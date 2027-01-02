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
    bundled_libraries()
        .into_iter()
        .chain(development)
        .find_map(|path| path.canonicalize().ok().filter(|path| path.is_file()))
}

/// On Linux, an installed app has its libraries in `lib`, and one that only was
/// unpacked has them beside it.
fn bundled_libraries() -> Vec<PathBuf> {
    let exe = std::env::current_exe().and_then(|exe| exe.canonicalize());
    let Some(directory) = exe.ok().and_then(|exe| Some(exe.parent()?.to_owned())) else {
        return Vec::new();
    };
    let folders: &[&str] = if cfg!(target_os = "macos") {
        &["../Frameworks"]
    } else if cfg!(windows) {
        &["."]
    } else {
        &[".", "../lib"]
    };
    folders
        .iter()
        .map(|folder| directory.join(folder).join(LIBRARY))
        .collect()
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
