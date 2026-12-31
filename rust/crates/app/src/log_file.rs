//! Keeps what the app prints in a file, so testers can send it.
//!
//! A released Windows app has no console, so without this every message is lost.

use std::{
    fs::File,
    path::{Path, PathBuf},
};

const LATEST: &str = "latest.log";
const PREVIOUS: &str = "previous.log";

/// Sends everything printed from now on to `latest.log`, and keeps the log of
/// the run before as `previous.log`. Returns the file.
pub fn start(folder: &Path) -> std::io::Result<PathBuf> {
    let file = open(folder)?;
    redirect(file)?;
    Ok(folder.join(LATEST))
}

fn open(folder: &Path) -> std::io::Result<File> {
    std::fs::create_dir_all(folder)?;
    let latest = folder.join(LATEST);
    // The first run has nothing to keep.
    let _ = std::fs::rename(&latest, folder.join(PREVIOUS));
    File::create(latest)
}

#[cfg(unix)]
fn redirect(file: File) -> std::io::Result<()> {
    rustix::stdio::dup2_stderr(file)?;
    Ok(())
}

#[cfg(windows)]
fn redirect(file: File) -> std::io::Result<()> {
    use std::os::windows::io::IntoRawHandle;

    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};

    // The handle stays open until the app ends, on purpose.
    let handle = file.into_raw_handle();
    // SAFETY: the handle is a file we own and never close.
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, handle) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn keeps_the_log_of_the_run_before() {
        let folder = tempfile::tempdir().unwrap();
        for run in ["first", "second", "third"] {
            write!(open(folder.path()).unwrap(), "{run}").unwrap();
        }
        let read = |name| std::fs::read_to_string(folder.path().join(name)).unwrap();
        assert_eq!(
            (read(LATEST), read(PREVIOUS)),
            ("third".into(), "second".into())
        );
    }
}
