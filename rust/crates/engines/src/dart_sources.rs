use std::{path::Path, process::Command, time::Duration};

use serde_json::{Value, json};

use crate::{Result, java::quiet, lines::Lines};

/// Time for the helper itself to answer after a source ran out of time.
const GRACE: Duration = Duration::from_secs(5);

/// The helper that runs Mangayomi sources written in Dart (`dart-helper`).
pub struct DartSources(Lines);

impl DartSources {
    /// `proxy` is the port of one on this PC that everything has to go through.
    pub fn start(program: &Path, proxy: Option<u16>) -> Result<Self> {
        let mut command = Command::new(program);
        if let Some(port) = proxy {
            for kind in ["http_proxy", "https_proxy"] {
                command.env(kind, format!("http://127.0.0.1:{port}"));
            }
        }
        let (helper, _) = Lines::start("dart", quiet(&mut command))?;
        helper.call("hello", json!({}), Duration::from_secs(10))?;
        Ok(Self(helper))
    }

    pub fn is_running(&self) -> bool {
        self.0.is_running()
    }

    /// Adds a source, or replaces the one with the same `key`.
    pub fn load(&self, key: &str, code: &str, source: Value, preferences: Value) -> Result<()> {
        let params =
            json!({ "key": key, "code": code, "source": source, "preferences": preferences });
        self.0.call("load", params, GRACE).map(drop)
    }

    pub fn unload(&self, key: &str) -> Result<()> {
        self.0
            .call("unload", json!({ "key": key }), GRACE)
            .map(drop)
    }

    /// What the Cloudflare window saved: request headers for each host.
    pub fn set_sessions(&self, hosts: Value) -> Result<()> {
        self.0
            .call("sessions", json!({ "hosts": hosts }), GRACE)
            .map(drop)
    }

    /// Past `limit` the helper ends this source, and only this one.
    pub fn call(
        &self,
        key: &str,
        operation: &str,
        arguments: Value,
        limit: Duration,
    ) -> Result<Value> {
        let params = json!({
            "key": key,
            "operation": operation,
            "arguments": arguments,
            "timeoutMs": limit.as_millis() as u64,
        });
        self.0.call("call", params, limit + GRACE)
    }
}
