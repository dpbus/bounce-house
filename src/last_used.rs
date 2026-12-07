use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// What the home screen offers again next time: the input and
/// template the last session was started with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LastUsed {
    pub input: Option<String>,
    pub template: Option<String>,
}

impl LastUsed {
    /// Nothing remembered if the file is missing or unreadable.
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Best effort: forgetting is harmless.
    pub fn save(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(text) = toml::to_string(self) {
            let _ = fs::write(path, text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn remembers_across_runs() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.toml");
        let last_used = LastUsed {
            input: Some("Apollo x8p".into()),
            template: Some("Full band".into()),
        };
        last_used.save(&path);
        assert_eq!(LastUsed::load(&path), last_used);
    }

    #[test]
    fn a_missing_or_damaged_file_remembers_nothing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.toml");
        assert_eq!(LastUsed::load(&path), LastUsed::default());
        fs::write(&path, "input = [").unwrap();
        assert_eq!(LastUsed::load(&path), LastUsed::default());
    }
}
