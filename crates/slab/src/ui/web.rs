//! Fetches things over HTTPS with Windows' own client.
use formats::Result;
use std::sync::OnceLock;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

struct Handle(*mut std::ffi::c_void);
// The client's sessions may be used by several threads at once.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn open(h: *mut std::ffi::c_void) -> Result<Handle> {
    if h.is_null() { Err(windows::core::Error::from_thread().message()) } else { Ok(Handle(h)) }
}

/// One session for everything, so that connections are used again.
fn session() -> Result<&'static Handle> {
    static ONE: OnceLock<Result<Handle>> = OnceLock::new();
    let made = ONE.get_or_init(|| unsafe {
        let s = open(WinHttpOpen(w!("SLAB"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 10_000, 15_000).map_err(|e| e.message())?;
        // Older Windows does not know this one and goes on without it.
        let _ = WinHttpSetOption(Some(s.0), WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, Some(&WINHTTP_PROTOCOL_FLAG_HTTP2.to_ne_bytes()));
        Ok(s)
    });
    made.as_ref().map_err(Clone::clone)
}

/// Reads an `https` address, up to `most` bytes. Stops early once `enough` says how much of it will do.
pub fn get(url: &str, most: usize, enough: impl Fn(&[u8]) -> Option<usize>) -> Result<Vec<u8>> {
    let rest = url.strip_prefix("https://").ok_or("only https addresses are read")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let e = |e: windows::core::Error| e.message();
    unsafe {
        let server = open(WinHttpConnect(session()?.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let path = HSTRING::from(if path.is_empty() { "/" } else { path });
        let ask = open(WinHttpOpenRequest(server.0, w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(ask.0, None, None, 0, 0, 0).map_err(e)?;
        WinHttpReceiveResponse(ask.0, std::ptr::null_mut()).map_err(e)?;
        let (mut status, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(ask.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some((&raw mut status).cast()), &mut n, std::ptr::null_mut()).map_err(e)?;
        if status != 200 {
            return Err(format!("the server answered {status}"));
        }
        let mut out = Vec::new();
        loop {
            let mut part = [0u8; 16384];
            let mut n = 0;
            WinHttpReadData(ask.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n).map_err(e)?;
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&part[..n as usize]);
            if let Some(n) = enough(&out) {
                out.truncate(n);
                return Ok(out);
            }
            if out.len() > most {
                return Err("too large".into());
            }
        }
    }
}

/// How many bytes of a GIF hold its first picture. `None` for anything else, and while that is not all there yet.
pub fn first_picture(b: &[u8]) -> Option<usize> {
    let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
    // Data comes in blocks that begin with their length and end with an empty one.
    let blocks = |mut at: usize| loop {
        match *b.get(at)? as usize {
            0 => return Some(at + 1),
            n => at += n + 1,
        }
    };
    if !b.starts_with(b"GIF8") {
        return None;
    }
    let mut at = 13 + table(*b.get(10)?);
    loop {
        match *b.get(at)? {
            0x21 => at = blocks(at + 2)?,
            0x2C => return blocks(at + 11 + table(*b.get(at + 9)?)),
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_of_many() {
        let mut gif = b"GIF89a\x02\x00\x02\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff".to_vec();
        gif.extend(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00\x21\xf9\x04\x00\x0a\x00\x00\x00");
        gif.extend(b"\x2c\x00\x00\x00\x00\x02\x00\x02\x00\x00\x02\x03\x84\x8f\x05\x00");
        let end = gif.len();
        gif.extend(b"\x2c\x00\x00\x00\x00\x02\x00\x02\x00\x00\x02\x03\x84\x8f\x05\x00\x3b");
        assert_eq!(first_picture(&gif), Some(end));
        assert!((0..end).all(|n| first_picture(&gif[..n]).is_none()));
        assert!(engine::gfx::decode_image(&gif[..end]).is_ok_and(|i| (i.0, i.1) == (2, 2)));
        assert_eq!(first_picture(b"\xff\xd8\xff\xe0 a jpeg, not a gif"), None);
    }
}
