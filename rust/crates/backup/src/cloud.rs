//! One backup for each account, on the sync server.

use account::cloud::Cloud;
use serde_json::json;

use crate::{Backup, Result};

/// Replaces the one that is there. Show that one first, because it may be of
/// the person's phone.
pub fn save(cloud: &Cloud<'_>, backup: &Backup) -> Result<()> {
    let session = cloud.session()?;
    let row = json!({
        "user_key": session.owner,
        "payload": backup.text(),
        "updated_at": jiff::Timestamp::now().to_string(),
    });
    Ok(session.upsert("backups", &row)?)
}

/// `None` when the account has no backup yet.
pub fn load(cloud: &Cloud<'_>) -> Result<Option<Backup>> {
    let session = cloud.session()?;
    let owner = format!("eq.{}", session.owner);
    let rows = session.select("backups", &[("select", "payload"), ("user_key", &owner)])?;
    rows.first()
        .and_then(|row| row["payload"].as_str())
        .map(|text| Backup::read(text.as_bytes()))
        .transpose()
}
