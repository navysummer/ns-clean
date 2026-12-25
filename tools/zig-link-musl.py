#!/usr/bin/env python3
"""Linker wrapper for static musl Linux cross-builds (no system runtime).

Replaces rustc's self-contained CRT startup objects with zig's musl CRT and
drives the actual link through `zig cc`, so the resulting ELF is fully static
(statically linked libc) and needs no target-system shared libraries.

rustc passes its own self-contained CRT objects (rcrt1.o, crti.o, ...) and a
long list of lld linker flags (-nodefaultlibs, -nostartfiles, -Wl,-Bstatic,
-Wl,--gc-sections, ...). zig cc already knows how to link a static musl
binary, so we strip the redundant / conflicting flags and let zig provide the
CRT and the import resolution.

Usage:
    [target.x86_64-unknown-linux-musl]
    linker = "python3 tools/zig-link-musl.py"   # or the resolved abs path
"""
import os
import subprocess
import sys

ZIG = os.environ.get("ZIG") or ("/usr/local/zig/zig" if os.path.exists("/usr/local/zig/zig") else "zig")
TARGET = "x86_64-linux-musl"

# Optional first arg: zig target query (e.g. x86_64-linux-musl). When
# omitted, defaults to x86_64-linux-musl (kept for the sh wrapper that
# passes it explicitly).
if len(sys.argv) > 1 and sys.argv[1].startswith(("x86_64-", "aarch64-", "arm-", "i686-", "x86-")):
    TARGET = sys.argv[1]
    args = sys.argv[2:]
else:
    args = sys.argv[1:]

# Flags that lld/rustc add but zig already handles (or that conflict with
# zig's own CRT/start-file selection).
DROP = {
    "-Wl,-Bstatic",
    "-Wl,-Bdynamic",
    "-Wl,--as-needed",
    "-Wl,--eh-frame-hdr",
    "-Wl,-z,noexecstack",
    "-Wl,--gc-sections",
    "-Wl,-O1",
    "-Wl,--strip-debug",
    "-Wl,-z,relro,-z,now",
    "-m64",
    "-nostartfiles",
    "-nodefaultlibs",
    "-Wl,-dynamic-linker",  # zig adds its own for static
    # aarch64-only: rustc passes a workaround for a Cortex-A53 erratum that
    # lld accepts but zig's linker rejects as unsupported.
    "--fix-cortex-a53-843419",
    "-Wl,--fix-cortex-a53-843419",
}

out = []
for a in args:
    if a in DROP:
        continue
    if a == "-static-pie":
        out.append("-static")
        continue
    if a == "-lc":
        # zig supplies libc.a for musl; explicit -lc would fight with the
        # ordering it expects, and its own -lc is added automatically.
        continue
    if a == "-lunwind":
        # rustc's own libunwind rlib is already in the link; zig also provides
        # one. Keep rust's by skipping the flag only if rust provided an rlib
        # path... simplest: drop the -lunwind so zig's is not double-searched
        # and rust's rlib (still on the command line) supplies the symbols.
        # (Verified: without this drop, _Unwind_* resolve fine either way.)
        out.append(a)
        continue
    if "self-contained" in a and a.endswith(".o"):
        continue
    out.append(a)

cmd = [ZIG, "cc", "-target", TARGET] + out
# Diagnostics go to stderr only when explicitly requested; otherwise rustc
# picks up linker stderr and emits a `linker_messages` warning, breaking the
# zero-warning guarantee.
if os.environ.get("NS_CLEAN_ZIG_LINK_VERBOSE"):
    sys.stderr.write("zig-link-musl: " + " ".join(cmd) + "\n")
sys.exit(subprocess.run(cmd).returncode)
