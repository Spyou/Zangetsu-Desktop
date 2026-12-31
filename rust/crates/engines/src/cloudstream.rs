use std::{path::Path, sync::mpsc::Receiver, time::Duration};

use serde_json::{Value, json};

use crate::{Java, Result, java::all_jars, lines::Lines};

/// The CloudStream engine.
pub struct CloudStream(Lines);

impl CloudStream {
    /// `jars` is the engine's folder and `data` is where it keeps its files.
    /// The second value brings what the engine reports without being asked.
    pub fn start(
        java: &Java,
        jars: &Path,
        data: &Path,
        max_heap_mb: u32,
    ) -> Result<(Self, Receiver<Value>)> {
        std::fs::create_dir_all(data)?;
        let mut command = java.command(max_heap_mb);
        command
            .arg("-cp")
            .arg(all_jars(jars))
            .args(["dev.akash.cs3engine.jvm.MainKt", "--stdio"])
            .arg(data);
        let (engine, events) = Lines::start("cloudstream", &mut command)?;
        engine.call("hello", json!({}), Duration::from_secs(40))?;
        Ok((Self(engine), events))
    }

    pub fn is_running(&self) -> bool {
        self.0.is_running()
    }

    pub fn call(&self, method: &str, params: Value, limit: Duration) -> Result<Value> {
        self.0.call(method, params, limit)
    }
}
