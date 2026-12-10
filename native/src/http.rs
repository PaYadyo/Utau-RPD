use std::ffi::OsStr;
use std::fs::File;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            _ => {
                out.push('%');
                out.push_str(&format!("{:02X}", b));
            }
        }
    }
    out
}

pub fn split_https_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), path.to_string()))
}

/// Fast HTTPS HEAD check to reject dead 404 cover URLs (e.g. deleted YouTube thumbnails on VocaDB)
pub fn https_head_ok(url: &str) -> bool {
    let Some((host, path)) = split_https_url(url) else {
        return false;
    };
    unsafe {
        let ua = to_wide("utau-discord-rpc/2.1");
        let h_session = WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return false;
        }
        let _ = WinHttpSetTimeouts(h_session, 2000, 2000, 2000, 2500);

        let w_host = to_wide(&host);
        let h_connect = WinHttpConnect(h_session, PCWSTR(w_host.as_ptr()), 443, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return false;
        }

        let w_method = to_wide("HEAD");
        let w_path = to_wide(&path);
        let h_request = WinHttpOpenRequest(
            h_connect,
            PCWSTR(w_method.as_ptr()),
            PCWSTR(w_path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if h_request.is_null() {
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return false;
        }

        let mut ok = false;
        if WinHttpSendRequest(h_request, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(h_request, std::ptr::null_mut()).is_ok()
        {
            let mut status: u32 = 0;
            let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
            if WinHttpQueryHeaders(
                h_request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut core::ffi::c_void),
                &mut status_len,
                std::ptr::null_mut(),
            )
            .is_ok()
            {
                ok = (200..300).contains(&status);
            }
        }

        let _ = WinHttpCloseHandle(h_request);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);
        ok
    }
}

/// Ultra-lightweight HTTPS GET using Windows built-in WinHTTP (zero TLS crate RAM overhead)
pub fn https_get(host: &str, path: &str, max_bytes: usize) -> Option<String> {
    https_get_with_ua(host, path, max_bytes, "utau-discord-rpc/2.2")
}

pub fn https_get_with_ua(host: &str, path: &str, max_bytes: usize, user_agent: &str) -> Option<String> {
    unsafe {
        let ua = to_wide(user_agent);
        let h_session = WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(h_session, 3000, 3000, 3000, 5000);
        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        let _ = WinHttpSetOption(
            Some(h_session),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&policy.to_ne_bytes()),
        );

        let w_host = to_wide(host);
        let h_connect = WinHttpConnect(h_session, PCWSTR(w_host.as_ptr()), 443, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return None;
        }

        let w_method = to_wide("GET");
        let w_path = to_wide(path);
        let h_request = WinHttpOpenRequest(
            h_connect,
            PCWSTR(w_method.as_ptr()),
            PCWSTR(w_path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if h_request.is_null() {
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return None;
        }

        let mut result = None;
        if WinHttpSendRequest(h_request, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(h_request, std::ptr::null_mut()).is_ok()
        {
            let mut status: u32 = 0;
            let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
            let ok_status = WinHttpQueryHeaders(
                h_request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut core::ffi::c_void),
                &mut status_len,
                std::ptr::null_mut(),
            )
            .is_ok();

            if ok_status && (200..300).contains(&status) {
                let mut body = Vec::new();
                loop {
                    let mut avail: u32 = 0;
                    if WinHttpQueryDataAvailable(h_request, &mut avail).is_err() || avail == 0 {
                        break;
                    }
                    let remaining = max_bytes.saturating_sub(body.len());
                    if remaining == 0 {
                        break;
                    }
                    let to_read = (avail as usize).min(remaining).min(16384);
                    let start = body.len();
                    body.resize(start + to_read, 0);
                    let mut downloaded: u32 = 0;
                    if WinHttpReadData(
                        h_request,
                        body[start..].as_mut_ptr() as *mut core::ffi::c_void,
                        to_read as u32,
                        &mut downloaded,
                    )
                    .is_err()
                        || downloaded == 0
                    {
                        body.truncate(start);
                        break;
                    }
                    body.truncate(start + downloaded as usize);
                }
                if !body.is_empty() {
                    result = Some(String::from_utf8_lossy(&body).into_owned());
                }
            }
        }

        let _ = WinHttpCloseHandle(h_request);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);
        result
    }
}

/// Stream an HTTPS URL directly to a local file (supports GitHub Release redirects, minimal RAM)
pub fn https_download_to_file(url: &str, dest: &Path) -> Result<(), String> {
    let (host, path) = split_https_url(url).ok_or_else(|| "Invalid HTTPS URL".to_string())?;
    unsafe {
        let ua = to_wide("utau-discord-rpc/2.1");
        let h_session = WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let _ = WinHttpSetTimeouts(h_session, 5000, 10000, 10000, 30000);
        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        let _ = WinHttpSetOption(
            Some(h_session),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&policy.to_ne_bytes()),
        );

        let w_host = to_wide(&host);
        let h_connect = WinHttpConnect(h_session, PCWSTR(w_host.as_ptr()), 443, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return Err("WinHttpConnect failed".to_string());
        }

        let w_method = to_wide("GET");
        let w_path = to_wide(&path);
        let h_request = WinHttpOpenRequest(
            h_connect,
            PCWSTR(w_method.as_ptr()),
            PCWSTR(w_path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if h_request.is_null() {
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err("WinHttpOpenRequest failed".to_string());
        }

        let res = (|| -> Result<(), String> {
            WinHttpSendRequest(h_request, None, None, 0, 0, 0)
                .map_err(|e| format!("SendRequest failed: {e}"))?;
            WinHttpReceiveResponse(h_request, std::ptr::null_mut())
                .map_err(|e| format!("ReceiveResponse failed: {e}"))?;

            let mut status: u32 = 0;
            let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                h_request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut core::ffi::c_void),
                &mut status_len,
                std::ptr::null_mut(),
            )
            .map_err(|e| format!("QueryHeaders failed: {e}"))?;

            if !(200..300).contains(&status) {
                return Err(format!("HTTP {status}"));
            }

            let mut file = File::create(dest).map_err(|e| format!("Create file failed: {e}"))?;
            let mut buf = [0u8; 16384];
            let mut total = 0usize;
            loop {
                let mut avail: u32 = 0;
                if WinHttpQueryDataAvailable(h_request, &mut avail).is_err() || avail == 0 {
                    break;
                }
                let to_read = (avail as usize).min(buf.len()) as u32;
                let mut downloaded: u32 = 0;
                WinHttpReadData(
                    h_request,
                    buf.as_mut_ptr() as *mut core::ffi::c_void,
                    to_read,
                    &mut downloaded,
                )
                .map_err(|e| format!("ReadData failed: {e}"))?;
                if downloaded == 0 {
                    break;
                }
                file.write_all(&buf[..downloaded as usize])
                    .map_err(|e| format!("Write failed: {e}"))?;
                total += downloaded as usize;
            }
            if total == 0 {
                return Err("Downloaded file is empty".to_string());
            }
            Ok(())
        })();

        let _ = WinHttpCloseHandle(h_request);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);
        res
    }
}
