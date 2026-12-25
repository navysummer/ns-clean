#!/usr/bin/env python3
"""Linker wrapper for x86_64-pc-windows-gnu cross-builds.

zig cc knows how to link a MinGW binary (CRT + import libraries), but rustc
passes `-nodefaultlibs` plus explicit -l<mingw-lib> flags whose archives under
zig are .def files. We drop `-nodefaultlibs` so zig adds the MinGW CRT and
system import libraries automatically, and drop the redundant explicit
-l<mingw> flags so zig resolves them from its own lib dirs.
"""
import os, subprocess, sys

ZIG = os.environ.get("ZIG") or ("/usr/local/zig/zig" if os.path.exists("/usr/local/zig/zig") else "zig")
TARGET = "x86_64-windows-gnu"

if len(sys.argv) > 1 and sys.argv[1].startswith(("x86_64-", "i686-", "aarch64-")):
    TARGET = sys.argv[1]
    args = sys.argv[2:]
else:
    args = sys.argv[1:]

# Flags rustc adds that fight zig's own CRT/import selection.
DROP = {
    "-nodefaultlibs",
    "-nostartfiles",
    "-Wl,-Bstatic",
    "-Wl,-Bdynamic",
    "-Wl,--gc-sections",
    "-Wl,-O1",
    "-Wl,--strip-debug",
    "-Wl,--dynamicbase",
    "-Wl,--disable-auto-image-base",
    "-Wl,--auto-image-base",
    "-Wl,--high-entropy-va",
    "-m64",
}
# Explicit mingw libs zig already provides (as import libs / CRT objects).
MINGW_LIBS = {
    # CRT / compiler-rt: zig links its own static CRT + libunwind when
    # -nodefaultlibs is dropped, so explicit references would be duplicates.
    "-lmsvcrt", "-lmingwex", "-lmingw32", "-lgcc", "-lgcc_eh",
    "-l:libpthread.a", "-lsynchronization", "-lgpui",
    # System import libraries are kept (zig resolves .def -> .lib); the
    # following are NOT dropped.
}

out = []
for a in args:
    if a in DROP:
        continue
    if a in MINGW_LIBS:
        continue
    out.append(a)

# zig's mingw CRT lacks a usable libunwind for Rust's panic_unwind on
# x86_64-windows-gnu; vendor a static libunwind built from zig's own source
# (see tools/build-libunwind.sh) and link it, plus libstdc++ for the C++ ABI
# vtables (__cxxabiv1::*) that libunwind's SEH shim references.
HERE = os.path.dirname(os.path.abspath(__file__))
UNWIND = os.path.join(HERE, "..", "vendor", "libunwind")
if TARGET == "x86_64-windows-gnu":
    out = out + [UNWIND + "/libunwind-x86_64.a", "-lstdc++"]

# -static makes zig link the static MinGW CRT (libcmt etc.) instead of the
# dynamic UCRT, so the resulting .exe has no vcruntime/ucrt DLL dependency.
cmd = [ZIG, "cc", "-target", TARGET, "-static"] + out
if os.environ.get("NS_CLEAN_ZIG_LINK_VERBOSE"):
    sys.stderr.write("zig-link-mingw: " + " ".join(cmd) + "\n")
sys.exit(subprocess.run(cmd).returncode)
