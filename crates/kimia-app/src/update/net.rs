//! Downloads with the tools of the system, which know its certificates and its proxy.
//!
//! GitHub answers a download with the address of another server. That server never gets the key:
//! redirections are followed here, one by one.

use super::{API, Trouble};
use std::path::Path;

struct Address<'a> {
    secure: bool,
    host: &'a str,
    #[cfg_attr(not(windows), allow(dead_code))]
    port: u16,
    #[cfg_attr(not(windows), allow(dead_code))]
    path: &'a str,
}

fn split(url: &str) -> Option<Address<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    let secure = match scheme {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let (place, path) = rest.find('/').map_or((rest, "/"), |i| rest.split_at(i));
    if place.contains('@') {
        return None;
    }
    let (host, port) = match place.split_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (place, if secure { 443 } else { 80 }),
    };
    Some(Address { secure, host, port, path })
}

/// Writes what is at `url` into a file and returns the answer of the server.
pub fn fetch(url: &str, key: Option<&str>, accept: &str, to: &Path) -> Result<u16, Trouble> {
    let home = split(API).expect("a right address");
    let mut url = url.to_string();
    for _ in 0..5 {
        let a = split(&url).filter(|a| a.secure || !home.secure).ok_or(Trouble::Network("address".into()))?;
        let key = key.filter(|_| a.host == home.host && a.port == home.port && a.secure == home.secure);
        let mut headers = vec![format!("Accept: {accept}"), "X-GitHub-Api-Version: 2022-11-28".into()];
        headers.extend(key.map(|k| format!("Authorization: Bearer {k}")));
        let (status, location) = os::get(&url, &a, &headers, to).map_err(Trouble::Network)?;
        match location.filter(|_| matches!(status, 301 | 302 | 303 | 307 | 308)) {
            Some(l) => url = l,
            None => return Ok(status),
        }
    }
    Err(Trouble::Network("too many redirections".into()))
}

#[cfg(windows)]
mod os {
    use super::Address;
    use std::ffi::c_void;
    use std::fs::File;
    use std::io::Write;
    use std::path::Path;
    use windows::Win32::Networking::WinHttp::*;
    use windows::core::{Error, HSTRING, PCWSTR, w};

    struct Handle(*mut c_void);

    impl Handle {
        fn new(h: *mut c_void) -> Result<Handle, String> {
            if h.is_null() { Err(Error::from_thread().message()) } else { Ok(Handle(h)) }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: closed once, after its last use.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    pub fn get(_: &str, a: &Address, headers: &[String], to: &Path) -> Result<(u16, Option<String>), String> {
        let say = |e: Error| e.message();
        // SAFETY: the handles are closed in the right order and every buffer has the size given.
        unsafe {
            let session = Handle::new(WinHttpOpen(w!("Kimia"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
            WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 30_000).map_err(say)?;
            let place = Handle::new(WinHttpConnect(session.0, &HSTRING::from(a.host), a.port, 0))?;
            let flags = if a.secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
            let r = Handle::new(WinHttpOpenRequest(place.0, w!("GET"), &HSTRING::from(a.path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
            // Redirections are followed by the caller, and nobody answers a password question.
            let off = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES;
            WinHttpSetOption(Some(r.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&off.to_ne_bytes())).map_err(say)?;
            let text: Vec<u16> = headers.iter().flat_map(|h| format!("{h}\r\n").encode_utf16().collect::<Vec<_>>()).collect();
            WinHttpSendRequest(r.0, Some(&text), None, 0, 0, 0).map_err(say)?;
            WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(say)?;

            let (mut status, mut n) = (0u32, 4u32);
            let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
            WinHttpQueryHeaders(r.0, what, PCWSTR::null(), Some((&raw mut status).cast()), &mut n, std::ptr::null_mut()).map_err(say)?;
            let mut b = vec![0u16; 8192];
            let mut n = (b.len() * 2) as u32;
            let location = WinHttpQueryHeaders(r.0, WINHTTP_QUERY_LOCATION, PCWSTR::null(), Some(b.as_mut_ptr().cast()), &mut n, std::ptr::null_mut())
                .is_ok()
                .then(|| String::from_utf16_lossy(&b[..n as usize / 2]));

            let mut f = File::create(to).map_err(|e| e.to_string())?;
            let mut b = vec![0u8; 1 << 16];
            loop {
                let mut n = 0;
                WinHttpReadData(r.0, b.as_mut_ptr().cast(), b.len() as u32, &mut n).map_err(say)?;
                if n == 0 {
                    break;
                }
                f.write_all(&b[..n as usize]).map_err(|e| e.to_string())?;
            }
            Ok((status as u16, location))
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::Address;
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};

    pub fn get(url: &str, a: &Address, headers: &[String], to: &Path) -> Result<(u16, Option<String>), String> {
        let mut c = Command::new("/usr/bin/curl")
            // First: ignores the settings of the user for this program.
            .args(["-q", "--silent", "--show-error", "--proto", if a.secure { "=https" } else { "=http" }])
            .args(["--connect-timeout", "15", "--speed-limit", "1000", "--speed-time", "30", "--user-agent", "Kimia"])
            .args(["--write-out", "%{http_code} %{redirect_url}", "--config", "-", "--output"])
            .arg(to)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        // Given as input, so that the key never shows in the list of processes.
        let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let mut lines = format!("url = \"{}\"\n", quote(url));
        for h in headers {
            lines += &format!("header = \"{}\"\n", quote(h));
        }
        c.stdin.take().expect("piped").write_all(lines.as_bytes()).map_err(|e| e.to_string())?;
        let o = c.wait_with_output().map_err(|e| e.to_string())?;
        if !o.status.success() {
            return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
        }
        let s = String::from_utf8_lossy(&o.stdout).into_owned();
        let (code, next) = s.split_once(' ').unwrap_or((&s, ""));
        Ok((code.parse().map_err(|_| s.clone())?, Some(next.trim().to_string()).filter(|n| !n.is_empty())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let a = split("https://api.github.com/repos/x?y=1").unwrap();
        assert_eq!((a.secure, a.host, a.port, a.path), (true, "api.github.com", 443, "/repos/x?y=1"));
        let a = split("http://127.0.0.1:8123").unwrap();
        assert_eq!((a.secure, a.host, a.port, a.path), (false, "127.0.0.1", 8123, "/"));
        for bad in ["file:///etc/passwd", "api.github.com", "https://api.github.com@evil.example/", "https://a:b/"] {
            assert!(split(bad).is_none(), "{bad}");
        }
    }

    /// Asks the network: `cargo test -- --ignored`. A public file of GitHub, which redirects like ours.
    #[test]
    #[ignore]
    fn follows_github_to_its_file_server() {
        let to = std::env::temp_dir().join(format!("kimia-net-{}", std::process::id()));
        let r = fetch("https://github.com/cli/cli/releases/download/v2.60.0/gh_2.60.0_checksums.txt", None, "*/*", &to);
        assert_eq!(r, Ok(200));
        assert!(std::fs::read_to_string(&to).unwrap().contains("gh_2.60.0_windows_amd64.zip"));
        assert_eq!(fetch("https://api.github.com/user", Some("github_pat_00000000000000000000"), "*/*", &to), Ok(401));
        let _ = std::fs::remove_file(to);
    }
}
