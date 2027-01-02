use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr},
    time::Instant,
};

use librqbit::{
    CreateTorrentOptions, ListenerOptions, create_torrent, spawn_utils::BlockingSpawner,
};

use super::*;

/// Every byte says where it is, so that a wrong one shows.
fn film(seed: u8, size: usize) -> Vec<u8> {
    (0..size)
        .map(|place| (place / 251) as u8 ^ (place % 251) as u8 ^ seed)
        .collect()
}

/// Somebody else on this PC who has a whole season.
struct Other {
    _runtime: Runtime,
    _session: Arc<Session>,
    address: SocketAddr,
    torrent: bytes::Bytes,
}

fn other_person(folder: &Path) -> Other {
    let runtime = Runtime::new().unwrap();
    let (session, address, torrent) = runtime.block_on(async {
        let options = SessionOptions {
            dht: None,
            disable_local_service_discovery: true,
            ipv4_only: true,
            listen: Some(ListenerOptions {
                listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
                ipv4_only: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let session = Session::new_with_opts(folder.to_owned(), options)
            .await
            .unwrap();
        let show = folder.join("Show");
        let made = CreateTorrentOptions {
            piece_length: Some(64 << 10),
            ..Default::default()
        };
        let made = create_torrent(&show, made, &BlockingSpawner::new(1))
            .await
            .unwrap();
        let torrent = made.as_bytes().unwrap();
        let options = AddTorrentOptions {
            overwrite: true,
            output_folder: Some(show.to_str().unwrap().into()),
            ..Default::default()
        };
        let file = AddTorrent::from_bytes(torrent.clone());
        let added = session.add_torrent(file, Some(options)).await.unwrap();
        let added = added.into_handle().unwrap();
        added.wait_until_completed().await.unwrap();
        (session.clone(), session.listen_addr().unwrap(), torrent)
    });
    Other {
        _runtime: runtime,
        _session: session,
        address: (Ipv4Addr::LOCALHOST, address.port()).into(),
        torrent,
    }
}

/// What a player gets, with the first line of the answer.
fn ask(url: &str, range: &str) -> (String, Vec<u8>) {
    let (host, path) = url
        .strip_prefix("http://")
        .unwrap()
        .split_once('/')
        .unwrap();
    let mut stream = std::net::TcpStream::connect(host).unwrap();
    write!(stream, "GET /{path} HTTP/1.1\r\nHost: x\r\n{range}\r\n").unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    let end = answer.windows(4).position(|four| four == b"\r\n\r\n");
    let body = answer.split_off(end.unwrap() + 4);
    let head = String::from_utf8(answer).unwrap();
    (head.lines().next().unwrap().to_owned(), body)
}

#[test]
fn plays_the_right_episode_and_leaves_nothing_behind() {
    let theirs = tempfile::tempdir().unwrap();
    let show = theirs.path().join("Show");
    std::fs::create_dir(&show).unwrap();
    let films = [film(1, 3 << 20), film(2, 2 << 20), film(3, 5 << 20)];
    for (number, film) in (1..).zip(&films) {
        std::fs::write(show.join(format!("Show.S01E0{number}.mkv")), film).unwrap();
    }
    let other = other_person(theirs.path());
    let ours = tempfile::tempdir().unwrap();
    let folder = ours.path().join("playing");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("left by a crash"), "x").unwrap();
    let torrents = Torrents::new(folder.clone());
    let play = |episode| {
        let wanted = Wanted {
            season: Some(1),
            episode: Some(episode),
            ..Wanted::default()
        };
        let mut seen = Vec::new();
        let playing = torrents
            .start(
                AddTorrent::from_bytes(other.torrent.clone()),
                &wanted,
                Some(vec![other.address]),
                &AtomicBool::new(false),
                |status| seen.push(status),
            )
            .unwrap();
        assert_eq!(seen[0], Status::default());
        playing
    };
    let second = play(2);
    assert_eq!(second.name, "Show.S01E02.mkv");
    let film = &films[1];
    // A jump to the end first, as players do to find the index.
    let (head, body) = ask(&second.url, "Range: bytes=-1000\r\n");
    assert_eq!(head, "HTTP/1.1 206 Partial Content");
    assert_eq!(body, film[film.len() - 1000..]);
    let (_, body) = ask(&second.url, "Range: bytes=700000-700099\r\n");
    assert_eq!(body, film[700_000..700_100]);
    let (head, body) = ask(&second.url, "");
    assert_eq!(head, "HTTP/1.1 200 OK");
    assert!(body == *film);
    let (head, _) = ask(&second.url, "Range: bytes=99999999-\r\n");
    assert!(head.contains("416"));
    let wrong = second.url.replace("video", "other");
    assert!(ask(&wrong, "").0.contains("404"));
    let status = second.status();
    assert!(status.ready);
    assert_eq!((status.bytes, status.total), (2 << 20, 2 << 20));

    // Another episode of the same torrent at the same time.
    let third = play(3);
    drop(second);
    assert!(ask(&third.url, "").1 == films[2]);
    // The first one was never downloaded.
    assert!(ask(&third.url, "Range: bytes=0-9\r\n").1 == films[2][..10]);
    drop(third);
    let end = Instant::now() + Duration::from_secs(10);
    while std::fs::read_dir(&folder).unwrap().count() > 0 {
        assert!(Instant::now() < end, "files are still there");
        std::thread::sleep(Duration::from_millis(20));
    }
    torrents.stop();
    assert!(!folder.exists());
}

#[test]
fn stops_when_the_person_stops_it() {
    let folder = tempfile::tempdir().unwrap();
    let torrents = Torrents::new(folder.path().join("playing"));
    let wanted = Wanted::read(&format!("magnet:?xt=urn:btih:{}", "a".repeat(40))).unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            stop.store(true, Ordering::Relaxed);
        });
        let http = base::http::Http::new("test");
        let began = Instant::now();
        let stopped = torrents.play(&wanted, &http, &stop, |_| {});
        assert!(matches!(stopped, Err(Error::Stopped)));
        assert!(began.elapsed() < Duration::from_secs(5));
    });
}

#[test]
fn reads_ranges() {
    for (asked, range_found) in [
        (None, Some((0, 99))),
        (Some("bytes=0-"), Some((0, 99))),
        (Some(" bytes=10-19"), Some((10, 19))),
        (Some("bytes=90-500"), Some((90, 99))),
        (Some("bytes=-5"), Some((95, 99))),
        (Some("bytes=-500"), Some((0, 99))),
        (Some("bytes=100-"), None),
        (Some("bytes=5-4"), None),
        (Some("lines=1-2"), None),
    ] {
        assert_eq!(range(asked, 100), range_found, "{asked:?}");
    }
    assert_eq!(range(None, 0), None);
}
