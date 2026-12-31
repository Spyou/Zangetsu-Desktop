//! The app's own name, id and data folder.
//!
//! The Flutter app keeps its files under `com.spyou\Zangetsu`. Everything here
//! must stay different from that, so both apps can be installed side by side.

use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "Zangetsu Rust";
pub const APP_ID: &str = "com.spyou.zangetsu-rust";

/// Where this app keeps its data:
/// - Windows: `%LOCALAPPDATA%\com.spyou.zangetsu-rust`
/// - Mac: `~/Library/Application Support/com.spyou.zangetsu-rust`
/// - Linux: `~/.local/share/com.spyou.zangetsu-rust`
pub fn data_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|base| data_dir_in(&base))
}

fn data_dir_in(base: &Path) -> PathBuf {
    base.join(APP_ID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_folder_is_separate_from_the_flutter_app() {
        let base = Path::new("base");
        let ours = data_dir_in(base);
        let flutter = base.join("com.spyou");

        assert_eq!(ours.parent(), Some(base));
        assert!(!ours.starts_with(&flutter));
        assert!(!flutter.starts_with(&ours));
    }
}
