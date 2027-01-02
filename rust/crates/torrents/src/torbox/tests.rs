use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};

use account::secrets::SecretFile;

use super::*;
use crate::Place;

const READY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

type Asked = Arc<Mutex<Vec<String>>>;

/// Answers like TorBox. Remembers the first line of each question.
fn service() -> (String, Asked) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let site = format!("http://{}", server.local_addr().unwrap());
    let asked = Asked::default();
    let heard = asked.clone();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let heard = heard.clone();
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut head, mut line) = (String::new(), String::new());
                while reader.read_line(&mut line).unwrap() > 2 {
                    head += &line.to_lowercase();
                    line.clear();
                }
                let length = head.split("content-length: ").nth(1);
                let length = length.map_or(0, |rest| rest.lines().next().unwrap().parse().unwrap());
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                let first = head.lines().next().unwrap().to_owned();
                let signed_in = head.contains("authorization: bearer good");
                let (status, answer) = answer(&first, &body, signed_in);
                heard.lock().unwrap().push(first);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            });
        }
    });
    (site, asked)
}

fn answer(first: &str, body: &str, signed_in: bool) -> (u16, String) {
    let is = |path: &str| first.contains(path);
    let (status, answer) = if is("/device/start") {
        (
            200,
            json!({ "success": true, "data": { "device_code": "d", "code": "AB12",
            "verification_url": "https://evil.test/", "interval": 1 } }),
        )
    } else if is("/device/token") {
        assert!(body.contains("\"d\""));
        (
            400,
            json!({ "success": false, "error": "PENDING", "detail": "not used yet" }),
        )
    } else if !signed_in {
        (403, json!({ "success": false, "error": "BAD_TOKEN" }))
    } else if is("/user/me") {
        (
            200,
            json!({ "success": true, "data": { "email": "a@b.test", "plan": 2 } }),
        )
    } else if is("/checkcached") {
        // It answers with another hash of the same files.
        (
            200,
            json!({ "success": true, "data": { "x": { "alternative_hashes": [READY] } } }),
        )
    } else if is("/createtorrent") {
        assert!(body.contains("add_only_if_cached\"\r\n\r\ntrue"));
        if body.contains(READY) {
            (200, json!({ "success": true, "data": { "torrent_id": 7 } }))
        } else {
            (
                400,
                json!({ "success": false, "error": "DOWNLOAD_NOT_CACHED", "detail": "no" }),
            )
        }
    } else if is("/mylist?id=7") {
        let file = |id: i64, name: &str| json!({ "id": id, "name": name, "size": id });
        (
            200,
            json!({ "success": true, "data": { "id": 7, "files": [
            file(10, "Show/Show.S01E01.mkv"), file(11, "Show/Show.S01E02.mkv")] } }),
        )
    } else {
        assert!(is("torrent_id=7&file_id=11"), "{first}");
        (
            200,
            json!({ "success": true, "data": "https://cdn.test/file" }),
        )
    };
    (status, answer.to_string())
}

#[test]
fn gives_links_only_for_what_is_ready() {
    let (site, asked) = service();
    let folder = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::in_memory().unwrap());
    let secrets = Arc::new(SecretFile::new(folder.path().join("secrets")));
    let mut torbox = TorBox::new(Http::new("test"), store, secrets);
    torbox.site = site;
    let wanted = |hash: &str| Wanted {
        place: Place::Hash(hash.into(), Vec::new()),
        season: Some(1),
        episode: Some(2),
        ..Wanted::default()
    };
    let count = |path: &str| {
        let asked = asked.lock().unwrap();
        asked.iter().filter(|first| first.contains(path)).count()
    };
    assert!(matches!(
        torbox.link(&wanted(READY), false),
        Err(Error::Key)
    ));
    assert!(matches!(torbox.sign_in("bad"), Err(Error::Key)));
    assert!(!torbox.is_signed_in());
    let account = torbox.sign_in(" good ").unwrap();
    assert_eq!(account.email.as_deref(), Some("a@b.test"));
    assert!(torbox.is_on());

    torbox.look_up([READY, OTHER, "no hash"]).unwrap();
    torbox.look_up([READY]).unwrap();
    assert_eq!(count("/checkcached"), 1);
    assert_eq!(torbox.is_ready(&READY.to_uppercase()), Some(true));
    assert_eq!(torbox.is_ready(OTHER), Some(false));
    assert!(torbox.allows(&wanted(READY), false));
    assert!(!torbox.allows(&wanted(OTHER), false));
    assert!(torbox.allows(&wanted(OTHER), true));
    torbox.set_hides_others(true).unwrap();
    assert!(!torbox.allows(&wanted(OTHER), true));

    // The click comes while it is being prepared, and uses the same link.
    let links = [wanted(OTHER), wanted(READY)];
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| torbox.prepare(&links, &stop));
        let link = torbox.link(&wanted(READY), false).unwrap();
        assert_eq!(link, "https://cdn.test/file");
    });
    assert_eq!(count("/requestdl"), 1);
    torbox.link(&wanted(READY), true).unwrap();
    assert_eq!(count("/requestdl"), 2);
    assert!(matches!(
        torbox.link(&wanted(OTHER), false),
        Err(Error::NotReady)
    ));
    torbox.sign_out().unwrap();
    assert_eq!(torbox.is_ready(READY), None);
    assert!(!torbox.is_on());
}

#[test]
fn signs_in_with_a_code() {
    let (site, _) = service();
    let folder = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::in_memory().unwrap());
    let secrets = Arc::new(SecretFile::new(folder.path().join("secrets")));
    let mut torbox = TorBox::new(Http::new("test"), store, secrets);
    torbox.site = site;
    let sign_in = torbox.start_sign_in().unwrap();
    assert_eq!(sign_in.code, "AB12");
    // Never a page of somebody else.
    assert_eq!(sign_in.page, CODE_PAGE);
    assert_eq!(sign_in.every, Duration::from_secs(2));
    assert_eq!(torbox.finish_sign_in(&sign_in).unwrap(), None);
}
