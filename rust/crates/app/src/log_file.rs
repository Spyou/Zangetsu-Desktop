//! Keeps what the app prints in a file, so testers can send it.
//!
//! A released Windows app has no console, so without this every message is lost.

use std::{
    fs::File,
    path::{Path, PathBuf},
};

const KEPT_RUNS: usize = 10;

/// Sends everything printed from now on to `latest.log`, and keeps the logs of
/// the nine runs before. Returns the file.
pub fn start(folder: &Path) -> std::io::Result<PathBuf> {
    let file = open(folder)?;
    redirect(file)?;
    Ok(folder.join("latest.log"))
}

fn open(folder: &Path) -> std::io::Result<File> {
    std::fs::create_dir_all(folder)?;
    make_room(folder, "log");
    File::create(folder.join("latest.log"))
}

/// Moves `latest` to `previous`, `previous` to `older-3`, and so on.
pub fn make_room(folder: &Path, kind: &str) {
    let name = |age| match age {
        1 => format!("latest.{kind}"),
        2 => format!("previous.{kind}"),
        _ => format!("older-{age}.{kind}"),
    };
    for age in (1..KEPT_RUNS).rev() {
        // The first runs have nothing to keep.
        let _ = std::fs::rename(folder.join(name(age)), folder.join(name(age + 1)));
    }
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
    fn keeps_the_logs_of_ten_runs() {
        let folder = tempfile::tempdir().unwrap();
        for run in 1..=12 {
            write!(open(folder.path()).unwrap(), "{run}").unwrap();
        }
        let read = |name: &str| std::fs::read_to_string(folder.path().join(name)).unwrap();
        assert_eq!(
            ["latest.log", "previous.log", "older-3.log", "older-10.log"].map(read),
            ["12", "11", "10", "3"]
        );
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), KEPT_RUNS);
    }
}
