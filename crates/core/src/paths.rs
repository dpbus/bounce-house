use std::io;
use std::path::{Path, PathBuf};

/// Moves `path` to the Trash, where it stays until the Trash is
/// emptied.
pub fn move_to_trash(path: &Path) -> io::Result<()> {
    #[allow(unused_mut)]
    let mut trash = trash::TrashContext::default();
    // Asking the Finder instead would need permission to control it.
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        trash.set_delete_method(DeleteMethod::NsFileManager);
    }
    trash.delete(path).map_err(io::Error::other)
}

/// Maps `s` to filename-safe characters: alphanumerics, `-`, and `_`
/// pass through; everything else becomes `_`. Caller handles empty
/// input.
pub fn filename_safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `name` as a folder or file name: kept as typed, spaces and all,
/// except for the characters a path can't hold and a leading dot,
/// which would hide it.
pub fn folder_safe(name: &str) -> String {
    let safe: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    safe.trim_start_matches('.').to_string()
}

/// Expands a leading `~/` to the user's home directory; returns the
/// path verbatim otherwise.
pub fn expand_home_dir(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(s)
}

/// What Tab can do with a folder path typed so far.
#[derive(Debug, PartialEq, Eq)]
pub enum Completion {
    /// Nothing in that folder starts with what's typed.
    None,
    /// One folder matched: the full path to it, ending in `/`.
    One(String),
    /// Several matched: the path extended as far as they all agree,
    /// and their names.
    Many { typed: String, names: Vec<String> },
}

/// Completes the last part of `typed` against the folders next to it,
/// like a shell does. Hidden folders only match a part starting `.`.
pub fn complete_folder(typed: &str) -> Completion {
    if typed == "~" {
        return Completion::One("~/".to_string());
    }
    let (head, part) = typed
        .rsplit_once('/')
        .map_or(("", typed), |(head, part)| (&typed[..head.len() + 1], part));
    let parent = if head.is_empty() {
        PathBuf::from(".")
    } else {
        expand_home_dir(head)
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Completion::None;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(part) && (part.starts_with('.') || !name.starts_with('.')))
        .collect();
    names.sort();
    match names.as_slice() {
        [] => Completion::None,
        [name] => Completion::One(format!("{head}{name}/")),
        [first, rest @ ..] => {
            let shared = rest.iter().fold(first.as_str(), |shared, name| {
                let end = shared
                    .char_indices()
                    .zip(name.chars())
                    .find(|((_, a), b)| a != b)
                    .map_or(shared.len().min(name.len()), |((i, _), _)| i);
                &shared[..end]
            });
            Completion::Many {
                typed: format!("{head}{shared}"),
                names,
            }
        }
    }
}

/// `path` with the home folder shown as `~`.
pub fn tilde(path: &Path) -> String {
    match std::env::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf))
    {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Picks an unused MP3 path in `dir`. Sanitizes `name`, then appends
/// `-2`, `-3`, ... until the path doesn't exist on disk.
/// `own` is a file the caller is renaming: its path counts as free,
/// since case-insensitive filesystems see `verse.mp3` as `Verse.mp3`.
pub fn unique_mp3_path(dir: &Path, name: &str, own: Option<&Path>) -> PathBuf {
    let trimmed = name.trim();
    let stem = if trimmed.is_empty() {
        "take".to_string()
    } else {
        filename_safe(trimmed)
    };
    let is_free = |path: &Path| !path.exists() || own.is_some_and(|own| is_same_file(own, path));
    let base = dir.join(format!("{}.mp3", stem));
    if is_free(&base) {
        return base;
    }
    for n in 2.. {
        let candidate = dir.join(format!("{}-{}.mp3", stem, n));
        if is_free(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(unix)]
pub(crate) fn is_same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (a.metadata(), b.metadata()) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

#[cfg(not(unix))]
pub(crate) fn is_same_file(a: &Path, b: &Path) -> bool {
    a == b
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn folder_names_keep_what_was_typed_but_separators() {
        assert_eq!(
            folder_safe("  Friday night: take 2 "),
            "Friday night- take 2"
        );
        assert_eq!(folder_safe("AC/DC covers"), "AC-DC covers");
        assert_eq!(folder_safe(".hidden"), "hidden");
    }

    fn folders(names: &[&str]) -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        for name in names {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        std::fs::write(dir.path().join("Music.txt"), b"").unwrap();
        dir
    }

    fn typed(dir: &tempfile::TempDir, rest: &str) -> String {
        format!("{}/{rest}", dir.path().display())
    }

    #[test]
    fn complete_folder_fills_in_a_single_match_and_opens_it() {
        let dir = folders(&["Music", "Documents"]);
        assert_eq!(
            complete_folder(&typed(&dir, "Mu")),
            Completion::One(typed(&dir, "Music/"))
        );
    }

    #[test]
    fn complete_folder_goes_as_far_as_several_matches_agree() {
        let dir = folders(&["Sessions", "Sessions-old", "Bounces"]);
        assert_eq!(
            complete_folder(&typed(&dir, "S")),
            Completion::Many {
                typed: typed(&dir, "Sessions"),
                names: vec!["Sessions".into(), "Sessions-old".into()],
            }
        );
    }

    #[test]
    fn complete_folder_skips_files_and_hidden_folders_unless_asked() {
        let dir = folders(&[".cache", "code"]);
        assert_eq!(
            complete_folder(&typed(&dir, "")),
            Completion::One(typed(&dir, "code/"))
        );
        assert_eq!(
            complete_folder(&typed(&dir, ".")),
            Completion::One(typed(&dir, ".cache/"))
        );
        assert_eq!(complete_folder(&typed(&dir, "Music.")), Completion::None);
    }

    #[test]
    fn complete_folder_finds_nothing_in_a_missing_folder() {
        assert_eq!(complete_folder("/no/such/place/x"), Completion::None);
        assert_eq!(complete_folder("~"), Completion::One("~/".into()));
    }

    #[test]
    fn filename_safe_passes_through_alphanumerics_dash_underscore() {
        assert_eq!(filename_safe("verse_1-take2"), "verse_1-take2");
        assert_eq!(filename_safe("ABCxyz123"), "ABCxyz123");
    }

    #[test]
    fn filename_safe_replaces_path_separators() {
        assert_eq!(filename_safe("a/b\\c"), "a_b_c");
    }

    #[test]
    fn filename_safe_replaces_spaces_and_punctuation() {
        assert_eq!(filename_safe("hello world!"), "hello_world_");
        assert_eq!(filename_safe("a.b:c?"), "a_b_c_");
    }

    #[test]
    fn filename_safe_preserves_unicode_letters() {
        assert_eq!(filename_safe("café"), "café");
        assert_eq!(filename_safe("日本語"), "日本語");
    }

    #[test]
    fn filename_safe_returns_empty_for_empty_input() {
        assert_eq!(filename_safe(""), "");
    }

    #[test]
    fn unique_mp3_path_treats_the_callers_own_file_as_free() {
        let dir = tempdir().unwrap();
        let own = dir.path().join("verse.mp3");
        std::fs::write(&own, b"").unwrap();
        let path = unique_mp3_path(dir.path(), "verse", Some(&own));
        assert_eq!(path, own);
    }

    #[test]
    fn unique_mp3_path_uses_take_name() {
        let dir = tempdir().unwrap();
        let path = unique_mp3_path(dir.path(), "verse", None);
        assert_eq!(path, dir.path().join("verse.mp3"));
    }

    #[test]
    fn unique_mp3_path_appends_counter_on_collision() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("verse.mp3"), b"existing").unwrap();
        let path = unique_mp3_path(dir.path(), "verse", None);
        assert_eq!(path, dir.path().join("verse-2.mp3"));
    }

    #[test]
    fn unique_mp3_path_finds_next_available_counter() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("verse.mp3"), b"x").unwrap();
        std::fs::write(dir.path().join("verse-2.mp3"), b"x").unwrap();
        let path = unique_mp3_path(dir.path(), "verse", None);
        assert_eq!(path, dir.path().join("verse-3.mp3"));
    }

    #[test]
    fn unique_mp3_path_falls_back_to_take_when_name_blank() {
        let dir = tempdir().unwrap();
        let path = unique_mp3_path(dir.path(), "   ", None);
        assert_eq!(path, dir.path().join("take.mp3"));
    }

    #[test]
    fn unique_mp3_path_sanitizes_unsafe_characters() {
        let dir = tempdir().unwrap();
        let path = unique_mp3_path(dir.path(), "take/with/slashes", None);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(!name.contains('/'), "sanitized name leaked '/': {name}");
    }
}
