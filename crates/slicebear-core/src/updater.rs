//! Opt-in GitHub Releases update checker and in-place binary installer.
//!
//! Never runs on its own: callers invoke [`check_latest_release`] only when the user
//! clicks "Check for updates" or explicitly enables launch checks in `ui.toml`.

use std::path::{Path, PathBuf};
use std::process::Command;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO_SLUG: &str = "Aureustaur/SliceBear";
pub const REPO_URL: &str = "https://github.com/Aureustaur/SliceBear";
const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/Aureustaur/SliceBear/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub name: String,
    pub html_url: String,
    pub notes: String,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate {
        current: String,
        latest: String,
    },
    Available {
        current: String,
        release: ReleaseInfo,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallReport {
    pub version: String,
    pub install_dir: PathBuf,
    pub updated_binaries: Vec<String>,
}

/// Parse a semver string like `v1.17.0` or `1.17.0-rc.1` into `(major, minor, patch)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    Some((major, minor, patch))
}

/// True when `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

/// Platform token matching `.github/workflows/release.yml` archive names.
pub fn current_platform_token() -> &'static str {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x86_64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-aarch64"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "windows-x86_64"
    } else {
        "unknown"
    }
}

fn select_platform_asset(assets: &[serde_json::Value], platform: &str) -> Option<(String, String)> {
    if platform == "unknown" {
        return None;
    }
    let ext = if platform.starts_with("windows") {
        ".zip"
    } else {
        ".tar.gz"
    };
    for asset in assets {
        let name = asset.get("name").and_then(|v| v.as_str())?;
        let url = asset.get("browser_download_url").and_then(|v| v.as_str())?;
        if name.contains(platform) && name.ends_with(ext) {
            return Some((name.to_string(), url.to_string()));
        }
    }
    None
}

fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(60))
        .user_agent(&format!("SliceBear/{CURRENT_VERSION}"))
        .build()
}

/// Query GitHub Releases for the latest version of SliceBear.
pub fn check_latest_release() -> Result<UpdateCheck, String> {
    let response = http_agent()
        .get(LATEST_RELEASE_API)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|err| format!("GitHub check failed: {err}"))?;
    let body = response
        .into_string()
        .map_err(|err| format!("Could not read GitHub response: {err}"))?;
    parse_release_json(&body, CURRENT_VERSION, current_platform_token())
}

fn parse_release_json(
    body: &str,
    current_version: &str,
    platform: &str,
) -> Result<UpdateCheck, String> {
    let json: serde_json::Value =
        serde_json::from_str(body).map_err(|err| format!("Invalid GitHub JSON: {err}"))?;
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "GitHub release response is missing tag_name".to_string())?
        .to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let name = json
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&tag)
        .to_string();
    let html_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or(REPO_URL)
        .to_string();
    let notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let assets = json
        .get("assets")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let (asset_name, asset_url) = match select_platform_asset(assets, platform) {
        Some((n, u)) => (Some(n), Some(u)),
        None => (None, None),
    };

    if is_newer_version(current_version, &version) {
        Ok(UpdateCheck::Available {
            current: current_version.to_string(),
            release: ReleaseInfo {
                tag,
                version,
                name,
                html_url,
                notes,
                asset_name,
                asset_url,
            },
        })
    } else {
        Ok(UpdateCheck::UpToDate {
            current: current_version.to_string(),
            latest: version,
        })
    }
}

/// Download the matching release archive and atomically replace binaries next to `current_exe()`.
pub fn install_release(release: &ReleaseInfo) -> Result<InstallReport, String> {
    let url = release.asset_url.as_deref().ok_or_else(|| {
        format!(
            "No downloadable release archive found for {}",
            current_platform_token()
        )
    })?;
    let asset_name = release
        .asset_name
        .as_deref()
        .unwrap_or("slicebear-release.tar.gz");

    let current_exe =
        std::env::current_exe().map_err(|err| format!("Could not locate current binary: {err}"))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "Current binary has no parent directory".to_string())?
        .to_path_buf();

    let staging = std::env::temp_dir().join(format!(
        "slicebear-update-{}-{}",
        release.version,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)
        .map_err(|err| format!("Could not create temp directory: {err}"))?;

    let result = (|| -> Result<InstallReport, String> {
        let archive_path = staging.join(asset_name);
        let response = http_agent()
            .get(url)
            .call()
            .map_err(|err| format!("Download failed: {err}"))?;
        let mut reader = response.into_reader();
        let mut file = std::fs::File::create(&archive_path)
            .map_err(|err| format!("Could not create archive file: {err}"))?;
        std::io::copy(&mut reader, &mut file)
            .map_err(|err| format!("Could not write archive file: {err}"))?;
        drop(file);

        let extract_dir = staging.join("extracted");
        std::fs::create_dir_all(&extract_dir)
            .map_err(|err| format!("Could not create extract directory: {err}"))?;
        extract_archive(&archive_path, &extract_dir)?;

        let names: &[&str] = if cfg!(windows) {
            &["slicebear.exe", "slicebear-ui.exe", "slicebear-import.exe"]
        } else {
            &["slicebear", "slicebear-ui", "slicebear-import"]
        };

        let mut updated = Vec::new();
        for &bin_name in names {
            if let Some(src) = find_file_recursive(&extract_dir, bin_name) {
                let dest = install_dir.join(bin_name);
                replace_binary(&src, &dest)?;
                updated.push(bin_name.to_string());
            }
        }
        if updated.is_empty() {
            return Err("Downloaded archive contained no SliceBear binaries".to_string());
        }
        Ok(InstallReport {
            version: release.version.clone(),
            install_dir,
            updated_binaries: updated,
        })
    })();

    let _ = std::fs::remove_dir_all(&staging);
    result
}

fn extract_archive(archive: &Path, dest: &Path) -> Result<(), String> {
    let name = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if name.ends_with(".zip") {
        let file =
            std::fs::File::open(archive).map_err(|err| format!("Could not open zip: {err}"))?;
        let mut zip =
            zip::ZipArchive::new(file).map_err(|err| format!("Invalid zip archive: {err}"))?;
        for i in 0..zip.len() {
            let mut entry = zip
                .by_index(i)
                .map_err(|err| format!("Zip entry error: {err}"))?;
            let Some(enclosed) = entry.enclosed_name() else {
                continue;
            };
            let out_path = dest.join(enclosed);
            if entry.is_dir() {
                std::fs::create_dir_all(&out_path)
                    .map_err(|err| format!("Could not create dir: {err}"))?;
            } else {
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|err| format!("Could not create parent dir: {err}"))?;
                }
                let mut out = std::fs::File::create(&out_path)
                    .map_err(|err| format!("Could not extract file: {err}"))?;
                std::io::copy(&mut entry, &mut out)
                    .map_err(|err| format!("Could not write extracted file: {err}"))?;
            }
        }
        Ok(())
    } else {
        let status = Command::new("tar")
            .arg("-xzf")
            .arg(archive)
            .arg("-C")
            .arg(dest)
            .status()
            .map_err(|err| format!("Could not run tar: {err}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("tar extraction failed with status {status}"))
        }
    }
}

fn find_file_recursive(dir: &Path, target_name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file_recursive(&path, target_name) {
                return Some(found);
            }
        } else if path.file_name().and_then(|n| n.to_str()) == Some(target_name) {
            return Some(path);
        }
    }
    None
}

fn replace_binary(src: &Path, dest: &Path) -> Result<(), String> {
    let tmp = dest.with_extension("update-tmp");
    std::fs::copy(src, &tmp).map_err(|err| {
        format!(
            "Could not write {} (check write permissions on {}): {err}",
            tmp.display(),
            dest.parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .map_err(|err| format!("Could not set executable bit on {}: {err}", tmp.display()))?;
    }
    if let Err(err) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Could not replace {}: {err}", dest.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix() {
        assert!(is_newer_version("1.17.0", "v1.18.0"));
        assert!(is_newer_version("1.17.0", "1.17.1"));
        assert!(!is_newer_version("1.17.0", "v1.17.0"));
        assert!(!is_newer_version("1.17.0", "1.16.9"));
    }

    #[test]
    fn parses_release_and_picks_linux_asset() {
        let sample = r#"{
            "tag_name": "v1.18.0",
            "name": "SliceBear v1.18.0",
            "html_url": "https://github.com/Aureustaur/SliceBear/releases/tag/v1.18.0",
            "body": "Added About page and updater.",
            "assets": [
                {"name": "slicebear-v1.18.0-linux-x86_64.tar.gz", "browser_download_url": "https://example.invalid/linux.tar.gz"},
                {"name": "slicebear-v1.18.0-windows-x86_64.zip", "browser_download_url": "https://example.invalid/win.zip"}
            ]
        }"#;
        let check = parse_release_json(sample, "1.17.0", "linux-x86_64").unwrap();
        match check {
            UpdateCheck::Available { current, release } => {
                assert_eq!(current, "1.17.0");
                assert_eq!(release.version, "1.18.0");
                assert_eq!(
                    release.asset_name.as_deref(),
                    Some("slicebear-v1.18.0-linux-x86_64.tar.gz")
                );
            }
            other => panic!("expected Available, got {other:?}"),
        }
    }
}
