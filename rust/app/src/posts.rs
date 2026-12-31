//! Padanan `clipx/posts.py`: footer deskripsi sosial deterministik.
//!
//! Regex Python diporting sebagai parser tangan std-only (dep baru 0)
//! dengan semantik sama: `parse_tags`, `source_label` (emulasi
//! `urllib.parse.urlsplit` sejauh yang dicek aslinya), `strip_footer`,
//! `parse_sources`, `compose_description`. Panjang dihitung per code
//! point seperti `len()` Python. Error = `config::Error::Value` dengan
//! pesan persis `ValueError` aslinya.

use crate::config::{Error, Result};
use crate::hook::{is_py_space, is_word_char};

/// Input sumber: Python menerima `str` (per baris) atau list.
#[derive(Clone, Copy)]
pub enum SourceInput<'a> {
    Text(&'a str),
    List(&'a [String]),
}

impl<'a> From<&'a str> for SourceInput<'a> {
    fn from(value: &'a str) -> Self {
        SourceInput::Text(value)
    }
}

impl<'a> From<&'a [String]> for SourceInput<'a> {
    fn from(value: &'a [String]) -> Self {
        SourceInput::List(value)
    }
}

fn py_trim(text: &str) -> &str {
    text.trim_matches(is_py_space)
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

/// Padanan `parse_tags(value)`: maks 5, dedupe case-insensitive.
pub fn parse_tags(value: &str) -> Result<Vec<String>> {
    let mut tags: Vec<String> = Vec::new();
    // re.split(r"[,\s]+", value)
    for token in value.split(|c| c == ',' || is_py_space(c)) {
        let tag: String = token
            .trim_start_matches('#')
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if !tag.is_empty() && !tags.iter().any(|t| t.to_lowercase() == tag.to_lowercase()) {
            tags.push(tag);
        }
    }
    if !py_trim(value).is_empty() && tags.is_empty() {
        return Err(Error::value("Enter at least one hashtag."));
    }
    tags.truncate(5);
    Ok(tags)
}

/// Hasil emulasi `urlsplit` bagian yang dipakai `source_label`.
struct SplitUrl {
    scheme: String,
    hostname: Option<String>,
    username: Option<String>,
    password: Option<String>,
    port: Option<String>,
}

fn urlsplit(source: &str) -> std::result::Result<SplitUrl, Error> {
    // Skema: [a-zA-Z][a-zA-Z0-9+.-]* sebelum ':' pertama, tanpa '/', '?',
    // '#' mendahului. Selain itu skema kosong (urlsplit tidak menebak).
    let mut scheme = "";
    let mut rest = source;
    if let Some(colon) = source.find(':') {
        let candidate = &source[..colon];
        let valid = !candidate.is_empty()
            && candidate
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            && candidate
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if valid {
            scheme = candidate;
            rest = &source[colon + 1..];
        }
    }
    // Netloc hanya bila rest diawali "//", sampai '/', '?' atau '#'.
    let mut netloc = "";
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        netloc = &after[..end];
    }
    // NFKC: karakter yang terurai jadi '/', '?', '#', '@', ':' di netloc
    // ditolak urlsplit. Std tidak punya NFKC; bentuk fullwidth ASCII
    // (kasus nyata) dicek, sisanya gap tercatat.
    for c in netloc.chars() {
        if ('\u{ff01}'..='\u{ff5e}').contains(&c) {
            let mapped = char::from_u32(c as u32 - 0xfee0).unwrap_or(c);
            if matches!(mapped, '/' | '?' | '#' | '@' | ':') {
                return Err(Error::value(format!(
                    "netloc '{netloc}' contains invalid characters under NFKC normalization"
                )));
            }
        }
    }
    let (userinfo, hostport) = match netloc.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, netloc),
    };
    let (username, password) = match userinfo {
        Some(user) => match user.split_once(':') {
            Some((name, pass)) => (Some(name.to_string()), Some(pass.to_string())),
            None => (Some(user.to_string()), None),
        },
        None => (None, None),
    };
    let (hostname, port) = if hostport.is_empty() {
        (None, None)
    } else if let Some(bracketed) = hostport.strip_prefix('[') {
        match bracketed.split_once(']') {
            Some((host, tail)) => {
                let port = tail.strip_prefix(':').map(str::to_string);
                if !tail.is_empty() && port.is_none() {
                    // urlsplit: sisa sesudah ']' tanpa ':' -> hostname
                    // tetap terbaca, port None. (CPython membiarkannya.)
                }
                (Some(host.to_lowercase()), port)
            }
            None => return Err(Error::value("Invalid IPv6 URL")),
        }
    } else {
        match hostport.split_once(':') {
            Some((host, port)) => (
                if host.is_empty() {
                    None
                } else {
                    Some(host.to_lowercase())
                },
                Some(port.to_string()),
            ),
            None => (Some(hostport.to_lowercase()), None),
        }
    };
    Ok(SplitUrl {
        scheme: scheme.to_lowercase(),
        hostname,
        username,
        password,
        port,
    })
}

/// Padanan `source_label(source)`.
pub fn source_label(source: &str) -> Result<String> {
    if source.is_empty() {
        return Ok(String::new());
    }
    let parts = urlsplit(source)?;
    // `parts.username`/`password` string kosong = falsy di Python.
    let bad_user = parts.username.as_deref().is_some_and(|u| !u.is_empty());
    let bad_pass = parts.password.as_deref().is_some_and(|p| !p.is_empty());
    if (parts.scheme != "http" && parts.scheme != "https")
        || parts.hostname.as_deref().is_none_or(|h| h.is_empty())
        || bad_user
        || bad_pass
        || source.chars().any(|c| is_py_space(c) || (c as u32) < 32)
    {
        return Err(Error::value("Source link must be an http(s) URL."));
    }
    // parts.port  # Reject malformed ports, too.
    if let Some(port) = &parts.port {
        if !port.is_empty() {
            if !port.chars().all(|c| c.is_numeric()) {
                return Err(Error::value(format!(
                    "Port could not be cast to integer value as '{port}'"
                )));
            }
            // Digit Unicode non-ASCII: isdigit() Python lolos, int() bisa
            // gagal; aproksimasi: hanya ASCII yang dihitung nilainya.
            let value: Option<u64> = port.parse().ok();
            match value {
                Some(v) if v <= 65535 => {}
                Some(_) => return Err(Error::value("Port out of range 0-65535")),
                None => {
                    if port.chars().all(|c| c.is_ascii_digit()) {
                        return Err(Error::value("Port out of range 0-65535"));
                    }
                    return Err(Error::value(format!(
                        "invalid literal for int() with base 10: '{port}'"
                    )));
                }
            }
        }
    }
    let host = parts.hostname.unwrap_or_default();
    for (hosts, label) in [
        (&["youtube.com", "youtu.be"][..], "Youtube"),
        (&["tiktok.com"][..], "TikTok"),
        (&["instagram.com"][..], "Instagram"),
        (&["twitch.tv"][..], "Twitch"),
        (&["x.com", "twitter.com"][..], "X"),
        (&["kick.com"][..], "Kick"),
        (&["facebook.com", "fb.watch"][..], "Facebook"),
    ] {
        if hosts
            .iter()
            .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
        {
            return Ok(label.to_string());
        }
    }
    Ok("Link".to_string())
}

/// `str.splitlines()` Python: batas \n \r \r\n \v \f \x1c-\x1f \x85
/// \u2028 \u2029, tanpa elemen kosong sesudah batas terakhir.
fn py_splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let bytes: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < bytes.len() {
        let (at, c) = bytes[i];
        if matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{1f}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            lines.push(&text[start..at]);
            let mut next = at + c.len_utf8();
            if c == '\r' && text[next..].starts_with('\n') {
                next += 1;
                i += 1;
            }
            start = next;
        }
        i += 1;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Padanan `parse_sources(value)`: maks 5, dedupe persis, urutan sama.
pub fn parse_sources(value: SourceInput<'_>) -> Result<Vec<String>> {
    let values: Vec<&str> = match value {
        SourceInput::Text(text) => py_splitlines(text),
        SourceInput::List(list) => list.iter().map(String::as_str).collect(),
    };
    let mut sources: Vec<String> = Vec::new();
    for (index, raw) in values.iter().enumerate() {
        let source = py_trim(raw);
        if source.is_empty() {
            continue;
        }
        if let Err(error) = source_label(source) {
            return Err(Error::value(format!("Source line {}: {error}", index + 1)));
        }
        if !sources.iter().any(|s| s == source) {
            sources.push(source.to_string());
        }
    }
    if sources.len() > 5 {
        return Err(Error::value("Source links: use at most 5 links."));
    }
    Ok(sources)
}

// ---- strip_footer: dua regex akhir-teks diporting sebagai parser ----

/// Sisa teks seluruhnya whitespace Python (untuk `\s*$`).
fn all_space(text: &str) -> bool {
    text.chars().all(is_py_space)
}

/// Baris hashtag `(?:[ \t]*(?:#[\w]+[ \t]*)+)` utuh satu baris.
fn is_hashtag_line(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() && matches!(chars[i], ' ' | '\t') {
        i += 1;
    }
    let mut tokens = 0;
    while i < chars.len() && chars[i] == '#' {
        let start = i + 1;
        let mut j = start;
        while j < chars.len() && is_word_char(chars[j]) {
            j += 1;
        }
        if j == start {
            return false;
        }
        tokens += 1;
        i = j;
        while i < chars.len() && matches!(chars[i], ' ' | '\t') {
            i += 1;
        }
    }
    tokens > 0 && i == chars.len()
}

/// `(?:\n|^)[ \t]*(?:#[\w]+[ \t]*)+(?:\n[ \t]*(?:#[\w]+[ \t]*)+)*\s*$`
/// dicari leftmost seperti `re.sub`; kembalikan teks tanpa match.
fn strip_hashtag_footer(body: &str) -> &str {
    // Kandidat awal match: 0, atau posisi '\n' (match memakan '\n'-nya).
    let mut candidates = vec![0usize];
    candidates.extend(body.match_indices('\n').map(|(at, _)| at));
    for start in candidates {
        let rest = if start == 0 && !body.starts_with('\n') {
            body
        } else if body[start..].starts_with('\n') {
            &body[start + 1..]
        } else {
            continue;
        };
        // Baris-baris hashtag berurutan + `\s*$`: ekor whitespace
        // (termasuk \r\n) dibuang dulu, sisanya wajib baris hashtag semua.
        let core = rest.trim_end_matches(is_py_space);
        if !core.is_empty() && core.split('\n').all(is_hashtag_line) {
            return &body[..start];
        }
    }
    body
}

/// Satu baris sumber `[^\n]+: https?://[^\s]+[ \t]*` utuh.
fn is_source_line(line: &str) -> bool {
    // [^\n]+ greedy: coba pemisah ": http(s)://" dari yang terakhir.
    for (at, _) in line
        .match_indices(": http")
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if at == 0 {
            continue; // [^\n]+ wajib minimal 1 char
        }
        let after = &line[at + 2..];
        let url = if let Some(u) = after.strip_prefix("https://") {
            u
        } else if let Some(u) = after.strip_prefix("http://") {
            u
        } else {
            continue;
        };
        // [^\s]+ lalu [ \t]* sampai akhir baris.
        let token_len = url
            .char_indices()
            .find(|(_, c)| is_py_space(*c))
            .map(|(i, _)| i)
            .unwrap_or(url.len());
        if token_len > 0 && url[token_len..].chars().all(|c| matches!(c, ' ' | '\t')) {
            return true;
        }
    }
    false
}

/// `(?:\n|^)[ \t]*Sc[ \t]*:[ \t]*\n(?:[^\n]+: https?://[^\s]+[ \t]*(?:\n|$))+\s*$`
/// leftmost seperti `re.sub`.
fn strip_source_footer(body: &str) -> &str {
    let mut candidates = vec![0usize];
    candidates.extend(body.match_indices('\n').map(|(at, _)| at));
    for start in candidates {
        let rest = if start == 0 && !body.starts_with('\n') {
            body
        } else if body[start..].starts_with('\n') {
            &body[start + 1..]
        } else {
            continue;
        };
        let Some((header, after_header)) = rest.split_once('\n') else {
            continue;
        };
        // [ \t]*Sc[ \t]*:[ \t]*
        let header = header.trim_start_matches([' ', '\t']);
        let Some(header) = header.strip_prefix("Sc") else {
            continue;
        };
        let header = header.trim_start_matches([' ', '\t']);
        let Some(header) = header.strip_prefix(':') else {
            continue;
        };
        if !header.chars().all(|c| matches!(c, ' ' | '\t')) {
            continue;
        }
        // 1+ baris sumber, lalu sisa whitespace saja.
        let mut matched = 0;
        let mut ok = false;
        let mut lines = after_header.split('\n').peekable();
        while let Some(line) = lines.next() {
            if is_source_line(line) {
                matched += 1;
                if lines.peek().is_none() {
                    ok = true;
                }
                continue;
            }
            let tail_start =
                after_header.len() - line.len() - lines.map(|l| l.len() + 1).sum::<usize>();
            ok = matched > 0 && all_space(&after_header[tail_start..]);
            break;
        }
        if ok && matched > 0 {
            return &body[..start];
        }
    }
    body
}

/// Padanan `strip_footer(body)`.
pub fn strip_footer(body: &str) -> String {
    py_trim(strip_source_footer(strip_hashtag_footer(body))).to_string()
}

/// Padanan `compose_description(body, tags, source)`: total maks 2200
/// code point, footer dilindungi dari pemotongan body.
pub fn compose_description(body: &str, tags: &[String], source: SourceInput<'_>) -> Result<String> {
    let sources = parse_sources(source)?;
    let mut footer_parts: Vec<String> = Vec::new();
    if !sources.is_empty() {
        let mut lines = vec!["Sc :".to_string()];
        for url in &sources {
            lines.push(format!("{}: {url}", source_label(url)?));
        }
        footer_parts.push(lines.join("\n"));
    }
    if !tags.is_empty() {
        footer_parts.push(
            tags.iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    let footer = footer_parts.join("\n\n");
    if char_len(&footer) > 2200 {
        return Err(Error::value(
            "Hashtags and source link must fit within 2200 characters.",
        ));
    }
    let mut body = body.to_string();
    if !tags.is_empty() {
        // re.sub(r"(?<!\w)#[\w]+", "", body) lalu re.sub(r"[ \t]+", " ")
        let chars: Vec<char> = body.chars().collect();
        let mut cleaned = String::new();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '#'
                && (i == 0 || !is_word_char(chars[i - 1]))
                && chars.get(i + 1).is_some_and(|c| is_word_char(*c))
            {
                i += 1;
                while i < chars.len() && is_word_char(chars[i]) {
                    i += 1;
                }
            } else {
                cleaned.push(chars[i]);
                i += 1;
            }
        }
        let mut collapsed = String::new();
        let mut in_run = false;
        for c in cleaned.chars() {
            if matches!(c, ' ' | '\t') {
                if !in_run {
                    collapsed.push(' ');
                    in_run = true;
                }
            } else {
                collapsed.push(c);
                in_run = false;
            }
        }
        body = collapsed;
    }
    let budget = 2200usize
        .saturating_sub(char_len(&footer))
        .saturating_sub(if footer.is_empty() { 0 } else { 2 });
    let trimmed = py_trim(&body);
    let cut: String = trimmed.chars().take(budget).collect();
    let body = cut.trim_end_matches(is_py_space);
    let parts: Vec<&str> = [body, footer.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    Ok(parts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags() -> Vec<String> {
        ["gta6", "gta5", "gameplaygta6", "windahbasudara", "ezklip"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn parse_tags_check_py() {
        assert_eq!(
            parse_tags("gta6, gta5, gameplaygta6, windahbasudara, ezklip").unwrap(),
            tags()
        );
        assert_eq!(
            parse_tags("#windahbasudara #GTAVI #windahGTAVI #motionklip #ezklip").unwrap(),
            [
                "windahbasudara",
                "GTAVI",
                "windahGTAVI",
                "motionklip",
                "ezklip"
            ]
        );
        assert_eq!(
            parse_tags("#GTAVI gtavi,a,b,c,d,e").unwrap(),
            ["GTAVI", "a", "b", "c", "d"]
        );
        assert_eq!(
            parse_tags("#café, #foo-bar, __").unwrap(),
            ["café", "foobar", "__"]
        );
        assert_eq!(parse_tags("").unwrap(), Vec::<String>::new());
        assert_eq!(
            parse_tags("### , !!!").unwrap_err().to_string(),
            "Enter at least one hashtag."
        );
    }

    #[test]
    fn sources_check_py() {
        let sources = vec![
            "https://www.youtube.com/@WindahBasudara".to_string(),
            "https://www.tiktok.com/@windah".to_string(),
        ];
        assert_eq!(
            parse_sources(SourceInput::Text(&format!(
                "{}\n{}\n{}",
                sources[0], sources[1], sources[0]
            )))
            .unwrap(),
            sources
        );
        let five: Vec<String> = (0..5).map(|i| format!("https://example.com/{i}")).collect();
        assert_eq!(parse_sources(SourceInput::List(&five)).unwrap().len(), 5);
        let six: Vec<String> = (0..6).map(|i| format!("https://example.com/{i}")).collect();
        assert!(parse_sources(SourceInput::List(&six)).is_err());
        assert_eq!(
            parse_sources(SourceInput::Text(&sources[0])).unwrap(),
            sources[..1]
        );
        let labels: Vec<String> = [
            "youtube.com",
            "youtu.be",
            "m.tiktok.com",
            "instagram.com",
            "twitch.tv",
            "x.com",
            "twitter.com",
            "kick.com",
            "facebook.com",
            "fb.watch",
            "notyoutube.com",
        ]
        .iter()
        .map(|host| source_label(&format!("https://{host}")).unwrap())
        .collect();
        assert_eq!(
            labels,
            [
                "Youtube",
                "Youtube",
                "TikTok",
                "Instagram",
                "Twitch",
                "X",
                "X",
                "Kick",
                "Facebook",
                "Facebook",
                "Link"
            ]
        );
    }

    #[test]
    fn compose_check_py() {
        let sources = vec![
            "https://www.youtube.com/@WindahBasudara".to_string(),
            "https://www.tiktok.com/@windah".to_string(),
        ];
        let expected = format!(
            "Deskripsi\n\nSc :\nYoutube: {}\n\n#gta6 #gta5 #gameplaygta6 #windahbasudara #ezklip",
            sources[0]
        );
        assert_eq!(
            compose_description("Deskripsi #llm", &tags(), SourceInput::List(&sources[..1]))
                .unwrap(),
            expected
        );
        let multi = compose_description("Deskripsi", &tags(), SourceInput::List(&sources)).unwrap();
        assert!(multi.contains(&format!(
            "Sc :\nYoutube: {}\nTikTok: {}",
            sources[0], sources[1]
        )));
        assert_eq!(
            compose_description(&strip_footer(&multi), &tags(), SourceInput::List(&sources))
                .unwrap(),
            multi
        );
        assert_eq!(
            compose_description("Body #llm", &[], SourceInput::Text("")).unwrap(),
            "Body #llm"
        );
        let capped =
            compose_description(&"a".repeat(3000), &tags(), SourceInput::List(&sources)).unwrap();
        assert_eq!(capped.chars().count(), 2200);
        assert!(capped.ends_with("#ezklip"));
    }
}
