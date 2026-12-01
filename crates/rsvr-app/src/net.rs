//! The only network code: anonymous HTTPS GETs to GitHub, and SHA-256.
//! Windows: WinHTTP (system proxy settings honoured) and CNG. Linux: ureq
//! over rustls with the bundled Mozilla roots (nothing from the system TLS
//! stack) and a pure-Rust SHA-256. Nothing about the user or the PC is
//! sent: a generic User-Agent and the request itself.

use anyhow::Result;

/// Where bytes come from. The real one is [`Http`]; tests pass a fake.
pub trait Net: Sync {
    /// GET `https://api.github.com<path>`.
    fn api(&self, path: &str, max: usize) -> Result<Vec<u8>>;
    /// GET a full `https://github.com/…` release download, reporting
    /// (bytes so far, total if known).
    fn download(
        &self,
        url: &str,
        max: usize,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>>;
}

pub struct Http;

impl Net for Http {
    fn api(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        http_get("api.github.com", path, max, &mut |_, _| {})
    }

    fn download(
        &self,
        url: &str,
        max: usize,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>> {
        let path = url
            .strip_prefix("https://github.com")
            .filter(|p| p.starts_with('/'))
            .ok_or_else(|| anyhow::anyhow!("refusing to download from {url}"))?;
        http_get("github.com", path, max, progress)
    }
}

/// SHA-256 of `data` (CNG one-shot hash, Windows 10+).
#[cfg(windows)]
pub fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    // SAFETY: CNG one-shot hash with the SHA-256 pseudo-handle.
    let st = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    anyhow::ensure!(st.is_ok(), "SHA-256 failed: {st:?}");
    Ok(out)
}

/// SHA-256 of `data`.
#[cfg(not(windows))]
pub fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    Ok(Sha256::digest(data).into())
}

/// Linux: ureq over rustls with the bundled Mozilla roots. HTTPS only,
/// redirects followed (to GitHub's download CDN), 5 s to connect, 15 s
/// without data, 5 minutes in all.
#[cfg(not(windows))]
fn http_get(
    host: &str,
    path: &str,
    max: usize,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Vec<u8>> {
    use std::io::Read;
    use std::time::Duration;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .user_agent("RSVR-Setup")
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_per_read(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .into();
    let mut resp = agent
        .get(format!("https://{host}{path}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|e| anyhow::anyhow!("{host}: {e}"))?;
    anyhow::ensure!(
        resp.status().as_u16() == 200,
        "{host} answered HTTP {}",
        resp.status().as_u16()
    );
    let total = resp.body().content_length();
    let mut reader = resp.body_mut().as_reader();
    let mut body = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    progress(0, total);
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
        anyhow::ensure!(body.len() <= max, "response too large");
        progress(body.len() as u64, total);
    }
    Ok(body)
}

/// HTTPS GET `host` + `path` (redirects followed, e.g. to GitHub's
/// download CDN), up to `max` bytes, reporting progress.
#[cfg(windows)]
fn http_get(
    host: &str,
    path: &str,
    max: usize,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Vec<u8>> {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;

    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: a handle WinHTTP gave us, closed once.
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    let nonnull = |h: *mut core::ffi::c_void, what: &str| -> Result<H> {
        anyhow::ensure!(!h.is_null(), "{what}: {}", std::io::Error::last_os_error());
        Ok(H(h))
    };

    // SAFETY: plain WinHTTP calls; every handle is owned by an `H` and
    // closed in reverse order; buffers outlive the calls using them.
    unsafe {
        let session = nonnull(
            WinHttpOpen(
                w!("RSVR-Setup"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ),
            "WinHttpOpen",
        )?;
        WinHttpSetTimeouts(session.0, 5_000, 5_000, 15_000, 15_000)?;
        let conn = nonnull(
            WinHttpConnect(
                session.0,
                &HSTRING::from(host),
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            ),
            "WinHttpConnect",
        )?;
        let req = nonnull(
            WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                &HSTRING::from(path),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ),
            "WinHttpOpenRequest",
        )?;
        let headers: Vec<u16> =
            "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
                .encode_utf16()
                .collect();
        WinHttpSendRequest(req.0, Some(&headers), None, 0, 0, 0)?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())?;
        let mut status = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _),
            &mut len,
            std::ptr::null_mut(),
        )?;
        anyhow::ensure!(status == 200, "{host} answered HTTP {status}");
        // Content-Length, when the server sends it (for the progress bar).
        let mut total = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        let total = WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut total as *mut u32 as *mut _),
            &mut len,
            std::ptr::null_mut(),
        )
        .ok()
        .map(|()| u64::from(total));
        let mut body = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        progress(0, total);
        loop {
            let mut read = 0u32;
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut _,
                buf.len() as u32,
                &mut read,
            )?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
            anyhow::ensure!(body.len() <= max, "response too large");
            progress(body.len() as u64, total);
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vectors() {
        let hex = |d: [u8; 32]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            hex(sha256(b"").unwrap()),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(sha256(b"abc").unwrap()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// One real request to GitHub (`cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn live_release_list_reaches_github() {
        let body = Http
            .api(&rsvr_core::release::api_path("RSPlayspace"), 2 << 20)
            .unwrap();
        let r = rsvr_core::release::newest_from_json(
            "RSPlayspace",
            &String::from_utf8(body).unwrap(),
            true,
            rsvr_core::apps::Platform::current(),
        );
        println!("newest RSPlayspace: {r:?}");
        assert!(r.is_some());
    }
}
