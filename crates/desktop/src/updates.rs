use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use semver::Version;
use serde::Deserialize;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/SkyExit/TI-ReSpire/releases";
const API: &str = "https://api.github.com/repos/SkyExit/TI-ReSpire/releases?per_page=100";
const DOWNLOAD_PREFIX: &str = "https://github.com/SkyExit/TI-ReSpire/releases/download/";
const MAX_PACKAGE_BYTES: &str = "268435456"; // 256 MiB

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub version: String,
    pub asset_name: String,
    pub download_url: String,
    pub size: u64,
    pub notes: String,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    draft: bool,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckError {
    UnsupportedPlatform,
    Unavailable,
}

pub fn check() -> std::result::Result<Option<Release>, CheckError> {
    let suffix = platform_asset_suffix().ok_or(CheckError::UnsupportedPlatform)?;
    let response = command(if cfg!(windows) { "curl.exe" } else { "curl" })
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--connect-timeout",
            "4",
            "--max-time",
            "8",
            "--max-filesize",
            "8000000",
            "--header",
            "Accept: application/vnd.github+json",
            "--user-agent",
            concat!("TI-ReSpire/", env!("CARGO_PKG_VERSION")),
            API,
        ])
        .output()
        .map_err(|_| CheckError::Unavailable)?;
    if !response.status.success() {
        return Err(CheckError::Unavailable);
    }
    let releases = serde_json::from_slice(&response.stdout).map_err(|_| CheckError::Unavailable)?;
    Ok(newer_release_for_suffix(releases, suffix))
}

fn newer_release_for_suffix(releases: Vec<ApiRelease>, suffix: &str) -> Option<Release> {
    let current = Version::parse(&VERSION.to_ascii_lowercase()).ok()?;
    releases
        .into_iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let tag = release.tag_name.to_ascii_lowercase();
            let parsed = Version::parse(tag.strip_prefix('v').unwrap_or(&tag)).ok()?;
            if !parsed.cmp_precedence(&current).is_gt() {
                return None;
            }
            let asset = release.assets.into_iter().find(|asset| {
                asset.name.ends_with(suffix)
                    && asset.browser_download_url.starts_with(DOWNLOAD_PREFIX)
            })?;
            let notes = release
                .body
                .unwrap_or_default()
                .trim()
                .chars()
                .take(480)
                .collect();
            Some((
                parsed.clone(),
                Release {
                    tag: release.tag_name,
                    version: parsed.to_string(),
                    asset_name: asset.name,
                    download_url: asset.browser_download_url,
                    size: asset.size,
                    notes,
                },
            ))
        })
        .max_by(|(a, _), (b, _)| a.cmp_precedence(b))
        .map(|(_, release)| release)
}

pub fn platform_asset_suffix() -> Option<&'static str> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("-windows-x64.msi")
    } else if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
        Some("-windows-arm64.msi")
    } else if cfg!(target_os = "macos") {
        Some("-macos-universal.dmg")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        linux_asset_suffix()
    } else {
        None
    }
}

fn linux_asset_suffix() -> Option<&'static str> {
    let os_release = fs::read_to_string("/etc/os-release").unwrap_or_default().to_ascii_lowercase();
    let has = |cmd: &str| {
        Command::new("sh")
            .args(["-c", &format!("command -v {cmd} >/dev/null 2>&1")])
            .status()
            .is_ok_and(|s| s.success())
    };
    if os_release.contains("arch") || os_release.contains("cachyos") || (!has("dpkg") && !has("dnf") && has("pacman")) {
        Some("-arch-x86_64.pkg.tar.zst")
    } else if os_release.contains("fedora") || os_release.contains("rhel") || has("dnf") {
        Some("-fedora-x86_64.rpm")
    } else if os_release.contains("ubuntu") || os_release.contains("debian") || has("dpkg") {
        Some("-ubuntu-amd64.deb")
    } else {
        None
    }
}

pub fn download(release: &Release) -> Result<PathBuf> {
    if !release.download_url.starts_with(DOWNLOAD_PREFIX) {
        bail!("Unerwartete Download-URL für das Update");
    }
    let file_name = ti_library::component(&release.asset_name)
        .context("Ungültiger Dateiname des Update-Pakets")?;
    let update_root = update_root();
    fs::create_dir_all(&update_root)?;
    let dir = tempfile::Builder::new()
        .prefix("update-")
        .tempdir_in(update_root)?;
    let target = dir.path().join(file_name);

    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let output = command(curl)
        .args([
            "--disable",
            "--location",
            "--fail",
            "--silent",
            "--show-error",
            "--connect-timeout",
            "10",
            "--max-time",
            "300",
            "--max-filesize",
            MAX_PACKAGE_BYTES,
            "--user-agent",
            concat!("TI-ReSpire/", env!("CARGO_PKG_VERSION")),
            "--output",
        ])
        .arg(&target)
        .arg(&release.download_url)
        .output()
        .context("Download konnte nicht gestartet werden")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if stderr.is_empty() {
            bail!("Download fehlgeschlagen ({})", output.status);
        }
        bail!("Download fehlgeschlagen: {stderr}");
    }
    let len = fs::metadata(&target)?.len();
    if len == 0 || (release.size > 0 && len != release.size) {
        bail!("Heruntergeladenes Update-Paket ist unvollständig");
    }
    let _ = dir.keep();
    Ok(target)
}

fn update_root() -> PathBuf {
    std::env::temp_dir().join("ti-respire-update")
}

pub fn clear_stale_downloads() -> std::io::Result<()> {
    clear_stale_downloads_in(&update_root(), SystemTime::now())
}

fn clear_stale_downloads_in(root: &Path, now: SystemTime) -> std::io::Result<()> {
    let entries = match fs::symlink_metadata(root) {
        Ok(metadata) if metadata.is_dir() => fs::read_dir(root)?,
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with("update-") && entry.file_type()?.is_dir()
        {
            let modified = entry.metadata()?.modified()?;
            // A live download or an installer waiting for confirmation may still need the package.
            if now
                .duration_since(modified)
                .is_ok_and(|age| age >= Duration::from_secs(86_400))
                && let Err(error) = fs::remove_dir_all(entry.path())
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(error);
            }
        }
    }
    Ok(())
}

pub fn install_and_restart(package: &Path) -> Result<()> {
    let current_exe = std::env::current_exe().context("Programmpfad unbekannt")?;
    let pid = std::process::id();
    let dir = package
        .parent()
        .context("Temporärer Update-Ordner fehlt")?;

    #[cfg(windows)]
    {
        let script = dir.join("apply-update.ps1");
        fs::write(&script, concat!("\u{feff}", include_str!("updates/windows.ps1")))?;
        windows_update_command(&script)
            .arg(pid.to_string())
            .arg(package)
            .arg(&current_exe)
            .spawn()
            .context("Windows-Installer konnte nicht gestartet werden")?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("apply-update.sh");
        let sh = r#"#!/bin/sh
OLD_PID="$1"
DMG="$2"
FALLBACK="$3"
while kill -0 "$OLD_PID" 2>/dev/null; do sleep 0.2; done
MNT=$(mktemp -d /tmp/ti-respire-dmg.XXXXXX)
if hdiutil attach -nobrowse -quiet -mountpoint "$MNT" "$DMG"; then
    if [ -d "$MNT/TI-ReSpire.app" ]; then
        rm -rf /Applications/TI-ReSpire.app
        ditto "$MNT/TI-ReSpire.app" /Applications/TI-ReSpire.app
    fi
    hdiutil detach -quiet "$MNT" || true
fi
rmdir "$MNT" 2>/dev/null || true
if [ -d /Applications/TI-ReSpire.app ]; then
    open -a /Applications/TI-ReSpire.app
else
    "$FALLBACK" >/dev/null 2>&1 &
fi
rm -f "$DMG" "$0"
rmdir "$(dirname "$DMG")" 2>/dev/null || true
"#;
        fs::write(&script, sh)?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700))?;
        Command::new("/bin/sh")
            .arg(&script)
            .arg(pid.to_string())
            .arg(package)
            .arg(&current_exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("macOS-Updater konnte nicht gestartet werden")?;
        return Ok(());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("apply-update.sh");
        let sh = r#"#!/bin/sh
OLD_PID="$1"
PKG="$2"
FALLBACK="$3"
while kill -0 "$OLD_PID" 2>/dev/null; do sleep 0.2; done
case "$PKG" in
    *.deb) pkexec apt-get install -y "$PKG" ;;
    *.rpm) pkexec dnf install -y "$PKG" ;;
    *.pkg.tar.zst) pkexec pacman -U --noconfirm "$PKG" ;;
esac
if [ -x /usr/bin/ti-respire ]; then
    nohup /usr/bin/ti-respire >/dev/null 2>&1 &
else
    nohup "$FALLBACK" >/dev/null 2>&1 &
fi
rm -f "$PKG" "$0"
rmdir "$(dirname "$PKG")" 2>/dev/null || true
"#;
        fs::write(&script, sh)?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700))?;
        Command::new("/bin/sh")
            .arg(&script)
            .arg(pid.to_string())
            .arg(package)
            .arg(&current_exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Linux-Updater konnte nicht gestartet werden")?;
        return Ok(());
    }

    #[allow(unreachable_code)]
    {
        let _ = (dir, pid, current_exe);
        bail!("Automatische Installation wird auf dieser Plattform nicht unterstützt");
    }
}

pub fn open_releases() {
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("rundll32.exe", &["url.dll,FileProtocolHandler", RELEASES])
    } else if cfg!(target_os = "macos") {
        ("open", &[RELEASES])
    } else {
        ("xdg-open", &[RELEASES])
    };
    let _ = command(program).args(args).status();
}

#[cfg(windows)]
fn windows_update_command(script: &Path) -> Command {
    // Windows PowerShell may exit without running -File with DETACHED_PROCESS.
    let mut helper = command("powershell.exe");
    helper
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    helper
}

fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_preserves_recent_and_unrelated_temporary_files() {
        let root = tempfile::tempdir().unwrap();
        let download = root.path().join("update-download");
        let unrelated = root.path().join("another-app");
        for path in [&download, &unrelated] {
            fs::create_dir(path).unwrap();
            fs::write(path.join("payload"), "test").unwrap();
        }
        let now = SystemTime::now();
        clear_stale_downloads_in(root.path(), now).unwrap();
        assert!(download.join("payload").exists());
        clear_stale_downloads_in(root.path(), now + Duration::from_secs(90_000)).unwrap();
        assert!(!download.exists());
        assert!(unrelated.join("payload").exists());
    }

    #[cfg(windows)]
    #[test]
    fn windows_update_process_runs_its_script() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("apply update.ps1");
        fs::write(
            &script,
            "Set-Content -LiteralPath (Join-Path $PSScriptRoot 'started.txt') -Value 'started'",
        )
        .unwrap();

        assert!(windows_update_command(&script).status().unwrap().success());
        let marker = fs::read_to_string(dir.path().join("started.txt")).unwrap();
        assert_eq!(marker.trim(), "started");
    }

    #[test]
    fn only_a_newer_published_release_with_matching_asset_triggers_notice() {
        let current = Version::parse(&VERSION.to_ascii_lowercase()).unwrap();
        let stable = format!("{}.{}.{}", current.major, current.minor, current.patch);
        let next_beta = format!(
            "v{}.{}.{}-BETA",
            current.major,
            current.minor,
            current.patch + 1
        );
        let suffix = "-windows-x64.msi";
        let valid_url = format!("{DOWNLOAD_PREFIX}{next_beta}/TI-ReSpire-test{suffix}");
        let older = serde_json::json!([
            {
                "tag_name": format!("v{VERSION}"),
                "draft": false,
                "assets": [{ "name": format!("TI-ReSpire{suffix}"), "browser_download_url": &valid_url, "size": 100 }]
            },
            {
                "tag_name": "nightly",
                "draft": false,
                "assets": [{ "name": format!("TI-ReSpire{suffix}"), "browser_download_url": &valid_url, "size": 100 }]
            },
            {
                "tag_name": &next_beta,
                "draft": true,
                "assets": [{ "name": format!("TI-ReSpire{suffix}"), "browser_download_url": &valid_url, "size": 100 }]
            },
            {
                "tag_name": &next_beta,
                "draft": false,
                "assets": [{ "name": "TI-ReSpire-other.deb", "browser_download_url": &valid_url, "size": 100 }]
            },
        ]);
        assert_eq!(
            newer_release_for_suffix(serde_json::from_value(older).unwrap(), suffix),
            None
        );

        let releases = serde_json::json!([
            {
                "tag_name": &stable,
                "draft": false,
                "assets": [{ "name": format!("TI-ReSpire{suffix}"), "browser_download_url": &valid_url, "size": 123 }]
            },
            {
                "tag_name": &next_beta,
                "draft": false,
                "body": "Neue Features",
                "assets": [
                    { "name": "TI-ReSpire-ubuntu-amd64.deb", "browser_download_url": "https://github.com/SkyExit/TI-ReSpire/releases/download/x/y.deb", "size": 50 },
                    { "name": format!("TI-ReSpire-x{suffix}"), "browser_download_url": &valid_url, "size": 456 }
                ]
            },
        ]);
        let found =
            newer_release_for_suffix(serde_json::from_value(releases).unwrap(), suffix).unwrap();
        assert_eq!(found.tag, next_beta);
        assert_eq!(found.asset_name, format!("TI-ReSpire-x{suffix}"));
        assert_eq!(found.download_url, valid_url);
        assert_eq!(found.size, 456);
        assert_eq!(found.notes, "Neue Features");
    }

    #[test]
    fn rejects_untrusted_download_origin() {
        let bad = Release {
            tag: "v9.9.9".into(),
            version: "9.9.9".into(),
            asset_name: "TI-ReSpire-9.9.9-windows-x64.msi".into(),
            download_url: "https://example.com/evil.msi".into(),
            size: 10,
            notes: String::new(),
        };
        assert!(download(&bad).is_err());
    }
}
