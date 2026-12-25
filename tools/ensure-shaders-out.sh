#!/bin/sh
# Generate placeholder D3D11 shaders (.cso) so a Windows release build can link
# without fxc/dxc. Honors GPUI_SHADERS_DIR if set; default to tools/shaders-out.
set -eu
MODS="quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite"
STAGES="vertex fragment"
OUT="${GPUI_SHADERS_DIR:-tools/shaders-out}"
mkdir -p "$OUT"
: > "$OUT/.keep"
for m in $MODS; do
  for s in $STAGES; do
    printf '\x00\x01\x02\x03PLACEHOLDER' > "$OUT/${m}_${s}.cso"
  done
done
echo "generated $(( $(ls -1 "$OUT" | wc -l) )) placeholder .cso into $OUT/"
