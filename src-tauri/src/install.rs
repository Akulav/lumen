//! Installing on Linux, and the start-up check on macOS (Windows: the Inno Setup wizard,
//! src-tauri/installer/lumen.iss).
//!
//! **Linux**: one release file, and the same file installs and updates. Started from anywhere (Downloads…)
//! the program asks for an **install folder** with the system's folder picker (zenity / kdialog;
//! `--install-dir <folder>` skips the question), copies itself to `<folder>/lumen`, adds an app-menu entry
//! (and a desktop shortcut when there is a desktop folder) and starts that copy. Everything Lumen keeps
//! (models, chats, settings, runtime) then lives in `<folder>/LumenData` (default ~/.local/share/lumen).
//! The folder is remembered (`~/.config/lumen/install-dir`), so a newer download updates that copy without
//! asking. `--here` runs where it is instead, `--uninstall` removes the program and its entries (the data
//! only with `--delete-data`). A program built on this computer (…/target/…) and one an update just
//! swapped in place (`--after-update`) always run where they are.
//!
//! **macOS**: Lumen comes as `Lumen-macos-arm64.dmg` with a ready `Lumen.app` (built by
//! .github/workflows/release.yml) that the user drags to Applications, like any Mac app. Nothing installs
//! itself; started from the disk image or from a quarantined copy macOS runs from a temporary place (App
//! Translocation), or as the bare program, Lumen says to drag it to Applications first (`mac::first_run`).

#[cfg(target_os = "macos")]
pub use mac::first_run;
#[cfg(not(target_os = "macos"))]
pub use linux::first_run;

#[cfg(not(target_os = "macos"))]
mod linux {
    use std::path::{Path, PathBuf};

    /// Returns true when this process should go on and start Lumen, false when it has done its job.
    pub fn first_run() -> bool {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let has = |a: &str| args.iter().any(|x| x == a);
        if has("--uninstall") {
            uninstall(has("--delete-data"));
            return false;
        }
        if has("--here") || has("--after-update") {
            return true;
        }
        let Ok(exe) = std::env::current_exe() else { return true };
        if crate::updater::self_built(&exe) {
            return true;
        }
        // the installed copy: keep its folder remembered and (Linux) its menu entry in place
        if let Some(folder) = installed_folder_of(&exe) {
            remember(&folder);
            let _ = menu_entries(&program_in(&folder));
            return true;
        }
        let explicit = args.iter().position(|a| a == "--install-dir").and_then(|i| args.get(i + 1)).map(|d| expand_home(d));
        let folder = match explicit.or_else(remembered_folder) {
            Some(f) => f,
            None => match ask_folder(&default_folder()) {
                Some(f) => f,
                None => return true, // cancelled: just run it
            },
        };
        match install(&exe, &folder) {
            Ok(()) => {
                let skip = args.iter().position(|a| a == "--install-dir");
                let rest: Vec<&String> =
                    args.iter().enumerate().filter(|(i, _)| skip.is_none_or(|s| *i != s && *i != s + 1)).map(|(_, a)| a).collect();
                match launch(&folder, &rest) {
                    Ok(()) => {
                        println!("Lumen is installed in {}.", folder.display());
                        false
                    }
                    Err(e) => {
                        eprintln!("Lumen: installed, but could not start it ({e}). Running from here.");
                        true
                    }
                }
            }
            Err(e) => {
                eprintln!("Lumen: could not install into {} ({e}). Running from here.", folder.display());
                true
            }
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Folders
    // ---------------------------------------------------------------------------------------------

    fn home() -> Option<PathBuf> {
        std::env::var_os("HOME").map(PathBuf::from)
    }

    fn expand_home(text: &str) -> PathBuf {
        match text.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => home().unwrap_or_default().join(rest.trim_start_matches('/')),
            _ => PathBuf::from(text),
        }
    }

    /// ~/.local/share/lumen (`$XDG_DATA_HOME/lumen`).
    fn default_folder() -> PathBuf {
        crate::state::user_data_dir().unwrap_or_else(|| home().unwrap_or_default().join(".local/share/lumen"))
    }

    fn pointer_file() -> Option<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home().map(|h| h.join(".config")))?;
        Some(config.join("lumen").join("install-dir"))
    }

    fn remembered_folder() -> Option<PathBuf> {
        let t = std::fs::read_to_string(pointer_file()?).ok()?;
        let t = t.trim();
        (!t.is_empty()).then(|| PathBuf::from(t))
    }

    fn remember(folder: &Path) {
        if remembered_folder().is_some_and(|r| same_file(&r, folder)) {
            return;
        }
        if let Some(f) = pointer_file() {
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(f, folder.to_string_lossy().as_bytes());
        }
    }

    fn same_file(a: &Path, b: &Path) -> bool {
        match (a.canonicalize(), b.canonicalize()) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
    }

    /// The program inside an install folder.
    fn program_in(folder: &Path) -> PathBuf {
        folder.join("lumen")
    }

    /// The install folder `exe` runs from: the remembered one, or the default ~/.local/share/lumen.
    fn installed_folder_of(exe: &Path) -> Option<PathBuf> {
        let candidates = [remembered_folder(), Some(default_folder())];
        candidates.into_iter().flatten().find(|f| same_file(exe, &program_in(f)))
    }

    /// The system's folder picker; `None` when cancelled. Without one, the default folder is used.
    fn ask_folder(default: &Path) -> Option<PathBuf> {
        use std::process::Command;
        let _ = std::fs::create_dir_all(default.parent().unwrap_or(default));
        let title = "Choose where to install Lumen (models and chats go there too)";
        let out = Command::new("zenity")
            .args(["--file-selection", "--directory", "--title", title, "--filename"])
            .arg(format!("{}/", default.display()))
            .output()
            .ok()
            .or_else(|| Command::new("kdialog").arg("--getexistingdirectory").arg(default).args(["--title", title]).output().ok());
        match out {
            None => Some(default.to_path_buf()),
            Some(o) if o.status.success() => {
                let picked = String::from_utf8_lossy(&o.stdout).trim().trim_end_matches('/').to_string();
                if picked.is_empty() {
                    return None;
                }
                Some(PathBuf::from(picked))
            }
            Some(_) => None,
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Installing
    // ---------------------------------------------------------------------------------------------

    /// The version an installed program reports (`lumen --version` → "Lumen 1.2.3 (made by Akulav)").
    fn installed_version(target: &Path) -> Option<String> {
        if !target.is_file() {
            return None;
        }
        let out = std::process::Command::new(target).arg("--version").output().ok()?;
        String::from_utf8_lossy(&out.stdout).split_whitespace().nth(1).map(String::from)
    }

    /// True when the program at `target` is missing or older than this one (it gets replaced then).
    fn needs_copy(target: &Path) -> bool {
        !installed_version(target).is_some_and(|v| !crate::updater::newer(env!("CARGO_PKG_VERSION"), &v))
    }

    /// Copies this program to `target` (executable). Written beside it and renamed: replacing a running
    /// program in place fails ("text file busy").
    fn copy_program(exe: &Path, target: &Path) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = target.with_extension("new");
        std::fs::copy(exe, &tmp)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&tmp, target)
    }

    /// Copies this program into `folder` (unless a newer one is there already), remembers the folder and adds
    /// the menu entry.
    fn install(exe: &Path, folder: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(folder)?;
        let target = program_in(folder);
        if needs_copy(&target) && !same_file(exe, &target) {
            copy_program(exe, &target)?;
        }
        menu_entries(&target)?;
        remember(folder);
        Ok(())
    }

    fn launch(folder: &Path, args: &[&String]) -> std::io::Result<()> {
        std::process::Command::new(program_in(folder)).args(args).current_dir(folder).spawn()?;
        Ok(())
    }

    /// 256 px app icon for the menu entry.
    const ICON_PNG: &[u8] = include_bytes!("../icons/128x128@2x.png");

    fn desktop_file(target: &Path, icon: &Path) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nName=Lumen\nGenericName=Local AI chat\n\
             Comment=Chat with local AI models on this computer - made by Akulav\n\
             Exec=\"{}\"\nIcon={}\nTerminal=false\nCategories=Utility;Development;\nStartupWMClass=lumen\n",
            target.display(),
            icon.display()
        )
    }

    /// ~/.local/share/applications/lumen.desktop, plus ~/Desktop/lumen.desktop when a desktop folder exists.
    fn entry_paths() -> Vec<PathBuf> {
        let mut v = Vec::new();
        if let Some(data) = crate::state::user_data_dir().and_then(|d| d.parent().map(Path::to_path_buf)) {
            v.push(data.join("applications").join("lumen.desktop"));
        }
        if let Some(desk) = home().map(|h| h.join("Desktop")).filter(|d| d.is_dir()) {
            v.push(desk.join("lumen.desktop"));
        }
        v
    }

    fn menu_entries(target: &Path) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = target.parent().ok_or_else(|| std::io::Error::other("no folder"))?;
        let icon = dir.join("lumen.png");
        if !icon.exists() {
            std::fs::write(&icon, ICON_PNG)?;
        }
        let text = desktop_file(target, &icon);
        for p in entry_paths() {
            if std::fs::read_to_string(&p).ok().as_deref() == Some(text.as_str()) {
                continue;
            }
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&p, &text)?;
            // a desktop launcher must be executable to be trusted
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    }

    fn uninstall(delete_data: bool) {
        let folder = remembered_folder().or_else(|| {
            let d = default_folder();
            program_in(&d).is_file().then_some(d)
        });
        let Some(dir) = folder else {
            println!("Lumen is not installed for this user.");
            return;
        };
        for p in entry_paths() {
            let _ = std::fs::remove_file(p);
        }
        for f in ["lumen", "lumen.png", "lumen.old", "lumen.new"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        if let Some(p) = pointer_file() {
            let _ = std::fs::remove_file(p);
        }
        if delete_data {
            let _ = std::fs::remove_dir_all(dir.join("LumenData"));
            println!("Lumen and its data (models, chats, settings) were removed from {}.", dir.display());
        } else {
            println!(
                "Lumen was removed. Its data stays in {} (run with --uninstall --delete-data to remove it too).",
                dir.join("LumenData").display()
            );
        }
        let _ = std::fs::remove_dir(&dir); // only when empty
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn menu_entry_points_at_the_installed_program() {
            let t = desktop_file(Path::new("/home/u/.local/share/lumen/lumen"), Path::new("/home/u/.local/share/lumen/lumen.png"));
            assert!(t.contains("Exec=\"/home/u/.local/share/lumen/lumen\""));
            assert!(t.contains("Icon=/home/u/.local/share/lumen/lumen.png"));
            assert!(t.starts_with("[Desktop Entry]"));
        }

        #[test]
        fn copy_program_makes_an_executable_copy() {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("lumen-install-{}", crate::state::new_id()));
            let src = dir.join("download");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&src, b"prog").unwrap();
            let target = dir.join("a").join("b").join("lumen");
            copy_program(&src, &target).unwrap();
            assert_eq!(std::fs::read(&target).unwrap(), b"prog");
            assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
            assert!(!target.with_extension("new").exists());
            // nothing installed yet: it gets copied
            assert!(needs_copy(&dir.join("missing")));
            assert_eq!(program_in(Path::new("/srv/l")).file_name().unwrap(), "lumen");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// macOS: Lumen.app comes ready in the disk image; this only checks it runs from a real place.
#[cfg(target_os = "macos")]
mod mac {
    use crate::macos::{mac_location, MacLocation};
    use std::process::Command;

    const RELEASES: &str = "https://github.com/Akulav/lumen/releases/latest";

    /// Returns true when this process should go on and start Lumen, false when the user chose to quit (or to
    /// get the disk image instead).
    pub fn first_run() -> bool {
        let Ok(exe) = std::env::current_exe() else { return true };
        if crate::updater::self_built(&exe) {
            return true;
        }
        let (text, other) = match mac_location(&exe, crate::state::writable) {
            MacLocation::Installed => return true,
            MacLocation::DiskImage => (
                "Lumen is running from its disk image.\n\nDrag Lumen onto the Applications folder in the disk image's window, then open Lumen from Applications (Launchpad or Finder).",
                "Quit",
            ),
            MacLocation::Translocated => (
                "Lumen hasn't been moved to Applications yet, so macOS runs it from a temporary place where it can't keep its chats and models.\n\nDrag Lumen.app to the Applications folder in Finder, then open it from there.",
                "Quit",
            ),
            MacLocation::Bare => (
                "This file is how older Lumen installs update themselves.\n\nTo install Lumen, download Lumen-macos-arm64.dmg from the release page, open it and drag Lumen to Applications.",
                "Open the download page",
            ),
        };
        match dialog(text, other) {
            Some(b) if b == other => {
                if other != "Quit" {
                    let _ = Command::new("/usr/bin/open").arg(RELEASES).status();
                }
                false
            }
            // "Run from here", or no dialog could be shown
            _ => true,
        }
    }

    /// A native dialog with the buttons "Run from here" and `other` (the default); the button pressed.
    fn dialog(text: &str, other: &str) -> Option<String> {
        // (AppleScript's own escape for the line breaks)
        let text = text.replace('\n', "\\n");
        let script = format!(
            "display dialog \"{text}\" with title \"Lumen\" buttons {{\"Run from here\", \"{other}\"}} default button \"{other}\" with icon caution"
        );
        let out = Command::new("/usr/bin/osascript").arg("-e").arg(script).output().ok()?;
        let said = String::from_utf8_lossy(&out.stdout);
        said.trim().strip_prefix("button returned:").map(str::to_string)
    }
}
