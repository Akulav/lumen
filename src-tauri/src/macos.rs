//! macOS: where Lumen.app runs from (install.rs asks to drag it to Applications unless it is installed)
//! and the update from the disk image `Lumen-macos-arm64.dmg`, which replaces the whole Lumen.app
//! (updater.rs). The location helpers are plain path logic, compiled and tested on every system.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

#[cfg(target_os = "macos")]
use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;

/// Where a macOS Lumen runs from (install.rs asks to drag it to Applications unless it is `Installed`).
#[derive(Debug, PartialEq, Eq)]
pub enum MacLocation {
    /// a Lumen.app somewhere the user put it (Applications, or any folder of theirs)
    Installed,
    /// inside the mounted disk image (read-only)
    DiskImage,
    /// a quarantined app macOS runs from a random read-only place (App Translocation) until it is moved
    Translocated,
    /// the bare program, outside any Lumen.app
    Bare,
}

pub fn mac_location(exe: &Path, writable: impl Fn(&Path) -> bool) -> MacLocation {
    let Some(bundle) = crate::updater::app_bundle(exe) else { return MacLocation::Bare };
    if bundle.components().any(|c| c.as_os_str() == "AppTranslocation") {
        return MacLocation::Translocated;
    }
    let folder = bundle.parent().unwrap_or(&bundle);
    // (an app on an external drive is in /Volumes too, but that one can be written to)
    if folder.starts_with("/Volumes") && !writable(folder) {
        return MacLocation::DiskImage;
    }
    MacLocation::Installed
}

/// Lumen.app's hidden siblings during an update: the new copy (`.Lumen.app.new`) and the replaced one
/// (`.Lumen.app.old`, removed at the next start). Not `.app` names, so Launchpad doesn't list them.
pub fn bundle_siblings(bundle: &Path) -> (PathBuf, PathBuf) {
    let name = bundle.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Lumen.app".into());
    let at = |ext: &str| bundle.with_file_name(format!(".{name}.{ext}"));
    (at("new"), at("old"))
}

// ---------------------------------------------------------------------------------------------
// Update from the disk image (macOS only)
// ---------------------------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn run(cmd: &mut Command, what: &str) -> Result<()> {
    let out = cmd.output().map_err(|e| anyhow!("{what}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(anyhow!("{what}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// The Lumen.app this program runs from, when its folder can take the new one; otherwise a message
/// that says what to do instead (nothing has been downloaded or changed yet).
#[cfg(target_os = "macos")]
pub fn check_replaceable(exe: &Path) -> Result<PathBuf> {
    let bundle = crate::updater::app_bundle(exe)
        .ok_or_else(|| anyhow!("Lumen isn't running from Lumen.app: download Lumen-macos-arm64.dmg and drag Lumen to Applications"))?;
    let folder = bundle.parent().ok_or_else(|| anyhow!("cannot locate Lumen's folder"))?;
    if !crate::state::writable(folder) {
        return Err(anyhow!(
            "Lumen can't replace itself in {} (no permission to write there). Download Lumen-macos-arm64.dmg from the release page and drag Lumen to Applications again.",
            folder.display()
        ));
    }
    Ok(bundle)
}

/// Copies Lumen.app out of the downloaded disk image next to `bundle`, then swaps the two (the running
/// one becomes `.Lumen.app.old`). Any failure leaves the installed app as it was.
#[cfg(target_os = "macos")]
pub fn install_dmg(dmg: &Path, bundle: &Path, work: &Path) -> Result<()> {
    let (new, old) = bundle_siblings(bundle);
    let _ = std::fs::remove_dir_all(&new);
    let mnt = work.join("mnt");
    let detach = || {
        let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-force"]).arg(&mnt).output();
    };
    detach(); // (left over from an update that was cut short)
    std::fs::create_dir_all(&mnt)?;
    run(
        Command::new("/usr/bin/hdiutil").args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"]).arg(&mnt).arg(dmg),
        "couldn't open the downloaded disk image",
    )?;
    let src = mnt.join("Lumen.app");
    let copied = if src.join("Contents").join("MacOS").join("lumen").is_file() {
        run(Command::new("/usr/bin/ditto").arg(&src).arg(&new), "couldn't copy the new Lumen.app")
    } else {
        Err(anyhow!("the disk image holds no Lumen.app"))
    };
    detach();
    let finish = || -> Result<()> {
        copied?;
        // Lumen checked the download itself (SHA256SUMS.txt): the copy must not wait for Gatekeeper
        let _ = Command::new("/usr/bin/xattr").args(["-dr", "com.apple.quarantine"]).arg(&new).output();
        let sealed = Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&new).output().is_ok_and(|o| o.status.success());
        if !sealed {
            run(Command::new("/usr/bin/codesign").args(["--force", "--deep", "--sign", "-"]).arg(&new), "couldn't sign the new Lumen.app")?;
        }
        let _ = std::fs::remove_dir_all(&old);
        std::fs::rename(bundle, &old).map_err(|e| anyhow!("couldn't move the running Lumen.app aside: {e}"))?;
        if let Err(e) = std::fs::rename(&new, bundle) {
            let _ = std::fs::rename(&old, bundle); // put it back: nothing changed
            return Err(anyhow!("couldn't put the new Lumen.app in place: {e}"));
        }
        Ok(())
    };
    let done = finish();
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&new);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_knows_where_it_runs_from() {
        let yes = |_: &Path| true;
        let no = |_: &Path| false;
        assert_eq!(mac_location(Path::new("/Applications/Lumen.app/Contents/MacOS/lumen"), no), MacLocation::Installed);
        assert_eq!(mac_location(Path::new("/Users/u/Applications/Lumen/Lumen.app/Contents/MacOS/lumen"), yes), MacLocation::Installed);
        assert_eq!(mac_location(Path::new("/Volumes/Lumen/Lumen.app/Contents/MacOS/lumen"), no), MacLocation::DiskImage);
        assert_eq!(mac_location(Path::new("/Volumes/External/Apps/Lumen.app/Contents/MacOS/lumen"), yes), MacLocation::Installed);
        let moved = "/private/var/folders/xy/abc/T/AppTranslocation/1F2E-3D/d/Lumen.app/Contents/MacOS/lumen";
        assert_eq!(mac_location(Path::new(moved), yes), MacLocation::Translocated);
        assert_eq!(mac_location(Path::new("/Users/u/Downloads/lumen-macos-arm64"), yes), MacLocation::Bare);
        let (new, old) = bundle_siblings(Path::new("/Applications/Lumen.app"));
        assert_eq!((new, old), (PathBuf::from("/Applications/.Lumen.app.new"), PathBuf::from("/Applications/.Lumen.app.old")));
    }
}
