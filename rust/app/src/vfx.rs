//! Padanan `clipx/vfx.py`: potongan graph ASS animasi + branding
//! ffmpeg bersama. Tanpa pipeline render kedua; `compose` masuk
//! `reframe::render_clip` jalur branding normal persis.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Value};

use crate::captions;
use crate::config::{self, Error, Result};
use crate::media;
use crate::reframe::{self, RenderOptions};

fn py_g(value: f64) -> String {
    captions::py_g(value)
}

fn py_round(value: f64) -> i64 {
    captions::py_round(value)
}

/// Padanan `hook_slam_frame`: (scale, opacity, motion), dicerminkan
/// literal di core.js asli.
pub fn hook_slam_frame(t: f64, duration: f64) -> (f64, f64, f64) {
    let enter = 0.35f64.min(duration / 2.0);
    let fade = enter.max(duration - 0.5);
    let motion = if t >= enter {
        0.0
    } else {
        2f64.powf(-10.0 * t.max(0.0) / enter)
    };
    let alpha = ((duration - t) / (duration - fade).max(0.001)).clamp(0.0, 1.0);
    (
        1.0 + 0.8 * motion,
        alpha,
        if t < enter { motion } else { 1.0 - alpha },
    )
}

/// Padanan `hook_slam_tags` (implementasi captions.rs wave 2).
pub fn hook_slam_tags(duration: f64) -> String {
    captions::hook_slam_tags(duration)
}

/// Padanan `outro_transition_graph`: xfade + acrossfade (+hex opsional).
pub fn outro_transition_graph(
    main_duration: f64,
    outro_duration: f64,
    transition_duration: f64,
    hex: bool,
    size: (i64, i64),
) -> (String, f64) {
    let seconds = transition_duration.min(main_duration).min(outro_duration);
    let offset = main_duration - seconds;
    let mut graph = format!(
        "[mainv]fps=30,settb=AVTB,setsar=1,format=yuv420p[mxf];\
         [outrov]fps=30,settb=AVTB,setsar=1,format=yuv420p[oxf];\
         [mxf][oxf]xfade=transition=fade:duration={seconds:.6}:offset={offset:.6}[joined];\
         [maina][outroa]acrossfade=d={seconds:.6}:c1=tri:c2=tri[joineda]"
    );
    if hex {
        // Satu frame prosedural di loop buffer ffmpeg; tanpa PNG/cache disk.
        let (w, h) = size;
        let edge = "lt(abs(mod(Y,48)-24),1)*lt(abs(mod(X+24*floor(Y/48),48)-24),16)+lt(abs(abs(mod(X+24*floor(Y/48),48)-24)-(24-abs(mod(Y,48)-24)/3)),1)";
        graph += &format!(
            ";color=c=0xffd166:s=270x480:r=30:d=0.033333,format=rgba,\
             geq=r=255:g=209:b=102:a='64*min(1,{edge})',scale={w}:{h},\
             loop=loop=-1:size=1:start=0,setpts=N/30/TB,trim=duration={seconds:.6},\
             fade=t=in:st=0:d={:.6}:alpha=1,\
             fade=t=out:st={:.6}:d={:.6}:alpha=1,\
             setpts=PTS+{offset:.6}/TB[hex];\
             [joined][hex]overlay=eof_action=pass:enable='between(t,{offset:.6},{main_duration:.6})'[joinv]",
            seconds / 3.0,
            seconds * 2.0 / 3.0,
            seconds / 3.0
        );
    } else {
        graph += ";[joined]null[joinv]";
    }
    (graph, seconds)
}

/// Padanan `sfx_mix_graph`: mix SFX ter-delay ke audio utama.
pub fn sfx_mix_graph(
    audio: &str,
    sounds: &[(i64, f64)],
    duration: f64,
    main_gain: f64,
    sfx_gain: f64,
) -> Result<String> {
    for value in [main_gain, sfx_gain] {
        if !value.is_finite() || !(0.0..=2.0).contains(&value) {
            return Err(Error::value("audio gain needs 0..2"));
        }
    }
    let norm = "aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo";
    let mut graph = format!("{audio}{norm},volume={}[vfxbase]", py_g(main_gain));
    let mut labels = "[vfxbase]".to_string();
    for (index, at) in sounds {
        let ms = py_round(at.max(0.0) * 1000.0);
        graph += &format!(
            ";[{index}:a]{norm},asetpts=PTS-STARTPTS,volume={},adelay={ms}|{ms}[sfx{index}]",
            py_g(sfx_gain)
        );
        labels += &format!("[sfx{index}]");
    }
    graph += &format!(
        ";{labels}amix=inputs={}:normalize=0:duration=first,\
         alimiter=limit=0.95:level=0:latency=1,atrim=duration={duration:.6}[vfxa]",
        1 + sounds.len()
    );
    Ok(graph)
}

#[allow(clippy::too_many_arguments)]
fn ass_header(
    w: i64,
    h: i64,
    size: &str,
    color: &str,
    outline_color: &str,
    bold: i64,
    outline: &str,
    shadow: &str,
    margin: i64,
) -> String {
    captions::ASS_HEADER
        .replace("{w}", &w.to_string())
        .replace("{h}", &h.to_string())
        .replace("{font}", "Arial")
        .replace("{size}", size)
        .replace("{color}", color)
        .replace("{outline_color}", outline_color)
        .replace("{bold}", &bold.to_string())
        .replace("{outline}", outline)
        .replace("{shadow}", shadow)
        .replace("{margin}", &margin.to_string())
}

/// Padanan `cta_ass`: tulis ASS panah+ring CTA outro, kembalikan
/// waktu klik.
pub fn cta_ass(
    path: &Path,
    size: (i64, i64),
    total: f64,
    outro_start: f64,
    cta: &Value,
    click_at: Option<f64>,
) -> Result<f64> {
    let (w, h) = size;
    let at = outro_start.max((total - 0.2).min(click_at.unwrap_or(total - 1.5)));
    let start = outro_start.max(at - 0.6);
    let x = w as f64 * cta.get("x").and_then(Value::as_f64).unwrap_or(0.5);
    let y = h as f64 * cta.get("y").and_then(Value::as_f64).unwrap_or(0.7);
    let k = h as f64 / 1920.0;
    let header = ass_header(w, h, "40", "&HFFFFFF&", "&H100F0E&", 0, "2", "1", 0);
    let arrow = "m 0 0 l 0 38 10 29 18 46 25 42 17 26 31 25 0 0";
    let mut body = String::new();
    let segments: [(f64, f64, String); 3] = [
        (
            start,
            at,
            format!(
                "\\move({},{},{},{},0,{})",
                py_g(x + 120.0 * k),
                py_g(y + 120.0 * k),
                py_g(x),
                py_g(y),
                py_round((at - start) * 1000.0)
            ),
        ),
        (
            at,
            (at + 0.12).min(total),
            format!(
                "\\pos({},{})\\fscx{}\\fscy{}",
                py_g(x),
                py_g(y),
                py_g(90.0 * k),
                py_g(90.0 * k)
            ),
        ),
        (at + 0.12, total, format!("\\pos({},{})", py_g(x), py_g(y))),
    ];
    for (a, b, tags) in segments {
        if b > a {
            body += &format!(
                "Dialogue: 90,{},{},Cap,,0,0,0,,{{\\an7\\bord2\\shad2\\1c&HFFFFFF&\\3c&H0E0F10&\\fscx{}\\fscy{}{tags}\\p1}}{arrow}\n",
                captions::ass_time(a),
                captions::ass_time(b),
                py_g(100.0 * k),
                py_g(100.0 * k)
            );
        }
    }
    let ring = "m 24 0 b 37 0 48 11 48 24 48 37 37 48 24 48 11 48 0 37 0 24 0 11 11 0 24 0";
    body += &format!(
        "Dialogue: 89,{},{},Cap,,0,0,0,,{{\\an5\\pos({},{})\\bord{}\\shad0\\1a&HFF&\\3c&H66D1FF&\\fscx{}\\fscy{}\\t(0,400,\\fscx{}\\fscy{}\\3a&HFF&)\\p1}}{ring}\n",
        captions::ass_time(at),
        captions::ass_time(total.min(at + 0.4)),
        py_g(x),
        py_g(y),
        py_g(3.0 * k),
        py_g(40.0 * k),
        py_g(40.0 * k),
        py_g(180.0 * k),
        py_g(180.0 * k)
    );
    std::fs::write(path, header + &body).map_err(|e| Error::io(path, &e))?;
    Ok(at)
}

/// Padanan `generated_outro`: cache satu kartu outro buatan ffmpeg;
/// slot still-outro menahannya 3 dtk. `cache_dir` =
/// `Storage::outro_cache_dir()` pemanggil (di dalam folder data).
#[allow(clippy::too_many_arguments)]
pub fn generated_outro(
    thumb: &Path,
    outro: &Value,
    size: (i64, i64),
    channel: &str,
    cancel: Option<&AtomicBool>,
    cache_dir: &Path,
) -> Result<PathBuf> {
    config::validate_branding(&json!({"outro": outro}), None)?;
    if !thumb.is_file() {
        return Err(Error::value(format!(
            "outro thumbnail file not found: {}",
            config::path_str(thumb)
        )));
    }
    let generated = outro.get("generate").cloned().unwrap_or_else(|| json!({}));
    let name = generated
        .get("channel")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if channel.is_empty() {
                thumb
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                channel.to_string()
            }
        });
    let text = generated
        .get("cta_text")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Ikuti channel")
        .to_string();
    let cta = outro.get("cta").cloned().unwrap_or_else(|| json!({}));
    let (w, h) = size;
    let metadata = std::fs::metadata(thumb).map_err(|e| Error::io(thumb, &e))?;
    let mtime_ns = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // Kunci cache internal: komponen sama asli (path, mtime, size,
    // ukuran, nama, teks, cta, versi 1).
    let key_source = format!(
        "[{:?},{mtime_ns},{},[{w},{h}],{:?},{:?},{cta},1]",
        config::path_str(&config::resolve_path(thumb)),
        metadata.len(),
        name,
        text
    );
    let key = &crate::project::sha256_hex(key_source.as_bytes())[..24];
    std::fs::create_dir_all(cache_dir).map_err(|e| Error::io(cache_dir, &e))?;
    let target = cache_dir.join(format!("{key}.png"));
    if target.is_file() {
        return Ok(target);
    }
    let work = cache_dir.join(format!(
        "card-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&work).map_err(|e| Error::io(&work, &e))?;
    let outcome = generated_outro_inner(thumb, &work, size, &name, &text, &cta, cancel);
    let result = match outcome {
        Ok(()) => {
            let card = work.join("card.png");
            match std::fs::rename(&card, &target) {
                Ok(()) => Ok(target),
                Err(error) => Err(Error::io(&target, &error)),
            }
        }
        Err(error) => Err(error),
    };
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn generated_outro_inner(
    thumb: &Path,
    work: &Path,
    size: (i64, i64),
    name: &str,
    text: &str,
    cta: &Value,
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    let (w, h) = size;
    let x = w as f64 * cta.get("x").and_then(Value::as_f64).unwrap_or(0.5);
    let y = h as f64 * cta.get("y").and_then(Value::as_f64).unwrap_or(0.7);
    // Tombol tetap terlihat walau target kursor di tepi frame.
    let box_ = [
        0.0f64.max(x - w as f64 * 0.3),
        0.0f64.max(y - h as f64 * 0.035),
        (w as f64).min(x + w as f64 * 0.3),
        (h as f64).min(y + h as f64 * 0.035),
    ];
    let header = ass_header(
        w,
        h,
        &captions::py_float_str(64.0 * h as f64 / 1920.0),
        "&HF3F1EC&",
        "&H100F0E&",
        -1,
        "0",
        "0",
        py_round(w as f64 * 0.08),
    );
    let ass = header
        + &format!(
            "Dialogue: 0,0:00:00.00,0:00:03.00,Cap,,0,0,0,,{{\\an5\\pos({},{})\\fs{}}}{}\n",
            py_g(w as f64 / 2.0),
            py_g(h as f64 * 0.59),
            py_g(72.0f64.min(1500.0 / (name.chars().count().max(1) as f64)) * h as f64 / 1920.0),
            captions::escape_text(name)
        )
        + &format!(
            "Dialogue: 0,0:00:00.00,0:00:03.00,Cap,,0,0,0,,{{\\an7\\pos(0,0)\\1c&H66D1FF&\\p1}}{}\n",
            captions::hook_rectangle(box_, 0.3)
        )
        + &format!(
            "Dialogue: 1,0:00:00.00,0:00:03.00,Cap,,0,0,0,,{{\\an5\\pos({},{})\\1c&H0E0F10&\\fs{}}}{}\n",
            py_g((box_[0] + box_[2]) / 2.0),
            py_g((box_[1] + box_[3]) / 2.0),
            py_g(54.0f64.min(1000.0 / (text.chars().count().max(1) as f64)) * h as f64 / 1920.0),
            captions::escape_text(text)
        );
    let ass_path = work.join("card.ass");
    std::fs::write(&ass_path, ass).map_err(|e| Error::io(&ass_path, &e))?;
    let tw = (2).max((w as f64 * 0.84 / 2.0) as i64 * 2);
    let th = (2).max((h as f64 * 0.4 / 2.0) as i64 * 2);
    let graph = format!(
        "[0:v]scale={tw}:{th}:force_original_aspect_ratio=increase,crop={tw}:{th},setsar=1[thumb];\
         color=c=0x100f0e:s={w}x{h}:d=1[bg];[bg][thumb]overlay=(W-w)/2:{},\
         subtitles=card.ass,format=rgb24[out]",
        py_round(h as f64 * 0.12)
    );
    let ffmpeg = config::ffmpeg()?;
    let mut args = vec![ffmpeg.into_os_string()];
    for part in ["-v", "error", "-nostdin", "-y", "-i"] {
        args.push(OsString::from(part));
    }
    args.push(config::resolve_path(thumb).into_os_string());
    for part in [
        "-filter_complex_threads",
        "1",
        "-filter_complex",
        &graph,
        "-map",
        "[out]",
        "-frames:v",
        "1",
        "-threads",
        "1",
        "card.png",
    ] {
        args.push(OsString::from(part));
    }
    // child_process asli: cwd work, stdout buang, stderr pipe.
    let mut child = std::process::Command::new(&args[0])
        .args(&args[1..])
        .current_dir(work)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| Error::Runtime(format!("{}: {e}", args[0].to_string_lossy())))?;
    let stderr_thread = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = pipe.read_to_end(&mut buffer);
            buffer
        })
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Runtime("outro generation cancelled".to_string()));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) => return Err(Error::Runtime(error.to_string())),
        }
    };
    let stderr = stderr_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(Error::Runtime("outro generation cancelled".to_string()));
    }
    if !status.success() {
        return Err(Error::Runtime(
            String::from_utf8_lossy(&stderr).trim().to_string(),
        ));
    }
    Ok(())
}

/// Padanan `compose`: pintu masuk render_clip jalur branding normal.
#[allow(clippy::too_many_arguments)]
pub fn compose(
    main_video: &Path,
    outro_path: &Path,
    hook_text: &str,
    sfx_hook_path: Option<&Path>,
    sfx_transition_path: Option<&Path>,
    sfx_click_path: Option<&Path>,
    main_gain: f64,
    sfx_gain: f64,
    out: &Path,
    outro_cache_dir: Option<&Path>,
) -> Result<PathBuf> {
    if !main_video.is_file() {
        return Err(Error::value(format!(
            "main file not found: {}",
            config::path_str(main_video)
        )));
    }
    let sfx_entry = |path: Option<&Path>| {
        json!({
            "enabled": path.is_some(),
            "path": path.map(|p| config::path_str(&config::resolve_path(p))).unwrap_or_default(),
        })
    };
    let branding = json!({
        "outro": {
            "enabled": true,
            "path": config::path_str(&config::resolve_path(outro_path)),
            "transition": "dissolve",
            "hex": true,
        },
        "hook": {
            "enabled": true, "animation": "slam", "duration": 3.25,
            "shape": "outline", "color": "#ffd166", "y": 0.5,
        },
        "sfx": {
            "hook": sfx_entry(sfx_hook_path),
            "transition": sfx_entry(sfx_transition_path),
            "click": sfx_entry(sfx_click_path),
            "main_gain": main_gain,
            "sfx_gain": sfx_gain,
        },
    });
    config::validate_branding(&branding, None)?;
    let info = media::probe(main_video)?;
    let clip = json!({"start": 0, "end": info.duration, "hook": hook_text});
    let mut options = RenderOptions {
        captions: false,
        branding: Some(&branding),
        outro_cache_dir,
        ..RenderOptions::default()
    };
    reframe::render_clip(main_video, &info, &clip, &[], out, "blur", &mut options)?;
    Ok(out.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_dan_frame() {
        // check.py test_vfx (assertion graph/frame).
        let (scale, alpha, motion) = hook_slam_frame(0.0, 3.25);
        assert!((scale - 1.8).abs() < 1e-9 && alpha == 1.0 && motion == 1.0);
        let (graph, seconds) = outro_transition_graph(10.0, 3.0, 0.75, false, (1080, 1920));
        assert_eq!(seconds, 0.75);
        assert!(graph.contains("xfade=transition=fade:duration=0.750000:offset=9.250000"));
        assert!(graph.ends_with("[joined]null[joinv]"));
        let (graph, _) = outro_transition_graph(10.0, 3.0, 0.75, true, (1080, 1920));
        assert!(graph.contains("[hex]") && graph.contains("geq="));
        let graph = sfx_mix_graph("[0:a]", &[(2, 0.5)], 10.0, 1.0, 0.8).unwrap();
        assert!(graph.contains("adelay=500|500"));
        assert!(graph.contains("amix=inputs=2"));
        assert!(sfx_mix_graph("[0:a]", &[], 1.0, 3.0, 1.0).is_err());
        assert!(hook_slam_tags(3.25).contains("\\fad(0,500)"));
    }
}
