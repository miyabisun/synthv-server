//! WAV export orchestration for Synthesizer V Studio 2 Pro on macOS.

use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{
    bridge::{ProcessChecker, SystemProcessChecker},
    macos_ax,
    protocol::{ProtocolError, validate_export_name},
    wav::{WavInfo, parse_wav_bytes},
};

/// Parameters for exporting the current project to WAV.
#[derive(Debug, Clone)]
pub struct ExportRequest {
    /// Base filename without path separators (`.wav` suffix optional).
    pub filename: String,
    /// Optional timeout in seconds while waiting for the rendered WAV file.
    pub timeout_secs: u64,
}

/// Verified metadata of a completed WAV export.
#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    pub path: String,
    pub filename: String,
    pub download_path: String,
    pub wav: WavInfo,
}

/// Abstract WAV exporter so MCP tools can be tested without macOS GUI automation.
pub trait Exporter: Send + Sync {
    fn export_wav(
        &self,
        request: ExportRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ExportResult, ProtocolError>> + Send + '_>>;

    fn export_dir(&self) -> &Path;
}

/// macOS WAV exporter driving Synthesizer V Studio 2 Pro via native Accessibility API
/// (or a custom shortcut via `osascript` when `SYNTHV_EXPORT_SHORTCUT` is set).
///
/// Trigger modes:
/// - If `SYNTHV_EXPORT_SHORTCUT` is set (e.g. `cmd+shift+e`), sends that custom shortcut
///   bound to `Export to Files` in Synthesizer V Studio 2 settings.
/// - Otherwise uses native macOS `AXUIElement` / `CoreGraphics` to open the Render Panel
///   and click the `Export to Files` button.
pub struct MacOsExporter {
    export_dir: PathBuf,
    shortcut: Option<String>,
}

impl MacOsExporter {
    #[must_use]
    pub fn new(export_dir: PathBuf, shortcut: Option<String>) -> Self {
        Self {
            export_dir,
            shortcut,
        }
    }

    async fn trigger_export(&self, target_dir: &Path, stem: &str) -> Result<(), ProtocolError> {
        let proc_info = SystemProcessChecker.check().await;
        let Some(pid) = proc_info.pid.filter(|_| proc_info.running) else {
            return Err(ProtocolError::SynthVNotRunning);
        };
        if macos_ax::is_screen_locked() {
            return Err(ProtocolError::BridgeError {
                code: "screen_locked".to_owned(),
                message: "macOS screen is locked (CGSSessionScreenIsLocked=true); unlock the GUI session to export WAV".to_owned(),
            });
        }
        if self.shortcut.is_none() {
            let pid_i32 = i32::try_from(pid)
                .map_err(|_| ProtocolError::InvalidInput(format!("pid {pid} out of i32 range")))?;
            let dir_owned = target_dir.to_path_buf();
            let stem_owned = stem.to_owned();
            let res = tokio::task::spawn_blocking(move || {
                macos_ax::click_export_to_files_button(pid_i32, &dir_owned, &stem_owned)
            })
            .await
            .map_err(|e| ProtocolError::Io(format!("AX export task join error: {e}")))?;
            return res.map_err(|message| ProtocolError::BridgeError {
                code: "export_trigger_failed".to_owned(),
                message,
            });
        }

        let script = build_applescript(target_dir, stem, self.shortcut.as_deref());
        let output = tokio::process::Command::new("osascript")
            .args(["-e", &script])
            .output()
            .await
            .map_err(|e| ProtocolError::Io(format!("failed to invoke osascript: {e}")))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(ProtocolError::BridgeError {
                code: "export_trigger_failed".to_owned(),
                message: format!("macOS export automation failed: {stderr}"),
            });
        }
        Ok(())
    }
}

/// Builds the `AppleScript` to trigger Synthesizer V Studio 2 Pro WAV export.
#[must_use]
pub fn build_applescript(target_dir: &Path, stem: &str, shortcut: Option<&str>) -> String {
    let dir_escaped = escape_applescript_string(&target_dir.display().to_string());
    let stem_escaped = escape_applescript_string(stem);

    if let Some(shortcut_spec) = shortcut {
        let (key, modifiers) = parse_shortcut_spec(shortcut_spec);
        let key_escaped = escape_applescript_string(&key);
        return format!(
            r#"tell application "Synthesizer V Studio 2 Pro" to activate
delay 0.3
tell application "System Events"
  tell process "synthv-studio"
    keystroke "{key_escaped}" using {{{modifiers}}}
  end tell
end tell"#
        );
    }

    format!(
        r#"tell application "Synthesizer V Studio 2 Pro" to activate
delay 0.3
tell application "System Events"
  tell process "synthv-studio"
    set frontmost to true
    set exportBtn to missing value
    try
      repeat with w in windows
        repeat with elem in entire contents of w
          try
            set r to role of elem
            if r is "AXButton" then
              set t to ""
              try
                set t to title of elem
              end try
              if t is "" then
                try
                  set t to description of elem
                end try
              end if
              if t contains "Export to Files" or t contains "ファイルへ書き出し" or t contains "Bounce to Files" then
                set exportBtn to elem
                exit repeat
              end if
            end if
          end try
        end repeat
        if exportBtn is not missing value then exit repeat
      end repeat
    end try
    if exportBtn is missing value then
      error "Could not locate Export to Files button in Render Panel (target={dir_escaped}/{stem_escaped}.wav). Open the Render Panel or set SYNTHV_EXPORT_SHORTCUT."
    end if
    click exportBtn
  end tell
end tell"#
    )
}

fn escape_applescript_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn parse_shortcut_spec(spec: &str) -> (String, String) {
    let mut modifiers = Vec::new();
    let mut key = String::new();
    for part in spec.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "cmd" | "command" => modifiers.push("command down"),
            "shift" => modifiers.push("shift down"),
            "opt" | "option" | "alt" => modifiers.push("option down"),
            "ctrl" | "control" => modifiers.push("control down"),
            other => other.clone_into(&mut key),
        }
    }
    (key, modifiers.join(", "))
}

/// Waits for a WAV file matching `expected_path` (or a newly written `.wav` in `export_dir`)
/// to appear and finish writing, then validates its WAV header.
///
/// # Errors
/// Returns `ProtocolError::Timeout` or `ProtocolError::BridgeError` if no valid WAV appears.
pub async fn wait_and_validate_wav(
    export_dir: &Path,
    stem: &str,
    started_at: std::time::SystemTime,
    timeout: Duration,
) -> Result<ExportResult, ProtocolError> {
    let expected = export_dir.join(format!("{stem}.wav"));
    let deadline = Instant::now() + timeout;
    let mut last_size: Option<u64> = None;
    let mut stable_ticks: u8 = 0;

    while Instant::now() < deadline {
        if let Some(candidate) = find_rendered_wav(&expected, export_dir, stem, started_at)
            && let Ok(meta) = tokio::fs::metadata(&candidate).await
        {
            let size = meta.len();
            if size >= 44 && last_size == Some(size) {
                stable_ticks = stable_ticks.saturating_add(1);
                if stable_ticks >= 3 {
                    let bytes = tokio::fs::read(&candidate).await.map_err(|e| {
                        ProtocolError::Io(format!("failed to read rendered WAV: {e}"))
                    })?;
                    let wav =
                        parse_wav_bytes(&bytes).map_err(|msg| ProtocolError::BridgeError {
                            code: "invalid_wav".to_owned(),
                            message: msg,
                        })?;
                    let filename = candidate
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("output.wav")
                        .to_owned();
                    return Ok(ExportResult {
                        path: candidate.display().to_string(),
                        download_path: format!("/exports/{filename}"),
                        filename,
                        wav,
                    });
                }
            } else {
                last_size = Some(size);
                stable_ticks = 0;
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    Err(ProtocolError::Timeout(format!(
        "no valid WAV file appeared in {} for '{stem}' within {}s",
        export_dir.display(),
        timeout.as_secs()
    )))
}

/// Returns `true` if `filename` is a WAV file produced for `stem` (`{stem}.wav` or `{stem}_*.wav`).
#[must_use]
pub(crate) fn matches_export_stem(filename: &str, stem: &str) -> bool {
    let Some(base) = filename.strip_suffix(".wav") else {
        return false;
    };
    base == stem
        || base
            .strip_prefix(stem)
            .is_some_and(|rest| rest.starts_with('_'))
}

fn find_rendered_wav(
    expected: &Path,
    export_dir: &Path,
    stem: &str,
    started_at: std::time::SystemTime,
) -> Option<PathBuf> {
    if expected.is_file()
        && let Ok(meta) = std::fs::metadata(expected)
        && meta.modified().is_ok_and(|m| m >= started_at)
    {
        return Some(expected.to_path_buf());
    }
    let entries = std::fs::read_dir(export_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !matches_export_stem(name, stem) {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.modified().is_ok_and(|m| m >= started_at)
        {
            return Some(path);
        }
    }
    None
}

fn remove_stale_wavs(export_dir: &Path, stem: &str) -> Result<(), ProtocolError> {
    let Ok(entries) = std::fs::read_dir(export_dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if matches_export_stem(name, stem) {
            std::fs::remove_file(&path).map_err(|e| {
                ProtocolError::Io(format!(
                    "failed to remove stale export {}: {e}",
                    path.display()
                ))
            })?;
        }
    }
    Ok(())
}

impl Exporter for MacOsExporter {
    fn export_wav(
        &self,
        request: ExportRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ExportResult, ProtocolError>> + Send + '_>> {
        Box::pin(async move {
            let stem = validate_export_name(&request.filename)?;
            tokio::fs::create_dir_all(&self.export_dir)
                .await
                .map_err(|e| ProtocolError::Io(format!("failed to create export dir: {e}")))?;

            remove_stale_wavs(&self.export_dir, &stem)?;

            let started_at = std::time::SystemTime::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);

            self.trigger_export(&self.export_dir, &stem).await?;

            let timeout = Duration::from_secs(request.timeout_secs.clamp(5, 600));
            wait_and_validate_wav(&self.export_dir, &stem, started_at, timeout).await
        })
    }

    fn export_dir(&self) -> &Path {
        &self.export_dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn builds_shortcut_applescript_correctly() {
        let script = build_applescript(Path::new("/tmp/out"), "moca", Some("cmd+shift+e"));
        assert!(
            script.contains(r#"keystroke "e" using {command down, shift down}"#),
            "shortcut script should contain parsed keystroke and modifiers"
        );
    }

    #[tokio::test]
    async fn wait_and_validate_wav_accepts_valid_file() {
        let tmp = TempDir::new().unwrap();
        let started_at = std::time::SystemTime::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap();

        let dir = tmp.path().to_path_buf();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let mut wav = Vec::new();
            let audio = vec![0u8; 4800 * 3];
            let data_len = u32::try_from(audio.len()).unwrap();
            wav.extend_from_slice(b"RIFF");
            wav.extend_from_slice(&(36 + data_len).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            wav.extend_from_slice(&16u32.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&48_000u32.to_le_bytes());
            wav.extend_from_slice(&(48_000u32 * 3).to_le_bytes());
            wav.extend_from_slice(&3u16.to_le_bytes());
            wav.extend_from_slice(&24u16.to_le_bytes());
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&data_len.to_le_bytes());
            wav.extend_from_slice(&audio);
            tokio::fs::write(dir.join("moca_take1.wav"), wav)
                .await
                .unwrap();
        });

        let result =
            wait_and_validate_wav(tmp.path(), "moca_take1", started_at, Duration::from_secs(5))
                .await
                .unwrap();
        assert_eq!(result.filename, "moca_take1.wav", "filename should match");
        assert_eq!(
            result.download_path, "/exports/moca_take1.wav",
            "download_path should point to /exports"
        );
        assert_eq!(
            result.wav.sample_rate, 48_000,
            "sample rate should be 48kHz"
        );
    }

    #[test]
    fn remove_stale_wavs_only_deletes_matching_stem() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        std::fs::write(dir.join("song.wav"), b"old").unwrap();
        std::fs::write(dir.join("song_MixDown.wav"), b"old").unwrap();
        std::fs::write(dir.join("song.svp"), b"keep").unwrap();
        std::fs::write(dir.join("song2_MixDown.wav"), b"keep").unwrap();

        remove_stale_wavs(dir, "song").unwrap();

        assert!(
            !dir.join("song.wav").exists(),
            "exact stem wav should be removed"
        );
        assert!(
            !dir.join("song_MixDown.wav").exists(),
            "prefixed stem wav should be removed"
        );
        assert!(
            dir.join("song.svp").exists(),
            "svp project file must not be removed"
        );
        assert!(
            dir.join("song2_MixDown.wav").exists(),
            "other stem wav must not be removed"
        );
        assert!(
            !matches_export_stem("song2_MixDown.wav", "song"),
            "find_rendered_wav stem matcher must not collide with song2"
        );
    }
}
