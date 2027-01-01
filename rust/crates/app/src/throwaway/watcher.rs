//! Writes down what testers can't see: memory of the app and its engines, what
//! the engines complain about, and crashes. It goes away with this folder.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use super::sources::only_hosts;

const EVERY: Duration = Duration::from_secs(10);
/// A broken engine can repeat itself forever.
const MOST_ENGINE_LINES: usize = 2000;
const RUNNING: &str = "running-";

/// What the screen holds on to. Growing numbers point to a leak.
pub static PICTURES: AtomicUsize = AtomicUsize::new(0);
pub static PICTURE_BYTES: AtomicU64 = AtomicU64::new(0);
static PLAYERS: AtomicUsize = AtomicUsize::new(0);

/// Lives inside every player, so a player that is never freed shows up.
pub struct CountPlayer(());

impl CountPlayer {
    pub fn new() -> Self {
        PLAYERS.fetch_add(1, Ordering::Relaxed);
        Self(())
    }
}

impl Drop for CountPlayer {
    fn drop(&mut self) {
        PLAYERS.fetch_sub(1, Ordering::Relaxed);
    }
}

static ENGINE_LINES: AtomicUsize = AtomicUsize::new(0);

pub fn start(logs: &Path, extension_log: PathBuf) {
    check_earlier_runs(logs);
    let _ = File::create(own_mark(logs));
    // Otherwise the messages of the run before show up as new ones.
    let _ = std::fs::remove_file(&extension_log);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |crash| {
        eprintln!(
            "crash: {crash}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        usual(crash);
    }));
    engines::on_log(engine_line);
    std::thread::spawn(move || watch(&extension_log));
}

fn own_mark(logs: &Path) -> PathBuf {
    logs.join(format!("{RUNNING}{}", std::process::id()))
}

/// Every run leaves a mark until it closes normally. A mark without its program
/// means that the run crashed or was ended by force.
fn check_earlier_runs(logs: &Path) {
    let system = System::new_with_specifics(
        sysinfo::RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing()),
    );
    let own = system
        .process(Pid::from_u32(std::process::id()))
        .map(|process| process.name());
    for mark in std::fs::read_dir(logs).into_iter().flatten().flatten() {
        let name = mark.file_name();
        let Some(id) = name.to_str().and_then(|name| name.strip_prefix(RUNNING)) else {
            continue;
        };
        let other = id
            .parse()
            .ok()
            .and_then(|id| system.process(Pid::from_u32(id)));
        if other.is_some() && other.map(|process| process.name()) == own {
            eprintln!("app: another copy is open as well");
        } else {
            eprintln!("crash: an earlier run didn't close normally. See its log");
            let _ = std::fs::remove_file(mark.path());
        }
    }
}

pub fn closed_normally(logs: &Path) {
    let _ = std::fs::remove_file(own_mark(logs));
    eprintln!("app: closed normally");
}

fn engine_line(engine: &str, line: &str) {
    match ENGINE_LINES.fetch_add(1, Ordering::Relaxed) {
        MOST_ENGINE_LINES => eprintln!("engine: too many messages, leaving out the rest"),
        count if count < MOST_ENGINE_LINES && !line.trim().is_empty() => {
            eprintln!("engine: {engine}: {}", only_hosts(&without_home(line)));
        }
        _ => {}
    }
}

/// The user's folder often has their name in it.
fn without_home(line: &str) -> String {
    dirs::home_dir().map_or_else(
        || line.to_owned(),
        |home| line.replace(&*home.to_string_lossy(), "~"),
    )
}

fn watch(extension_log: &Path) {
    let mut system = System::new();
    let mut read_to = 0;
    let started = Instant::now();
    // Opening the window takes memory that stays, so compare with 30 seconds in.
    let mut readings = 0;
    let mut settled = 0;
    loop {
        let own = memory_stats::memory_stats().map_or(0, |usage| usage.physical_mem >> 20);
        readings += 1;
        if readings <= 4 {
            settled = own;
        }
        eprintln!(
            "memory: after {:.0}s app {own} MB ({:+} MB since 30s), {} pictures ({} MB), {} players{}",
            started.elapsed().as_secs_f64(),
            own as i64 - settled as i64,
            PICTURES.load(Ordering::Relaxed),
            PICTURE_BYTES.load(Ordering::Relaxed) >> 20,
            PLAYERS.load(Ordering::Relaxed),
            engine_memory(&mut system)
        );
        for _ in 0..EVERY.as_secs() {
            std::thread::sleep(Duration::from_secs(1));
            for line in new_lines(extension_log, &mut read_to) {
                engine_line("extensions", &line);
            }
        }
    }
}

/// The engines are the programs that this app started.
fn engine_memory(system: &mut System) -> String {
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    let own = Pid::from_u32(std::process::id());
    let mut engines: Vec<_> = system
        .processes()
        .values()
        .filter(|process| process.parent() == Some(own) && process.thread_kind().is_none())
        .map(|process| {
            format!(
                ", {} {} MB",
                process.name().to_string_lossy(),
                process.memory() >> 20
            )
        })
        .collect();
    engines.sort();
    engines.concat()
}

fn new_lines(log: &Path, read_to: &mut u64) -> Vec<String> {
    let Ok(mut file) = File::open(log) else {
        return Vec::new();
    };
    // A restarted engine starts its log over.
    if file.metadata().is_ok_and(|log| log.len() < *read_to) {
        *read_to = 0;
    }
    let mut new = Vec::new();
    if file.seek(SeekFrom::Start(*read_to)).is_err() || file.read_to_end(&mut new).is_err() {
        return Vec::new();
    }
    // Leave half a line for the next time.
    let whole = new
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    *read_to += whole as u64;
    String::from_utf8_lossy(&new[..whole])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_whole_new_lines() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("engine.log");
        let mut at = 0;
        assert!(new_lines(&log, &mut at).is_empty());
        std::fs::write(&log, "one\ntwo\nhal").unwrap();
        assert_eq!(new_lines(&log, &mut at), ["one", "two"]);
        std::fs::write(&log, "one\ntwo\nhalf\n").unwrap();
        assert_eq!(new_lines(&log, &mut at), ["half"]);
        std::fs::write(&log, "new\n").unwrap();
        assert_eq!(new_lines(&log, &mut at), ["new"]);
    }
}
