//! GitHub release lists: which release is the newest, what to download
//! for it, and the allow-list that keeps every page and download inside
//! `rsvr-apps/<repo>`.

use crate::apps::{Os, Platform, OWNER};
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
    /// The zip (Windows): the exe plus the README and licences.
    Zip { url: String, sha_url: String },
    /// The tarball (Linux): the program plus the README, licences and
    /// whatever libraries the app ships next to it.
    Tar { url: String, sha_url: String },
    /// The bare program (releases without an archive, and RSVR Setup's
    /// own updates).
    Exe { url: String, sha_url: String },
}

impl Package {
    pub fn urls(&self) -> (&str, &str) {
        match self {
            Package::Zip { url, sha_url }
            | Package::Tar { url, sha_url }
            | Package::Exe { url, sha_url } => (url, sha_url),
        }
    }
}

/// The asset-name suffixes of `p`'s archive and bare program (each has a
/// `.sha256` next to it): `-windows-x64.zip` / `-windows-x64.exe`,
/// `-linux-x64.tar.gz` / `-linux-x64`, `-linux-arm64.tar.gz` /
/// `-linux-arm64`.
pub fn asset_suffixes(p: Platform) -> (String, String) {
    let tag = p.tag();
    match p.os {
        Os::Windows => (format!("-{tag}.zip"), format!("-{tag}.exe")),
        Os::Linux => (format!("-{tag}.tar.gz"), format!("-{tag}")),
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
/// `repo` that has a downloadable package for `platform` (the archive, or
/// the bare program without one). A release without an asset for this OS
/// and CPU is skipped, so an app that has none for it yields `None` (and
/// isn't offered). Drafts are skipped; pre-releases only when
/// `prereleases` is on. Release pages that fail [`is_release_page`] are
/// rejected, and so are downloads that fail [`is_download`] (a release
/// with only such assets is skipped).
pub fn newest_from_json(
    repo: &str,
    json: &str,
    prereleases: bool,
    platform: Platform,
) -> Option<Release> {
    newest(repo, json, prereleases, platform, false)
}

/// Like [`newest_from_json`] but only the bare program counts, never an
/// archive: what a program replacing itself downloads.
pub fn newest_program_from_json(
    repo: &str,
    json: &str,
    prereleases: bool,
    platform: Platform,
) -> Option<Release> {
    newest(repo, json, prereleases, platform, true)
}

fn newest(
    repo: &str,
    json: &str,
    prereleases: bool,
    platform: Platform,
    bare_only: bool,
) -> Option<Release> {
    let (archive_suffix, bare_suffix) = asset_suffixes(platform);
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
            let archive = match (
                asset(&archive_suffix),
                asset(&format!("{archive_suffix}.sha256")),
            ) {
                (Some(url), Some(sha_url)) if !bare_only => Some(match platform.os {
                    Os::Windows => Package::Zip { url, sha_url },
                    Os::Linux => Package::Tar { url, sha_url },
                }),
                _ => None,
            };
            let bare = match (asset(&bare_suffix), asset(&format!("{bare_suffix}.sha256"))) {
                (Some(url), Some(sha_url)) => Some(Package::Exe { url, sha_url }),
                _ => None,
            };
            let package = archive.or(bare)?;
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

    const W: Platform = Platform::WINDOWS_X64;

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
        let r = newest_from_json("RSOverlay", OVERLAY_JSON, true, W).unwrap();
        assert_eq!(r.tag, "v0.2.0-beta.10");
        assert!(r.prerelease);
        assert_eq!(r.notes, "notes 10");
        assert!(
            matches!(&r.package, Package::Zip { url, .. } if url.ends_with("-windows-x64.zip"))
        );
    }

    #[test]
    fn stable_only_skips_test_builds_and_falls_back_to_the_bare_exe() {
        let r = newest_from_json("RSOverlay", OVERLAY_JSON, false, W).unwrap();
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
        assert_eq!(newest_from_json("RSOverlay", j, true, W), None);
        assert_eq!(newest_from_json("RSOverlay", "not json", true, W), None);
        assert_eq!(newest_from_json("RSOverlay", "{}", true, W), None);
    }

    #[test]
    fn a_checksum_without_its_file_is_not_a_package() {
        let j = r#"[{"tag_name":"v1.0.0","draft":false,"prerelease":false,
          "html_url":"https://github.com/rsvr-apps/RSOverlay/releases/tag/v1.0.0",
          "assets":[{"name":"x-windows-x64.zip","browser_download_url":"https://github.com/rsvr-apps/RSOverlay/releases/download/v1.0.0/x-windows-x64.zip"}]}]"#;
        assert_eq!(newest_from_json("RSOverlay", j, true, W), None);
    }

    #[test]
    fn foreign_owners_repos_and_hosts_are_rejected() {
        // The release page of another owner / repo.
        let j = OVERLAY_JSON.replace(
            "rsvr-apps/RSOverlay/releases/tag",
            "evil/RSOverlay/releases/tag",
        );
        assert_eq!(newest_from_json("RSOverlay", &j, true, W), None);
        let j = OVERLAY_JSON.replace(
            "rsvr-apps/RSOverlay/releases/tag",
            "rsvr-apps/Other/releases/tag",
        );
        assert_eq!(newest_from_json("RSOverlay", &j, true, W), None);
        // Downloads from elsewhere: nothing downloadable is left.
        let j = OVERLAY_JSON.replace(
            "https://github.com/rsvr-apps/",
            "https://example.com/rsvr-apps/",
        );
        assert_eq!(newest_from_json("RSOverlay", &j, true, W), None);
        // The same release served as another repo's.
        assert_eq!(newest_from_json("RSPlayspace", OVERLAY_JSON, true, W), None);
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

    // ── Linux assets ──────────────────────────────────────────────────

    /// A release list like RSPlayspace's: a Windows-only newest release
    /// (so an old one is the Linux answer), an x64-only one, and one with
    /// both CPUs.
    fn playspace_json() -> String {
        let dl = "https://github.com/rsvr-apps/RSPlayspace/releases/download";
        let release = |tag: &str, pre: bool, files: &[&str]| {
            let assets: Vec<String> = files
                .iter()
                .map(|f| {
                    format!(
                        r#"{{"name":"RSPlayspace-{tag}-{f}","browser_download_url":"{dl}/{tag}/RSPlayspace-{tag}-{f}"}}"#
                    )
                })
                .collect();
            format!(
                r#"{{"tag_name":"{tag}","prerelease":{pre},"draft":false,"body":"n {tag}",
                "html_url":"https://github.com/rsvr-apps/RSPlayspace/releases/tag/{tag}",
                "assets":[{}]}}"#,
                assets.join(",")
            )
        };
        let win = ["windows-x64.zip", "windows-x64.zip.sha256"];
        let x64 = [
            "linux-x64.tar.gz",
            "linux-x64.tar.gz.sha256",
            "linux-x64",
            "linux-x64.sha256",
        ];
        let arm = [
            "linux-arm64.tar.gz",
            "linux-arm64.tar.gz.sha256",
            "linux-arm64",
            "linux-arm64.sha256",
        ];
        let both: Vec<&str> = win.iter().chain(&x64).chain(&arm).copied().collect();
        let x64_only: Vec<&str> = win.iter().chain(&x64).copied().collect();
        format!(
            "[{},{},{}]",
            release("v0.3.0", false, &win),
            release("v0.2.0", false, &x64_only),
            release("v0.1.0", false, &both),
        )
    }

    #[test]
    fn asset_names_follow_the_platform() {
        assert_eq!(
            asset_suffixes(Platform::WINDOWS_X64),
            (
                "-windows-x64.zip".to_string(),
                "-windows-x64.exe".to_string()
            )
        );
        assert_eq!(
            asset_suffixes(Platform::LINUX_X64),
            ("-linux-x64.tar.gz".to_string(), "-linux-x64".to_string())
        );
        assert_eq!(
            asset_suffixes(Platform::LINUX_ARM64),
            (
                "-linux-arm64.tar.gz".to_string(),
                "-linux-arm64".to_string()
            )
        );
    }

    #[test]
    fn each_cpu_gets_the_newest_release_that_has_its_asset() {
        let j = playspace_json();
        let tag = |p| newest_from_json("RSPlayspace", &j, false, p).map(|r| r.tag);
        // Windows: the newest, whatever Linux has.
        assert_eq!(tag(Platform::WINDOWS_X64).as_deref(), Some("v0.3.0"));
        // x86-64 Linux: v0.3.0 has no Linux asset, v0.2.0 does.
        assert_eq!(tag(Platform::LINUX_X64).as_deref(), Some("v0.2.0"));
        // The Steam Frame: only v0.1.0 carries arm64.
        assert_eq!(tag(Platform::LINUX_ARM64).as_deref(), Some("v0.1.0"));
    }

    #[test]
    fn linux_prefers_the_tarball_and_falls_back_to_the_bare_program() {
        let j = playspace_json();
        let r = newest_from_json("RSPlayspace", &j, false, Platform::LINUX_ARM64).unwrap();
        let Package::Tar { url, sha_url } = &r.package else {
            panic!("{:?}", r.package);
        };
        assert!(url.ends_with("/RSPlayspace-v0.1.0-linux-arm64.tar.gz"));
        assert!(sha_url.ends_with("/RSPlayspace-v0.1.0-linux-arm64.tar.gz.sha256"));
        // Only the bare program on offer: that.
        let bare = j.replace("linux-arm64.tar.gz", "linux-arm64.nope");
        let r = newest_from_json("RSPlayspace", &bare, false, Platform::LINUX_ARM64).unwrap();
        let Package::Exe { url, sha_url } = &r.package else {
            panic!("{:?}", r.package);
        };
        assert!(url.ends_with("/RSPlayspace-v0.1.0-linux-arm64"));
        assert!(sha_url.ends_with("/RSPlayspace-v0.1.0-linux-arm64.sha256"));
        // A program updating itself never takes the archive.
        let r = newest_program_from_json("RSPlayspace", &j, false, Platform::LINUX_X64).unwrap();
        assert!(matches!(&r.package, Package::Exe { url, .. } if url.ends_with("-linux-x64")));
    }

    #[test]
    fn an_app_with_no_asset_for_the_system_is_not_offered() {
        // RSOverlay's releases are Windows-only.
        assert!(newest_from_json("RSOverlay", OVERLAY_JSON, true, Platform::LINUX_X64).is_none());
        assert!(newest_from_json("RSOverlay", OVERLAY_JSON, true, Platform::LINUX_ARM64).is_none());
        // And one CPU's assets never answer for the other.
        let x64_only = playspace_json().replace("linux-arm64", "linux-riscv");
        assert!(newest_from_json("RSPlayspace", &x64_only, false, Platform::LINUX_ARM64).is_none());
        // A checksum without its file, or the file without its checksum.
        let no_sha = playspace_json()
            .replace("linux-arm64.tar.gz.sha256", "x.txt")
            .replace("linux-arm64.sha256", "y.txt");
        assert!(newest_from_json("RSPlayspace", &no_sha, false, Platform::LINUX_ARM64).is_none());
        // The Windows exe isn't a Linux program.
        let j = OVERLAY_JSON.replace("windows-x64", "linux-x64.exe");
        assert!(newest_from_json("RSOverlay", &j, true, Platform::LINUX_X64).is_none());
    }

    #[test]
    fn linux_downloads_still_have_to_come_from_the_right_repo() {
        let j = playspace_json().replace(
            "https://github.com/rsvr-apps/RSPlayspace/releases/download",
            "https://example.com/rsvr-apps/RSPlayspace/releases/download",
        );
        assert!(newest_from_json("RSPlayspace", &j, false, Platform::LINUX_X64).is_none());
    }
}
