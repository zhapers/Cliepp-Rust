//! Padanan `clipx/media.py`: ffprobe wrapper, run_quiet, Cancelled.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::config::{self, Error, Result};

#[derive(Debug)]
#[allow(dead_code)] // dipakai wave pipeline/render
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// `CREATE_NO_WINDOW`: app GUI (`windows_subsystem = "windows"`)
/// tidak punya konsol, jadi child console (ffmpeg/ffprobe/yt-dlp/
/// powershell/df) tanpa flag ini memunculkan jendela cmd sendiri —
/// popup saat app dibuka. Semua spawn di crate (selain main.rs/
/// updater.rs) wajib lewat helper ini; test audit di bawah menjaga.
#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Command tersembunyi; `extra_flags` hanya Windows (mis.
/// `CREATE_BREAKAWAY_FROM_JOB` untuk explorer), diabaikan OS lain.
pub(crate) fn hidden_command_with_flags(program: impl AsRef<OsStr>, extra_flags: u32) -> Command {
    #[allow(unused_mut)] // mut hanya dipakai cfg(windows)
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW | extra_flags);
    }
    #[cfg(not(windows))]
    let _ = extra_flags;
    command
}

pub(crate) fn hidden_command(program: impl AsRef<OsStr>) -> Command {
    hidden_command_with_flags(program, 0)
}

/// Spawn child dengan cek cancel di depan. shortcut: watcher thread
/// pembunuh saat cancel di tengah jalan belum diport (wave pipeline);
/// `run_quiet_cancellable` di bawah sudah poll+kill untuk jalur quiet.
pub fn child_process(
    args: &[OsString],
    cancel: Option<&AtomicBool>,
) -> std::result::Result<Child, Error> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(Error::Runtime("cancelled".to_string()));
    }
    let (program, rest) = args
        .split_first()
        .ok_or_else(|| Error::Runtime("empty command".to_string()))?;
    hidden_command(program)
        .args(rest)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Runtime(format!("{}: {e}", program.to_string_lossy())))
}

fn run_quiet_inner(args: &[OsString], cancel: Option<&AtomicBool>) -> Result<String> {
    let mut child = child_process(args, cancel)?;
    // Baca pipe di thread supaya output besar tidak deadlock.
    let stdout_thread = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer);
            buffer
        })
    });
    let stderr_thread = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer);
            buffer
        })
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Runtime("cancelled".to_string()));
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Runtime(format!(
                        "{} timed out after 60 seconds",
                        args[0].to_string_lossy()
                    )));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                return Err(Error::Runtime(format!(
                    "{}: {error}",
                    args[0].to_string_lossy()
                )))
            }
        }
    };
    let stdout = stdout_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    let stderr = stderr_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        let detail: String = stderr.trim().chars().take(800).collect();
        return Err(Error::Runtime(format!(
            "{} failed: {detail}",
            args[0].to_string_lossy()
        )));
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

/// Padanan `run_quiet`: timeout 60 detik, error sama teksnya.
pub fn run_quiet(args: &[OsString]) -> Result<String> {
    run_quiet_inner(args, None)
}

#[allow(dead_code)] // dipakai wave pipeline/render
pub fn run_quiet_cancellable(args: &[OsString], cancel: &AtomicBool) -> Result<String> {
    run_quiet_inner(args, Some(cancel))
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // dipakai wave pipeline/render
pub struct VideoInfo {
    pub path: PathBuf,
    pub duration: f64,
    pub width: i64,
    pub height: i64,
}

fn os_args(parts: &[&str], path: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = parts.iter().map(OsString::from).collect();
    args.push(path.as_os_str().to_os_string());
    args
}

pub fn has_audio(path: &Path) -> Result<bool> {
    let ffprobe = config::ffprobe()?;
    let mut args = vec![ffprobe.into_os_string()];
    args.extend(os_args(
        &[
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=index",
            "-of",
            "json",
        ],
        path,
    ));
    let raw = run_quiet(&args)?;
    parse_has_audio(&raw)
}

pub fn parse_has_audio(raw: &str) -> Result<bool> {
    let data: Value = serde_json::from_str(raw).map_err(|e| Error::Runtime(e.to_string()))?;
    Ok(data
        .get("streams")
        .and_then(Value::as_array)
        .is_some_and(|streams| !streams.is_empty()))
}

#[allow(dead_code)] // dipakai wave pipeline/render
pub fn probe(path: &Path) -> Result<VideoInfo> {
    let ffprobe = config::ffprobe()?;
    let mut args = vec![ffprobe.into_os_string()];
    args.extend(os_args(
        &[
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,duration:stream_side_data=rotation:format=duration",
            "-of",
            "json",
        ],
        path,
    ));
    let raw = run_quiet(&args)?;
    parse_probe(&raw, path)
}

/// Parse JSON ffprobe persis `probe` media.py: rotasi 90/270 menukar
/// lebar/tinggi, durasi stream lalu format.
#[allow(dead_code)] // dipakai wave pipeline/render
pub fn parse_probe(raw: &str, path: &Path) -> Result<VideoInfo> {
    let data: Value = serde_json::from_str(raw).map_err(|e| Error::Runtime(e.to_string()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let streams = data.get("streams").and_then(Value::as_array);
    let Some(stream) = streams.and_then(|s| s.first()) else {
        return Err(Error::Runtime(format!("no video stream in {name}")));
    };
    let mut width = stream.get("width").and_then(Value::as_i64).unwrap_or(0);
    let mut height = stream.get("height").and_then(Value::as_i64).unwrap_or(0);
    if let Some(sides) = stream.get("side_data_list").and_then(Value::as_array) {
        for side in sides {
            let rotation = side
                .get("rotation")
                .and_then(|v| {
                    v.as_f64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .map(|r| (r as i64).abs());
            if let Some(rotation) = rotation {
                if rotation % 180 == 90 {
                    std::mem::swap(&mut width, &mut height);
                }
            }
        }
    }
    let mut duration = 0.0f64;
    for value in [
        stream.get("duration"),
        data.get("format").and_then(|f| f.get("duration")),
    ] {
        let parsed = value.and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        });
        if let Some(parsed) = parsed {
            duration = parsed;
            break;
        }
    }
    if duration <= 0.0 {
        return Err(Error::Runtime(format!("could not read duration of {name}")));
    }
    if width <= 0 || height <= 0 {
        return Err(Error::Runtime(format!("could not read size of {name}")));
    }
    Ok(VideoInfo {
        path: path.to_path_buf(),
        duration,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_parse_rotation_and_duration() {
        let info = parse_probe(
            r#"{"streams":[{"width":1920,"height":1080,"duration":"12.5",
                "side_data_list":[{"rotation":-90}]}],"format":{"duration":"99"}}"#,
            Path::new("/x/video.mp4"),
        )
        .unwrap();
        assert_eq!((info.width, info.height), (1080, 1920));
        assert_eq!(info.duration, 12.5);
        // Durasi format jadi fallback.
        let info = parse_probe(
            r#"{"streams":[{"width":640,"height":360}],"format":{"duration":"3.25"}}"#,
            Path::new("/x/video.mp4"),
        )
        .unwrap();
        assert_eq!(info.duration, 3.25);
        assert!(parse_probe(r#"{"streams":[]}"#, Path::new("/x/a.mp4")).is_err());
        assert!(parse_probe(
            r#"{"streams":[{"width":0,"height":0,"duration":"1"}]}"#,
            Path::new("/x/a.mp4")
        )
        .is_err());
    }

    #[test]
    fn has_audio_parse() {
        assert!(parse_has_audio(r#"{"streams":[{"index":1}]}"#).unwrap());
        assert!(!parse_has_audio(r#"{"streams":[]}"#).unwrap());
        assert!(!parse_has_audio(r#"{}"#).unwrap());
    }

    #[test]
    fn run_quiet_failure_text() {
        // check.py test_probe_timeout: teks timeout sama; di sini jalur
        // gagal cepat (timeout 60s tidak dijalankan di test).
        let args: Vec<OsString> = vec!["false".into()];
        let error = run_quiet(&args).unwrap_err();
        assert_eq!(error.to_string(), "false failed: ");
        let cancel = AtomicBool::new(true);
        let error = run_quiet_cancellable(&args, &cancel).unwrap_err();
        assert_eq!(error.to_string(), "cancelled");
    }

    #[test]
    fn audit_spawn_tersembunyi() {
        // Popup cmd Windows: tidak ada Command::new/creation_flags/
        // powershell di luar media.rs (helper), main.rs, updater.rs.
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(&src).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.extension().is_none_or(|ext| ext != "rs")
                || matches!(name.as_str(), "media.rs" | "main.rs" | "updater.rs")
            {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for needle in ["command::new", "creation_flags", "powershell"] {
                assert!(
                    !text.to_lowercase().contains(needle),
                    "{name} mengandung {needle}: spawn wajib lewat media::hidden_command"
                );
            }
        }
    }
}
