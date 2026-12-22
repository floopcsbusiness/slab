//! Fetches things over HTTPS with Windows' own client.
use formats::Result;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

struct Handle(*mut std::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn open(h: *mut std::ffi::c_void) -> Result<Handle> {
    if h.is_null() { Err(windows::core::Error::from_thread().message()) } else { Ok(Handle(h)) }
}

/// Reads an `https` address, up to `most` bytes.
pub fn get(url: &str, most: usize) -> Result<Vec<u8>> {
    let rest = url.strip_prefix("https://").ok_or("only https addresses are read")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let e = |e: windows::core::Error| e.message();
    unsafe {
        let session = open(WinHttpOpen(w!("SLAB"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 15_000).map_err(e)?;
        let server = open(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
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
            if out.len() > most {
                return Err("too large".into());
            }
        }
    }
}
