//! Where the programs of the engines are.

use std::path::{Path, PathBuf};

use crate::{Java, Result};

/// The folder with all engines. It looks the same on every system.
#[derive(Clone, Debug)]
pub struct Programs(PathBuf);

fn program(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

impl Programs {
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    pub fn folder(&self) -> &Path {
        &self.0
    }

    fn java_program(&self) -> PathBuf {
        self.0.join("java/bin").join(program("java"))
    }

    pub fn java(&self) -> Result<Java> {
        let own = self.java_program();
        // Only when building the app: the finished one always has its own.
        let own = if own.is_file() { own } else { "java".into() };
        Java::new(own)
    }

    pub fn cloudstream(&self) -> PathBuf {
        self.0.join("cloudstream")
    }

    pub fn extensions(&self) -> PathBuf {
        self.0.join("miwayomi-all.jar")
    }

    pub fn dart(&self) -> PathBuf {
        self.0.join(program("zangetsu_dart_sources"))
    }

    /// What has to be downloaded (again) before all engines work.
    pub fn missing(&self) -> Vec<PathBuf> {
        let mut needed = vec![
            self.java_program(),
            self.cloudstream().join("engine-jvm.jar"),
            self.extensions(),
            self.dart(),
        ];
        needed.retain(|file| !file.is_file());
        needed
    }
}
