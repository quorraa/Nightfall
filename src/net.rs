//! A tiny https client on Windows' own WinHTTP, for talking to web APIs (Spotify).
#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};

type HINTERNET = *mut c_void;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> HINTERNET;
    fn WinHttpSetTimeouts(h: HINTERNET, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
    fn WinHttpConnect(session: HINTERNET, host: *const u16, port: u16, reserved: u32) -> HINTERNET;
    fn WinHttpOpenRequest(
        connect: HINTERNET, verb: *const u16, path: *const u16, version: *const u16, referrer: *const u16,
        accept: *const *const u16, flags: u32,
    ) -> HINTERNET;
    fn WinHttpSendRequest(
        request: HINTERNET, headers: *const u16, headers_len: u32, optional: *const c_void, optional_len: u32, total: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: HINTERNET, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(request: HINTERNET, level: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
    fn WinHttpReadData(request: HINTERNET, buf: *mut c_void, len: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(h: HINTERNET) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

struct Handle(HINTERNET);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn fail(what: &str) -> io::Error {
    let code = unsafe { GetLastError() };
    io::Error::other(format!("{what} failed ({code})"))
}

fn handle(h: HINTERNET, what: &str) -> io::Result<Handle> {
    if h.is_null() {
        Err(fail(what))
    } else {
        Ok(Handle(h))
    }
}

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// ("api.spotify.com", "/v1/search?q=x") from "https://api.spotify.com/v1/search?q=x".
fn split_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.find('/').map_or((rest, "/"), |i| (&rest[..i], &rest[i..]));
    (!host.is_empty() && !host.contains([':', '@'])).then_some((host, path))
}

/// One https request. `headers` are "Name: value" lines.
pub fn request(method: &str, url: &str, headers: &[String], body: &[u8]) -> io::Result<Reply> {
    let (host, path) = split_url(url).ok_or_else(|| io::Error::other(format!("not an https URL: {url}")))?;
    unsafe {
        let agent = wide(concat!("Nightfall/", env!("CARGO_PKG_VERSION")));
        let session = handle(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0), "WinHttpOpen")?;
        WinHttpSetTimeouts(session.0, 5000, 8000, 10000, 15000);
        let connect = handle(WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0), "WinHttpConnect")?;
        let req = handle(
            WinHttpOpenRequest(connect.0, wide(method).as_ptr(), wide(path).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE),
            "WinHttpOpenRequest",
        )?;
        let header_text: Vec<u16> = headers.iter().map(|h| format!("{h}\r\n")).collect::<String>().encode_utf16().collect();
        let (hp, hl) = if header_text.is_empty() { (null(), 0) } else { (header_text.as_ptr(), header_text.len() as u32) };
        let (bp, bl) = if body.is_empty() { (null(), 0) } else { (body.as_ptr().cast(), body.len() as u32) };
        if WinHttpSendRequest(req.0, hp, hl, bp, bl, bl, 0) == 0 {
            return Err(fail(&format!("sending to {host}")));
        }
        if WinHttpReceiveResponse(req.0, null_mut()) == 0 {
            return Err(fail(&format!("answer from {host}")));
        }
        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut len,
            null_mut(),
        );
        let mut out = Vec::new();
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read) == 0 {
                return Err(fail(&format!("reading from {host}")));
            }
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
            if out.len() > 8 * 1024 * 1024 {
                return Err(io::Error::other("reply too large"));
            }
        }
        Ok(Reply { status: status as u16, body: out })
    }
}

/// Percent-encode for a query string or form body.
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

/// Base64 without padding, URL-safe alphabet (PKCE, state values).
pub fn base64url(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..chunk.len() + 1 {
            out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_split_into_host_and_path() {
        assert_eq!(split_url("https://api.spotify.com/v1/search?q=a"), Some(("api.spotify.com", "/v1/search?q=a")));
        assert_eq!(split_url("https://accounts.spotify.com"), Some(("accounts.spotify.com", "/")));
        assert_eq!(split_url("http://x/"), None);
        assert_eq!(split_url("https://user@x/"), None);
    }

    #[test]
    fn encoding() {
        assert_eq!(encode("rain sounds & más"), "rain%20sounds%20%26%20m%C3%A1s");
        // RFC 7636 appendix B
        let verifier = [
            116u8, 24, 223, 180, 151, 153, 224, 37, 79, 250, 96, 125, 216, 173, 187, 186, 22, 212, 37, 77, 105, 214, 191, 240,
            91, 88, 5, 88, 83, 132, 141, 121,
        ];
        assert_eq!(base64url(&verifier), "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
    }
}
