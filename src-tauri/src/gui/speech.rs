//! Read aloud with the system's own voices: Windows' speech synthesizer (System.Speech, through PowerShell),
//! `say` on macOS, `spd-say` or `espeak-ng`/`espeak` on Linux. The text goes through stdin, never the command
//! line, so nothing in a reply can be run. One reading at a time; `stop` ends it.

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

static CURRENT: Mutex<Option<(String, Child)>> = Mutex::new(None);

/// Starts reading `text` aloud (stops any reading first). `id` names what is being read (a message id).
pub fn speak(id: &str, text: &str) -> Result<(), String> {
    stop();
    let mut child = spawn().ok_or("no text-to-speech voice found on this system")?;
    if let Some(mut stdin) = child.stdin.take() {
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        });
    }
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some((id.to_string(), child));
    Ok(())
}

/// The message being read, if a reading is still going.
pub fn speaking() -> Option<String> {
    let mut cur = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    let done = match cur.as_mut() {
        Some((_, child)) => !matches!(child.try_wait(), Ok(None)),
        None => return None,
    };
    if done {
        *cur = None;
        return None;
    }
    cur.as_ref().map(|(id, _)| id.clone())
}

pub fn stop() {
    if let Some((_, mut child)) = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(windows)]
fn spawn() -> Option<Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
                  $s.SetOutputToDefaultAudioDevice(); [Console]::InputEncoding = [Text.Encoding]::UTF8; \
                  $t = [Console]::In.ReadToEnd(); if ($t.Trim()) { $s.Speak($t) }";
    Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()
}

#[cfg(target_os = "macos")]
fn spawn() -> Option<Child> {
    Command::new("say").args(["-f", "-"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn spawn() -> Option<Child> {
    for (cmd, args) in [("spd-say", &["-w", "-e"][..]), ("espeak-ng", &["--stdin"][..]), ("espeak", &["--stdin"][..])] {
        if let Ok(c) = Command::new(cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            return Some(c);
        }
    }
    None
}
