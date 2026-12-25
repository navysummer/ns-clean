#!/bin/sh
# Compile the D3D11 shaders (.hlsl -> .cso) so a Windows release build can
# cross-compile on a host without fxc.exe.
#
# Usage:
#   tools/build-d3d11-shaders.sh [path-to-dxc]
#
# Requires the standalone DirectXShaderCompiler (dxc), e.g. the Linux release
# tarball from https://github.com/microsoft/DirectXShaderCompiler/releases.
#
# On a Windows host, prefer running `cargo build` directly (it picks up fxc
# automatically) and skip this script.

set -eu

DXC="${1:-dxc}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

# Locate shaders.hlsl under the cargo registry (gpui_renderer_d3d11 sources).
HLSL=""
for src in \
  "$(find ~/.cargo/registry/src -path '*gpui_renderer_d3d11*/src/shaders.hlsl' 2>/dev/null | head -1)" \
  "$SCRIPT_DIR/../../../.cargo/registry/src/*/gpui_renderer_d3d11-*/src/shaders.hlsl" ; do
  if [ -n "$src" ] && [ -f "$src" ]; then
    HLSL="$src"; break
  fi
done

if [ -z "$HLSL" ]; then
  echo "error: could not locate gpui_renderer_d3d11/src/shaders.hlsl" >&2
  exit 1
fi

OUT_DIR="$SCRIPT_DIR/tools/shaders-out"
mkdir -p "$OUT_DIR"

MODULES="quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite"
STAGES="vertex vs fragment ps"

ok=0
fail=0
for mod in $MODULES; do
  for st in $STAGES; do
    case "$st" in
      vertex)  entry="_vertex" ;;
      fragment) entry="_fragment" ;;
    esac
    out="$OUT_DIR/${mod}${entry}.cso"
    if "$DXC" "$HLSL" -T "vs_4_1" -E "${mod}${entry}" -Fo "$out" >/dev/null 2>&1; then
      echo "  ok ${mod}_${st}  -> $(wc -c < "$out") bytes"
      ok=$((ok+1))
    else
      echo "error: dxc failed for ${mod}_${st} (entry ${mod}${entry})" >&2
      fail=$((fail+1))
    fi
  done
done

echo "compiled ${ok} shaders into ${OUT_DIR}/ (${fail} failures)"
[ "$fail" -eq 0 ] || exit 1
