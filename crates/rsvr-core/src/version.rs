//! Versions, compared like semver with the full release tag.

use std::cmp::Ordering;

/// Semver-ish version: major.minor.patch plus an optional pre-release
/// suffix. A pre-release sorts *before* its final release
/// (0.2.0-beta.1 < 0.2.0), and pre-releases compare by their dotted
/// parts, numerically where both are numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub core: (u64, u64, u64),
    pub pre: Vec<String>,
}

impl Version {
    /// Parse "v1.2.3", "1.2.3" or "1.2.3-beta.4" (build metadata after
    /// `+` is ignored). `None` if it isn't a version.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, p.split('.').map(str::to_string).collect()),
            None => (s, Vec::new()),
        };
        let mut it = core.split('.').map(|n| n.parse::<u64>().ok());
        let v = (it.next()??, it.next()??, it.next()??);
        if it.next().is_some() {
            return None;
        }
        Some(Self { core: v, pre })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.core.0, self.core.1, self.core.2)?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre.join("."))?;
        }
        Ok(())
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        use Ordering::*;
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Equal,
                (true, false) => Greater,
                (false, true) => Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(&other.pre) {
                        let o = match (a.parse::<u64>(), b.parse::<u64>()) {
                            (Ok(x), Ok(y)) => x.cmp(&y),
                            (Ok(_), Err(_)) => Less,
                            (Err(_), Ok(_)) => Greater,
                            (Err(_), Err(_)) => a.cmp(b),
                        };
                        if o != Equal {
                            return o;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

/// The version an app prints for `--version` (or in its first log line):
/// the word after the app's name that parses as a version. "RSPlayspace
/// 0.1.0-beta.4 (ea8c1f2)" and "... INFO RSOverlay 0.2.0-beta.10 (2cba1de)
/// starting" both give the version; clap's bare "rsoverlay 0.2.0" (no
/// pre-release tag, lower case) is not trusted and gives `None`.
pub fn parse_version_output(app_name: &str, text: &str) -> Option<Version> {
    let mut words = text.split_whitespace();
    while let Some(w) = words.next() {
        if w == app_name {
            if let Some(v) = words.next().and_then(Version::parse) {
                return Some(v);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn parses_tags_and_rejects_junk() {
        assert_eq!(v("v0.2.0-beta.10").to_string(), "0.2.0-beta.10");
        assert_eq!(v("1.2.3+build5").to_string(), "1.2.3");
        assert!(Version::parse("1.2").is_none());
        assert!(Version::parse("1.2.3.4").is_none());
        assert!(Version::parse("latest").is_none());
        assert!(v("0.1.0-dev").is_prerelease());
        assert!(!v("0.1.0").is_prerelease());
    }

    #[test]
    fn orders_like_semver() {
        assert!(v("0.2.0-beta.2") > v("0.2.0-beta.1"));
        assert!(v("0.2.0-beta.10") > v("0.2.0-beta.9"));
        assert!(v("0.2.0") > v("0.2.0-rc.1"));
        assert!(v("0.2.0-rc.1") > v("0.2.0-beta.9"));
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("0.2.0-beta") < v("0.2.0-beta.1"));
    }

    #[test]
    fn reads_the_version_an_app_prints() {
        assert_eq!(
            parse_version_output("RSPlayspace", "RSPlayspace 0.1.0-beta.4 (ea8c1f2)\n"),
            Some(v("0.1.0-beta.4"))
        );
        assert_eq!(
            parse_version_output(
                "RSOverlay",
                "2026-11-30T08:34:46Z  INFO RSOverlay 0.2.0-beta.10 (2cba1de) starting\nrsoverlay 0.2.0\n"
            ),
            Some(v("0.2.0-beta.10"))
        );
        // Only clap's lossy line: not trusted.
        assert_eq!(parse_version_output("RSOverlay", "rsoverlay 0.2.0\n"), None);
        assert_eq!(parse_version_output("RSOverlay", ""), None);
    }
}
