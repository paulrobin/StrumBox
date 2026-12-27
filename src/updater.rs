//! Lightweight, pure-Windows in-app release checker & self-updater for StrumBox.
//!
//! - On boot-up, checks `https://api.github.com/repos/paulrobin/StrumBox/releases/latest`
//!   in a background thread (never blocks startup or audio).
//! - When the user clicks **Upgrade**, downloads the matching Windows release asset
//!   directly and performs an in-place upgrade (either running `StrumBox-Setup.exe`
//!   silently for installed copies, or atomically swapping & relaunching `strumbox.exe`
//!   for portable copies) — never opens a browser link.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

use serde::Deserialize;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API_URL: &str = "https://api.github.com/repos/paulrobin/StrumBox/releases/latest";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateKind {
    /// Installed via Inno Setup (`unins000.exe` detected next to `strumbox.exe`).
    Installer,
    /// Running as a standalone portable `strumbox.exe`.
    PortableExe,
}

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub download_url: String,
    pub kind: UpdateKind,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

/// Remove any leftover `.old` executable from a previous portable self-update.
pub fn cleanup_old_executable() {
    if let Ok(exe) = std::env::current_exe() {
        let old = old_exe_path(&exe);
        if old.exists() {
            let _ = fs::remove_file(old);
        }
    }
}

fn old_exe_path(exe: &Path) -> PathBuf {
    let mut os = exe.as_os_str().to_os_string();
    os.push(".old");
    PathBuf::from(os)
}

/// Detect whether this copy of StrumBox was installed with Inno Setup.
fn is_inno_installed() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("unins000.exe").is_file()))
        .unwrap_or(false)
}

/// Parse a `"v0.2.1"` or `"0.2.1"` version string into `(major, minor, patch)`.
pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let main_part = clean.split(['-', '+']).next()?;
    let mut parts = main_part.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

/// Returns `true` if `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

/// Parse a GitHub `releases/latest` JSON payload and select the right Windows asset.
pub fn parse_release_update(
    json: &str,
    current_version: &str,
    installed: bool,
) -> Option<UpdateInfo> {
    let release: GithubRelease = serde_json::from_str(json).ok()?;
    if !is_newer_version(current_version, &release.tag_name) {
        return None;
    }

    let installer_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("StrumBox-Setup.exe"));
    let portable_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("strumbox.exe"));

    let (asset, kind) = if installed {
        if let Some(a) = installer_asset {
            (a, UpdateKind::Installer)
        } else if let Some(a) = portable_asset {
            (a, UpdateKind::PortableExe)
        } else {
            return None;
        }
    } else if let Some(a) = portable_asset {
        (a, UpdateKind::PortableExe)
    } else if let Some(a) = installer_asset {
        (a, UpdateKind::Installer)
    } else {
        return None;
    };

    let clean_ver = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();

    Some(UpdateInfo {
        version: clean_ver,
        download_url: asset.browser_download_url.clone(),
        kind,
    })
}

fn curl_command() -> Command {
    let mut cmd = Command::new("curl.exe");
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Spawn a non-blocking boot-up check for a newer GitHub Release.
pub fn spawn_update_check() -> Receiver<Option<UpdateInfo>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let installed = is_inno_installed();
        let ua = format!("StrumBox/{CURRENT_VERSION}");
        let output = curl_command()
            .args([
                "-fsSL",
                "--max-time",
                "8",
                "-H",
                &format!("User-Agent: {ua}"),
                "-H",
                "Accept: application/vnd.github+json",
                RELEASES_API_URL,
            ])
            .output();

        let info = match output {
            Ok(out) if out.status.success() => {
                let body = String::from_utf8_lossy(&out.stdout);
                parse_release_update(&body, CURRENT_VERSION, installed)
            }
            _ => None,
        };
        let _ = tx.send(info);
    });
    rx
}

/// Spawn a background download + in-place upgrade.
/// Sends `Ok(())` when the new version has been launched and the current app should close.
pub fn spawn_perform_upgrade(info: UpdateInfo) -> Receiver<Result<(), String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let res = download_and_apply(&info);
        let _ = tx.send(res);
    });
    rx
}

fn download_to_file(url: &str, dest: &Path) -> Result<(), String> {
    let ua = format!("StrumBox/{CURRENT_VERSION}");
    let out = curl_command()
        .args([
            "-fsSL",
            "--max-time",
            "180",
            "-H",
            &format!("User-Agent: {ua}"),
            "-o",
            &dest.to_string_lossy(),
            url,
        ])
        .output()
        .map_err(|e| format!("Could not run Windows curl to download update: {e}"))?;

    if !out.status.success() {
        let _ = fs::remove_file(dest);
        return Err(format!(
            "Download failed (HTTP/curl error {}). Check your internet connection.",
            out.status.code().unwrap_or(-1)
        ));
    }

    // Verify we got a valid Windows PE executable ("MZ" header, > 100 KB)
    let meta = fs::metadata(dest).map_err(|e| format!("Downloaded file missing: {e}"))?;
    if meta.len() < 100_000 {
        let _ = fs::remove_file(dest);
        return Err("Downloaded update file looks incomplete.".into());
    }
    let header = fs::read(dest)
        .map_err(|e| format!("Could not verify downloaded file: {e}"))?;
    if header.len() < 2 || &header[..2] != b"MZ" {
        let _ = fs::remove_file(dest);
        return Err("Downloaded update is not a valid Windows executable.".into());
    }
    Ok(())
}

fn download_and_apply(info: &UpdateInfo) -> Result<(), String> {
    match info.kind {
        UpdateKind::Installer => {
            let installer_path =
                std::env::temp_dir().join(format!("StrumBox-Setup-v{}.exe", info.version));
            download_to_file(&info.download_url, &installer_path)?;

            // Launch Inno Setup silently to upgrade in-place and relaunch StrumBox
            Command::new(&installer_path)
                .args(["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPPLICATIONS"])
                .spawn()
                .map_err(|e| format!("Could not launch updater installer: {e}"))?;
            Ok(())
        }
        UpdateKind::PortableExe => {
            let current_exe = std::env::current_exe()
                .map_err(|e| format!("Could not locate current strumbox.exe: {e}"))?;
            let exe_dir = current_exe
                .parent()
                .ok_or_else(|| "Could not determine application folder.".to_string())?;

            let staged = exe_dir.join(format!("strumbox-v{}.new.exe", info.version));
            download_to_file(&info.download_url, &staged)?;

            let backup = old_exe_path(&current_exe);
            if backup.exists() {
                let _ = fs::remove_file(&backup);
            }

            // Windows allows renaming a running .exe; swap new binary into place atomically.
            fs::rename(&current_exe, &backup)
                .map_err(|e| format!("Could not prepare executable for update: {e}"))?;

            if let Err(e) = fs::rename(&staged, &current_exe) {
                // Roll back cleanly so the app is never left broken
                let _ = fs::rename(&backup, &current_exe);
                let _ = fs::remove_file(&staged);
                return Err(format!("Could not install updated executable: {e}"));
            }

            // Launch the newly updated StrumBox
            if let Err(e) = Command::new(&current_exe).spawn() {
                return Err(format!(
                    "Updated successfully, but could not auto-restart ({e}) — reopen StrumBox!"
                ));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_ordering() {
        assert_eq!(parse_semver("v0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_semver("0.3.1"), Some((0, 3, 1)));
        assert!(is_newer_version("0.2.0", "v0.2.1"));
        assert!(is_newer_version("0.2.0", "v0.3.0"));
        assert!(is_newer_version("0.2.0", "v1.0.0"));
        assert!(!is_newer_version("0.2.0", "v0.2.0"));
        assert!(!is_newer_version("0.3.0", "v0.2.9"));
    }

    #[test]
    fn parses_github_release_and_picks_matching_asset() {
        let json = r#"{
            "tag_name": "v0.3.0",
            "assets": [
                {
                    "name": "StrumBox-Setup.exe",
                    "browser_download_url": "https://example.com/StrumBox-Setup.exe"
                },
                {
                    "name": "strumbox.exe",
                    "browser_download_url": "https://example.com/strumbox.exe"
                }
            ]
        }"#;

        let installed = parse_release_update(json, "0.2.0", true).expect("should find update");
        assert_eq!(installed.version, "0.3.0");
        assert_eq!(installed.kind, UpdateKind::Installer);
        assert!(installed.download_url.ends_with("StrumBox-Setup.exe"));

        let portable = parse_release_update(json, "0.2.0", false).expect("should find update");
        assert_eq!(portable.version, "0.3.0");
        assert_eq!(portable.kind, UpdateKind::PortableExe);
        assert!(portable.download_url.ends_with("strumbox.exe"));

        assert!(parse_release_update(json, "0.3.0", false).is_none());
    }
}
