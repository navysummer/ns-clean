extern crate libc;
#[cfg(feature = "wayland")]
extern crate memmap2;
// Vendored static libxkbcommon/libxcb/libXau (see Cargo.toml / ../xkbcommon-sys).
// Referencing the crate here forces its `cargo:rustc-link-lib` directives into
// the final link (Rust only links dependency crates that are actually used).
extern crate xkbcommon_sys;

pub mod xkb;
