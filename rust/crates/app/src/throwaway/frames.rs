//! Measures every frame, only while testing. It goes away with this folder.
//!
//! `frames.csv` gets one line for each frame. A thread of its own writes it, so
//! that measuring doesn't slow the frames down. Every ten seconds `latest.log`
//! gets a summary.

use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    sync::{
        OnceLock,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

const NAME: &str = "frames.csv";
const SAVE_EVERY: Duration = Duration::from_secs(1);
const SUMMARY_EVERY: Duration = Duration::from_secs(10);
/// The screen stands still when nothing changes. Longer gaps are that, not lag.
const STANDING_STILL: Duration = Duration::from_millis(500);
/// About 60 MB, or many hours.
const MOST_LINES: u64 = 2_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The window was drawn again.
    Screen,
    /// The player handed over a new picture.
    Video,
}

struct Frame {
    kind: Kind,
    at: Instant,
    work: Duration,
}

static FRAMES: OnceLock<Sender<Frame>> = OnceLock::new();

pub fn start(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let path = folder.join(NAME);
    let _ = std::fs::rename(&path, folder.join("frames-previous.csv"));
    let mut file = BufWriter::new(File::create(path)?);
    writeln!(file, "at_ms,kind,since_last_ms,work_ms")?;
    let (send, receive) = channel();
    if FRAMES.set(send).is_ok() {
        std::thread::spawn(move || write(&receive, &mut file, Instant::now()));
    }
    Ok(())
}

/// Notes a frame that the app started to work on at `began`.
pub fn record(kind: Kind, began: Instant) {
    if let Some(frames) = FRAMES.get() {
        let work = began.elapsed();
        let _ = frames.send(Frame {
            kind,
            at: began,
            work,
        });
    }
}

/// How long one step took, such as a search.
pub fn step(name: &str, began: Instant) {
    eprintln!("timing: {name} took {:.3} ms", ms(began.elapsed()));
}

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.
}

fn write(frames: &Receiver<Frame>, file: &mut impl Write, started: Instant) {
    let mut last: [Option<Instant>; 2] = [None; 2];
    let mut gaps: [Vec<Duration>; 2] = Default::default();
    let mut summary = Instant::now();
    let mut saved = Instant::now();
    let mut lines = 0;
    loop {
        match frames.recv_timeout(SAVE_EVERY) {
            Ok(frame) => {
                let index = frame.kind as usize;
                let gap = last[index]
                    .replace(frame.at)
                    .map_or(Duration::ZERO, |last| frame.at - last);
                if !gap.is_zero() && gap < STANDING_STILL {
                    gaps[index].push(gap);
                }
                if lines < MOST_LINES {
                    lines += 1;
                    let _ = writeln!(
                        file,
                        "{:.3},{:?},{:.3},{:.3}",
                        ms(frame.at - started),
                        frame.kind,
                        ms(gap),
                        ms(frame.work)
                    );
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Closing the app, or a crash, then loses a second at most.
        if saved.elapsed() >= SAVE_EVERY {
            saved = Instant::now();
            let _ = file.flush();
        }
        if summary.elapsed() >= SUMMARY_EVERY {
            summary = Instant::now();
            for (kind, gaps) in [Kind::Screen, Kind::Video].into_iter().zip(&mut gaps) {
                if let Some(text) = summarize(gaps) {
                    eprintln!("frames: {kind:?}: {text}");
                }
                gaps.clear();
            }
        }
    }
}

fn summarize(gaps: &mut [Duration]) -> Option<String> {
    gaps.sort_unstable();
    let longest = ms(*gaps.last()?);
    let total: Duration = gaps.iter().sum();
    let at = |part: usize| ms(gaps[(gaps.len() - 1) * part / 100]);
    Some(format!(
        "{} frames, average {:.3} ms, middle {:.3} ms, slowest 1% from {:.3} ms, longest {longest:.3} ms",
        gaps.len(),
        ms(total) / gaps.len() as f64,
        at(50),
        at(99),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_each_frame_with_fractions_of_a_millisecond() {
        let (send, receive) = channel();
        let started = Instant::now();
        for (index, kind) in [Kind::Screen, Kind::Video, Kind::Screen]
            .into_iter()
            .enumerate()
        {
            let at = started + Duration::from_micros(16_667) * index as u32;
            let work = Duration::from_micros(1_234);
            send.send(Frame { kind, at, work }).unwrap();
        }
        drop(send);
        let mut file = Vec::new();
        write(&receive, &mut file, started);
        assert_eq!(
            String::from_utf8(file).unwrap(),
            "0.000,Screen,0.000,1.234\n16.667,Video,0.000,1.234\n33.334,Screen,33.334,1.234\n"
        );
    }

    #[test]
    fn sums_up_the_slowest_frames() {
        let mut gaps = vec![Duration::from_millis(10); 99];
        gaps.push(Duration::from_millis(110));
        let text = summarize(&mut gaps).unwrap();
        assert!(text.starts_with("100 frames, average 11.000 ms, middle 10.000 ms"));
        assert!(text.ends_with("longest 110.000 ms"));
        assert_eq!(summarize(&mut []), None);
    }
}
