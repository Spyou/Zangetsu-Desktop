//! Downloads the engines. They come as one file for each system and chip, and
//! are only needed by people who use sources in Java or Dart.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use flate2::read::GzDecoder;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{Error, Programs, Result};

const VERSION: &str = "version.txt";

/// The engines for this PC, as the list of downloads describes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
}

/// Such as `windows-x86_64` and `macos-aarch64`.
pub fn system() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

impl Pack {
    /// `list` has one entry for each [`system`]. `None` when there is none for
    /// this one.
    pub fn of_list(list: &Value) -> Option<Self> {
        let entry = &list[system()];
        let text = |name: &str| entry[name].as_str().map(str::to_owned);
        let url = text("url").filter(|url| url.starts_with("https://"))?;
        let sha256 = text("sha256").filter(|hash| hash.len() == 64)?;
        Some(Self {
            version: text("version")?,
            url,
            sha256: sha256.to_lowercase(),
            bytes: entry["bytes"].as_u64()?,
        })
    }

    /// Call it when no engine runs. What is there stays until the new one is
    /// complete. `progress` gets how many bytes came.
    pub fn install(
        &self,
        programs: &Programs,
        stop: &AtomicBool,
        mut progress: impl FnMut(u64),
    ) -> Result<()> {
        let folder = programs.folder();
        let (part, new, old) = (
            folder.with_extension("part"),
            folder.with_extension("new"),
            folder.with_extension("old"),
        );
        if let Some(parent) = folder.parent() {
            fs::create_dir_all(parent)?;
        }
        let downloaded = self.download(&part, stop, &mut progress);
        let done = downloaded.and_then(|()| {
            remove(&new)?;
            tar::Archive::new(GzDecoder::new(File::open(&part)?)).unpack(&new)?;
            let missing = Programs::new(new.clone()).missing();
            if let Some(file) = missing.first() {
                let name = file.strip_prefix(&new).unwrap_or(file).display();
                return Err(Error::Start(format!("{name} is missing in the download")));
            }
            fs::write(new.join(VERSION), &self.version)?;
            remove(&old)?;
            if folder.exists() {
                fs::rename(folder, &old)?;
            }
            if let Err(error) = fs::rename(&new, folder) {
                let _ = fs::rename(&old, folder);
                return Err(error.into());
            }
            Ok(())
        });
        let _ = fs::remove_file(part);
        let _ = remove(&new);
        let _ = remove(&old);
        done
    }

    fn download(
        &self,
        file: &Path,
        stop: &AtomicBool,
        progress: &mut impl FnMut(u64),
    ) -> Result<()> {
        let failed = |error: &dyn std::fmt::Display| Error::Start(format!("Download: {error}"));
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .build()
            .into();
        let answer = agent
            .get(&self.url)
            .call()
            .map_err(|error| failed(&error))?;
        let mut from = answer.into_body().into_reader().take(self.bytes + 1);
        let mut to = File::create(file)?;
        let (mut hash, mut count) = (Sha256::new(), 0);
        let mut part = vec![0; 256 << 10];
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped("The download was stopped".into()));
            }
            let size = from.read(&mut part).map_err(|error| failed(&error))?;
            if size == 0 {
                break;
            }
            hash.update(&part[..size]);
            to.write_all(&part[..size])?;
            count += size as u64;
            progress(count);
        }
        to.sync_all()?;
        let hash: String = hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if count != self.bytes || hash != self.sha256 {
            return Err(failed(&"the file came broken"));
        }
        Ok(())
    }
}

fn remove(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

impl Programs {
    /// The version that was downloaded.
    pub fn version(&self) -> Option<String> {
        fs::read_to_string(self.folder().join(VERSION)).ok()
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn archive(files: &[&str]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        for name in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(4);
            header.set_mode(0o755);
            tar.append_data(&mut header, name, &b"file"[..]).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn pack(file: Vec<u8>, version: &str) -> Pack {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let hash = Sha256::digest(&file);
        let pack = Pack {
            version: version.into(),
            url: format!("http://{}/pack", server.local_addr().unwrap()),
            sha256: hash.iter().map(|byte| format!("{byte:02x}")).collect(),
            bytes: file.len() as u64,
        };
        std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let _ = stream.read(&mut [0; 2000]).unwrap();
            let length = file.len();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n"
            )
            .unwrap();
            stream.write_all(&file).unwrap();
        });
        pack
    }

    #[test]
    fn only_a_complete_download_replaces_the_engines() {
        let folder = tempfile::tempdir().unwrap();
        let programs = Programs::new(folder.path().join("engines"));
        let end = std::env::consts::EXE_SUFFIX;
        let (java, dart) = (
            format!("java/bin/java{end}"),
            format!("zangetsu_dart_sources{end}"),
        );
        let all = [
            &*java,
            "cloudstream/engine-jvm.jar",
            "miwayomi-all.jar",
            &*dart,
        ];
        assert_eq!(programs.missing().len(), 4);
        let install = |pack: Pack| {
            let mut seen = 0;
            let done = pack.install(&programs, &AtomicBool::new(false), |bytes| seen = bytes);
            done.map(|()| assert_eq!(seen, pack.bytes))
        };
        install(pack(archive(&all), "1")).unwrap();
        assert!(programs.missing().is_empty());
        assert_eq!(programs.version().as_deref(), Some("1"));

        assert!(install(pack(archive(&all[1..]), "2")).is_err());
        let mut broken = pack(archive(&all), "3");
        broken.sha256 = "0".repeat(64);
        assert!(install(broken).is_err());
        let stopped = pack(archive(&all), "4");
        let stop = AtomicBool::new(true);
        assert!(stopped.install(&programs, &stop, |_| {}).is_err());
        assert_eq!(programs.version().as_deref(), Some("1"));
        install(pack(archive(&all), "5")).unwrap();
        assert_eq!(programs.version().as_deref(), Some("5"));
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn finds_the_engines_for_this_system() {
        let entry = serde_json::json!({
            "version": "1", "url": "https://a.test/x", "sha256": "A".repeat(64), "bytes": 5,
        });
        let mut list = serde_json::json!({ "other-chip": entry });
        assert_eq!(Pack::of_list(&list), None);
        list[system()] = entry;
        assert_eq!(Pack::of_list(&list).unwrap().bytes, 5);
        list[system()]["url"] = "http://a.test/x".into();
        assert_eq!(Pack::of_list(&list), None);
    }
}
