//! Enkripsi ganda kredensial lokal (aturan Sul 2026-12-31:
//! "data kredensial yang tersimpan di lokal itu harus di enkripsi ganda").
//!
//! Lapisan 1 (app): XChaCha20-Poly1305, data key acak 256-bit per
//! instalasi, nonce acak 192-bit per secret per simpan, AAD mengikat
//! nama field (`cliepp-credentials-v1:<field>`) supaya ciphertext tidak
//! bisa dipindah antar field/provider. Dipilih atas AES-256-GCM karena
//! nonce 192-bit aman diacak murni tanpa risiko reuse yang berarti
//! (AES-GCM nonce 96-bit), implementasi pure-Rust tanpa variasi
//! hardware AES, dan satu crate RustCrypto kecil.
//!
//! Lapisan 2 (OS): data key dibungkus Windows DPAPI scope user
//! (`CryptProtectData`, tanpa `CRYPTPROTECT_LOCAL_MACHINE`, jadi hanya
//! user Windows yang sama yang bisa membuka) dan blob-nya disimpan di
//! `credentials.json` sebagai `wrapped_key`. Non-Windows (dev saja):
//! data key di file terpisah `credentials.key` mode 0600 — jujur lebih
//! lemah, siapa pun yang bisa membaca file itu bisa membuka secret;
//! target rilis Windows memakai DPAPI.
//!
//! Tidak ada fallback plaintext dan tidak ada pengecualian localhost:
//! key provider lokal (Ollama/LM Studio/9Router/custom) yang user
//! masukkan tetap lewat jalur ini. Enkripsi/DPAPI gagal = simpan
//! ditolak, error menyebut path, file lama tidak ditimpa. Secret tidak
//! pernah masuk `.env`, log, atau `Debug`; API hanya `has_key` +
//! hint 4 karakter terakhir.

use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use serde_json::{json, Map, Value};

use crate::config::{parse_env_text, write_text_atomic, Error, Result};

pub const CREDENTIALS_FILE: &str = "credentials.json";
/// Hanya non-Windows dev; di Windows data key dibungkus DPAPI.
#[cfg(not(windows))]
pub const KEY_FILE: &str = "credentials.key";
const VERSION: u64 = 1;
const CIPHER: &str = "xchacha20poly1305";

/// Nama env lama yang isinya kredensial: tidak boleh lagi ditulis ke
/// `.env` maupun dimuat ke environment proses dari `.env`.
pub const SECRET_ENV_KEYS: &[&str] = &[
    "LLM_API_KEY",
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "GROQ_API_KEY",
    // Token GitHub updater (wave 8): enkripsi ganda sama, .env lama
    // yang memuatnya ikut dimigrasi + dibersihkan.
    "GITHUB_TOKEN",
];

pub fn is_secret_env_key(key: &str) -> bool {
    SECRET_ENV_KEYS.contains(&key)
}

/// Hint API: 4 karakter terakhir, hanya bila key cukup panjang
/// (perilaku lama `key_hint` di /api/config).
pub fn key_hint(secret: &str) -> String {
    let count = secret.chars().count();
    if count >= 12 {
        secret.chars().skip(count - 4).collect()
    } else {
        String::new()
    }
}

pub fn credentials_path(dir: &Path) -> PathBuf {
    dir.join(CREDENTIALS_FILE)
}

fn aad(field: &str) -> Vec<u8> {
    format!("cliepp-credentials-v1:{field}").into_bytes()
}

fn random_bytes<const N: usize>(path: &Path) -> Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| {
        Error::Runtime(format!(
            "{}: gagal mengambil byte acak OS untuk enkripsi kredensial: {e}",
            path.display()
        ))
    })?;
    Ok(buf)
}

/// Tulis atomic (tmp folder sama + fsync + rename) dengan mode 0600 di
/// Unix sejak tmp dibuat, supaya isi tidak pernah terbaca user lain.
fn write_secure_atomic(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
        }
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let dir = parent.unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{stem}.{}-{n}.tmp", std::process::id()));
    let write = (|| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    })();
    if let Err(error) = write {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::Io {
            path: path.to_path_buf(),
            message: format!("{} -> {}: {error}", tmp.display(), path.display()),
        });
    }
    Ok(())
}

// ---------------------------------------------------------- lapisan 2: wrap

/// Bungkus data key. Windows: DPAPI scope user. Non-Windows: tulis
/// file kunci terpisah 0600, `wrapped_key` di JSON null.
#[cfg(windows)]
fn wrap_data_key(dir: &Path, data_key: &[u8; 32]) -> Result<Value> {
    let blob = dpapi_protect(data_key).map_err(|e| {
        Error::Runtime(format!(
            "{}: DPAPI CryptProtectData gagal, kredensial tidak disimpan: {e}",
            credentials_path(dir).display()
        ))
    })?;
    Ok(json!(STANDARD.encode(blob)))
}

#[cfg(not(windows))]
fn wrap_data_key(dir: &Path, data_key: &[u8; 32]) -> Result<Value> {
    let key_path = dir.join(KEY_FILE);
    // File kunci yang sudah ada dipakai ulang (per instalasi); menimpa
    // kunci lama akan membuat secret lama tidak terbaca.
    if !key_path.is_file() {
        write_secure_atomic(&key_path, &format!("{}\n", STANDARD.encode(data_key)))?;
    }
    Ok(Value::Null)
}

#[cfg(windows)]
fn unwrap_data_key(dir: &Path, store: &Map<String, Value>) -> Result<[u8; 32]> {
    let path = credentials_path(dir);
    let wrapped = store
        .get("wrapped_key")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Error::Runtime(format!(
                "{}: wrapped_key DPAPI hilang, kredensial tidak bisa dibuka",
                path.display()
            ))
        })?;
    let blob = STANDARD.decode(wrapped).map_err(|_| {
        Error::Runtime(format!(
            "{}: wrapped_key bukan base64 valid, kredensial tidak bisa dibuka",
            path.display()
        ))
    })?;
    let plain = dpapi_unprotect(&blob).map_err(|e| {
        Error::Runtime(format!(
            "{}: DPAPI CryptUnprotectData gagal (user Windows berbeda atau file rusak?), kredensial tidak bisa dibuka: {e}; hapus file ini manual untuk mulai ulang (key lama hilang)",
            path.display()
        ))
    })?;
    plain.try_into().map_err(|_| {
        Error::Runtime(format!(
            "{}: data key hasil DPAPI bukan 32 byte, kredensial tidak bisa dibuka",
            path.display()
        ))
    })
}

#[cfg(not(windows))]
fn unwrap_data_key(dir: &Path, _store: &Map<String, Value>) -> Result<[u8; 32]> {
    let key_path = dir.join(KEY_FILE);
    let text = std::fs::read_to_string(&key_path).map_err(|e| Error::Io {
        path: key_path.clone(),
        message: format!("file kunci kredensial tidak terbaca, kredensial tidak bisa dibuka: {e}"),
    })?;
    let raw = STANDARD.decode(text.trim()).map_err(|_| {
        Error::Runtime(format!(
            "{}: file kunci bukan base64 valid, kredensial tidak bisa dibuka",
            key_path.display()
        ))
    })?;
    raw.try_into().map_err(|_| {
        Error::Runtime(format!(
            "{}: data key bukan 32 byte, kredensial tidak bisa dibuka",
            key_path.display()
        ))
    })
}

/// DPAPI scope user: tanpa CRYPTPROTECT_LOCAL_MACHINE, jadi blob hanya
/// bisa dibuka user Windows yang sama di mesin yang sama.
#[cfg(windows)]
fn dpapi_protect(data: &[u8]) -> std::result::Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: input menunjuk slice hidup selama panggilan; output diisi
    // DPAPI dan dibebaskan LocalFree sesudah disalin.
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        let code = unsafe { GetLastError() };
        return Err(format!("CryptProtectData error {code}"));
    }
    let blob =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        LocalFree(output.pbData as *mut core::ffi::c_void);
    }
    Ok(blob)
}

#[cfg(windows)]
fn dpapi_unprotect(blob: &[u8]) -> std::result::Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: blob.len() as u32,
        pbData: blob.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: sama seperti dpapi_protect; deskripsi tidak diminta.
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        let code = unsafe { GetLastError() };
        return Err(format!("CryptUnprotectData error {code}"));
    }
    let plain =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        LocalFree(output.pbData as *mut core::ffi::c_void);
    }
    Ok(plain)
}

// ------------------------------------------------------------- store baca

fn read_store(dir: &Path) -> Result<Option<Map<String, Value>>> {
    let path = credentials_path(dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::io(&path, &e)),
    };
    let value: Value = serde_json::from_str(&text).map_err(|e| {
        Error::Runtime(format!(
            "{}: credentials.json rusak ({e}), kredensial tidak bisa dibuka dan tidak ditimpa; hapus file ini manual untuk mulai ulang (key lama hilang)",
            path.display()
        ))
    })?;
    let Some(store) = value.as_object() else {
        return Err(Error::Runtime(format!(
            "{}: credentials.json bukan objek JSON, kredensial tidak bisa dibuka dan tidak ditimpa",
            path.display()
        )));
    };
    if store.get("version").and_then(Value::as_u64) != Some(VERSION)
        || store.get("cipher").and_then(Value::as_str) != Some(CIPHER)
    {
        return Err(Error::Runtime(format!(
            "{}: versi/cipher credentials.json tidak dikenal, kredensial tidak bisa dibuka dan tidak ditimpa",
            path.display()
        )));
    }
    Ok(Some(store.clone()))
}

/// Baca satu secret. `Ok(None)` = belum ada. File rusak/tamper/DPAPI
/// gagal = Err menyebut path, bukan panic, bukan fallback plaintext.
pub fn load_secret(dir: &Path, field: &str) -> Result<Option<String>> {
    let Some(store) = read_store(dir)? else {
        return Ok(None);
    };
    let Some(entry) = store
        .get("secrets")
        .and_then(Value::as_object)
        .and_then(|secrets| secrets.get(field))
    else {
        return Ok(None);
    };
    let path = credentials_path(dir);
    let decode = |name: &str| -> Result<Vec<u8>> {
        let text = entry.get(name).and_then(Value::as_str).ok_or_else(|| {
            Error::Runtime(format!(
                "{}: field kredensial {field} tidak punya {name}, tidak bisa dibuka",
                path.display()
            ))
        })?;
        STANDARD.decode(text).map_err(|_| {
            Error::Runtime(format!(
                "{}: {name} field kredensial {field} bukan base64 valid, tidak bisa dibuka",
                path.display()
            ))
        })
    };
    let nonce = decode("nonce")?;
    let ciphertext = decode("ciphertext")?;
    if nonce.len() != 24 {
        return Err(Error::Runtime(format!(
            "{}: nonce field kredensial {field} bukan 24 byte, tidak bisa dibuka",
            path.display()
        )));
    }
    let data_key = unwrap_data_key(dir, &store)?;
    let cipher = XChaCha20Poly1305::new((&data_key).into());
    let plain = cipher
        .decrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &ciphertext,
                aad: &aad(field),
            },
        )
        .map_err(|_| {
            Error::Runtime(format!(
                "{}: dekripsi field kredensial {field} gagal (file diubah atau kunci salah), kredensial tidak dipakai",
                path.display()
            ))
        })?;
    String::from_utf8(plain).map(Some).map_err(|_| {
        Error::Runtime(format!(
            "{}: field kredensial {field} hasil dekripsi bukan UTF-8, tidak dipakai",
            path.display()
        ))
    })
}

// ------------------------------------------------------------ store tulis

/// Simpan/hapus beberapa secret dalam satu tulis atomic. Semua enkripsi
/// dan wrap dilakukan sebelum file disentuh; gagal di mana pun sebelum
/// rename = file lama utuh, simpan ditolak (tidak ada plaintext).
pub fn update_secrets(dir: &Path, sets: &[(String, String)], removes: &[&str]) -> Result<()> {
    let path = credentials_path(dir);
    let existing = read_store(dir)?;
    let (data_key, wrapped_key, mut secrets) = match &existing {
        Some(store) => {
            let data_key = unwrap_data_key(dir, store)?;
            let wrapped = store.get("wrapped_key").cloned().unwrap_or(Value::Null);
            let secrets = store
                .get("secrets")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            (data_key, wrapped, secrets)
        }
        None => {
            // Instalasi baru: data key acak 256-bit. Non-Windows file
            // kunci lama (orphan dari simpan yang gagal di tengah)
            // dipakai ulang supaya konsisten per instalasi.
            #[cfg(not(windows))]
            let reused = {
                let key_path = dir.join(KEY_FILE);
                if key_path.is_file() {
                    Some(unwrap_data_key(dir, &Map::new())?)
                } else {
                    None
                }
            };
            #[cfg(windows)]
            let reused: Option<[u8; 32]> = None;
            let data_key = match reused {
                Some(key) => key,
                None => random_bytes::<32>(&path)?,
            };
            let wrapped = wrap_data_key(dir, &data_key)?;
            (data_key, wrapped, Map::new())
        }
    };
    let cipher = XChaCha20Poly1305::new((&data_key).into());
    for (field, value) in sets {
        let nonce = random_bytes::<24>(&path)?;
        let ciphertext = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: value.as_bytes(),
                    aad: &aad(field),
                },
            )
            .map_err(|_| {
                Error::Runtime(format!(
                    "{}: enkripsi field kredensial {field} gagal, tidak disimpan",
                    path.display()
                ))
            })?;
        secrets.insert(
            field.clone(),
            json!({
                "nonce": STANDARD.encode(nonce),
                "ciphertext": STANDARD.encode(ciphertext),
            }),
        );
    }
    for field in removes {
        secrets.remove(*field);
    }
    let store = json!({
        "version": VERSION,
        "cipher": CIPHER,
        "key_storage": if cfg!(windows) { "dpapi-user" } else { "file-0600-dev" },
        "wrapped_key": wrapped_key,
        "secrets": Value::Object(secrets),
    });
    let text = serde_json::to_string_pretty(&store)
        .map_err(|e| Error::Runtime(format!("{}: {e}", path.display())))?;
    write_secure_atomic(&path, &format!("{text}\n"))
}

#[allow(dead_code)] // API field kredensial masa depan; route pakai update_secrets
pub fn save_secret(dir: &Path, field: &str, value: &str) -> Result<()> {
    update_secrets(dir, &[(field.to_string(), value.to_string())], &[])
}

// --------------------------------------------------------------- migrasi

/// Migrasi sekali dari `.env` lama: key plaintext dibaca, dienkripsi
/// ganda ke `credentials.json`, lalu baris key di `.env` dihapus
/// (write atomic, baris non-secret utuh). Enkripsi gagal = `.env`
/// tidak disentuh dan error dikembalikan. `.env` rewrite gagal sesudah
/// enkripsi sukses = error; jalan berikutnya migrasi mengulang dan
/// membersihkan `.env` (idempoten). Mengembalikan nama field yang
/// dimigrasi, tidak pernah nilainya.
pub fn migrate_env_secrets(dir: &Path) -> Result<Vec<String>> {
    let env_path = dir.join(".env");
    let text = match std::fs::read_to_string(&env_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io(&env_path, &e)),
    };
    let mut sets: Vec<(String, String)> = Vec::new();
    for (key, value) in parse_env_text(&text) {
        if is_secret_env_key(&key) && !value.is_empty() {
            // Baris duplikat: yang terakhir menang, seperti load_env
            // lama yang menimpa lewat urutan baca... sebenarnya lama
            // first-wins via env; di file, nilai terakhir yang user
            // edit terakhir. Ambil terakhir, catat di laporan.
            sets.retain(|(k, _)| *k != key);
            sets.push((key, value));
        }
    }
    let has_secret_line = text.lines().any(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || !line.contains('=') {
            return false;
        }
        let key = line.split('=').next().unwrap_or("").trim();
        let key = key.strip_prefix("export ").map(str::trim).unwrap_or(key);
        is_secret_env_key(key)
    });
    if !has_secret_line {
        return Ok(Vec::new());
    }
    if !sets.is_empty() {
        update_secrets(dir, &sets, &[])?;
    }
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || !trimmed.contains('=') {
                return true;
            }
            let key = trimmed.split('=').next().unwrap_or("").trim();
            let key = key.strip_prefix("export ").map(str::trim).unwrap_or(key);
            !is_secret_env_key(key)
        })
        .collect();
    let cleaned = if kept.is_empty() {
        String::new()
    } else {
        format!("{}\n", kept.join("\n"))
    };
    write_text_atomic(&env_path, &cleaned)?;
    Ok(sets.into_iter().map(|(key, _)| key).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::temp_dir;

    // Key palsu jelas untuk test, bukan kredensial nyata.
    const FAKE: &str = "sk-test-FAKE-1234567890abcdWXYZ";

    #[test]
    fn round_trip_ciphertext_tanpa_plaintext() {
        let dir = temp_dir("cred-roundtrip");
        save_secret(&dir, "LLM_API_KEY", FAKE).unwrap();
        assert_eq!(
            load_secret(&dir, "LLM_API_KEY").unwrap().as_deref(),
            Some(FAKE)
        );
        let raw = std::fs::read_to_string(credentials_path(&dir)).unwrap();
        assert!(!raw.contains(FAKE), "plaintext bocor ke credentials.json");
        assert!(!raw.contains("FAKE-1234"));
        let store: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(store["version"], 1);
        assert_eq!(store["cipher"], "xchacha20poly1305");
        assert!(store["secrets"]["LLM_API_KEY"]["nonce"].is_string());
        assert!(store["secrets"]["LLM_API_KEY"]["ciphertext"].is_string());
        #[cfg(not(windows))]
        {
            assert_eq!(store["key_storage"], "file-0600-dev");
            assert!(store["wrapped_key"].is_null());
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(KEY_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
            let key_raw = std::fs::read_to_string(dir.join(KEY_FILE)).unwrap();
            assert!(!raw.contains(key_raw.trim()), "data key bocor ke JSON");
        }
        // Field lain kosong, hint hanya 4 terakhir.
        assert_eq!(load_secret(&dir, "OPENAI_API_KEY").unwrap(), None);
        assert_eq!(key_hint(FAKE), "WXYZ");
        assert_eq!(key_hint("pendek"), "");
    }

    #[test]
    fn nonce_beda_tiap_simpan() {
        let dir = temp_dir("cred-nonce");
        save_secret(&dir, "LLM_API_KEY", FAKE).unwrap();
        let first = std::fs::read_to_string(credentials_path(&dir)).unwrap();
        save_secret(&dir, "LLM_API_KEY", FAKE).unwrap();
        let second = std::fs::read_to_string(credentials_path(&dir)).unwrap();
        let a: Value = serde_json::from_str(&first).unwrap();
        let b: Value = serde_json::from_str(&second).unwrap();
        assert_ne!(
            a["secrets"]["LLM_API_KEY"]["nonce"],
            b["secrets"]["LLM_API_KEY"]["nonce"]
        );
        assert_ne!(
            a["secrets"]["LLM_API_KEY"]["ciphertext"],
            b["secrets"]["LLM_API_KEY"]["ciphertext"]
        );
        assert_eq!(
            load_secret(&dir, "LLM_API_KEY").unwrap().as_deref(),
            Some(FAKE)
        );
    }

    #[test]
    fn migrasi_env_sekali_baris_key_hilang() {
        let dir = temp_dir("cred-migrate");
        std::fs::write(
            dir.join(".env"),
            format!(
                "# komentar tetap\nLLM_PROVIDER=openai\nLLM_API_KEY={FAKE}\nOPENAI_API_KEY=sk-test-FAKE-lainnya-9999\nLLM_MODEL=gpt-4o-mini\n"
            ),
        )
        .unwrap();
        let migrated = migrate_env_secrets(&dir).unwrap();
        assert_eq!(migrated, vec!["LLM_API_KEY", "OPENAI_API_KEY"]);
        let env = std::fs::read_to_string(dir.join(".env")).unwrap();
        assert_eq!(
            env,
            "# komentar tetap\nLLM_PROVIDER=openai\nLLM_MODEL=gpt-4o-mini\n"
        );
        assert!(!env.contains(FAKE));
        assert_eq!(
            load_secret(&dir, "LLM_API_KEY").unwrap().as_deref(),
            Some(FAKE)
        );
        assert_eq!(
            load_secret(&dir, "OPENAI_API_KEY").unwrap().as_deref(),
            Some("sk-test-FAKE-lainnya-9999")
        );
        // Idempoten: migrasi kedua tidak mengubah apa pun.
        assert!(migrate_env_secrets(&dir).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(dir.join(".env")).unwrap(), env);
    }

    #[test]
    fn tamper_error_bukan_panic_dan_aad_mengikat_field() {
        let dir = temp_dir("cred-tamper");
        save_secret(&dir, "LLM_API_KEY", FAKE).unwrap();
        save_secret(&dir, "OPENAI_API_KEY", "sk-test-FAKE-lainnya-9999").unwrap();
        let path = credentials_path(&dir);
        let mut store: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        // Tukar ciphertext antar field: AAD harus menolak.
        let a = store["secrets"]["LLM_API_KEY"].clone();
        let b = store["secrets"]["OPENAI_API_KEY"].clone();
        store["secrets"]["LLM_API_KEY"] = b;
        store["secrets"]["OPENAI_API_KEY"] = a;
        std::fs::write(&path, store.to_string()).unwrap();
        let err = load_secret(&dir, "LLM_API_KEY").unwrap_err();
        assert!(err.to_string().contains("credentials.json"), "{err}");
        assert!(!err.to_string().contains(FAKE));

        // Balik satu byte ciphertext: error, bukan panic/plaintext.
        let dir2 = temp_dir("cred-tamper2");
        save_secret(&dir2, "LLM_API_KEY", FAKE).unwrap();
        let path2 = credentials_path(&dir2);
        let mut store2: Value =
            serde_json::from_str(&std::fs::read_to_string(&path2).unwrap()).unwrap();
        let ct = store2["secrets"]["LLM_API_KEY"]["ciphertext"]
            .as_str()
            .unwrap()
            .to_string();
        let mut raw = STANDARD.decode(&ct).unwrap();
        raw[0] ^= 0xff;
        store2["secrets"]["LLM_API_KEY"]["ciphertext"] = json!(STANDARD.encode(raw));
        std::fs::write(&path2, store2.to_string()).unwrap();
        assert!(load_secret(&dir2, "LLM_API_KEY").is_err());
    }

    #[test]
    fn simpan_gagal_tidak_menimpa_file_lama() {
        let dir = temp_dir("cred-fail-keep");
        save_secret(&dir, "LLM_API_KEY", FAKE).unwrap();
        let path = credentials_path(&dir);
        // Rusak store: simpan berikutnya harus ditolak, byte utuh.
        std::fs::write(&path, "{bukan json").unwrap();
        let before = std::fs::read(&path).unwrap();
        let err = save_secret(&dir, "LLM_API_KEY", "sk-test-FAKE-baru-0000").unwrap_err();
        assert!(err.to_string().contains("credentials.json"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(!std::fs::read_to_string(dir.join(".env")).is_ok_and(|t| t.contains("FAKE")));
    }

    #[test]
    fn key_localhost_tetap_ciphertext_env_bersih() {
        // Tanpa pengecualian localhost: key custom/Ollama/9Router yang
        // user masukkan tetap enkripsi ganda, .env tanpa key.
        let dir = temp_dir("cred-localhost");
        std::fs::write(
            dir.join(".env"),
            "LLM_PROVIDER=custom\nLLM_BASE_URL=http://127.0.0.1:11434/v1\n",
        )
        .unwrap();
        save_secret(&dir, "LLM_API_KEY", FAKE).unwrap();
        let raw = std::fs::read_to_string(credentials_path(&dir)).unwrap();
        assert!(!raw.contains(FAKE));
        let env = std::fs::read_to_string(dir.join(".env")).unwrap();
        assert!(!env.contains(FAKE));
        assert!(!env.contains("API_KEY"));
        assert_eq!(
            load_secret(&dir, "LLM_API_KEY").unwrap().as_deref(),
            Some(FAKE)
        );
    }
}
