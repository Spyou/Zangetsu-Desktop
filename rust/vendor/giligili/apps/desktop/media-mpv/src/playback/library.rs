//! Zangetsu: finds the mpv library that `scripts/desktop/build-libmpv` made.
//!
//! There is no fallback to a system mpv. It lacks the GPU output patch and may
//! lack DASH, so videos would fail in ways that are hard to explain.

use std::{io, path::PathBuf};

#[cfg(target_os = "macos")]
pub(super) const CORE_VIDEO: &std::ffi::CStr = c"mpv_giligili_render_corevideo_v3";
#[cfg(target_os = "linux")]
pub(super) const VULKAN_ABI: &std::ffi::CStr = c"mpv_giligili_vulkan_abi_v1";

pub const LIBRARY: &str = if cfg!(windows) {
    "libmpv-2.dll"
} else if cfg!(target_os = "macos") {
    "libmpv.2.dylib"
} else {
    "libmpv.so.2"
};

pub(super) fn load_library() -> io::Result<()> {
    if libmpv2_sys::library().is_some() {
        return Ok(());
    }
    let path = library_path().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{LIBRARY} is missing beside the app and in MPV_DIR"),
        )
    })?;
    unsafe { libmpv2_sys::load(&path) }
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
}

/// `MPV_DIR` is for development. An installed app ships the library itself.
pub fn library_path() -> Option<PathBuf> {
    let development = std::env::var_os("MPV_DIR")
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join(LIBRARY));
    // Windows only searches beside the library for what it needs if the path is a full one.
    [bundled_library(), development]
        .into_iter()
        .flatten()
        .find_map(|path| path.canonicalize().ok().filter(|path| path.is_file()))
}

fn bundled_library() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let directory = exe.parent()?;
    Some(if cfg!(target_os = "macos") {
        directory.join("../Frameworks").join(LIBRARY)
    } else if cfg!(windows) {
        directory.join(LIBRARY)
    } else {
        directory.join("../lib").join(LIBRARY)
    })
}

#[cfg(target_os = "linux")]
pub(super) fn vulkan_abi_version() -> Option<u32> {
    let library = libmpv2_sys::library()?;
    let symbol = unsafe {
        *library
            .get::<unsafe extern "C" fn() -> u32>(VULKAN_ABI.to_bytes_with_nul())
            .ok()?
    };
    Some(unsafe { symbol() })
}
