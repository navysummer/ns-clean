// Builds vendored libxkbcommon 1.7.0 + libxcb 1.17.0 + libXau 1.0.11
// statically for the target triple, so Linux cross builds need no system
// libxkbcommon-dev / libxcb / libXau.h. Generated files (bison parser,
// xcb protocol stubs) are pre-generated under gen/ (see tools/gen-sources.sh
// in the upstream project for how they were produced).
use std::path::PathBuf;

fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    let out_dir = std::env::var("OUT_DIR").unwrap();
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let gen = manifest.join("../xkbcommon-sys-build/gen");
    let xkb = manifest.join("../libxkbcommon-1.7.0");
    let xcb = manifest.join("../libxcb-1.17.0");
    let xau = manifest.join("../libXau");

    println!("cargo:rerun-if-changed=build.rs");
    for d in [&xkb, &xcb, &xau, &gen] {
        walk_rerun(d);
    }

    let is_musl = target.contains("musl");
    let _ = is_musl;

    // Upstream libxkbcommon / libxcb / libXau ship a few functions whose
    // parameters are unused in some #ifndef branches and some non-void
    // functions that omit a return on a path; silence just those two lints.
    fn no_warn(b: &mut cc::Build) -> &mut cc::Build {
        b.flag("-Wno-unused-parameter")
            .flag("-Wno-return-type")
            .flag("-Wno-unused-but-set-variable")
            .flag("-Wno-missing-field-initializers")
            .flag("-Wno-sign-compare")
            .flag("-Wno-alloc-size")
            .flag("-Wno-incompatible-pointer-types-discards-qualifiers")
            .flag("-Wno-format")
    }

    // ---- libxkbcommon core ----
    let xkb_srcs = [
        "src/atom.c",
        "src/context.c",
        "src/context-priv.c",
        "src/keymap-priv.c",
        "src/keymap.c",
        "src/keysym.c",
        "src/keysym-utf.c",
        "src/state.c",
        "src/text.c",
        "src/utf8.c",
        "src/util-list.c",
        "src/utils.c",
        "src/compose/parser.c",
        "src/compose/paths.c",
        "src/compose/state.c",
        "src/compose/table.c",
        "src/xkbcomp/action.c",
        "src/xkbcomp/ast-build.c",
        "src/xkbcomp/compat.c",
        "src/xkbcomp/expr.c",
        "src/xkbcomp/include.c",
        "src/xkbcomp/keycodes.c",
        "src/xkbcomp/keymap.c",
        "src/xkbcomp/keymap-dump.c",
        "src/xkbcomp/keywords.c",
        "src/xkbcomp/rules.c",
        "src/xkbcomp/scanner.c",
        "src/xkbcomp/symbols.c",
        "src/xkbcomp/types.c",
        "src/xkbcomp/vmod.c",
        "src/xkbcomp/xkbcomp.c",
    ];
    let mut b = cc::Build::new();
    b.opt_level(2)
        .flag_if_supported("-fno-strict-aliasing")
        .include(&gen)
        .include(xkb.join("src"))
        .include(xkb.join("include"))
        .define("HAVE_CONFIG_H", "1");
    for s in &xkb_srcs {
        b.file(xkb.join(s));
    }
    b.file(gen.join("parser.c"));
    no_warn(&mut b);
    b.compile("xkbcommon");

    // ---- libxcb core + xkb extension ----
    // libxcb sources do `#include "config.h"` with quotes, so the compiler
    // searches the source file's own dir first, then -I paths. Both
    // libxkbcommon and libxcb ship a config.h; stage a private include dir
    // holding only the libxcb config (gen/xcb_config.h) so the quoted
    // include resolves to it and never to libxkbcommon's config.h.
    let xcb_inc = PathBuf::from(&out_dir).join("xcb-inc");
    std::fs::create_dir_all(&xcb_inc).unwrap();
    std::fs::copy(gen.join("xcb_config.h"), xcb_inc.join("config.h")).unwrap();
    let mut b = cc::Build::new();
    b.opt_level(2)
        .include(&xcb_inc)
        .include(&gen)
        .include(xcb.join("src"))
        .include(xau.join("include"))
        .define("HAVE_CONFIG_H", "1")
        .define("_GNU_SOURCE", "1");
    for s in [
        "src/xcb_conn.c",
        "src/xcb_in.c",
        "src/xcb_out.c",
        "src/xcb_ext.c",
        "src/xcb_list.c",
        "src/xcb_util.c",
        "src/xcb_xid.c",
        "src/xcb_auth.c",
    ] {
        b.file(xcb.join(s));
    }
    b.file(gen.join("xkb.c"));
    b.file(gen.join("xproto.c"));
    b.file(gen.join("bigreq.c"));
    b.file(gen.join("xc_misc.c"));
    no_warn(&mut b);
    b.compile("xcb");

    // ---- libXau ----
    let mut b = cc::Build::new();
    b.opt_level(2).include(&xau).include(xau.join("include"));
    for s in [
        "AuDispose.c",
        "AuFileName.c",
        "AuGetAddr.c",
        "AuGetBest.c",
        "AuLock.c",
        "AuRead.c",
        "AuUnlock.c",
        "AuWrite.c",
    ] {
        b.file(xau.join(s));
    }
    no_warn(&mut b);
    b.compile("Xau");

    // ---- libxkbcommon-x11 (needs xcb headers) ----
    // Its sources include <xcb/xkb.h>; stage a private include dir with
    // xcb/*.h symlinks onto the generated headers + libxcb's own xcb.h.
    let x11_inc = PathBuf::from(&out_dir).join("x11-inc");
    let xcb_hdir = x11_inc.join("xcb");
    std::fs::create_dir_all(&xcb_hdir).unwrap();
    for h in ["xkb.h", "xproto.h", "bigreq.h", "xc_misc.h"] {
        link_or_copy(&gen.join(h), &xcb_hdir.join(h));
    }
    link_or_copy(&xcb.join("src/xcb.h"), &xcb_hdir.join("xcb.h"));
    link_or_copy(&xcb.join("src/xcbext.h"), &xcb_hdir.join("xcbext.h"));
    let mut b = cc::Build::new();
    b.opt_level(2)
        .flag_if_supported("-fno-strict-aliasing")
        .include(&gen)
        .include(&x11_inc)
        .include(xkb.join("src"))
        .include(xkb.join("include"))
        .define("HAVE_CONFIG_H", "1");
    for s in ["src/x11/keymap.c", "src/x11/state.c", "src/x11/util.c"] {
        b.file(xkb.join(s));
    }
    no_warn(&mut b);
    b.compile("xkbcommon-x11");

    // Link order matters for static archives.
    println!("cargo:rustc-link-lib=static=xkbcommon-x11");
    println!("cargo:rustc-link-lib=static=xkbcommon");
    println!("cargo:rustc-link-lib=static=xcb");
    println!("cargo:rustc-link-lib=static=Xau");
    let _ = out_dir;
}

fn link_or_copy(src: &std::path::Path, dst: &std::path::Path) {
    let _ = std::fs::remove_file(dst);
    #[cfg(unix)]
    {
        if std::os::unix::fs::symlink(src, dst).is_err() {
            std::fs::copy(src, dst).unwrap();
        }
    }
    #[cfg(not(unix))]
    {
        std::fs::copy(src, dst).unwrap();
    }
}

fn walk_rerun(d: &std::path::Path) {
    fn rec(p: &std::path::Path) {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                let path = e.path();
                if path.is_dir() {
                    rec(&path);
                } else {
                    println!("cargo:rerun-if-changed={}", path.display());
                }
            }
        }
    }
    rec(d);
}
