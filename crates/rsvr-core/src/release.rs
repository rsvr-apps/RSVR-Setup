//! GitHub release lists: which release is the newest, what to download
//! for it, and the allow-list that keeps every page and download inside
//! `rsvr-apps/<repo>`.

use crate::apps::OWNER;
use crate::version::Version;

/// `https://github.com/rsvr-apps/<repo>/releases`
pub fn releases_url(repo: &str) -> String {
    format!("https://github.com/{OWNER}/{repo}/releases")
}

/// The API path of a repository's release list.
pub fn api_path(repo: &str) -> String {
    format!("/repos/{OWNER}/{repo}/releases?per_page=20")
}

/// `repo`'s releases list or one of its release pages (the pages are
/// opened in the browser, so a URL from a response is never trusted
/// blindly).
pub fn is_release_page(repo: &str, u: &str) -> bool {
    let base = releases_url(repo);
    u == base || u.strip_prefix(&base).is_some_and(|r| r.starts_with('/'))
}

/// A release download of `repo` (and nothing else on github.com).
pub fn is_download(repo: &str, u: &str) -> bool {
    let base = format!("https://github.com/{OWNER}/{repo}/releases/download/");
    u.strip_prefix(&base)
        .is_some_and(|rest| !rest.is_empty() && !rest.contains("..") && !rest.contains('\\'))
}

/// What to download for a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Package {
    /// The zip: the exe plus the README and licences.
    Zip { url: String, sha_url: String },
    /// The bare exe (releases without a zip).
    Exe { url: String, sha_url: String },
}

impl Package {
    pub fn urls(&self) -> (&str, &str) {
        match self {
            Package::Zip { url, sha_url } | Package::Exe { url, sha_url } => (url, sha_url),
        }
    }
}

/// A published release.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// Tag as published, e.g. "v0.2.0-beta.10".
    pub tag: String,
    pub version: Version,
    /// Release page (always passes [`is_release_page`]).
    pub url: String,
    /// A tester (pre-release) build.
    pub prerelease: bool,
    /// Release notes (Markdown).
    pub notes: String,
    pub package: Package,
}

/// From a GitHub `/releases` response (JSON array), the newest release of
/// `repo` that has a downloadable package. Drafts are skipped;
/// pre-releases only when `prereleases` is on. Release pages that fail
/// [`is_release_page`] are rejected, and so are downloads that fail
/// [`is_download`] (a release with only such assets is skipped).
pub fn newest_from_json(repo: &str, json: &str, prereleases: bool) -> Option<Release> {
    let list: serde_json::Value = serde_json::from_str(json).ok()?;
    let text =
        |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let flag = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
    list.as_array()?
        .iter()
        .filter(|r| !flag(r, "draft") && (prereleases || !flag(r, "prerelease")))
        .filter_map(|r| {
            let url = text(r, "html_url").filter(|u| is_release_page(repo, u))?;
            let tag = text(r, "tag_name")?;
            let version = Version::parse(&tag)?;
            let assets = r.get("assets").and_then(|a| a.as_array())?;
            let asset = |suffix: &str| {
                assets.iter().find_map(|a| {
                    let name = text(a, "name")?;
                    let url = text(a, "browser_download_url")?;
                    (name.ends_with(suffix) && is_download(repo, &url)).then_some(url)
                })
            };
            let package = match (
                asset("-windows-x64.zip"),
                asset("-windows-x64.zip.sha256"),
                asset("-windows-x64.exe"),
                asset("-windows-x64.exe.sha256"),
            ) {
                (Some(url), Some(sha_url), _, _) => Package::Zip { url, sha_url },
                (_, _, Some(url), Some(sha_url)) => Package::Exe { url, sha_url },
                _ => return None,
            };
            Some(Release {
                tag,
                version,
                url,
                prerelease: flag(r, "prerelease"),
                notes: text(r, "body").unwrap_or_default(),
                package,
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

/// First 64-hex-digit token of a `sha256sum` / `certutil` style file.
pub fn parse_sha256(text: &str) -> Option<[u8; 32]> {
    let hex = text
        .split_whitespace()
        .find(|t| t.len() == 64 && t.chars().all(|c| c.is_ascii_hexdigit()))?;
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OVERLAY_JSON: &str = r#"[
      {"tag_name":"v0.2.0-beta.10","prerelease":true,"draft":false,"body":"notes 10",
       "html_url":"https://github.com/rsvr-apps/RSOverlay/releases/tag/v0.2.0-beta.10",
       "assets":[
        {"name":"RSOverlay-v0.2.0-beta.10-windows-x64.exe","browser_download_url":"https://github.com/rsvr-apps/RSOverlay/releases/download/v0.2.0-beta.10/RSOverlay-v0.2.0-beta.10-windows-x64.exe"},
        {"name":"RSOverlay-v0.2.0-beta.10-windows-x64.exe.sha256","browser_download_url":"https://github.com/rsvr-apps/RSOverlay/releases/download/v0.2.0-beta.10/RSOverlay-v0.2.0-beta.10-windows-x64.exe.sha256"},
        {"name":"RSOverlay-v0.2.0-beta.10-windows-x64.zip","browser_download_url":"https://github.com/rsvr-apps/RSOverlay/releases/download/v0.2.0-beta.10/RSOverlay-v0.2.0-beta.10-windows-x64.zip"},
        {"name":"RSOverlay-v0.2.0-beta.10-windows-x64.zip.sha256","browser_download_url":"https://github.com/rsvr-apps/RSOverlay/releases/download/v0.2.0-beta.10/RSOverlay-v0.2.0-beta.10-windows-x64.zip.sha256"}]},
      {"tag_name":"v0.2.0-beta.9","prerelease":true,"draft":false,"body":"",
       "html_url":"https://github.com/rsvr-apps/RSOverlay/releases/tag/v0.2.0-beta.9","assets":[]},
      {"tag_name":"v0.1.0","prerelease":false,"draft":false,"body":"stable",
       "html_url":"https://github.com/rsvr-apps/RSOverlay/releases/tag/v0.1.0",
       "assets":[
        {"name":"RSOverlay-v0.1.0-windows-x64.exe","browser_download_url":"https://github.com/rsvr-apps/RSOverlay/releases/download/v0.1.0/RSOverlay-v0.1.0-windows-x64.exe"},
        {"name":"RSOverlay-v0.1.0-windows-x64.exe.sha256","browser_download_url":"https://github.com/rsvr-apps/RSOverlay/releases/download/v0.1.0/RSOverlay-v0.1.0-windows-x64.exe.sha256"}]}
    ]"#;

    #[test]
    fn newest_prerelease_wins_with_test_builds_on_and_prefers_the_zip() {
        let r = newest_from_json("RSOverlay", OVERLAY_JSON, true).unwrap();
        assert_eq!(r.tag, "v0.2.0-beta.10");
        assert!(r.prerelease);
        assert_eq!(r.notes, "notes 10");
        assert!(
            matches!(&r.package, Package::Zip { url, .. } if url.ends_with("-windows-x64.zip"))
        );
    }

    #[test]
    fn stable_only_skips_test_builds_and_falls_back_to_the_bare_exe() {
        let r = newest_from_json("RSOverlay", OVERLAY_JSON, false).unwrap();
        assert_eq!(r.tag, "v0.1.0");
        assert!(matches!(r.package, Package::Exe { .. }));
    }

    #[test]
    fn drafts_and_releases_without_packages_are_ignored() {
        let j = r#"[
          {"tag_name":"v9.0.0","draft":true,"prerelease":false,
           "html_url":"https://github.com/rsvr-apps/RSOverlay/releases/tag/v9.0.0","assets":[]},
          {"tag_name":"v8.0.0","draft":false,"prerelease":false,
           "html_url":"https://github.com/rsvr-apps/RSOverlay/releases/tag/v8.0.0","assets":[]}]"#;
        assert_eq!(newest_from_json("RSOverlay", j, true), None);
        assert_eq!(newest_from_json("RSOverlay", "not json", true), None);
        assert_eq!(newest_from_json("RSOverlay", "{}", true), None);
    }

    #[test]
    fn a_checksum_without_its_file_is_not_a_package() {
        let j = r#"[{"tag_name":"v1.0.0","draft":false,"prerelease":false,
          "html_url":"https://github.com/rsvr-apps/RSOverlay/releases/tag/v1.0.0",
          "assets":[{"name":"x-windows-x64.zip","browser_download_url":"https://github.com/rsvr-apps/RSOverlay/releases/download/v1.0.0/x-windows-x64.zip"}]}]"#;
        assert_eq!(newest_from_json("RSOverlay", j, true), None);
    }

    #[test]
    fn foreign_owners_repos_and_hosts_are_rejected() {
        // The release page of another owner / repo.
        let j = OVERLAY_JSON.replace(
            "rsvr-apps/RSOverlay/releases/tag",
            "evil/RSOverlay/releases/tag",
        );
        assert_eq!(newest_from_json("RSOverlay", &j, true), None);
        let j = OVERLAY_JSON.replace(
            "rsvr-apps/RSOverlay/releases/tag",
            "rsvr-apps/Other/releases/tag",
        );
        assert_eq!(newest_from_json("RSOverlay", &j, true), None);
        // Downloads from elsewhere: nothing downloadable is left.
        let j = OVERLAY_JSON.replace(
            "https://github.com/rsvr-apps/",
            "https://example.com/rsvr-apps/",
        );
        assert_eq!(newest_from_json("RSOverlay", &j, true), None);
        // The same release served as another repo's.
        assert_eq!(newest_from_json("RSPlayspace", OVERLAY_JSON, true), None);
    }

    #[test]
    fn allow_list_is_exact() {
        let ok = "https://github.com/rsvr-apps/RSPlayspace/releases/download/v1/a.zip";
        assert!(is_download("RSPlayspace", ok));
        assert!(!is_download("RSOverlay", ok));
        assert!(!is_download(
            "RSPlayspace",
            "https://github.com/rsvr-apps/RSPlayspace/releases/download/"
        ));
        assert!(!is_download(
            "RSPlayspace",
            "https://github.com/rsvr-apps/RSPlayspace/releases/download/../../x"
        ));
        assert!(!is_download(
            "RSPlayspace",
            "http://github.com/rsvr-apps/RSPlayspace/releases/download/v1/a.zip"
        ));
        assert!(!is_download(
            "RSPlayspace",
            "https://github.com.evil.com/rsvr-apps/RSPlayspace/releases/download/v1/a.zip"
        ));
        assert!(is_release_page(
            "RSPlayspace",
            "https://github.com/rsvr-apps/RSPlayspace/releases"
        ));
        assert!(is_release_page(
            "RSPlayspace",
            "https://github.com/rsvr-apps/RSPlayspace/releases/tag/v1"
        ));
        assert!(!is_release_page(
            "RSPlayspace",
            "https://github.com/rsvr-apps/RSPlayspace/releasesx"
        ));
        assert!(!is_release_page(
            "RSPlayspace",
            "https://github.com/rsvr-apps/RSPlayspace-fork/releases"
        ));
    }

    #[test]
    fn checksum_files_parse() {
        let h = "8231b1e8871c05209503caac627878e2dd250d00b34b7093b31585ee14246d65";
        let got = parse_sha256(&format!("{h} *RSOverlay-x.zip\n")).unwrap();
        assert_eq!(got[0], 0x82);
        assert_eq!(got[31], 0x65);
        assert!(parse_sha256("nonsense").is_none());
        assert!(parse_sha256(&h[..63]).is_none());
        assert!(parse_sha256(&format!("{}zz", &h[..62])).is_none());
    }
}
