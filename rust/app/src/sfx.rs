//! Padanan `clipx/sfx.py`: katalog SFX builtin prosedural 48 kHz stereo.
//!
//! Sintesis numpy diporting std-only f64 (dep baru 0). Catatan paritas:
//! Python menyemai RNG dari `abs(hash(sfx_id))`, dan `hash()` string
//! Python teracak per proses, jadi SFX ber-noise aslinya sendiri tidak
//! deterministik antar-run; di sini seed deterministik dari id
//! (FNV-1a + SplitMix64 + Box-Muller). SFX tanpa noise (pop_bubble,
//! vine_boom, ding_chime, notify_ping, news_alert) identik sampel.
//! WAV ditulis atomic tmp+rename, header 44 byte sama modul `wave`.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::config::{self, Error, Result};
use crate::storage::Storage;

pub const SAMPLE_RATE: u32 = 48_000;
pub const PEAK_LINEAR: f64 = 0.84;

#[derive(Debug, Clone, Copy)]
pub struct SfxMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub category_label: &'static str,
    pub description: &'static str,
    pub duration: f64,
}

pub const SFX_CATALOG: &[SfxMeta] = &[
    SfxMeta {
        id: "whoosh_fast",
        name: "Whoosh Cepat",
        category: "transition",
        category_label: "Transisi",
        description: "Angin transisi cepat untuk teks atau ganti adegan",
        duration: 0.32,
    },
    SfxMeta {
        id: "swoosh_soft",
        name: "Swoosh Halus",
        category: "transition",
        category_label: "Transisi",
        description: "Transisi udara lembut untuk podcast & edukasi",
        duration: 0.42,
    },
    SfxMeta {
        id: "riser_whoosh",
        name: "Riser Tension",
        category: "transition",
        category_label: "Transisi",
        description: "Suara menanjak sebelum punchline atau reveal",
        duration: 0.85,
    },
    SfxMeta {
        id: "rewind_zip",
        name: "Rewind / Tape Zip",
        category: "transition",
        category_label: "Transisi",
        description: "Efek mundur cepat ala kaset/timeline",
        duration: 0.38,
    },
    SfxMeta {
        id: "boom_impact",
        name: "Cinematic Boom",
        category: "impact",
        category_label: "Hentakan",
        description: "Sub-bass dalam untuk judul hentak atau klimaks",
        duration: 0.75,
    },
    SfxMeta {
        id: "vine_boom",
        name: "Bass Hit Meme",
        category: "impact",
        category_label: "Hentakan",
        description: "Hentakan bass ikonik untuk momen lucu/kaget",
        duration: 0.65,
    },
    SfxMeta {
        id: "slam_hit",
        name: "Slam Punch",
        category: "impact",
        category_label: "Hentakan",
        description: "Pukulan rapat + sub cepat untuk animasi Hentak",
        duration: 0.40,
    },
    SfxMeta {
        id: "glitch_cut",
        name: "Digital Glitch",
        category: "impact",
        category_label: "Hentakan",
        description: "Statik digital pendek untuk highlight gaming/edit",
        duration: 0.24,
    },
    SfxMeta {
        id: "pop_bubble",
        name: "Pop Gelembung",
        category: "ui",
        category_label: "Pop & UI",
        description: "Pop renyah saat teks atau stiker muncul",
        duration: 0.14,
    },
    SfxMeta {
        id: "click_tick",
        name: "Klik CTA",
        category: "ui",
        category_label: "Pop & UI",
        description: "Klik mekanis tajam untuk tombol & cursor outro",
        duration: 0.08,
    },
    SfxMeta {
        id: "type_key",
        name: "Ketik Mesin Tik",
        category: "ui",
        category_label: "Pop & UI",
        description: "Ketukan tombol singkat untuk teks faktual",
        duration: 0.07,
    },
    SfxMeta {
        id: "camera_shutter",
        name: "Shutter Kamera",
        category: "ui",
        category_label: "Pop & UI",
        description: "Jepretan kamera untuk freeze-frame atau foto",
        duration: 0.18,
    },
    SfxMeta {
        id: "ding_chime",
        name: "Ding / Chime",
        category: "callout",
        category_label: "Notifikasi",
        description: "Lonceng bersih saat tips atau jawaban benar muncul",
        duration: 0.55,
    },
    SfxMeta {
        id: "notify_ping",
        name: "Notifikasi Ping",
        category: "callout",
        category_label: "Notifikasi",
        description: "Ping dua nada modern untuk callout & pesan",
        duration: 0.36,
    },
    SfxMeta {
        id: "news_alert",
        name: "Breaking Alert",
        category: "callout",
        category_label: "Notifikasi",
        description: "Nada perhatian cepat untuk hook berita & fakta",
        duration: 0.52,
    },
];

fn meta_of(sfx_id: &str) -> Option<&'static SfxMeta> {
    SFX_CATALOG.iter().find(|item| item.id == sfx_id)
}

fn unknown(sfx_id: &str) -> Error {
    Error::value(format!("unknown builtin sfx: {sfx_id}"))
}

/// RNG deterministik pengganti `np.random.default_rng(hash(id))`.
struct Rng {
    state: u64,
    spare: Option<f64>,
}

impl Rng {
    fn seeded(sfx_id: &str) -> Self {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in sfx_id.bytes() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Rng {
            state: hash,
            spare: None,
        }
    }
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn uniform(&mut self) -> f64 {
        // (0, 1] supaya log aman.
        1.0 - (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn normal(&mut self) -> f64 {
        if let Some(spare) = self.spare.take() {
            return spare;
        }
        let radius = (-2.0 * self.uniform().ln()).sqrt();
        let angle = 2.0 * std::f64::consts::PI * self.uniform();
        self.spare = Some(radius * angle.sin());
        radius * angle.cos()
    }
    fn standard_normal(&mut self, n: usize) -> Vec<f64> {
        (0..n).map(|_| self.normal()).collect()
    }
}

/// Penjumlahan pairwise numpy (blok 128, 8 akumulator) untuk `np.mean`.
fn pairwise_sum(values: &[f64]) -> f64 {
    let n = values.len();
    if n < 8 {
        return values.iter().sum();
    }
    if n <= 128 {
        let mut r = [
            values[0], values[1], values[2], values[3], values[4], values[5], values[6], values[7],
        ];
        let mut i = 8;
        while i < n - n % 8 {
            for (j, acc) in r.iter_mut().enumerate() {
                *acc += values[i + j];
            }
            i += 8;
        }
        let mut total = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        while i < n {
            total += values[i];
            i += 1;
        }
        return total;
    }
    let half = n / 2 - (n / 2) % 8;
    pairwise_sum(&values[..half]) + pairwise_sum(&values[half..])
}

fn mean(values: &[f64]) -> f64 {
    pairwise_sum(values) / values.len() as f64
}

/// Padanan `_fade`.
fn fade(samples: &[f64], attack_s: f64, release_s: f64) -> Vec<f64> {
    let n = samples.len();
    // round() Python ties-to-even.
    let a = (n / 2).min(((attack_s * SAMPLE_RATE as f64).round_ties_even() as i64).max(1) as usize);
    let r =
        (n / 2).min(((release_s * SAMPLE_RATE as f64).round_ties_even() as i64).max(1) as usize);
    let mut env = vec![1.0; n];
    for (i, slot) in env.iter_mut().take(a).enumerate() {
        *slot = 0.5 - 0.5 * (std::f64::consts::PI * i as f64 / a as f64).cos();
    }
    if r > 0 {
        for i in 0..r {
            env[n - r + i] = 0.5 + 0.5 * (std::f64::consts::PI * i as f64 / r as f64).cos();
        }
    }
    samples.iter().zip(env).map(|(s, e)| s * e).collect()
}

/// Padanan `_swept_bandpass`.
fn swept_bandpass(
    noise: &[f64],
    t: &[f64],
    f_start: f64,
    f_mid: f64,
    f_end: f64,
    bw: f64,
) -> Vec<f64> {
    let dur = t.last().copied().unwrap_or(0.0).max(1e-4);
    let mut out = vec![0.0; noise.len()];
    let (mut y1, mut y2) = (0.0f64, 0.0f64);
    let r = (1.0 - bw * 0.12).clamp(0.75, 0.97);
    let two_pi_sr = 2.0 * std::f64::consts::PI / SAMPLE_RATE as f64;
    for i in 0..noise.len() {
        let frac = t[i] / dur;
        let fc = if frac < 0.45 {
            f_start + (f_mid - f_start) * (frac / 0.45)
        } else {
            f_mid + (f_end - f_mid) * ((frac - 0.45) / 0.55)
        };
        let c = 2.0 * r * (two_pi_sr * fc).cos();
        let y = (1.0 - r) * noise[i] + c * y1 - (r * r) * y2;
        y2 = y1;
        y1 = y;
        out[i] = y;
    }
    out
}

fn cumsum(values: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut total = 0.0;
    values
        .map(|v| {
            total += v;
            total
        })
        .collect()
}

fn roll(values: &[f64], shift: usize) -> Vec<f64> {
    let n = values.len();
    if n == 0 {
        return Vec::new();
    }
    let shift = shift % n;
    (0..n).map(|i| values[(i + n - shift) % n]).collect()
}

/// Padanan `_synth_stereo`: sampel stereo interleaved `[l, r, l, r, ...]`,
/// peak ternormalisasi `PEAK_LINEAR`.
pub fn synth_stereo(sfx_id: &str, duration: f64) -> Result<Vec<f64>> {
    let n = ((duration * SAMPLE_RATE as f64).round_ties_even() as i64).max(1) as usize;
    let t: Vec<f64> = (0..n).map(|i| i as f64 / SAMPLE_RATE as f64).collect();
    let mut rng = Rng::seeded(sfx_id);
    let pi = std::f64::consts::PI;
    let (l, r): (Vec<f64>, Vec<f64>) = match sfx_id {
        "whoosh_fast" | "swoosh_soft" => {
            let (mix, mix_extra, power, fl, fr, bw) = if sfx_id == "whoosh_fast" {
                (
                    0.72,
                    0.28,
                    1.35,
                    (240.0, 2600.0, 380.0),
                    (280.0, 2900.0, 420.0),
                    0.7,
                )
            } else {
                (
                    0.78,
                    0.22,
                    1.8,
                    (180.0, 1450.0, 260.0),
                    (200.0, 1550.0, 280.0),
                    0.5,
                )
            };
            let noise_l = rng.standard_normal(n);
            let extra = rng.standard_normal(n);
            let noise_r: Vec<f64> = noise_l
                .iter()
                .zip(&extra)
                .map(|(a, b)| mix * a + mix_extra * b)
                .collect();
            let env: Vec<f64> = t
                .iter()
                .map(|&x| (pi * (x / duration)).sin().powf(power))
                .collect();
            let apply =
                |sig: Vec<f64>| -> Vec<f64> { sig.iter().zip(&env).map(|(s, e)| s * e).collect() };
            (
                apply(swept_bandpass(&noise_l, &t, fl.0, fl.1, fl.2, bw)),
                apply(swept_bandpass(&noise_r, &t, fr.0, fr.1, fr.2, bw)),
            )
        }
        "riser_whoosh" => {
            let noise = rng.standard_normal(n);
            let env: Vec<f64> = t
                .iter()
                .map(|&x| {
                    let frac = x / duration;
                    frac.powf(2.2) * (1.0 - (-28.0 * (duration - x)).exp())
                })
                .collect();
            let sweep = swept_bandpass(&noise, &t, 150.0, 950.0, 3600.0, 0.65);
            let phase = cumsum(t.iter().map(|&x| {
                let frac = x / duration;
                90.0 + 760.0 * frac * frac
            }));
            let extra = rng.standard_normal(n);
            let sig: Vec<f64> = (0..n)
                .map(|i| {
                    let tone = (2.0 * pi * phase[i] / SAMPLE_RATE as f64).sin() * 0.32;
                    (sweep[i] + tone) * env[i]
                })
                .collect();
            let right: Vec<f64> = (0..n)
                .map(|i| sig[i] * 0.96 + 0.04 * extra[i] * env[i])
                .collect();
            (sig, right)
        }
        "rewind_zip" => {
            let phase = cumsum(t.iter().map(|&x| {
                let frac = x / duration;
                let freq = 2400.0 * (-2.8 * frac).exp() + 190.0;
                let flutter = 1.0 + 0.14 * (2.0 * pi * 28.0 * x).sin();
                freq * flutter
            }));
            let noise = swept_bandpass(&rng.standard_normal(n), &t, 2800.0, 1100.0, 260.0, 0.6);
            let sig: Vec<f64> = (0..n)
                .map(|i| {
                    let env = (pi * (t[i] / duration)).sin().powf(0.9);
                    (0.65 * (2.0 * pi * phase[i] / SAMPLE_RATE as f64).sin() + 0.45 * noise[i])
                        * env
                })
                .collect();
            let right = roll(&sig, 18);
            (sig, right)
        }
        "boom_impact" | "slam_hit" => {
            let (base, drop, decay, hit_params, hit_decay, body_gain, hit_gain, drive, r_mix) =
                if sfx_id == "boom_impact" {
                    (
                        36.0,
                        105.0,
                        16.0,
                        (900.0, 320.0, 90.0, 0.7),
                        14.0,
                        1.3,
                        0.85,
                        1.4,
                        0.02,
                    )
                } else {
                    (
                        48.0,
                        130.0,
                        26.0,
                        (2400.0, 1100.0, 280.0, 0.8),
                        34.0,
                        1.2,
                        1.4,
                        1.5,
                        -0.03,
                    )
                };
            let sub_decay = if sfx_id == "boom_impact" { 3.6 } else { 7.5 };
            let phase = cumsum(t.iter().map(|&x| base + drop * (-decay * x).exp()));
            let hit_raw = swept_bandpass(
                &rng.standard_normal(n),
                &t,
                hit_params.0,
                hit_params.1,
                hit_params.2,
                hit_params.3,
            );
            let hit: Vec<f64> = (0..n)
                .map(|i| hit_raw[i] * (-hit_decay * t[i]).exp())
                .collect();
            let sig: Vec<f64> = (0..n)
                .map(|i| {
                    let sub = (2.0 * pi * phase[i] / SAMPLE_RATE as f64).sin()
                        * (-sub_decay * t[i]).exp();
                    ((sub * body_gain + hit[i] * hit_gain) * drive).tanh()
                })
                .collect();
            let right_factor = if sfx_id == "boom_impact" { 0.98 } else { 0.97 };
            let right: Vec<f64> = (0..n)
                .map(|i| sig[i] * right_factor + r_mix * hit[i])
                .collect();
            (sig, right)
        }
        "vine_boom" => {
            let phase = cumsum(t.iter().map(|&x| 44.0 + 125.0 * (-22.0 * x).exp()));
            let thud_phase = cumsum(t.iter().map(|&x| 110.0 + 180.0 * (-40.0 * x).exp()));
            let sig: Vec<f64> = (0..n)
                .map(|i| {
                    let sub =
                        (2.0 * pi * phase[i] / SAMPLE_RATE as f64).sin() * (-4.4 * t[i]).exp();
                    let thud = (2.0 * pi * thud_phase[i] / SAMPLE_RATE as f64).sin()
                        * (-22.0 * t[i]).exp();
                    ((sub * 1.5 + thud * 0.6) * 1.8).tanh()
                })
                .collect();
            (sig.clone(), sig)
        }
        "glitch_cut" => {
            let steps: Vec<i64> = t.iter().map(|&x| (x / 0.022).floor() as i64).collect();
            let phase = cumsum(
                steps
                    .iter()
                    .map(|&s| 260.0 + ((s * 173 + 41) % 13) as f64 * 195.0),
            );
            let tone: Vec<f64> = phase
                .iter()
                .map(|&p| {
                    let s = (2.0 * pi * p / SAMPLE_RATE as f64).sin();
                    (if s > 0.0 {
                        1.0
                    } else if s < 0.0 {
                        -1.0
                    } else {
                        0.0
                    }) * 0.45
                })
                .collect();
            let burst_raw = rng.standard_normal(n);
            let burst: Vec<f64> = (0..n)
                .map(|i| burst_raw[i] * if steps[i] % 2 == 0 { 0.85 } else { 0.25 })
                .collect();
            let env: Vec<f64> = (0..n)
                .map(|i| (-9.0 * t[i]).exp() * (1.0 - if steps[i] % 3 == 1 { 0.35 } else { 0.0 }))
                .collect();
            let rolled = roll(&tone, 24);
            let l: Vec<f64> = (0..n).map(|i| (tone[i] + burst[i]) * env[i]).collect();
            let r: Vec<f64> = (0..n)
                .map(|i| (rolled[i] - burst[i] * 0.8) * env[i])
                .collect();
            (l, r)
        }
        "pop_bubble" => {
            let phase = cumsum(t.iter().map(|&x| 320.0 + 720.0 * (1.0 - (-38.0 * x).exp())));
            let sig: Vec<f64> = (0..n)
                .map(|i| (2.0 * pi * phase[i] / SAMPLE_RATE as f64).sin() * (-26.0 * t[i]).exp())
                .collect();
            (sig.clone(), sig)
        }
        "click_tick" => {
            let noise = rng.standard_normal(n);
            let sig: Vec<f64> = (0..n)
                .map(|i| {
                    (2.0 * pi * 1850.0 * t[i]).sin() * (-85.0 * t[i]).exp()
                        + 0.65 * (2.0 * pi * 4100.0 * t[i]).sin() * (-120.0 * t[i]).exp()
                        + 0.35 * noise[i] * (-140.0 * t[i]).exp()
                })
                .collect();
            (sig.clone(), sig)
        }
        "type_key" => {
            let noise = rng.standard_normal(n);
            let sig: Vec<f64> = (0..n)
                .map(|i| {
                    0.8 * noise[i] * (-150.0 * t[i]).exp()
                        + 0.6 * (2.0 * pi * 1250.0 * t[i]).sin() * (-72.0 * t[i]).exp()
                })
                .collect();
            (sig.clone(), sig)
        }
        "camera_shutter" => {
            let noise1 = rng.standard_normal(n);
            let noise2 = rng.standard_normal(n);
            let mut l = vec![0.0; n];
            let mut r = vec![0.0; n];
            for i in 0..n {
                let t2 = (t[i] - 0.048).max(0.0);
                let m2 = if t[i] >= 0.048 { 1.0 } else { 0.0 };
                let s1 = (noise1[i] * 0.9 + (2.0 * pi * 1400.0 * t[i]).sin() * 0.5)
                    * (-95.0 * t[i]).exp();
                let s2 = (noise2[i] * 0.85 + (2.0 * pi * 2100.0 * t2).sin() * 0.45)
                    * (-110.0 * t2).exp()
                    * m2;
                l[i] = s1 + 0.9 * s2;
                r[i] = 0.9 * s1 + s2;
            }
            (l, r)
        }
        "ding_chime" => {
            let f0 = 1046.5;
            let sig: Vec<f64> = t
                .iter()
                .map(|&x| {
                    (2.0 * pi * f0 * x).sin() * (-6.5 * x).exp()
                        + 0.45 * (2.0 * pi * f0 * 2.0 * x).sin() * (-9.5 * x).exp()
                        + 0.25 * (2.0 * pi * f0 * 3.01 * x).sin() * (-14.0 * x).exp()
                })
                .collect();
            let right: Vec<f64> = sig.iter().map(|s| s * 0.98).collect();
            (sig, right)
        }
        "notify_ping" | "news_alert" => {
            let (delay, f1, f2, h1, h2, d1, d2, gain2, drive, right_factor) =
                if sfx_id == "notify_ping" {
                    (
                        0.09, 880.0, 1318.5, 1760.0, 2637.0, 14.0, 8.5, 0.9, None, 0.96,
                    )
                } else {
                    (
                        0.14,
                        740.0,
                        987.77,
                        1480.0,
                        1975.5,
                        12.0,
                        7.5,
                        1.0,
                        Some(1.15),
                        0.97,
                    )
                };
            let harmonic = if sfx_id == "notify_ping" { 0.25 } else { 0.35 };
            let sig: Vec<f64> = t
                .iter()
                .map(|&x| {
                    let t2 = (x - delay).max(0.0);
                    let m2 = if x >= delay { 1.0 } else { 0.0 };
                    let p1 = ((2.0 * pi * f1 * x).sin() + harmonic * (2.0 * pi * h1 * x).sin())
                        * (-d1 * x).exp();
                    let p2 = ((2.0 * pi * f2 * t2).sin() + harmonic * (2.0 * pi * h2 * t2).sin())
                        * (-d2 * t2).exp()
                        * m2;
                    let sum = p1 + gain2 * p2;
                    match drive {
                        Some(d) => (sum * d).tanh(),
                        None => sum,
                    }
                })
                .collect();
            let right: Vec<f64> = sig.iter().map(|s| s * right_factor).collect();
            (sig, right)
        }
        _ => return Err(unknown(sfx_id)),
    };

    let l_mean = mean(&l);
    let r_mean = mean(&r);
    let l = fade(
        &l.iter().map(|s| s - l_mean).collect::<Vec<_>>(),
        0.004,
        0.015,
    );
    let r = fade(
        &r.iter().map(|s| s - r_mean).collect::<Vec<_>>(),
        0.004,
        0.015,
    );
    let peak = l.iter().chain(&r).fold(0.0f64, |acc, s| acc.max(s.abs()));
    let gain = if peak > 1e-6 { PEAK_LINEAR / peak } else { 1.0 };
    let mut stereo = Vec::with_capacity(n * 2);
    for i in 0..n {
        stereo.push(l[i] * gain);
        stereo.push(r[i] * gain);
    }
    Ok(stereo)
}

/// Bytes WAV PCM16 stereo 48 kHz, header sama modul `wave` Python.
fn wav_bytes(stereo: &[f64]) -> Vec<u8> {
    let data_len = (stereo.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in stereo {
        // np.clip(np.round(audio * 32767), -32767, 32767); round ties-even.
        let pcm = (sample * 32767.0)
            .round_ties_even()
            .clamp(-32767.0, 32767.0) as i16;
        out.extend_from_slice(&pcm.to_le_bytes());
    }
    out
}

/// Padanan `ensure_sfx` dengan folder cache eksplisit (untuk test/wiring).
pub fn ensure_sfx_in(sfx_dir: &Path, sfx_id: &str) -> Result<PathBuf> {
    let meta = meta_of(sfx_id).ok_or_else(|| unknown(sfx_id))?;
    std::fs::create_dir_all(sfx_dir).map_err(|e| Error::io(sfx_dir, &e))?;
    let target = config::resolve_path(&sfx_dir.join(format!("{sfx_id}_v1.wav")));
    if target.is_file()
        && std::fs::metadata(&target)
            .map(|m| m.len() > 44)
            .unwrap_or(false)
    {
        return Ok(target);
    }
    let audio = synth_stereo(sfx_id, meta.duration)?;
    let bytes = wav_bytes(&audio);
    // Tulis atomic: tmp di folder sama, fsync, rename; tmp dibersihkan
    // bila gagal, error menyertakan path.
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = sfx_dir.join(format!("{sfx_id}-{}-{seq}.wav", std::process::id()));
    let write = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, &target)
    })();
    if let Err(error) = write {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::Io {
            path: target.clone(),
            message: format!("{} -> {}: {error}", tmp.display(), target.display()),
        });
    }
    Ok(target)
}

/// Padanan `ensure_sfx(sfx_id)` (cache dari `storage.sfx_cache_dir()`).
pub fn ensure_sfx(storage: &Storage, sfx_id: &str) -> Result<PathBuf> {
    ensure_sfx_in(&storage.sfx_cache_dir(), sfx_id)
}

fn meta_value(meta: &SfxMeta, path: &Path) -> Value {
    json!({
        "id": meta.id,
        "name": meta.name,
        "category": meta.category,
        "category_label": meta.category_label,
        "description": meta.description,
        "duration": meta.duration,
        "path": config::path_str(path),
        "url": format!("/api/sfx/builtin/{}", meta.id),
    })
}

/// Padanan `sfx_library()` dengan folder cache eksplisit.
pub fn sfx_library_in(sfx_dir: &Path) -> Result<Value> {
    let mut items = Vec::new();
    for meta in SFX_CATALOG {
        let path = ensure_sfx_in(sfx_dir, meta.id)?;
        items.push(meta_value(meta, &path));
    }
    Ok(Value::Array(items))
}

/// Padanan `sfx_library()`: pastikan semua WAV ada, kembalikan katalog
/// + `path` + `url` per item.
pub fn sfx_library(storage: &Storage) -> Result<Value> {
    sfx_library_in(&storage.sfx_cache_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_15_check_py() {
        assert_eq!(SFX_CATALOG.len(), 15);
    }

    #[test]
    fn synth_headroom_check_py() {
        // check.py: peak 0.2..=0.892, rms > 0.02, stereo 48k.
        for meta in SFX_CATALOG {
            let audio = synth_stereo(meta.id, meta.duration).unwrap();
            let expected = (meta.duration * SAMPLE_RATE as f64).round() as usize * 2;
            assert_eq!(audio.len(), expected, "{}", meta.id);
            let peak = audio.iter().fold(0.0f64, |a, s| a.max(s.abs()));
            let rms = (audio.iter().map(|s| s * s).sum::<f64>() / audio.len() as f64).sqrt();
            assert!((0.2..=0.892).contains(&peak), "{} peak {peak}", meta.id);
            assert!(rms > 0.02, "{} rms {rms}", meta.id);
        }
        assert_eq!(
            synth_stereo("missing_sfx", 0.1).unwrap_err().to_string(),
            "unknown builtin sfx: missing_sfx"
        );
    }

    #[test]
    fn ensure_sfx_wav_and_cache() {
        let dir = std::env::temp_dir().join(format!("cliepp-sfx-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = ensure_sfx_in(&dir, "whoosh_fast").unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 2);
        assert_eq!(
            u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
            48000
        );
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 16);
        // Cache: file >44 byte dipakai ulang apa adanya.
        std::fs::write(&path, vec![7u8; 100]).unwrap();
        assert_eq!(ensure_sfx_in(&dir, "whoosh_fast").unwrap(), path);
        assert_eq!(std::fs::read(&path).unwrap().len(), 100);
        assert_eq!(
            ensure_sfx_in(&dir, "missing_sfx").unwrap_err().to_string(),
            "unknown builtin sfx: missing_sfx"
        );
        let library = sfx_library_in(&dir).unwrap();
        assert_eq!(library.as_array().unwrap().len(), 15);
        assert_eq!(library[0]["url"], "/api/sfx/builtin/whoosh_fast");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
