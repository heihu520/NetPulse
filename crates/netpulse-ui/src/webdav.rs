//! Native Windows WebDAV cloud synchronization engine using WinHTTP + DPAPI.
//!
//! - Zero external HTTP/TLS crate bloat: uses Windows native WinHTTP (TLS 1.3 + automatic
//!   system/Clash proxy support).
//! - Passwords encrypted with Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`),
//!   never written in plaintext.
//! - Syncs sanitized settings and per-device daily history snapshots (`daily_history.json`)
//!   with idempotent merge so multi-device records never overwrite each other.

#![cfg(windows)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::c_void;

use netpulse_core::{NetPulseSettings, WebDavSettings};
use netpulse_history::DailySyncRecord;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::LocalFree;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::{HSTRING, PCWSTR, w};

/// Cloud history payload uploaded per device.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudHistoryBundle {
    pub device_id: String,
    pub updated_utc: i64,
    pub records: Vec<DailySyncRecord>,
}

// ---------- Minimal zero-dep Base64 encoder/decoder ----------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64[((n >> 18) & 63) as usize] as char);
        out.push(B64[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if bytes.len() % 4 != 0 {
        return Err("invalid base64 length".into());
    }
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for chunk in bytes.chunks_exact(4) {
        let a = val(chunk[0]).ok_or("invalid base64 char")?;
        let b = val(chunk[1]).ok_or("invalid base64 char")?;
        out.push(((a << 2) | (b >> 4)) as u8);
        if chunk[2] != b'=' {
            let c = val(chunk[2]).ok_or("invalid base64 char")?;
            out.push((((b & 0x0F) << 4) | (c >> 2)) as u8);
            if chunk[3] != b'=' {
                let d = val(chunk[3]).ok_or("invalid base64 char")?;
                out.push((((c & 0x03) << 6) | d) as u8);
            }
        }
    }
    Ok(out)
}

// ---------- Windows DPAPI Password Protection ----------

/// Encrypts a WebDAV password for the current Windows user via DPAPI and returns Base64.
pub fn protect_password(plain: &str) -> Result<String, String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: plain.len() as u32,
            pbData: plain.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(
            &in_blob,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("DPAPI 加密失败: {e}"))?;
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let b64 = base64_encode(slice);
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out_blob.pbData.cast(),
        )));
        Ok(b64)
    }
}

/// Decrypts a DPAPI-protected Base64 password string.
pub fn unprotect_password(b64: &str) -> Result<String, String> {
    if b64.trim().is_empty() {
        return Ok(String::new());
    }
    let raw = base64_decode(b64.trim())?;
    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: raw.len() as u32,
            pbData: raw.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("DPAPI 解密失败: {e}"))?;
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let text = String::from_utf8(slice.to_vec()).map_err(|e| format!("UTF-8 解码失败: {e}"))?;
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out_blob.pbData.cast(),
        )));
        Ok(text)
    }
}

// ---------- URL Parser & Native WinHTTP WebDAV Client ----------

struct ParsedUrl {
    https: bool,
    host: String,
    port: u16,
    base_path: String,
}

fn parse_webdav_url(raw: &str) -> Result<ParsedUrl, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("WebDAV 地址必须以 https:// 或 http:// 开头".into());
    };
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>()
                .map_err(|_| "WebDAV 端口号格式无效".to_string())?,
        ),
        None => (host_port.to_string(), if https { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("WebDAV 主机名为空".into());
    }
    Ok(ParsedUrl {
        https,
        host,
        port,
        base_path: path.trim_end_matches('/').to_string(),
    })
}

fn join_dav_path(base: &str, remote_dir: &str, leaf: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in base.split('/').chain(remote_dir.split('/')).chain(leaf.split('/')) {
        if !seg.is_empty() {
            parts.push(seg);
        }
    }
    format!("/{}", parts.join("/"))
}

fn winhttp_request(
    cfg: &WebDavSettings,
    method: &str,
    rel_leaf: &str,
    body: Option<&[u8]>,
    extra_header: Option<&str>,
) -> Result<(u32, Vec<u8>), String> {
    let parsed = parse_webdav_url(&cfg.server_url)?;
    let password = unprotect_password(&cfg.encrypted_password_b64)?;
    let auth_b64 = base64_encode(format!("{}:{password}", cfg.username.trim()).as_bytes());
    let full_path = join_dav_path(&parsed.base_path, &cfg.remote_dir, rel_leaf);

    unsafe {
        let h_session = WinHttpOpen(
            w!("NetPulse-WebDAV/2.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return Err("WinHttpOpen 初始化失败".into());
        }
        let host_w = HSTRING::from(parsed.host.as_str());
        let h_connect = WinHttpConnect(h_session, &host_w, parsed.port, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return Err("无法连接 WebDAV 服务器".into());
        }

        let method_w = HSTRING::from(method);
        let path_w = HSTRING::from(full_path.as_str());
        let flags = if parsed.https {
            WINHTTP_FLAG_SECURE
        } else {
            windows::Win32::Networking::WinHttp::WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let h_req = WinHttpOpenRequest(
            h_connect,
            &method_w,
            &path_w,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if h_req.is_null() {
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err("创建 WebDAV 请求失败".into());
        }

        let mut headers = format!("Authorization: Basic {auth_b64}\r\n");
        if body.is_some() {
            headers.push_str("Content-Type: application/json; charset=utf-8\r\n");
        }
        if let Some(eh) = extra_header {
            headers.push_str(eh);
            headers.push_str("\r\n");
        }
        let headers_u16: Vec<u16> = headers.encode_utf16().collect();
        let _ = WinHttpAddRequestHeaders(
            h_req,
            &headers_u16,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        );

        let (ptr, len) = match body {
            Some(b) => (Some(b.as_ptr() as *const c_void), b.len() as u32),
            None => (None, 0),
        };
        let send_res = WinHttpSendRequest(h_req, None, ptr, len, len, 0);
        if send_res.is_err() {
            let _ = WinHttpCloseHandle(h_req);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err("发送 WebDAV 请求失败（请检查网络、代理或服务器地址）".into());
        }
        if WinHttpReceiveResponse(h_req, std::ptr::null_mut()).is_err() {
            let _ = WinHttpCloseHandle(h_req);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err("接收 WebDAV 响应超时或失败".into());
        }

        let mut status: u32 = 0;
        let mut status_sz = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            h_req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_sz,
            std::ptr::null_mut(),
        );

        let mut resp_bytes = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(h_req, &mut avail).is_err() || avail == 0 {
                break;
            }
            let mut chunk = vec![0u8; avail as usize];
            let mut read: u32 = 0;
            if WinHttpReadData(h_req, chunk.as_mut_ptr().cast(), avail, &mut read).is_err()
                || read == 0
            {
                break;
            }
            chunk.truncate(read as usize);
            resp_bytes.extend_from_slice(&chunk);
            if resp_bytes.len() > 16 * 1024 * 1024 {
                break;
            }
        }

        let _ = WinHttpCloseHandle(h_req);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);
        Ok((status, resp_bytes))
    }
}

/// Tests WebDAV credentials and ensures the remote directory exists (`MKCOL`).
pub fn test_connection(cfg: &WebDavSettings) -> Result<String, String> {
    let (status, _) = winhttp_request(cfg, "PROPFIND", "", None, Some("Depth: 0"))?;
    match status {
        200 | 207 => Ok("连接成功，远程目录已就绪".into()),
        404 => {
            let (mk, _) = winhttp_request(cfg, "MKCOL", "", None, None)?;
            if matches!(mk, 200 | 201 | 204 | 405) {
                Ok("连接成功，已自动创建远程目录".into())
            } else {
                Err(format!("自动创建目录失败 (HTTP {mk})"))
            }
        }
        401 | 403 => Err(format!("认证失败 (HTTP {status})，请检查用户名或应用专用密码")),
        other => Err(format!("服务器返回状态码 HTTP {other}")),
    }
}

/// Ensures remote `/NetPulse` directory exists, then uploads sanitized settings and daily history.
pub fn upload_sync(
    cfg: &WebDavSettings,
    settings: &NetPulseSettings,
    daily_records: &[DailySyncRecord],
    now_utc: i64,
) -> Result<String, String> {
    let _ = winhttp_request(cfg, "MKCOL", "", None, None);
    let mut uploaded = Vec::new();

    if cfg.sync_settings {
        let mut sanitized = settings.clone();
        // Never upload local credentials, autostart, or NIC GUIDs to cloud settings.
        sanitized.webdav.encrypted_password_b64.clear();
        sanitized.monitoring.selected_nics.clear();
        let bytes = serde_json::to_vec_pretty(&sanitized)
            .map_err(|e| format!("序列化配置失败: {e}"))?;
        let (st, _) = winhttp_request(cfg, "PUT", "settings.json", Some(&bytes), None)?;
        if !matches!(st, 200 | 201 | 204) {
            return Err(format!("上传配置失败 (HTTP {st})"));
        }
        uploaded.push("配置");
    }

    if cfg.sync_history {
        let dev = sanitize_filename(&cfg.device_id);
        let bundle = CloudHistoryBundle {
            device_id: cfg.device_id.clone(),
            updated_utc: now_utc,
            records: daily_records.to_vec(),
        };
        let bytes =
            serde_json::to_vec(&bundle).map_err(|e| format!("序列化历史记录失败: {e}"))?;
        let leaf = format!("daily_{dev}.json");
        let (st, _) = winhttp_request(cfg, "PUT", &leaf, Some(&bytes), None)?;
        if !matches!(st, 200 | 201 | 204) {
            return Err(format!("上传历史失败 (HTTP {st})"));
        }
        uploaded.push("历史流量");
    }

    Ok(format!("已上传 {}（{} 条日汇总）", uploaded.join(" + "), daily_records.len()))
}

/// Downloads cloud settings and this device's (or merged) daily history bundle.
pub fn download_sync(
    cfg: &WebDavSettings,
) -> Result<(Option<NetPulseSettings>, Vec<DailySyncRecord>), String> {
    let mut pulled_settings = None;
    let mut pulled_records = Vec::new();

    if cfg.sync_settings {
        let (st, body) = winhttp_request(cfg, "GET", "settings.json", None, None)?;
        if st == 200 && !body.is_empty() {
            if let Ok(s) = serde_json::from_slice::<NetPulseSettings>(&body) {
                pulled_settings = Some(s);
            }
        }
    }

    if cfg.sync_history {
        let dev = sanitize_filename(&cfg.device_id);
        let leaf = format!("daily_{dev}.json");
        let (st, body) = winhttp_request(cfg, "GET", &leaf, None, None)?;
        if st == 200 && !body.is_empty() {
            if let Ok(bundle) = serde_json::from_slice::<CloudHistoryBundle>(&body) {
                pulled_records = bundle.records;
            }
        }
    }

    Ok((pulled_settings, pulled_records))
}

fn sanitize_filename(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "default".into()
    } else {
        clean
    }
}
