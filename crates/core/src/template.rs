use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::scene::Scene;

#[derive(Clone, Serialize, Deserialize)]
pub struct Template {
    pub name: String,
    pub device_name: String,
    #[serde(default, rename = "channels")]
    pub scene: Scene,
    /// The file it was loaded from or saved to. Two files can hold
    /// templates with the same name, so this, not the name, says which.
    #[serde(skip)]
    pub file: Option<PathBuf>,
}

impl Template {
    pub fn load(path: &Path) -> io::Result<Self> {
        let text = fs::read_to_string(path)?;
        let mut template: Template =
            toml::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        template.file = Some(path.to_path_buf());
        Ok(template)
    }

    /// Whether this is the template `remembered` names: its file, or
    /// its name for what older versions remembered.
    pub fn is(&self, remembered: &str) -> bool {
        self.file
            .as_deref()
            .is_some_and(|f| f.as_os_str() == remembered)
            || self.name == remembered
    }

    /// What to remember it by.
    pub fn key(&self) -> String {
        self.file
            .as_ref()
            .map_or_else(|| self.name.clone(), |f| f.display().to_string())
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        fs::write(path, text)
    }
}

/// The template a session started from, with the scene it gave this
/// session's input, to tell whether the session changed it.
pub struct Origin {
    pub template: Template,
    applied: Scene,
}

impl Origin {
    pub fn new(template: Template, applied: Scene) -> Self {
        Origin { template, applied }
    }

    /// The template with `scene`'s changes from `device_name` merged
    /// in, if `scene` isn't what the template gave. Inputs the device
    /// didn't have keep what the template says.
    pub fn update(&self, scene: &Scene, device_name: &str) -> Option<Template> {
        if *scene == self.applied {
            return None;
        }
        let mut merged = self.template.scene.clone();
        merged.merge(scene);
        let covers_template = scene.channels().len() >= self.template.scene.channels().len();
        Some(Template {
            name: self.template.name.clone(),
            device_name: if covers_template {
                device_name.to_string()
            } else {
                self.template.device_name.clone()
            },
            scene: merged,
            file: self.template.file.clone(),
        })
    }
}

pub fn path_for_name(templates_dir: &Path, name: &str) -> PathBuf {
    templates_dir.join(format!("{}.toml", name))
}

/// Loads every `*.toml` template in `templates_dir`, sorted by name.
/// Files that fail to deserialize are silently skipped.
pub fn list(templates_dir: &Path) -> io::Result<Vec<Template>> {
    let mut entries: Vec<Template> = Vec::new();
    if !templates_dir.exists() {
        return Ok(entries);
    }
    for entry in fs::read_dir(templates_dir)? {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("toml") {
            continue;
        }
        if let Ok(t) = Template::load(&path) {
            entries.push(t);
        }
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

pub fn is_valid_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed != "."
        && trimmed != ".."
        && !trimmed.contains('/')
        && !trimmed.contains('\\')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Channel;
    use tempfile::tempdir;

    fn make(name: &str) -> Template {
        let mut ch0 = Channel::new(0);
        ch0.label = Some("Vocals".into());
        ch0.armed = true;
        Template {
            name: name.into(),
            device_name: "Mock Device".into(),
            scene: Scene::fixture(vec![ch0, Channel::new(1)]),
            file: None,
        }
    }

    #[test]
    fn save_then_load_roundtrips() {
        let dir = tempdir().unwrap();
        let path = path_for_name(dir.path(), "drums");
        let original = make("drums");
        original.save(&path).expect("save");

        let loaded = Template::load(&path).expect("load");
        assert_eq!(loaded.name, "drums");
        assert_eq!(loaded.device_name, "Mock Device");
        assert_eq!(loaded.scene, original.scene);
    }

    #[test]
    fn saved_file_keeps_its_channels_table() {
        let text = toml::to_string_pretty(&make("drums")).unwrap();
        assert!(text.contains("[[channels]]"), "got: {text}");
        let parsed: Template = toml::from_str(&text).unwrap();
        assert_eq!(parsed.scene, make("drums").scene);
    }

    #[test]
    fn an_unchanged_scene_offers_no_update() {
        let template = make("band");
        let origin = Origin::new(template.clone(), template.scene.clone());
        assert!(origin.update(&template.scene, "Mock Device").is_none());
    }

    #[test]
    fn a_changed_scene_offers_the_template_rewritten() {
        let template = make("band");
        let origin = Origin::new(template.clone(), template.scene.clone());
        let mut scene = template.scene.clone();
        scene.set_label(1, Some("Bass".into()));

        let updated = origin.update(&scene, "Interface").expect("update");
        assert_eq!(updated.name, "band");
        assert_eq!(updated.device_name, "Interface");
        assert_eq!(updated.scene, scene);
    }

    #[test]
    fn an_update_from_a_smaller_input_keeps_the_inputs_it_lacked() {
        let mut high = Channel::new(9);
        high.label = Some("Room".into());
        high.armed = true;
        let mut channels: Vec<Channel> = (0..9).map(Channel::new).collect();
        channels.push(high);
        let template = Template {
            scene: Scene::fixture(channels),
            ..make("band")
        };
        let mut applied = Scene::blank(2);
        applied.apply(&template.scene);
        let origin = Origin::new(template.clone(), applied.clone());
        let mut scene = applied;
        scene.set_label(1, Some("Bass".into()));

        let updated = origin.update(&scene, "Small box").expect("update");
        let room = &updated.scene.channels()[9];
        assert_eq!(room.label.as_deref(), Some("Room"));
        assert!(room.armed);
        assert_eq!(updated.scene.channels()[1].label.as_deref(), Some("Bass"));
        assert_eq!(updated.device_name, "Mock Device");
    }

    #[test]
    fn load_remembers_the_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("band copy.toml");
        make("band").save(&path).unwrap();
        let loaded = Template::load(&path).unwrap();
        assert_eq!(loaded.file.as_deref(), Some(path.as_path()));
        assert!(loaded.is(&path.display().to_string()));
        assert!(loaded.is("band"), "older state names it");
        assert_eq!(loaded.key(), path.display().to_string());
    }

    #[test]
    fn save_creates_parent_directory() {
        let dir = tempdir().unwrap();
        let nested = dir.path().join("a").join("b").join("c");
        let path = path_for_name(&nested, "x");
        make("x").save(&path).expect("save");
        assert!(path.exists());
    }

    #[test]
    fn path_for_name_appends_toml_extension() {
        let dir = std::path::Path::new("/templates");
        assert_eq!(path_for_name(dir, "foo"), dir.join("foo.toml"));
    }

    #[test]
    fn list_returns_empty_when_dir_missing() {
        let dir = tempdir().unwrap();
        let templates = list(&dir.path().join("nope")).expect("list");
        assert!(templates.is_empty());
    }

    #[test]
    fn list_returns_only_toml_files_sorted_by_name() {
        let dir = tempdir().unwrap();
        make("zebra")
            .save(&path_for_name(dir.path(), "zebra"))
            .unwrap();
        make("apple")
            .save(&path_for_name(dir.path(), "apple"))
            .unwrap();
        make("mango")
            .save(&path_for_name(dir.path(), "mango"))
            .unwrap();
        // Non-toml shouldn't appear:
        std::fs::write(dir.path().join("readme.txt"), "ignore me").unwrap();

        let names: Vec<String> = list(dir.path())
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, vec!["apple", "mango", "zebra"]);
    }

    #[test]
    fn list_skips_corrupt_toml_files() {
        let dir = tempdir().unwrap();
        make("good")
            .save(&path_for_name(dir.path(), "good"))
            .unwrap();
        std::fs::write(dir.path().join("broken.toml"), "this is not toml = = =").unwrap();

        let names: Vec<String> = list(dir.path())
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, vec!["good"]);
    }

    #[test]
    fn is_valid_name_accepts_normal_strings() {
        assert!(is_valid_name("drums"));
        assert!(is_valid_name("vocals_take_2"));
        assert!(is_valid_name("a"));
    }

    #[test]
    fn is_valid_name_trims_before_checking() {
        assert!(is_valid_name("  drums  "));
        assert!(!is_valid_name("   "));
    }

    #[test]
    fn is_valid_name_rejects_empty_and_dot_paths() {
        assert!(!is_valid_name(""));
        assert!(!is_valid_name("."));
        assert!(!is_valid_name(".."));
    }

    #[test]
    fn is_valid_name_rejects_path_separators() {
        assert!(!is_valid_name("a/b"));
        assert!(!is_valid_name("a\\b"));
        assert!(!is_valid_name("../escape"));
    }
}
