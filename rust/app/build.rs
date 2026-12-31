// Label build versi+hash (pelajaran GT-Review): tanpa label, exe lama vs
// build perbaikan tidak bisa dibedakan di PC Sul.
use std::process::Command;

fn main() {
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
