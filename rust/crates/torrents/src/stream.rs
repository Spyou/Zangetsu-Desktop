//! Plays a torrent while it downloads. The player gets an address on this PC,
//! and what it asks for is downloaded first. Nothing stays on the disk
//! afterwards.
//!
//! Others see this PC's address, as with every torrent. The proxy for sources
//! doesn't change that, so the screens have to say it.

use std::{
    collections::HashMap,
    future::Future,
    io::SeekFrom,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ManagedTorrent, Session,
    SessionOptions, api::TorrentIdOrHash,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    runtime::Runtime,
    time::timeout,
};

use crate::{
    Error, Place, Result, Wanted,
    choose::{File, choose},
};

const FIND: Duration = Duration::from_secs(60);
const FIRST_BYTES: Duration = Duration::from_secs(90);
const LOOK: Duration = Duration::from_millis(500);

fn other(error: impl std::fmt::Display) -> Error {
    // The whole chain of reasons.
    Error::Other(format!("{error:#}"))
}

/// Shown while the person waits, and beside the player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Until then nobody was found who knows what is in the torrent.
    pub found: bool,
    /// There is enough to start.
    pub ready: bool,
    pub peers: usize,
    /// Bytes in a second.
    pub speed: u64,
    /// Of the file that plays.
    pub bytes: u64,
    pub total: u64,
}

struct Engine {
    runtime: Runtime,
    session: Arc<Session>,
    /// How many players each torrent has. Two episodes of a season are the same
    /// torrent.
    used: Mutex<HashMap<usize, usize>>,
}

impl Engine {
    fn count(&self, torrent: usize) {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        *used.entry(torrent).or_default() += 1;
    }
}

pub struct Torrents {
    folder: PathBuf,
    /// Starts with the first torrent.
    engine: Mutex<Option<Arc<Engine>>>,
}

impl Torrents {
    /// `folder` is for what is playing. What a crash left there goes.
    pub fn new(folder: PathBuf) -> Self {
        let _ = std::fs::remove_dir_all(&folder);
        Self {
            folder,
            engine: Mutex::default(),
        }
    }

    fn engine(&self) -> Result<Arc<Engine>> {
        let mut engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(engine) = engine.as_ref() {
            return Ok(engine.clone());
        }
        std::fs::create_dir_all(&self.folder)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("torrents")
            .enable_all()
            .build()?;
        let options = SessionOptions {
            // It would save a file in a folder of its own choice.
            dht: Some(DhtSessionConfig {
                persistence: None,
                ..Default::default()
            }),
            disable_local_service_discovery: true,
            // Some people switch the newer kind of addresses off.
            ipv4_only: std::net::UdpSocket::bind("[::]:0").is_err(),
            ..Default::default()
        };
        // It doesn't wait for others to call, so no firewall asks anything.
        let session = runtime
            .block_on(Session::new_with_opts(self.folder.clone(), options))
            .map_err(other)?;
        let new = Arc::new(Engine {
            runtime,
            session,
            used: Mutex::default(),
        });
        *engine = Some(new.clone());
        Ok(new)
    }

    /// Waits until the first part of the video is there. `tell` gets how it is
    /// going about twice in a second.
    pub fn play(
        &self,
        wanted: &Wanted,
        http: &base::http::Http,
        stop: &AtomicBool,
        tell: impl FnMut(Status),
    ) -> Result<Playing> {
        let source = match (&wanted.place, wanted.magnet()) {
            (Place::File(link), _) => AddTorrent::from_bytes(http.get(link, &[])?),
            (_, Some(magnet)) => AddTorrent::from_url(magnet),
            _ => return Err(Error::Link),
        };
        self.start(source, wanted, None, stop, tell)
    }

    fn start(
        &self,
        source: AddTorrent<'_>,
        wanted: &Wanted,
        peers: Option<Vec<std::net::SocketAddr>>,
        stop: &AtomicBool,
        mut tell: impl FnMut(Status),
    ) -> Result<Playing> {
        let engine = self.engine()?;
        let mut name = [0_u8; 16];
        getrandom::fill(&mut name).map_err(other)?;
        let key: String = name.iter().map(|byte| format!("{byte:02x}")).collect();
        let folder = self.folder.join(&key);
        let run = engine.runtime.handle().clone();
        let mut playing = run.block_on(async {
            tell(Status::default());
            let look = AddTorrentOptions {
                list_only: true,
                initial_peers: peers.clone(),
                ..Default::default()
            };
            let adding = engine.session.add_torrent(source, Some(look));
            let listed = until(stop, FIND, adding).await?.map_err(other)?;
            let AddTorrentResponse::ListOnly(listed) = listed else {
                return Err(other("the torrent is there already"));
            };
            let files: Vec<File> = listed
                .info
                .iter_file_details()
                .map(|file| File {
                    name: file.filename.to_string(),
                    size: file.len,
                })
                .collect();
            let file = choose(&files, wanted).ok_or(Error::NoVideo)?;
            let known = peers.into_iter().flatten().chain(listed.seen_peers);
            let known = known.collect();
            let options = AddTorrentOptions {
                only_files: Some(vec![file]),
                output_folder: Some(folder.to_string_lossy().into_owned()),
                overwrite: true,
                initial_peers: Some(known),
                ..Default::default()
            };
            let bytes = AddTorrent::from_bytes(listed.torrent_bytes);
            let added = engine.session.add_torrent(bytes, Some(options));
            let added = until(stop, FIND, added).await?.map_err(other)?;
            // The same torrent twice: both use the one that is there.
            let torrent = added.into_handle().ok_or_else(|| other("not added"))?;
            engine.count(torrent.id());
            let playing = Playing {
                server: None,
                url: String::new(),
                name: String::new(),
                file,
                torrent,
                engine: engine.clone(),
            };
            let torrent = &playing.torrent;
            until(stop, FIND, torrent.wait_until_initialized())
                .await?
                .map_err(other)?;
            let now = torrent.only_files().unwrap_or_default();
            if !now.contains(&file) {
                let all = now.into_iter().chain([file]).collect();
                let all = engine.session.update_only_files(torrent, &all);
                all.await.map_err(other)?;
            }
            Ok::<_, Error>(playing)
        })?;
        run.block_on(playing.wait_for_start(stop, &mut tell))?;
        run.block_on(playing.serve(&key))?;
        Ok(playing)
    }

    /// When the app closes. What still plays stops.
    pub fn stop(&self) {
        let engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(engine) = engine.as_ref() {
            engine.runtime.block_on(engine.session.stop());
        }
        drop(engine);
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Gives up when the person stops it or it takes too long.
async fn until<T>(
    stop: &AtomicBool,
    longest: Duration,
    work: impl Future<Output = T>,
) -> Result<T> {
    let stopped = async {
        while !stop.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::select! {
        answer = timeout(longest, work) => answer.map_err(|_| Error::NoPeers),
        () = stopped => Err(Error::Stopped),
    }
}

/// A torrent that plays. Dropping it ends the download and removes its files.
pub struct Playing {
    /// For the player. Only programs on this PC that know it can use it.
    pub url: String,
    /// Of the file, without folders.
    pub name: String,
    file: usize,
    torrent: Arc<ManagedTorrent>,
    server: Option<tokio::task::JoinHandle<()>>,
    engine: Arc<Engine>,
}

impl Playing {
    pub fn status(&self) -> Status {
        let stats = self.torrent.stats();
        let live = stats.live.as_ref();
        let total = self.torrent.with_metadata(|about| {
            let file = about.file_infos.get(self.file);
            file.map_or(0, |file| file.len)
        });
        Status {
            found: true,
            ready: self.server.is_some(),
            peers: live.map_or(0, |live| live.snapshot.peer_stats.live as usize),
            speed: live.map_or(0, |live| {
                (live.download_speed.mbps * 1024. * 1024.).max(0.) as u64
            }),
            bytes: stats.file_progress.get(self.file).copied().unwrap_or(0),
            total: total.unwrap_or(0),
        }
    }

    async fn wait_for_start(
        &mut self,
        stop: &AtomicBool,
        tell: &mut impl FnMut(Status),
    ) -> Result<()> {
        let name = self.torrent.with_metadata(|about| {
            let file = about.file_infos.get(self.file);
            file.and_then(|file| Some(file.relative_filename.file_name()?.to_owned()))
        });
        let name = name.map_err(other)?.unwrap_or_default();
        self.name = name.to_string_lossy().into_owned();
        let mut stream = self.torrent.clone().stream(self.file).await;
        let stream = stream.as_mut().map_err(other)?;
        let mut first = [0; 1024];
        let mut reading = std::pin::pin!(stream.read(&mut first));
        let begun = tokio::time::Instant::now();
        loop {
            tell(self.status());
            match until(stop, LOOK, reading.as_mut()).await {
                Ok(Ok(0)) => return Err(Error::NoVideo),
                Ok(Ok(_)) => return Ok(()),
                Ok(Err(error)) => return Err(error.into()),
                Err(Error::NoPeers) if begun.elapsed() < FIRST_BYTES => {}
                Err(error) => return Err(error),
            }
        }
    }

    async fn serve(&mut self, key: &str) -> Result<()> {
        let server = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = server.local_addr()?.port();
        // Some players look at the end of the name.
        let end = Path::new(&self.name).extension();
        let end = end.map(|end| end.to_string_lossy().to_lowercase());
        let path = format!("/{key}/video.{}", end.unwrap_or_default());
        self.url = format!("http://127.0.0.1:{port}{path}");
        let (torrent, file) = (self.torrent.clone(), self.file);
        self.server = Some(tokio::spawn(async move {
            // They end with the server.
            let mut players = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    Ok((player, _)) = server.accept() => {
                        let (torrent, path) = (torrent.clone(), path.clone());
                        players.spawn(async move {
                            // A player that goes away in the middle is normal.
                            let _ = answer(player, torrent, file, &path).await;
                        });
                    }
                    Some(_) = players.join_next() => {}
                }
            }
        }));
        Ok(())
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        if let Some(server) = &self.server {
            server.abort();
        }
        let id = self.torrent.id();
        let mut used = self
            .engine
            .used
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let left = used.get_mut(&id).map_or(0, |count| {
            *count = count.saturating_sub(1);
            *count
        });
        if left > 0 {
            return;
        }
        used.remove(&id);
        let (session, folder) = (
            self.engine.session.clone(),
            self.torrent.output_folder().to_owned(),
        );
        self.engine.runtime.spawn(async move {
            let _ = session.delete(TorrentIdOrHash::Id(id), true).await;
            let _ = tokio::fs::remove_dir_all(folder).await;
        });
    }
}

/// From and to which byte, as the player asked. `None` for a wrong question.
fn range(asked: Option<&str>, total: u64) -> Option<(u64, u64)> {
    let Some(asked) = asked else {
        return Some((0, total.checked_sub(1)?));
    };
    let (from, to) = asked.trim().strip_prefix("bytes=")?.split_once('-')?;
    let last = total.checked_sub(1)?;
    let (from, to) = match (from.trim(), to.trim()) {
        // The last so many bytes.
        ("", count) => (total.saturating_sub(count.parse().ok()?), last),
        (from, "") => (from.parse().ok()?, last),
        (from, to) => (from.parse().ok()?, to.parse::<u64>().ok()?.min(last)),
    };
    (from <= to).then_some((from, to))
}

async fn answer(
    mut player: TcpStream,
    torrent: Arc<ManagedTorrent>,
    file: usize,
    path: &str,
) -> anyhow::Result<()> {
    let mut asked = Vec::new();
    while !asked.ends_with(b"\r\n\r\n") {
        // Byte by byte is fine: it is a short text on this PC.
        asked.push(timeout(Duration::from_secs(10), player.read_u8()).await??);
        anyhow::ensure!(asked.len() < 16 << 10, "too long");
    }
    let asked = String::from_utf8_lossy(&asked);
    let mut lines = asked.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (first.next(), first.next());
    if target != Some(path) || !matches!(method, Some("GET" | "HEAD")) {
        player
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await?;
        return Ok(());
    }
    let asked_range = lines.find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("range").then_some(value)
    });
    let mut stream = torrent.stream(file).await?;
    let total = stream.len();
    let Some((from, to)) = range(asked_range, total) else {
        let text = format!(
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\n\
             Content-Length: 0\r\nConnection: close\r\n\r\n"
        );
        player.write_all(text.as_bytes()).await?;
        return Ok(());
    };
    let status = if asked_range.is_some() {
        format!("206 Partial Content\r\nContent-Range: bytes {from}-{to}/{total}")
    } else {
        "200 OK".into()
    };
    let count = to - from + 1;
    let text = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {count}\r\nContent-Type: video/mp4\r\n\
         Accept-Ranges: bytes\r\nConnection: close\r\n\r\n"
    );
    player.write_all(text.as_bytes()).await?;
    if method == Some("HEAD") {
        return Ok(());
    }
    stream.seek(SeekFrom::Start(from)).await?;
    let mut stream = stream.take(count);
    let mut part = vec![0; 64 << 10];
    let (mut ear, mut mouth) = player.split();
    loop {
        // A player that jumps to another place closes this connection. Without
        // looking, this would go on downloading for the old place.
        let size = tokio::select! {
            size = stream.read(&mut part) => size?,
            _ = ear.read_u8() => return Ok(()),
        };
        if size == 0 {
            return Ok(());
        }
        mouth.write_all(&part[..size]).await?;
    }
}

#[cfg(test)]
mod tests;
