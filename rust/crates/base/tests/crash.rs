//! Kills a program in the middle of saving, again and again.

use std::{
    process::{Command, Stdio},
    time::Duration,
};

use base::store::Store;

const FOLDER: &str = "ZANGETSU_CRASH_TEST";

/// Runs inside the program that gets killed.
#[test]
fn child() {
    let Some(folder) = std::env::var_os(FOLDER) else {
        return;
    };
    let store = Store::open(folder.as_ref()).unwrap();
    assert!(store.damaged.is_none());
    let mut count = 0_u64;
    loop {
        count += 1;
        store
            .write(|change| {
                // Two values that must always match.
                for key in ["first", "second"] {
                    change.execute(
                        "INSERT OR REPLACE INTO settings VALUES (?, ?)",
                        (key, format!("{}-{count}", std::process::id())),
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn a_crash_while_saving_loses_nothing_and_breaks_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let mut saved = 0;
    for round in 0..8 {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["child", "--exact"])
            .env(FOLDER, folder.path())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(250 + round * 37));
        child.kill().unwrap();
        child.wait().unwrap();

        let store = Store::open(folder.path()).unwrap();
        assert!(store.damaged.is_none(), "round {round}");
        let values: Vec<String> = store
            .read(|database| {
                database
                    .prepare("SELECT value FROM settings ORDER BY key")?
                    .query_map([], |row| row.get(0))?
                    .collect()
            })
            .unwrap();
        if let [first, second] = &values[..] {
            assert_eq!(first, second, "round {round}");
            saved += 1;
        } else {
            assert!(values.is_empty());
        }
    }
    assert!(saved > 0, "nothing was ever saved");
}
