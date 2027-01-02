//! Knows whether there is internet, and tells the app when it comes back.
//!
//! It tries to reach our own servers instead of asking the system: a PC can be
//! on Wi-Fi without any way out. One failed try isn't enough to say "offline".

use std::{
    net::{TcpStream, ToSocketAddrs},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

const WHILE_ONLINE: Duration = Duration::from_secs(10);
const WHILE_OFFLINE: Duration = Duration::from_secs(3);
const TRIES: u32 = 3;
/// Short breaks, such as switching the network, must not show as offline.
const GRACE: Duration = Duration::from_secs(8);
const BETWEEN_TRIES: Duration = Duration::from_secs(3);

/// True when one of these servers can be reached.
pub fn reaches_any(hosts: &[String]) -> bool {
    std::thread::scope(|scope| {
        let tries: Vec<_> = hosts
            .iter()
            .map(|host| scope.spawn(move || reaches(host)))
            .collect();
        // Every try is waited for, so none is left running behind the app.
        tries
            .into_iter()
            .map(|attempt| attempt.join().unwrap_or(false))
            .fold(false, |any, reached| any | reached)
    })
}

fn reaches(host: &str) -> bool {
    let Ok(mut addresses) = (host, 443).to_socket_addrs() else {
        return false;
    };
    addresses.any(|address| TcpStream::connect_timeout(&address, Duration::from_secs(3)).is_ok())
}

/// Watches the connection in the background until it is dropped.
pub struct Connection {
    offline: Arc<AtomicBool>,
    check: Sender<()>,
}

impl Connection {
    /// `changed` is told `true` when the internet is gone and `false` when it is
    /// back. It runs on the watcher's own thread.
    pub fn watch(
        offline: bool,
        reach: impl Fn() -> bool + Send + 'static,
        changed: impl Fn(bool) + Send + 'static,
    ) -> Self {
        let state = Arc::new(AtomicBool::new(offline));
        let (check, wanted) = mpsc::channel();
        let shared = state.clone();
        std::thread::spawn(move || {
            loop {
                let offline = shared.load(Ordering::Relaxed);
                let wait = if offline { WHILE_OFFLINE } else { WHILE_ONLINE };
                match wanted.recv_timeout(wait) {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                let started = Instant::now();
                let now_offline =
                    still_offline(offline, &reach, || started.elapsed(), std::thread::sleep);
                if now_offline != offline {
                    shared.store(now_offline, Ordering::Relaxed);
                    changed(now_offline);
                }
            }
        });
        Self {
            offline: state,
            check,
        }
    }

    pub fn is_offline(&self) -> bool {
        self.offline.load(Ordering::Relaxed)
    }

    /// Call this when a request failed, to find out sooner.
    pub fn check_now(&self) {
        let _ = self.check.send(());
    }
}

/// Coming back needs one success. Going offline needs several failures over
/// some time.
fn still_offline(
    offline: bool,
    reach: impl Fn() -> bool,
    passed: impl Fn() -> Duration,
    wait: impl Fn(Duration),
) -> bool {
    let mut tries = 1;
    loop {
        let tried_at = passed();
        if reach() {
            return false;
        }
        if offline || (tries >= TRIES && passed() >= GRACE) {
            return true;
        }
        tries += 1;
        wait(BETWEEN_TRIES.saturating_sub(passed().saturating_sub(tried_at)));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// Plays `answers` against a clock that only moves when asked to.
    fn run(offline: bool, answers: &[bool], each_try: u64) -> (bool, Duration, usize) {
        let clock = Cell::new(Duration::ZERO);
        let answers = RefCell::new(answers.iter());
        let tries = Cell::new(0);
        let result = still_offline(
            offline,
            || {
                tries.set(tries.get() + 1);
                clock.set(clock.get() + Duration::from_secs(each_try));
                *answers.borrow_mut().next().expect("asked too often")
            },
            || clock.get(),
            |time| clock.set(clock.get() + time),
        );
        (result, clock.get(), tries.get())
    }

    #[test]
    fn a_short_break_does_not_count_as_offline() {
        assert!(!run(false, &[false, true], 0).0);
        assert!(!run(false, &[false, false, true], 0).0);
    }

    #[test]
    fn a_real_break_counts_after_a_few_tries_and_seconds() {
        let (offline, time, tries) = run(false, &[false; 9], 0);
        assert!(offline && time >= GRACE && tries >= TRIES as usize);
        // Slow tries don't get another wait on top.
        let (offline, time, tries) = run(false, &[false; 9], 3);
        assert!(offline);
        assert_eq!((time.as_secs(), tries), (9, 3));
    }

    #[test]
    fn coming_back_needs_one_success() {
        assert_eq!(run(true, &[true], 0), (false, Duration::ZERO, 1));
        assert_eq!(run(true, &[false], 0), (true, Duration::ZERO, 1));
    }

    #[test]
    fn tells_the_app_about_changes_only() {
        let reachable = Arc::new(AtomicBool::new(false));
        let (send, told) = mpsc::channel();
        let reach = reachable.clone();
        let connection = Connection::watch(
            true,
            move || reach.load(Ordering::Relaxed),
            move |offline| send.send(offline).unwrap(),
        );
        connection.check_now();
        assert!(told.recv_timeout(Duration::from_millis(300)).is_err());
        reachable.store(true, Ordering::Relaxed);
        connection.check_now();
        assert_eq!(told.recv_timeout(Duration::from_secs(2)), Ok(false));
        assert!(!connection.is_offline());
    }
}
