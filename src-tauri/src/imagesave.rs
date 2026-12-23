//! Where generated images are saved besides the chat: the folder the user named in the chat (`save_to`), the
//! chat's own folder, or the one from Settings → Images. The chat always keeps its copy in `data/attachments`.

use anyhow::{anyhow, Result};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

/// What decides the folder: the chat's project folder, the settings and what the user wrote in this chat.
pub struct Context<'a> {
    pub project: Option<&'a Path>,
    /// Settings → Images: save into the chat's folder when it has one
    pub to_project: bool,
    /// Settings → Images: the folder for other chats ("" = none)
    pub default_dir: &'a str,
    pub user_texts: &'a [String],
}

/// Desktop, Pictures, Documents and Downloads, with the word a user would write for each.
fn known_folders() -> Vec<(&'static str, &'static str, PathBuf)> {
    [
        ("desktop", "desktop", dirs::desktop_dir()),
        ("pictures", "picture", dirs::picture_dir()),
        ("documents", "document", dirs::document_dir()),
        ("downloads", "download", dirs::download_dir()),
    ]
    .into_iter()
    .filter_map(|(name, word, dir)| dir.map(|d| (name, word, d)))
    .collect()
}

fn norm(s: &str) -> String {
    s.trim().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// `path` is `dir` or below it (both normalised).
fn under(path: &str, dir: &str) -> bool {
    !dir.is_empty() && path.strip_prefix(dir).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// The user wrote this very path ("D:\art" is not in "D:\artwork", nor "D:\" in "D:\art").
fn mentioned(path: &str, texts: &[String]) -> bool {
    if path.is_empty() {
        return false;
    }
    texts.iter().any(|t| {
        let t = t.replace('\\', "/").to_lowercase();
        t.match_indices(path).any(|(i, _)| {
            let before = t[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '/' && c != '.');
            let rest = &t[i + path.len()..];
            let mut after = rest.strip_prefix('/').unwrap_or(rest).chars();
            let end = match after.next() {
                None => true,
                Some('.') => after.next().is_none_or(|c| !c.is_alphanumeric()),
                Some(c) => !c.is_alphanumeric() && !matches!(c, '_' | '-' | '/'),
            };
            before && end
        })
    })
}

/// The folder for the next images (None: only the chat keeps them). A folder outside the project must be one
/// the user named, so text on a web page or in a file can't make the model write elsewhere.
pub fn folder(save_to: &str, c: &Context) -> Result<Option<PathBuf>> {
    let want = save_to.trim().trim_matches(['"', '\'', '`']).trim();
    let project = c.project.filter(|p| p.is_dir());
    if want.is_empty() {
        if let Some(p) = project.filter(|_| c.to_project) {
            return Ok(Some(p.to_path_buf()));
        }
        return Ok(Some(c.default_dir.trim()).filter(|d| !d.is_empty()).map(PathBuf::from));
    }
    let known = known_folders();
    let home = want.strip_prefix("~/").or(want.strip_prefix("~\\"));
    let mut path = match home {
        Some(rest) => dirs::home_dir().ok_or_else(|| anyhow!("the home folder is unknown"))?.join(rest),
        None => PathBuf::from(want),
    };
    if !path.is_absolute() {
        let slashed = want.replace('\\', "/");
        let (first, rest) = slashed.split_once('/').unwrap_or((&slashed, ""));
        let in_project = project.is_some_and(|p| p.join(first).is_dir());
        match (known.iter().find(|(name, _, _)| !in_project && first.eq_ignore_ascii_case(name)), project) {
            (Some((_, _, dir)), _) => path = if rest.is_empty() { dir.clone() } else { dir.join(rest) },
            (None, Some(p)) => return Ok(Some(crate::tools::resolve(p, want)?.0)),
            (None, None) if !c.default_dir.trim().is_empty() => path = Path::new(c.default_dir.trim()).join(want),
            (None, None) => return Err(anyhow!("`save_to` must be a full path (or Desktop, Pictures, Documents, Downloads) when the chat has no folder")),
        }
    }
    if path.components().any(|x| x == Component::ParentDir) {
        return Err(anyhow!("`save_to` can't contain `..`"));
    }
    let n = norm(&path.to_string_lossy());
    if let Some(p) = project.filter(|p| under(&n, &norm(&p.to_string_lossy()))) {
        return Ok(Some(crate::tools::resolve(p, &path.to_string_lossy())?.0));
    }
    let named = path.ancestors().any(|a| mentioned(&norm(&a.to_string_lossy()), c.user_texts))
        || (home.is_some() && mentioned(&norm(want), c.user_texts))
        || known.iter().any(|(_, word, dir)| under(&n, &norm(&dir.to_string_lossy())) && c.user_texts.iter().any(|t| t.to_lowercase().contains(word)));
    if named || under(&n, &norm(c.default_dir)) {
        return Ok(Some(path));
    }
    Err(anyhow!("images can only be saved in the chat's folder or in a folder the user named in this chat: leave `save_to` out, or ask the user for the folder"))
}

/// A file name (without ending) from the prompt's first words.
pub fn stem(prompt: &str) -> String {
    let mut s = String::new();
    for w in prompt.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        if !s.is_empty() && s.chars().count() + w.chars().count() > 40 {
            break;
        }
        if !s.is_empty() {
            s.push('-');
        }
        s.extend(w.to_lowercase().chars().take(40));
    }
    // (short names could be one of Windows' reserved ones, like "con")
    match s.len() {
        0 => "image".into(),
        1..=4 => format!("image-{s}"),
        _ => s,
    }
}

/// Writes `png` as `<stem>.png` in `dir` (made if missing), or `<stem>-2.png`…: never over another file.
pub fn save(dir: &Path, stem: &str, png: &[u8]) -> Result<PathBuf> {
    save_as(dir, stem, "png", png)
}

/// The same for any kind of file.
pub fn save_as(dir: &Path, stem: &str, ext: &str, data: &[u8]) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).map_err(|e| anyhow!("{}: {e}", dir.display()))?;
    for i in 1..10_000 {
        let path = dir.join(if i == 1 { format!("{stem}.{ext}") } else { format!("{stem}-{i}.{ext}") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(data)?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(anyhow!("{}: {e}", path.display())),
        }
    }
    Err(anyhow!("too many files called {stem} in {}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("lumen-img-{}", crate::state::new_id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn default_folder_is_the_chats_then_the_settings() {
        let p = temp();
        let c = |project, to_project, default_dir| Context { project, to_project, default_dir, user_texts: &[] };
        assert_eq!(folder("", &c(Some(&p), true, "/pics")).unwrap(), Some(p.clone()));
        assert_eq!(folder("", &c(Some(&p), false, "/pics")).unwrap(), Some(PathBuf::from("/pics")));
        assert_eq!(folder("", &c(None, true, "/pics")).unwrap(), Some(PathBuf::from("/pics")));
        assert_eq!(folder("", &c(None, true, "")).unwrap(), None);
        assert!(folder("art/cats", &c(Some(&p), true, "")).unwrap().unwrap().ends_with("art/cats"));
        assert!(folder("../out", &c(Some(&p), true, "")).is_err());
        assert!(folder("cats", &c(None, true, "")).is_err());
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn outside_folders_must_be_named_by_the_user() {
        let root = if cfg!(windows) { "D:\\" } else { "/srv/" };
        let say = |t: String| vec![t];
        let ok = |want: &str, texts: &[String]| folder(want, &Context { project: None, to_project: true, default_dir: "", user_texts: texts }).is_ok();
        let art = format!("{root}art");
        assert!(ok(&art, &say(format!("draw a cat and save it to {art}."))));
        assert!(ok(&format!("{art}/cats"), &say(format!("save in {art}, in a cats folder"))));
        assert!(ok(&art.replace('\\', "/"), &say(format!("save to {}\\ please", art.to_uppercase()).replace("\\ ", " "))));
        assert!(!ok(&art, &say("draw a cat".into())));
        assert!(!ok(&art, &say(format!("save to {art}work"))));
        assert!(!ok(&art, &say(format!("save to {art}/cats"))), "naming a subfolder doesn't open its parent");
        assert!(!ok(&format!("{art}/../other"), &say(format!("save to {art}"))));
        if dirs::desktop_dir().is_some() {
            assert!(ok("Desktop", &say("put it on my desktop".into())));
            assert!(!ok("Desktop", &say("draw a cat".into())));
        }
    }

    #[test]
    fn saving_names_files_and_never_overwrites() {
        assert_eq!(stem("A red fox, in the snow!"), "a-red-fox-in-the-snow");
        assert_eq!(stem("con"), "image-con");
        assert_eq!(stem("  "), "image");
        assert!(stem(&"word ".repeat(50)).len() <= 48);
        let d = temp().join("new");
        assert!(save(&d, "a-fox", b"1").unwrap().ends_with("a-fox.png"));
        assert!(save(&d, "a-fox", b"2").unwrap().ends_with("a-fox-2.png"));
        assert_eq!(std::fs::read(d.join("a-fox.png")).unwrap(), b"1");
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn prompts_never_overwrite_a_file() {
        let d = temp();
        let a = save_as(&d, "fox", "txt", "a fox\nNegative prompt: blurry".as_bytes()).unwrap();
        let b = save_as(&d, "fox", "txt", b"another").unwrap();
        assert!(a.ends_with("fox.txt") && b.ends_with("fox-2.txt"));
        assert_eq!(std::fs::read_to_string(a).unwrap(), "a fox\nNegative prompt: blurry");
        std::fs::remove_dir_all(d).unwrap();
    }
}
