//! Finding out which Java we have, and starting it.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use crate::{Error, Result};

/// The extension engine doesn't start on anything older.
const OLDEST: u32 = 21;

/// What an engine gets from this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// Only a ceiling: the engines start small and give memory back.
    pub max_heap_mb: u32,
    /// The port of a proxy on this PC that everything has to go through.
    pub proxy: Option<u16>,
}

impl Needs {
    /// Big CloudStream extensions ran out of 512 MB while they loaded.
    pub fn cloudstream() -> Self {
        Self::part(4, 1024, 3072, 1536)
    }

    /// One engine holds all of Aniyomi and Mihon.
    pub fn extensions() -> Self {
        Self::part(8, 512, 1536, 768)
    }

    fn part(divide: u32, least: u32, most: u32, unknown: u32) -> Self {
        let mut system = sysinfo::System::new();
        system.refresh_memory();
        let memory = u32::try_from(system.total_memory() >> 20).unwrap_or(u32::MAX);
        let heap = if memory == 0 {
            unknown
        } else {
            (memory / divide).clamp(least, most)
        };
        Self {
            max_heap_mb: heap,
            proxy: None,
        }
    }
}

/// A Java program that is new enough for both engines.
#[derive(Clone, Debug)]
pub struct Java(PathBuf);

impl Java {
    pub fn new(program: impl Into<PathBuf>) -> Result<Self> {
        let program = program.into();
        let output = quiet(Command::new(&program).arg("-version"))
            .output()
            .map_err(|error| Error::Start(format!("{}: {error}", program.display())))?;
        let text = String::from_utf8_lossy(&output.stderr);
        match version(&text) {
            Some(found) if found >= OLDEST => Ok(Self(program)),
            Some(found) => Err(Error::Start(format!(
                "Java {OLDEST} or newer is needed, and this is Java {found}"
            ))),
            None => Err(Error::Start(format!("{} is not Java", program.display()))),
        }
    }

    pub(crate) fn command(&self, needs: Needs) -> Command {
        let mut command = Command::new(&self.0);
        let max_heap_mb = needs.max_heap_mb;
        if let Some(port) = needs.proxy {
            for kind in ["http", "https"] {
                command.arg(format!("-D{kind}.proxyHost=127.0.0.1"));
                command.arg(format!("-D{kind}.proxyPort={port}"));
            }
        }
        command
            .arg(format!("-Xmx{max_heap_mb}m"))
            // Without these an idle engine never gives memory back: one kept
            // 1.6 GB when it needed 150 MB (see the memory rules).
            .args([
                "-Xms64m",
                "-XX:+UseG1GC",
                "-XX:G1PeriodicGCInterval=30000",
                "-XX:MinHeapFreeRatio=10",
                "-XX:MaxHeapFreeRatio=30",
                "-XX:+ExitOnOutOfMemoryError",
                "-Dfile.encoding=UTF-8",
            ]);
        quiet(&mut command);
        command
    }
}

/// Reads `21` from `openjdk version "21.0.13" ...`, and `8` from `"1.8.0_1"`.
fn version(text: &str) -> Option<u32> {
    let quoted = text.split("version \"").nth(1)?;
    let mut parts = quoted.split(|c: char| !c.is_ascii_digit());
    match parts.next()?.parse().ok()? {
        1 => parts.next()?.parse().ok(),
        major => Some(major),
    }
}

/// Keeps a black console window from flashing up on Windows.
pub(crate) fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.stdin(Stdio::null())
}

/// Every jar in the folder, as Java's `-cp` wants it.
pub(crate) fn all_jars(folder: &Path) -> impl AsRef<OsStr> + use<> {
    folder.join("*")
}

/// Waits a moment for the engine to end by itself, then ends it.
pub(crate) fn stop(child: &mut Child, wait: Duration) {
    let end = Instant::now() + wait;
    while Instant::now() < end {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn reads_new_and_old_version_numbers() {
        assert_eq!(
            version("openjdk version \"21.0.13.1\" 2026-11-17"),
            Some(21)
        );
        assert_eq!(version("java version \"1.8.0_401\""), Some(8));
        assert_eq!(version("openjdk version \"25\" 2025-09-16"), Some(25));
        assert_eq!(version("bash: java: command not found"), None);
    }
}
