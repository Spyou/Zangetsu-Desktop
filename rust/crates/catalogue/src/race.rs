//! Asks a few sources at the same time, and still prefers the first ones.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

use crate::finder::Reason;

const AT_ONCE: usize = 3;
/// How long a source that has something waits for a better one.
const PATIENCE: Duration = Duration::from_secs(4);
const TICK: Duration = Duration::from_millis(50);

/// Gets a source and where to put what it finds. That says `false` when nobody
/// wants more.
pub(crate) type Work<T> =
    dyn Fn(&str, &AtomicBool, &mut dyn FnMut(T) -> bool) -> Result<(), Reason> + Send + Sync;

pub(crate) struct Runner {
    pub source: String,
    pub limit: Duration,
}

enum Said<T> {
    Part(T),
    End(Result<(), Reason>),
}

struct Running<T> {
    since: Instant,
    stop: Arc<AtomicBool>,
    parts: Vec<T>,
    had_parts: bool,
    end: Option<Result<(), Reason>>,
}

/// Starts the next source. Nobody waits for its thread: one that hangs must not
/// hold the others.
fn start<T: Send + 'static>(
    place: usize,
    source: String,
    work: Arc<Work<T>>,
    sender: mpsc::Sender<(usize, Said<T>)>,
) -> Running<T> {
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::spawn(move || {
        let mut found =
            |part: T| !stopped.load(Relaxed) && sender.send((place, Said::Part(part))).is_ok();
        let ask = std::panic::AssertUnwindSafe(|| work(&source, &stopped, &mut found));
        let end = std::panic::catch_unwind(ask)
            .unwrap_or_else(|_| Err(Reason::Failed("The source stopped".into())));
        let _ = sender.send((place, Said::End(end)));
    });
    Running {
        since: Instant::now(),
        stop,
        parts: Vec::new(),
        had_parts: false,
        end: None,
    }
}

/// `tell` gets what they find, those of the first sources first. It returns
/// `false` when that is enough. `first_alone` gives the first one time for
/// itself. The answer says why the others had nothing.
pub(crate) fn race<T: Send + 'static>(
    runners: &[Runner],
    first_alone: bool,
    work: &Arc<Work<T>>,
    stop: &AtomicBool,
    tell: &mut dyn FnMut(&str, T) -> bool,
) -> Vec<(String, Reason)> {
    let (sender, said) = mpsc::channel();
    let mut running: Vec<Running<T>> = Vec::new();
    let mut front = 0;
    'race: while front < runners.len() && !stop.load(Relaxed) {
        let lanes = if first_alone && front == 0 {
            1
        } else {
            AT_ONCE
        };
        while running.len() < runners.len()
            && running.iter().filter(|one| one.end.is_none()).count() < lanes
        {
            let place = running.len();
            let source = runners[place].source.clone();
            running.push(start(place, source, work.clone(), sender.clone()));
        }
        let first = said.recv_timeout(TICK).ok();
        for (place, news) in first.into_iter().chain(said.try_iter()) {
            let one = &mut running[place];
            match news {
                // Too late.
                _ if one.end.is_some() => {}
                Said::Part(part) => {
                    one.parts.push(part);
                    one.had_parts = true;
                }
                Said::End(end) => one.end = Some(end),
            }
        }
        for (one, runner) in running.iter_mut().zip(runners) {
            if one.end.is_none() && one.since.elapsed() > runner.limit {
                one.stop.store(true, Relaxed);
                // Some links are better than none.
                one.end = Some(if one.had_parts {
                    Ok(())
                } else {
                    Err(Reason::Slow)
                });
            }
        }
        while front < running.len() {
            let one = &mut running[front];
            for part in one.parts.drain(..) {
                if !tell(&runners[front].source, part) {
                    break 'race;
                }
            }
            if one.end.is_none() {
                break;
            }
            front += 1;
        }
        let is_slow = running
            .get(front)
            .is_some_and(|one| !one.had_parts && one.since.elapsed() > PATIENCE);
        if is_slow {
            for (one, runner) in running.iter_mut().zip(runners).skip(front + 1) {
                for part in one.parts.drain(..) {
                    if !tell(&runner.source, part) {
                        break 'race;
                    }
                }
            }
        }
    }
    for one in &running {
        one.stop.store(true, Relaxed);
    }
    let ended = running.into_iter().zip(runners);
    ended
        .filter_map(|(one, runner)| Some((runner.source.clone(), one.end?.err()?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runners(names: &[&str], limit: u64) -> Vec<Runner> {
        let make = |name: &&str| Runner {
            source: (*name).into(),
            limit: Duration::from_millis(limit),
        };
        names.iter().map(make).collect()
    }

    /// The name says how long it takes and what it finds: `300:a,b`.
    fn work() -> Arc<Work<String>> {
        Arc::new(|name, _, found| {
            let (wait, finds) = name.split_once(':').unwrap();
            std::thread::sleep(Duration::from_millis(wait.parse().unwrap()));
            assert_ne!(finds, "crash");
            for one in finds.split(',').filter(|one| !one.is_empty()) {
                found(one.into());
            }
            if finds.is_empty() {
                Err(Reason::NoTitle)
            } else {
                Ok(())
            }
        })
    }

    fn run(names: &[&str], alone: bool, limit: u64) -> (Vec<String>, Vec<(String, Reason)>) {
        let mut told = Vec::new();
        let stop = AtomicBool::new(false);
        let reasons = race(
            &runners(names, limit),
            alone,
            &work(),
            &stop,
            &mut |_, part| {
                told.push(part);
                true
            },
        );
        (told, reasons)
    }

    #[test]
    fn keeps_the_order_and_says_what_went_wrong() {
        let (told, reasons) = run(&["200:a,b", "0:c", "0:", "0:crash", "0:d"], false, 5000);
        assert_eq!(told, ["a", "b", "c", "d"]);
        assert_eq!(reasons.len(), 2);
        assert_eq!(reasons[0], ("0:".into(), Reason::NoTitle));
        assert!(matches!(reasons[1].1, Reason::Failed(_)));
    }

    #[test]
    fn a_source_that_hangs_holds_nobody() {
        let began = Instant::now();
        let (told, reasons) = run(&["60000:a", "0:b"], false, 300);
        assert_eq!(told, ["b"]);
        assert_eq!(reasons, [("60000:a".into(), Reason::Slow)]);
        // Alone, the second one begins after it.
        let (told, _) = run(&["60000:a", "0:b"], true, 300);
        assert_eq!(told, ["b"]);
        assert!(began.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn stops_when_it_is_enough() {
        let mut told = 0;
        let stop = AtomicBool::new(false);
        race(
            &runners(&["0:a,b", "0:c"], 1000),
            false,
            &work(),
            &stop,
            &mut |_, _| {
                told += 1;
                false
            },
        );
        assert_eq!(told, 1);
        stop.store(true, Relaxed);
        race(
            &runners(&["0:a"], 1000),
            false,
            &work(),
            &stop,
            &mut |_, _| unreachable!(),
        );
    }
}
