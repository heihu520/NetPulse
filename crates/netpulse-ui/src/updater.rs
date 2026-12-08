//! Native Windows in-app updater using WinHTTP (TLS 1.3 + automatic system/Clash proxy),
//! GitHub Releases API (public + optional DPAPI-encrypted token for private repos),
//! optional mirror prefix, PE header verification, and safe atomic self-replacement.

#![cfg(windows)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use netpulse_core::SystemSettings;
use serde::Deserialize;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_CONTENT_LENGTH,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
};
use windows::core::{HSTRING, PCWSTR, w};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Metadata for an available update release.
#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub version: String,
    pub title: String,
    pub notes: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_api_url: String,
    pub asset_size: u64,
    pub is_zip: bool,
}

/// Lifecycle state of the in-app updater.
#[derive(Debug, Clone, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate {
        checked_at: String,
    },
    Available(ReleaseInfo),
    Downloading {
        info: ReleaseInfo,
        downloaded: u64,
        total: u64,
    },
    ReadyToInstall {
        info: ReleaseInfo,
        staged_exe: PathBuf,
    },
    Failed(String),
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    #[serde(default)]
    url: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Parses `"v0.2.1"` or `"0.2.1-beta"` into `(0, 2, 1)`.
pub fn parse_semver(raw: &str) -> (u32, u32, u32) {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

pub fn is_newer_version(remote: &str, local: &str) -> bool {
    parse_semver(remote) > parse_semver(local)
}

struct ParsedUrl {
    https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_url(raw: &str) -> Result<ParsedUrl, String> {
    let trimmed = raw.trim();
    let (https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("更新地址必须以 https:// 或 http:// 开头".into());
    };
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>()
                .map_err(|_| "更新地址端口格式无效".to_string())?,
        ),
        None => (host_port.to_string(), if https { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("更新服务器主机名为空".into());
    }
    Ok(ParsedUrl {
        https,
        host,
        port,
        path_and_query: path.to_string(),
    })
}

fn winhttp_get_bytes(url: &str, headers: &str) -> Result<(u32, Vec<u8>), String> {
    let parsed = parse_url(url)?;
    unsafe {
        let h_session = WinHttpOpen(
            w!("NetPulse-Updater/0.2"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return Err("WinHttpOpen 失败".into());
        }
        let host_w = HSTRING::from(parsed.host.as_str());
        let h_connect = WinHttpConnect(h_session, &host_w, parsed.port, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return Err("无法连接更新服务器".into());
        }
        let path_w = HSTRING::from(parsed.path_and_query.as_str());
        let flags = if parsed.https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let h_req = WinHttpOpenRequest(
            h_connect,
            w!("GET"),
            &path_w,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if h_req.is_null() {
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err("创建更新请求失败".into());
        }

        if !headers.is_empty() {
            let h_u16: Vec<u16> = headers.encode_utf16().collect();
            let _ = WinHttpAddRequestHeaders(
                h_req,
                &h_u16,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }

        if WinHttpSendRequest(h_req, None, None, 0, 0, 0).is_err() {
            let _ = WinHttpCloseHandle(h_req);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err("无法访问更新服务器（请检查网络或代理设置）".into());
        }
        if WinHttpReceiveResponse(h_req, std::ptr::null_mut()).is_err() {
            let _ = WinHttpCloseHandle(h_req);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err("等待更新服务器响应超时".into());
        }

        let mut status: u32 = 0;
        let mut sz = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            h_req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut sz,
            std::ptr::null_mut(),
        );

        let mut body = Vec::new();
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
            body.extend_from_slice(&chunk);
            if body.len() > 4 * 1024 * 1024 {
                break;
            }
        }

        let _ = WinHttpCloseHandle(h_req);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);
        Ok((status, body))
    }
}

fn winhttp_download_file(
    url: &str,
    headers: &str,
    dest: &Path,
    expected_total: u64,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let parsed = parse_url(url)?;
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut file = File::create(dest).map_err(|e| format!("创建下载临时文件失败: {e}"))?;

    unsafe {
        let h_session = WinHttpOpen(
            w!("NetPulse-Updater/0.2"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return Err("WinHttpOpen 失败".into());
        }
        let host_w = HSTRING::from(parsed.host.as_str());
        let h_connect = WinHttpConnect(h_session, &host_w, parsed.port, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return Err("无法连接下载服务器".into());
        }
        let path_w = HSTRING::from(parsed.path_and_query.as_str());
        let flags = if parsed.https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let h_req = WinHttpOpenRequest(
            h_connect,
            w!("GET"),
            &path_w,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if h_req.is_null() {
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err("创建下载请求失败".into());
        }

        if !headers.is_empty() {
            let h_u16: Vec<u16> = headers.encode_utf16().collect();
            let _ = WinHttpAddRequestHeaders(
                h_req,
                &h_u16,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }

        if WinHttpSendRequest(h_req, None, None, 0, 0, 0).is_err()
            || WinHttpReceiveResponse(h_req, std::ptr::null_mut()).is_err()
        {
            let _ = WinHttpCloseHandle(h_req);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err("下载更新包连接中断".into());
        }

        let mut status: u32 = 0;
        let mut sz = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            h_req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut sz,
            std::ptr::null_mut(),
        );
        if status != 200 {
            let _ = WinHttpCloseHandle(h_req);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(format!("下载服务器返回 HTTP {status}"));
        }

        let mut content_len: u32 = 0;
        let mut cl_sz = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            h_req,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut content_len as *mut u32).cast()),
            &mut cl_sz,
            std::ptr::null_mut(),
        );
        let total = if content_len > 0 {
            content_len as u64
        } else {
            expected_total
        };

        let mut downloaded: u64 = 0;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut read: u32 = 0;
            if WinHttpReadData(
                h_req,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut read,
            )
            .is_err()
            {
                let _ = WinHttpCloseHandle(h_req);
                let _ = WinHttpCloseHandle(h_connect);
                let _ = WinHttpCloseHandle(h_session);
                return Err("读取下载数据流失败".into());
            }
            if read == 0 {
                break;
            }
            file.write_all(&buf[..read as usize])
                .map_err(|e| format!("写入更新包失败: {e}"))?;
            downloaded += read as u64;
            on_progress(downloaded, total.max(downloaded));
            if downloaded > 256 * 1024 * 1024 {
                let _ = WinHttpCloseHandle(h_req);
                let _ = WinHttpCloseHandle(h_connect);
                let _ = WinHttpCloseHandle(h_session);
                return Err("更新包体积超过 256 MB 安全上限，已中止".into());
            }
        }
        let _ = file.flush();
        let _ = WinHttpCloseHandle(h_req);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);
    }
    Ok(())
}

/// Checks GitHub Releases (or custom release JSON URL) for a newer NetPulse version.
pub fn check_latest_release(sys: &SystemSettings) -> Result<Option<ReleaseInfo>, String> {
    let repo = sys.update_repo.trim();
    let api_url = if repo.starts_with("https://") || repo.starts_with("http://") {
        repo.to_string()
    } else if repo.is_empty() {
        "https://api.github.com/repos/heihu520/NetPulse/releases/latest".into()
    } else {
        format!("https://api.github.com/repos/{repo}/releases/latest")
    };

    let token = crate::webdav::unprotect_password(&sys.update_token_b64).unwrap_or_default();
    let mut headers = String::from("Accept: application/vnd.github+json\r\n");
    if !token.trim().is_empty() {
        headers.push_str(&format!("Authorization: Bearer {}\r\n", token.trim()));
    }

    let (status, body) = winhttp_get_bytes(&api_url, &headers)?;
    match status {
        200 => {}
        404 => {
            return Err(
                "未找到已发布的 Release（私有仓库请在下方填入 GitHub 访问令牌，或先在仓库发布首个 Release）"
                    .into(),
            );
        }
        401 | 403 => {
            return Err(format!(
                "GitHub API 访问受限 (HTTP {status})，可填入访问令牌提高限额或访问私有仓库"
            ));
        }
        other => return Err(format!("检查更新失败 (HTTP {other})")),
    }

    let rel: GhRelease =
        serde_json::from_slice(&body).map_err(|e| format!("解析 Release 信息失败: {e}"))?;

    if !is_newer_version(&rel.tag_name, CURRENT_VERSION) {
        return Ok(None);
    }

    // Prefer direct NetPulse*.exe asset; fallback to portable .zip archive.
    let asset = rel
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        .or_else(|| {
            rel.assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".zip"))
        })
        .ok_or_else(|| "最新版本未附带 .exe 或 .zip 可更新安装包".to_string())?;

    let notes_trimmed = rel
        .body
        .trim()
        .chars()
        .take(480)
        .collect::<String>();

    Ok(Some(ReleaseInfo {
        version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
        title: if rel.name.trim().is_empty() {
            rel.tag_name.clone()
        } else {
            rel.name.clone()
        },
        notes: notes_trimmed,
        asset_name: asset.name.clone(),
        asset_url: asset.browser_download_url.clone(),
        asset_api_url: asset.url.clone(),
        asset_size: asset.size,
        is_zip: asset.name.to_ascii_lowercase().ends_with(".zip"),
    }))
}

/// Downloads and validates the release binary into `<data_dir>/updates/NetPulse_update.exe`.
pub fn download_and_stage_update(
    sys: &SystemSettings,
    info: &ReleaseInfo,
    data_dir: &Path,
    on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    let update_dir = data_dir.join("updates");
    fs::create_dir_all(&update_dir).map_err(|e| format!("创建更新目录失败: {e}"))?;

    let token = crate::webdav::unprotect_password(&sys.update_token_b64).unwrap_or_default();
    let (dl_url, headers) = if !token.trim().is_empty() && !info.asset_api_url.is_empty() {
        (
            info.asset_api_url.clone(),
            format!(
                "Accept: application/octet-stream\r\nAuthorization: Bearer {}\r\n",
                token.trim()
            ),
        )
    } else {
        let prefix = sys.update_mirror_prefix.trim();
        let url = if !prefix.is_empty() && info.asset_url.starts_with("https://github.com/") {
            format!("{}{}", prefix.trim_end_matches('/'), format!("/{}", info.asset_url))
        } else {
            info.asset_url.clone()
        };
        (url, String::new())
    };

    let staged_exe = update_dir.join("NetPulse_update.exe");
    if info.is_zip {
        let zip_path = update_dir.join("NetPulse_update.zip");
        winhttp_download_file(&dl_url, &headers, &zip_path, info.asset_size, on_progress)?;
        let extract_dir = update_dir.join("extracted");
        let _ = fs::remove_dir_all(&extract_dir);
        fs::create_dir_all(&extract_dir).map_err(|e| format!("创建解压目录失败: {e}"))?;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let status = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &format!(
                    "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                    zip_path.display(),
                    extract_dir.display()
                ),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| format!("解压更新包失败: {e}"))?;
        if !status.success() {
            return Err("解压便携更新包失败".into());
        }
        let found = find_exe_recursive(&extract_dir)
            .ok_or_else(|| "压缩包内未找到 NetPulse.exe".to_string())?;
        fs::copy(&found, &staged_exe).map_err(|e| format!("复制更新程序失败: {e}"))?;
        let _ = fs::remove_file(&zip_path);
        let _ = fs::remove_dir_all(&extract_dir);
    } else {
        winhttp_download_file(&dl_url, &headers, &staged_exe, info.asset_size, on_progress)?;
    }

    // Verify valid Windows PE executable ("MZ" header & >= 512 KB) before allowing swap!
    let meta = fs::metadata(&staged_exe).map_err(|e| format!("校验更新文件失败: {e}"))?;
    if meta.len() < 512 * 1024 {
        let _ = fs::remove_file(&staged_exe);
        return Err("下载文件过小，可能并非有效可执行程序，已中止".into());
    }
    let head = fs::read(&staged_exe)
        .map_err(|e| format!("读取更新文件头失败: {e}"))?;
    if head.len() < 2 || head[0] != b'M' || head[1] != b'Z' {
        let _ = fs::remove_file(&staged_exe);
        return Err("下载文件校验失败（缺少 Windows PE 文件头），请检查镜像源或权限".into());
    }

    Ok(staged_exe)
}

fn find_exe_recursive(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_exe_recursive(&p) {
                return Some(found);
            }
        } else if p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("NetPulse.exe"))
        {
            return Some(p);
        }
    }
    None
}

/// Spawns a hidden self-replacement script that waits for the current process to exit,
/// atomically swaps `staged_exe` into `current_exe()` (with `.bak` rollback safety and
/// 10-second AV retry loop), and relaunches the new NetPulse automatically.
pub fn spawn_apply_update_script(staged_exe: &Path) -> Result<(), String> {
    let current_exe =
        std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))?;
    let pid = std::process::id();
    let script_path = staged_exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("apply_update.cmd");

    let cur_str = current_exe.display().to_string();
    let new_str = staged_exe.display().to_string();
    let bak_str = format!("{cur_str}.bak");

    let script = format!(
        "@echo off\r\n\
         setlocal\r\n\
         set \"CUR={cur_str}\"\r\n\
         set \"NEW={new_str}\"\r\n\
         set \"BAK={bak_str}\"\r\n\
         for /L %%i in (1,1,20) do (\r\n\
           tasklist /FI \"PID eq {pid}\" 2>NUL | find /I \"{pid}\" >NUL\r\n\
           if errorlevel 1 goto :DO_SWAP\r\n\
           timeout /t 1 /nobreak >NUL\r\n\
         )\r\n\
         :DO_SWAP\r\n\
         for /L %%r in (1,1,10) do (\r\n\
           if exist \"%BAK%\" del /F /Q \"%BAK%\" >NUL 2>&1\r\n\
           move /Y \"%CUR%\" \"%BAK%\" >NUL 2>&1\r\n\
           if exist \"%BAK%\" (\r\n\
             move /Y \"%NEW%\" \"%CUR%\" >NUL 2>&1\r\n\
             if exist \"%CUR%\" (\r\n\
               del /F /Q \"%BAK%\" >NUL 2>&1\r\n\
               start \"\" \"%CUR%\"\r\n\
               del /F /Q \"%~f0\" >NUL 2>&1\r\n\
               exit /b 0\r\n\
             ) else (\r\n\
               move /Y \"%BAK%\" \"%CUR%\" >NUL 2>&1\r\n\
             )\r\n\
           )\r\n\
           timeout /t 1 /nobreak >NUL\r\n\
         )\r\n\
         start \"\" \"%CUR%\"\r\n\
         del /F /Q \"%~f0\" >NUL 2>&1\r\n"
    );

    fs::write(&script_path, script).map_err(|e| format!("写入更新替换脚本失败: {e}"))?;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("cmd.exe")
        .args(["/C", &script_path.display().to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("启动更新替换脚本失败: {e}"))?;

    Ok(())
}
