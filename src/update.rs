//! Checking GitHub for a newer Nightfall, and fetching it for the manage window.

use std::io;
use std::path::PathBuf;

use crate::json::{self, Value};

const LATEST: &str = "https://api.github.com/repos/quorraa/Nightfall/releases/latest";
/// Only ever download from this repository's own releases.
const DOWNLOADS: &str = "https://github.com/quorraa/Nightfall/releases/download/";

#[derive(Debug, PartialEq)]
pub struct Release {
    /// "2.4.1"
    pub version: String,
    exe_url: String,
    /// nightfall.exe's SHA-256 as GitHub reports it, lowercase hex.
    sha256: String,
}

#[cfg(test)]
pub fn release_for_test(version: &str) -> Release {
    Release { version: version.into(), exe_url: String::new(), sha256: String::new() }
}

/// The latest release on GitHub.
pub fn latest() -> io::Result<Release> {
    let headers = ["Accept: application/vnd.github+json".to_string(), "X-GitHub-Api-Version: 2022-11-28".to_string()];
    let reply = crate::net::request("GET", LATEST, &headers, &[])?;
    if reply.status != 200 {
        return Err(io::Error::other(format!("GitHub answered {}", reply.status)));
    }
    parse(&reply.text()).ok_or_else(|| io::Error::other("GitHub's latest release has no nightfall.exe to update to"))
}

fn parse(text: &str) -> Option<Release> {
    let text_of = |v: Option<&Value>| match v {
        Some(Value::Str(s)) => Some(s.clone()),
        _ => None,
    };
    let release = json::parse(text)?;
    let version = text_of(release.get("tag_name"))?.trim_start_matches('v').to_string();
    let Some(Value::Arr(assets)) = release.get("assets") else { return None };
    let exe = assets.iter().find(|a| text_of(a.get("name")).as_deref() == Some("nightfall.exe"))?;
    let exe_url = text_of(exe.get("browser_download_url")).filter(|u| u.starts_with(DOWNLOADS))?;
    let sha256 = text_of(exe.get("digest"))?.strip_prefix("sha256:")?.to_ascii_lowercase();
    (sha256.len() == 64).then_some(Release { version, exe_url, sha256 })
}

/// Is version `a` later than `b`? Compared number by number, so 2.10.0 is later than 2.9.3.
pub fn newer(a: &str, b: &str) -> bool {
    let numbers = |v: &str| v.split('.').map(|n| n.parse::<u32>()).collect::<Result<Vec<_>, _>>();
    match (numbers(a), numbers(b)) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    }
}

/// Download the release's nightfall.exe to %TEMP%\Nightfall-<version>, check it against the
/// SHA-256 GitHub gave, and return where it is.
pub fn download(release: &Release) -> io::Result<PathBuf> {
    let reply = crate::net::request("GET", &release.exe_url, &[], &[])?;
    if reply.status != 200 {
        return Err(io::Error::other(format!("GitHub answered {} for nightfall.exe", reply.status)));
    }
    let got: String = crate::cert::sha256(&reply.body)?.iter().map(|b| format!("{b:02x}")).collect();
    if got != release.sha256 || !reply.body.starts_with(b"MZ") {
        return Err(io::Error::other("The downloaded nightfall.exe isn't the one GitHub lists, so it wasn't opened."));
    }
    let dir = std::env::temp_dir().join(format!("Nightfall-{}", release.version));
    std::fs::create_dir_all(&dir)?;
    let exe = dir.join("nightfall.exe");
    std::fs::write(&exe, &reply.body)?;
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"tag_name": "v2.5.0", "assets": [
        {"name": "nightfall-extension.zip", "digest": "sha256:aa", "browser_download_url": "https://github.com/quorraa/Nightfall/releases/download/v2.5.0/nightfall-extension.zip"},
        {"name": "nightfall.exe", "digest": "sha256:5ABF1178898d9c8101a9837cad513a338acfbdd04a53061b3abc36f60347e88b",
         "browser_download_url": "https://github.com/quorraa/Nightfall/releases/download/v2.5.0/nightfall.exe"}]}"#;

    #[test]
    fn reads_the_version_and_the_exe() {
        assert_eq!(
            parse(SAMPLE),
            Some(Release {
                version: "2.5.0".into(),
                exe_url: "https://github.com/quorraa/Nightfall/releases/download/v2.5.0/nightfall.exe".into(),
                sha256: "5abf1178898d9c8101a9837cad513a338acfbdd04a53061b3abc36f60347e88b".into(),
            })
        );
    }

    #[test]
    fn refuses_an_exe_from_elsewhere_or_without_a_hash() {
        assert_eq!(parse(&SAMPLE.replace("github.com/quorraa/Nightfall/releases/download", "example.com/x")), None);
        assert_eq!(parse(&SAMPLE.replace("sha256:5ABF", "md5:5ABF")), None);
        assert_eq!(parse(r#"{"tag_name": "v2.5.0", "assets": []}"#), None);
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn compares_versions_number_by_number() {
        assert!(newer("2.4.2", "2.4.1"));
        assert!(newer("2.10.0", "2.9.3"));
        assert!(newer("3.0.0", "2.99.99"));
        assert!(!newer("2.4.1", "2.4.1"));
        assert!(!newer("2.4.0", "2.4.1"));
        assert!(!newer("2.5.0-beta", "2.4.1"));
    }

    /// Asks GitHub (reads only). `cargo test -- --ignored asks_github --nocapture`
    #[test]
    #[ignore]
    fn asks_github() {
        let r = latest().unwrap();
        println!("latest: {} ({})", r.version, r.exe_url);
        assert!(r.exe_url.starts_with(DOWNLOADS));
    }

    /// Downloads the latest nightfall.exe to %TEMP% and checks it (runs nothing).
    /// `cargo test -- --ignored downloads_the_latest --nocapture`
    #[test]
    #[ignore]
    fn downloads_the_latest() {
        let r = latest().unwrap();
        let exe = download(&r).unwrap();
        println!("{} ({} bytes)", exe.display(), std::fs::metadata(&exe).unwrap().len());
        let mut tampered = r;
        tampered.sha256 = "0".repeat(64);
        assert!(download(&tampered).is_err());
    }
}
