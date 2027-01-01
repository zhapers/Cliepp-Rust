//! Padanan `clipx/fetch.py`: unduh satu video HTTP(S) ke folder impor.
//! Asli memakai library yt_dlp in-process; Rust memanggil binary
//! eksternal `yt-dlp` subprocess (ADR-006, dibundel installer di
//! `tools/yt-dlp.exe`, pin versi+SHA-256 di packaging). Opsi sama:
//! format `bv*[height<=1080]+ba/b[height<=1080]`, merge mp4,
//! noplaylist, socket_timeout 30, cookiefile opsional, progress
//! 0..0,95 lalu 1,0 saat selesai. Cancel membunuh + reap child
//! (ADR-016). Update yt-dlp hanya lewat `update_yt_dlp` eksplisit
//! (tombol user), tidak pernah otomatis.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Value};

use crate::config::{self, Error, Result};

/// Temukan binary yt-dlp: env `YT_DLP` -> `tools/` samping exe
/// (layout terpasang) -> samping exe -> PATH.
pub fn find_yt_dlp() -> Option<PathBuf> {
    if let Ok(env) = std::env::var("YT_DLP") {
        let path = PathBuf::from(&env);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(root) = config::exe_dir() {
        for candidate in [
            root.join("tools").join("yt-dlp.exe"),
            root.join("tools").join("yt-dlp"),
            root.join("yt-dlp.exe"),
            root.join("yt-dlp"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    config::find_in_path("yt-dlp")
}

pub fn yt_dlp() -> Result<PathBuf> {
    find_yt_dlp().ok_or_else(|| {
        Error::Runtime("yt-dlp not found next to the app (tools/yt-dlp.exe) or on PATH".to_string())
    })
}

fn valid_url(url: &str) -> bool {
    // urlsplit asli: scheme http/https + hostname ada.
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !matches!(scheme.to_lowercase().as_str(), "http" | "https") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    !host.is_empty()
}

/// Argumen yt-dlp persis opsi asli (untuk differential test).
pub fn download_args(
    url: &str,
    dest_dir: &Path,
    cookies: Option<&Path>,
    ffmpeg: &Path,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--no-playlist",
        "--quiet",
        "--no-warnings",
        "--socket-timeout",
        "30",
        "--newline",
        "--progress",
        "-f",
        "bv*[height<=1080]+ba/b[height<=1080]",
        "--merge-output-format",
        "mp4",
        "--ffmpeg-location",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    args.push(ffmpeg.as_os_str().to_os_string());
    args.push(OsString::from("-o"));
    args.push(dest_dir.join("%(id)s.%(ext)s").into_os_string());
    if let Some(cookies) = cookies {
        args.push(OsString::from("--cookies"));
        args.push(cookies.as_os_str().to_os_string());
    }
    args.push(OsString::from("--"));
    args.push(OsString::from(url));
    args
}

/// Parse persen baris progress yt-dlp `[download]  45.2% of ...`.
fn progress_fraction(line: &str) -> Option<f64> {
    let rest = line.strip_prefix("[download]")?.trim_start();
    let percent = rest.split('%').next()?.trim().parse::<f64>().ok()?;
    Some((percent / 100.0).clamp(0.0, 1.0))
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

/// Padanan `download`: kembalikan path file hasil merge (resolve).
/// `on_event` menerima `{stage, message, progress}` sama asli.
pub fn download(
    url: &str,
    dest_dir: &Path,
    cookies: Option<&Path>,
    on_event: Option<&(dyn Fn(Value) + Sync)>,
    cancel: Option<&AtomicBool>,
) -> Result<PathBuf> {
    if !valid_url(url) {
        return Err(Error::value("only http/https video URLs are supported"));
    }
    if cancelled(cancel) {
        return Err(Error::Runtime("download cancelled".to_string()));
    }
    let binary = yt_dlp()?;
    let ffmpeg = config::ffmpeg()?;
    std::fs::create_dir_all(dest_dir).map_err(|e| Error::io(dest_dir, &e))?;
    let before: HashSet<PathBuf> = std::fs::read_dir(dest_dir)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    let args = download_args(url, dest_dir, cookies, &ffmpeg);
    let mut child = crate::media::hidden_command(&binary)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Runtime(format!("{}: {e}", config::path_str(&binary))))?;
    // stderr dibaca thread, dibatasi ekor 8 KB (ADR-016).
    let stderr_thread = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut tail: Vec<u8> = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                match pipe.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        tail.extend_from_slice(&buffer[..n]);
                        if tail.len() > 8192 {
                            tail.drain(..tail.len() - 8192);
                        }
                    }
                }
            }
            tail
        })
    });
    let mut failure: Option<Error> = None;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines() {
            if cancelled(cancel) {
                failure = Some(Error::Runtime("download cancelled".to_string()));
                break;
            }
            let Ok(line) = line else { break };
            if let (Some(fraction), Some(on_event)) = (progress_fraction(&line), on_event) {
                on_event(json!({
                    "stage": "download",
                    "message": "downloading",
                    "progress": (fraction * 0.95).min(0.95),
                }));
            }
        }
    }
    if failure.is_some() {
        let _ = child.kill();
    }
    let status = child.wait();
    let stderr = stderr_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    if let Some(error) = failure {
        return Err(error);
    }
    if cancelled(cancel) {
        return Err(Error::Runtime("download cancelled".to_string()));
    }
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => {
            let text = String::from_utf8_lossy(&stderr);
            let detail = text
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("yt-dlp failed")
                .trim()
                .chars()
                .take(500)
                .collect::<String>();
            return Err(Error::Runtime(format!(
                "yt-dlp exited with {}: {detail}",
                status.code().unwrap_or(-1)
            )));
        }
        Err(error) => {
            return Err(Error::Runtime(format!(
                "{}: {error}",
                config::path_str(&binary)
            )))
        }
    }
    // Kandidat: file baru di dest, .mp4 diutamakan (merge_output_format).
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(dest_dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_file() && !before.contains(path))
                .collect()
        })
        .unwrap_or_default();
    candidates.sort_by_key(|path| {
        (
            path.extension()
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("mp4")),
            path.clone(),
        )
    });
    // File lama yang ditimpa unduhan sama id: terima .mp4 mana pun
    // bila tidak ada file baru (padanan candidates asli).
    if candidates.is_empty() {
        candidates = before
            .into_iter()
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
            })
            .collect();
        candidates.sort();
    }
    let Some(path) = candidates.into_iter().next() else {
        return Err(Error::Runtime(
            "download finished without a merged video file".to_string(),
        ));
    };
    if let Some(on_event) = on_event {
        on_event(json!({
            "stage": "download",
            "message": "download complete",
            "progress": 1.0,
        }));
    }
    Ok(config::resolve_path(&path))
}

/// Update yt-dlp (`yt-dlp -U`) HANYA aksi eksplisit user (tombol).
/// Tidak dipanggil otomatis dari jalur mana pun.
pub fn update_yt_dlp(cancel: Option<&AtomicBool>) -> Result<String> {
    if cancelled(cancel) {
        return Err(Error::Runtime("download cancelled".to_string()));
    }
    let binary = yt_dlp()?;
    let args = vec![binary.clone().into_os_string(), OsString::from("-U")];
    crate::media::run_quiet_cancellable(&args, cancel.unwrap_or(&AtomicBool::new(false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_dan_args() {
        assert!(valid_url("https://www.youtube.com/watch?v=x"));
        assert!(valid_url("http://127.0.0.1:8080/v.mp4"));
        assert!(!valid_url("ftp://example.com/v.mp4"));
        assert!(!valid_url("https:///v.mp4"));
        assert!(!valid_url("bukan url"));
        let args = download_args(
            "https://example.com/v",
            Path::new("/tmp/impor"),
            None,
            Path::new("/usr/bin/ffmpeg"),
        );
        let text: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(text.contains(&"bv*[height<=1080]+ba/b[height<=1080]".to_string()));
        let expected = Path::new("/tmp/impor").join("%(id)s.%(ext)s");
        assert!(text.contains(&expected.to_string_lossy().into_owned()));
        assert_eq!(text.last().unwrap(), "https://example.com/v");
        assert_eq!(progress_fraction("[download]  45.2% of 10MiB"), Some(0.452));
        assert_eq!(progress_fraction("[Merger] Merging formats"), None);
        // Error URL sama asli sebelum binary dicari.
        let error = download("ftp://x/y", Path::new("/tmp"), None, None, None).unwrap_err();
        assert_eq!(
            error.to_string(),
            "only http/https video URLs are supported"
        );
    }
}
