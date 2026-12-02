use std::process::Command;

use semver::Version;
use serde::Deserialize;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/SkyExit/TI-ReSpire/releases";
const API: &str = "https://api.github.com/repos/SkyExit/TI-ReSpire/releases?per_page=100";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
}

pub fn check() -> Option<String> {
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
        .ok()?;
    if !response.status.success() {
        return None;
    }
    newer_release(&response.stdout)
}

fn newer_release(response: &[u8]) -> Option<String> {
    let current = Version::parse(&VERSION.to_ascii_lowercase()).ok()?;
    serde_json::from_slice::<Vec<Release>>(response)
        .ok()?
        .into_iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let tag = release.tag_name.to_ascii_lowercase();
            let version = Version::parse(tag.strip_prefix('v').unwrap_or(&tag)).ok()?;
            (version.cmp_precedence(&current).is_gt()).then_some((version, release.tag_name))
        })
        .max_by(|(a, _), (b, _)| a.cmp_precedence(b))
        .map(|(_, tag)| tag)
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
    fn only_a_newer_published_release_triggers_the_notice() {
        let current = Version::parse(&VERSION.to_ascii_lowercase()).unwrap();
        let stable = format!("{}.{}.{}", current.major, current.minor, current.patch);
        let next_beta = format!(
            "v{}.{}.{}-BETA",
            current.major,
            current.minor,
            current.patch + 1
        );
        let older = serde_json::json!([
            { "tag_name": format!("v{VERSION}"), "draft": false },
            { "tag_name": "nightly", "draft": false },
            { "tag_name": &next_beta, "draft": true },
        ]);
        assert_eq!(newer_release(older.to_string().as_bytes()), None);
        let releases = serde_json::json!([
            { "tag_name": &stable, "draft": false },
            { "tag_name": &next_beta, "draft": false },
        ]);
        assert_eq!(
            newer_release(releases.to_string().as_bytes()),
            Some(next_beta)
        );
    }
}
