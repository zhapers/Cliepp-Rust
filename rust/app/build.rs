// Label build versi+hash (pelajaran GT-Review): tanpa label, exe lama vs
// build perbaikan tidak bisa dibedakan di PC Sul.
use std::path::Path;
use std::process::Command;

/// Icon Tauri tersimpan teks `.b64` (snapshot push hanya UTF-8,
/// ADR-017); decode di sini supaya build lokal/CI tanpa langkah
/// manual. Hasil decode gitignored, jangan commit binary-nya.
fn decode_icon(name: &str) {
    let source = Path::new("icons").join(format!("{name}.b64"));
    let target = Path::new("icons").join(name);
    println!("cargo:rerun-if-changed={}", source.display());
    let text =
        std::fs::read_to_string(&source).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
    let bytes = base64_decode(&text);
    if std::fs::read(&target).ok().as_deref() != Some(bytes.as_slice()) {
        std::fs::write(&target, &bytes).unwrap_or_else(|e| panic!("{}: {e}", target.display()));
    }
}

fn base64_decode(text: &str) -> Vec<u8> {
    let mut values = Vec::new();
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => panic!("base64 tidak valid: byte {byte}"),
        };
        values.push(value);
    }
    let mut out = Vec::new();
    for chunk in values.chunks(4) {
        let mut acc: u32 = 0;
        for (index, value) in chunk.iter().enumerate() {
            acc |= (*value as u32) << (18 - 6 * index);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    out
}

fn main() {
    decode_icon("icon.png");
    decode_icon("icon.ico");
    tauri_build::build();
    let hash = std::env::var("GITHUB_SHA")
        .ok()
        .filter(|s| s.len() >= 7)
        .map(|s| s[..7].to_string())
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "--short=7", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "dev".to_string());
    println!("cargo:rustc-env=CLIEPP_GIT_HASH={hash}");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
}
