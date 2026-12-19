//! Release checks against the public GitHub repository. Downloads happen on a
//! worker thread; callers only install a tested binary after the user asks.
use serde_json::Value;
use std::path::{Path, PathBuf};

const REPO: &str = "p0lymatic/Caduceus";
const BINARY_ASSET: &str = "caduceus-linux-x86_64";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub tag: String,
    pub page: String,
    pub notes: String,
    pub binary: Option<String>,
}

#[derive(Debug, PartialEq)]
struct Semver {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<String>,
}

fn semver(value: &str) -> Option<Semver> {
    let value = value.trim().trim_start_matches('v');
    let (core, pre) = match value.split_once('-') {
        Some((core, pre)) => (core, Some(pre.to_string())),
        None => (value, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Semver {
        major,
        minor,
        patch,
        pre,
    })
}

fn newer(candidate: &str, current: &str) -> bool {
    let (Some(a), Some(b)) = (semver(candidate), semver(current)) else {
        return false;
    };
    (a.major, a.minor, a.patch) > (b.major, b.minor, b.patch)
        || ((a.major, a.minor, a.patch) == (b.major, b.minor, b.patch)
            && a.pre.is_none()
            && b.pre.is_some())
}

fn parse_release(row: &Value) -> Option<Release> {
    let tag = row.get("tag_name")?.as_str()?.to_string();
    let version = tag.trim_start_matches('v').to_string();
    let page = row.get("html_url")?.as_str()?.to_string();
    let notes = row
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let binary = row
        .get("assets")
        .and_then(Value::as_array)
        .and_then(|assets| {
            assets.iter().find_map(|asset| {
                let name = asset.get("name")?.as_str()?;
                (name == BINARY_ASSET).then(|| asset.get("browser_download_url")?.as_str())
            })
        })
        .flatten()
        .map(str::to_string);
    Some(Release {
        version,
        tag,
        page,
        notes,
        binary,
    })
}

/// Returns the newest published release if it is newer than `current`.
pub fn check(current: &str) -> Result<Option<Release>, String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(format!("Caduceus/{}", crate::version::VERSION))
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|e| e.to_string())?;
    check_pages(current, |page| {
        let response = client
            .get(format!(
                "https://api.github.com/repos/{REPO}/releases?per_page={PAGE_SIZE}&page={page}"
            ))
            .header("Accept", "application/vnd.github+json")
            .send()
            .map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!("GitHub returned {}", response.status()));
        }
        response.json().map_err(|e| e.to_string())
    })
}

const PAGE_SIZE: usize = 100;

fn check_pages(
    current: &str,
    mut fetch: impl FnMut(usize) -> Result<Vec<Value>, String>,
) -> Result<Option<Release>, String> {
    // One release per commit can fill entire pages. Avoid downloading an
    // unbounded history on every startup if no version has been published.
    for page in 1..=10 {
        let rows = fetch(page)?;
        let mut best: Option<Release> = None;
        for row in &rows {
            if row["draft"] == true || row["tag_name"].as_str().and_then(semver).is_none() {
                continue;
            }
            let Some(release) = parse_release(row) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|b| newer(&release.version, &b.version))
            {
                best = Some(release);
            }
        }
        if best.is_some() || rows.len() < PAGE_SIZE {
            return Ok(best.filter(|r| newer(&r.version, current)));
        }
    }
    Ok(None)
}

/// A release binary can only replace a user-owned installation. Packages
/// installed by the system keep using their package manager.
pub fn installable() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if std::env::var_os("APPIMAGE").is_some() {
        return None;
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    if !exe.starts_with(&home) {
        return None;
    }
    let parent = exe.parent()?;
    let writable = std::fs::metadata(parent)
        .map(|m| !m.permissions().readonly())
        .unwrap_or(false);
    writable.then_some(exe)
}

/// Downloads next to the installed binary, then swaps it on the caller's
/// thread so a running executable is never truncated in place.
pub fn download(url: &str, destination: &Path) -> Result<PathBuf, String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(format!("Caduceus/{}", crate::version::VERSION))
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client.get(url).send().map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("Download failed ({})", response.status()));
    }
    let bytes = response.bytes().map_err(|e| e.to_string())?;
    if bytes.len() < 1_000_000 {
        return Err("Downloaded file is too small to be Caduceus".into());
    }
    let staged = destination.with_extension("update");
    std::fs::write(&staged, &bytes).map_err(|e| e.to_string())?;
    let mut permissions = std::fs::metadata(&staged)
        .map_err(|e| e.to_string())?
        .permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o755);
    }
    std::fs::set_permissions(&staged, permissions).map_err(|e| e.to_string())?;
    Ok(staged)
}

pub fn swap(staged: &Path, destination: &Path) -> Result<(), String> {
    std::fs::rename(staged, destination).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_orders_prereleases_before_final_releases() {
        assert!(newer("1.0.0", "0.1.0"));
        assert!(newer("1.0.1", "1.0.0"));
        assert!(newer("1.0.0", "1.0.0-beta.2"));
        assert!(!newer("1.0.0-beta.2", "1.0.0"));
        assert!(!newer("0.9.9", "1.0.0"));
        assert!(!newer("garbage", "1.0.0"));
    }

    #[test]
    fn snapshot_pages_cannot_hide_a_versioned_update() {
        let fetch = |page| match page {
            1 => Ok(vec![
                serde_json::json!({
                    "tag_name": "caduceus-bleeding-edge-123abcd", "html_url": "snapshot"
                });
                PAGE_SIZE
            ]),
            2 => Ok(vec![
                serde_json::json!({"tag_name": "v3.0.0", "html_url": "draft", "draft": true}),
                serde_json::json!({"tag_name": "caduceus-beta-123abcd", "html_url": "manual"}),
                serde_json::json!({"tag_name": "v1.0.2", "html_url": "update"}),
            ]),
            _ => panic!("unexpected extra page"),
        };
        assert_eq!(check_pages("1.0.1", fetch).unwrap().unwrap().page, "update");
        assert!(check_pages("1.0.2", fetch).unwrap().is_none());
    }

    #[test]
    fn release_parsing_keeps_the_page_and_binary() {
        let row = serde_json::json!({
            "tag_name": "v1.2.3",
            "html_url": "https://example.test/release",
            "body": "notes",
            "assets": [{
                "name": BINARY_ASSET,
                "browser_download_url": "https://example.test/caduceus"
            }]
        });
        let release = parse_release(&row).expect("release");
        assert_eq!(release.version, "1.2.3");
        assert_eq!(
            release.binary.as_deref(),
            Some("https://example.test/caduceus")
        );
    }
}
