//! Static libxkbcommon/libxcb/libXau bundled for self-contained Linux builds.
//! Linking happens entirely through this crate's build.rs; no system
//! libxkbcommon-dev / libxcb / libXau headers are required at build or run time.

#[link(name = "xkbcommon", kind = "static")]
#[link(name = "xkbcommon-x11", kind = "static")]
#[link(name = "xcb", kind = "static")]
#[link(name = "Xau", kind = "static")]
extern "C" {}
