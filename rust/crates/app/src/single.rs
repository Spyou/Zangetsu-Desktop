//! Only one copy of the app runs, because two would change the same data.
//!
//! A second copy, such as the one Windows starts for a `zangetsu://` link,
//! hands its link to the first and ends.

use std::{
    fs::{File, TryLockError},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    time::Duration,
};

const LOCK: &str = "running.lock";
/// The port and a secret, so that only programs of this user can send links.
const ADDRESS: &str = "running.address";
const WAIT: Duration = Duration::from_secs(3);
const LONGEST: u64 = 64 << 10;

pub enum Copy {
    /// Keep it for as long as the app runs.
    First(First),
    /// The link went to the copy that was running.
    Second,
}

pub struct First {
    _lock: File,
    links: async_channel::Receiver<String>,
}

impl First {
    /// What other copies were started with. Empty means "show the window".
    pub fn links(&self) -> async_channel::Receiver<String> {
        self.links.clone()
    }
}

pub fn start(folder: &Path, link: &str) -> io::Result<Copy> {
    let lock = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(folder.join(LOCK))?;
    match lock.try_lock() {
        Ok(()) => listen(folder, lock).map(Copy::First),
        Err(TryLockError::WouldBlock) => hand_over(folder, link).map(|()| Copy::Second),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn listen(folder: &Path, lock: File) -> io::Result<First> {
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut secret = [0_u8; 16];
    getrandom::fill(&mut secret).map_err(|error| io::Error::other(error.to_string()))?;
    let secret: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
    let path = folder.join(ADDRESS);
    let _ = std::fs::remove_file(&path);
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    write!(
        options.open(path)?,
        "{} {secret}",
        server.local_addr()?.port()
    )?;
    let (send, links) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("links".into())
        .spawn(move || {
            for stream in server.incoming().flatten() {
                if let Some(link) = receive(&stream, &secret)
                    && send.try_send(link).is_err()
                {
                    return;
                }
            }
        })?;
    Ok(First { _lock: lock, links })
}

fn receive(stream: &TcpStream, secret: &str) -> Option<String> {
    stream.set_read_timeout(Some(WAIT)).ok()?;
    let mut lines = BufReader::new(stream.take(LONGEST)).lines();
    if lines.next()?.ok()? != secret {
        return None;
    }
    let link = lines.next()?.ok()?;
    let mut stream = stream;
    stream.write_all(b"ok").ok()?;
    Some(link)
}

fn hand_over(folder: &Path, link: &str) -> io::Result<()> {
    let wrong = || io::Error::other("the running copy can't be reached");
    let mut tries = 0;
    loop {
        // The first copy may have started just now and not listen yet.
        match send(folder, link) {
            Some(()) => return Ok(()),
            None if tries == 20 => return Err(wrong()),
            None => std::thread::sleep(Duration::from_millis(100)),
        }
        tries += 1;
    }
}

fn send(folder: &Path, link: &str) -> Option<()> {
    let address = std::fs::read_to_string(folder.join(ADDRESS)).ok()?;
    let (port, secret) = address.split_once(' ')?;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse().ok()?)).ok()?;
    stream.set_read_timeout(Some(WAIT)).ok()?;
    let link = link.replace(['\r', '\n'], "");
    write!(stream, "{secret}\n{link}\n").ok()?;
    let mut answer = [0; 2];
    stream.read_exact(&mut answer).ok()?;
    (&answer == b"ok").then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_hands_its_link_to_the_first() {
        let folder = tempfile::tempdir().unwrap();
        let Copy::First(first) = start(folder.path(), "").unwrap() else {
            panic!("nothing was running");
        };
        for link in ["zangetsu://open?s=a&u=b", ""] {
            assert!(matches!(start(folder.path(), link).unwrap(), Copy::Second));
            assert_eq!(first.links().recv_blocking().unwrap(), link);
        }
        // Somebody who doesn't know the secret is ignored.
        let address = std::fs::read_to_string(folder.path().join(ADDRESS)).unwrap();
        let port = address.split_once(' ').unwrap().0.parse::<u16>().unwrap();
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.write_all(b"guess\nzangetsu://open\n").unwrap();
        assert_eq!(stream.read(&mut [0; 2]).unwrap_or(0), 0);
        assert!(first.links().is_empty());
        // After it ends, or crashes, the next one is the first again.
        drop(first);
        assert!(matches!(start(folder.path(), "").unwrap(), Copy::First(_)));
    }
}
