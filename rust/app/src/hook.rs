//! Padanan `clipx/hook.py`: skor hook heuristik + klasifikasi formula.
//!
//! Python membaca `hooks.json` di samping modulnya; di sini 21 formula
//! (nama + pola `match`) di-embed sebagai tabel konstan supaya binary
//! portable tidak bergantung file data. Pola regex Python dijalankan
//! mini engine backtracking std-only di bawah (dep baru 0): mendukung
//! `\b \d \w \s`, kelas `[...]`, grup + alternasi, `? * + {n,m}`,
//! `^ $ .`, case-insensitive. `\w`/`\d`/`\s` aproksimasi Unicode Rust
//! (`is_alphanumeric`/`is_numeric`/`is_whitespace` + `\x1c`..=`\x1f`).

use std::collections::HashSet;
use std::sync::OnceLock;

use serde_json::{json, Value};

const FILLER: &[&str] = &[
    "basically",
    "actually",
    "literally",
    "just",
    "really",
    "very",
    "so",
    "kind",
    "sort",
    "like",
    "guys",
    "hey",
    "welcome",
    "today",
    "video",
    "subscribe",
    "channel",
    "sih",
    "dong",
    "deh",
    "kayak",
    "banget",
    "gaes",
    "halo",
];
const VAGUE: &[&str] = &[
    "amazing",
    "incredible",
    "insane",
    "crazy",
    "huge",
    "massive",
    "game",
    "changer",
    "secret",
    "powerful",
    "ultimate",
    "best",
    "revolutionary",
    "mind",
    "blowing",
    "unbelievable",
    "gila",
    "keren",
    "mantap",
    "terbaik",
];

const CONCRETE_SRC: &str = r"\b(\d[\d,.]*\s?(%|k|m|x|s|m|h)?|\$\d|\d+\s?(second|minute|hour|day|week|month|year)s?|\d+\s?(detik|menit|jam|hari|minggu|bulan|tahun))\b";
const ADDRESS_SRC: &str = r"\b(you|your|you're|youre|yourself|kamu|lo|lu|elo|anda|kalian)\b";
const STAKE_SRC: &str = r"\b(lose|lost|wasting|waste|quit|fail|broke|cost|risk|before|stop|never|die|dying|dead|rugi|gagal|hilang|jangan|berhenti|bahaya|mati|sebelum)\b";
const CURIOSITY_SRC: &str = r"\b(why|how|what|which|until|before|but|nobody|almost|except|reason|actually|kenapa|gimana|bagaimana|apa|siapa|tapi|ternyata|rahasia|padahal|kecuali)\b";
const LUAR_BIASA_SRC: &str = r"\bluar biasa\b";
const BECAUSE_SRC: &str = r"\b(because|so that|which means)\b";

/// 21 formula dari `clipx/hooks.json` (`name` + `match`), urutan sama.
const FORMULAS: &[(&str, &[&str])] = &[
    (
        "The Statistic",
        &[
            r"\b\d+(\.\d+)?\s?%",
            r"\b\d+ (out of|in) \d+\b",
            r"\b\d{2,}(,\d{3})+\b",
        ],
    ),
    (
        "Someone Else's Result",
        &[
            r"\bthis (channel|guy|creator|account)\b",
            r"\bwent from .* to\b",
            r"\bin (a|one|two|three|\d+) (week|month|year)s?\b",
        ],
    ),
    (
        "The Mistake",
        &[
            r"\byou('re| are) (probably |still )?(doing|making)\b",
            r"\bthe (mistake|reason) (everyone|most people|nobody)\b",
            r"\bstop (doing )?\b",
        ],
    ),
    (
        "Contrarian Flip",
        &[
            r"\beveryone (says|thinks|tells you)\b",
            r"\bis (actually )?wrong\b",
            r"\bnobody (tells|talks about)\b",
        ],
    ),
    (
        "The Reveal",
        &[
            r"\bI('m| am) going to show you\b",
            r"\bhere('s| is) (the|exactly)\b",
            r"\bon screen\b",
        ],
    ),
    (
        "The Superlative",
        &[
            r"\bthe (best|worst|fastest|easiest|only)\b",
            r"\bnumber one\b",
        ],
    ),
    (
        "The Clock",
        &[
            r"\bin (the next )?\d+ (seconds|minutes|hours)\b",
            r"\bby the end of this video\b",
            r"\bunder \d+\b",
        ],
    ),
    (
        "I Tried It",
        &[
            r"\bI (tried|spent|tested|let|gave)\b",
            r"\bfor \d+ (days|weeks|months)\b",
            r"\bso you don'?t have to\b",
        ],
    ),
    (
        "The Question",
        &[r"^(why|how|what|when|should|can|do|does|is)\b", r"\?\s*$"],
    ),
    (
        "Before and After",
        &[
            r"\bbefore\b.*\bafter\b",
            r"\bthis was\b.*\bthis is\b",
            r"\bused to\b",
        ],
    ),
    (
        "The Teardown",
        &[
            r"\b(broke|break|breaking) (it )?down\b",
            r"\bteardown\b",
            r"\banalys(ed|ed|is|e)\b",
            r"\bI pulled\b",
        ],
    ),
    (
        "The Stack",
        &[r"\b\w+ (plus|\+) \w+\b", r"\bcombine\b", r"\btogether\b"],
    ),
    (
        "The Warning",
        &[
            r"\bdo not\b",
            r"\bdon'?t (upload|post|publish|start)\b",
            r"\bbefore you\b",
            r"\bstop\b",
        ],
    ),
    ("The List", &[r"^\d+ \w+", r"\b(here are|these are) \d+\b"]),
    (
        "The Receipt",
        &[
            r"\bthis is (the|my)\b",
            r"\bscreenshot\b",
            r"\bproof\b",
            r"\breceipts?\b",
        ],
    ),
    (
        "The Insider",
        &[
            r"\b(nobody|almost nobody|most people) (knows?|opens?|uses?)\b",
            r"\bhidden\b",
            r"\bburied\b",
        ],
    ),
    (
        "The Impossible Claim",
        &[r"\bwithout\b", r"\bnever\b", r"\bin one\b", r"\bzero\b"],
    ),
    (
        "The Comparison",
        &[
            r"\bvs\.?\b",
            r"\bversus\b",
            r"\bwhich (one )?(is|wins)\b",
            r"\bsame .* (three|two) ways\b",
        ],
    ),
    (
        "The Origin",
        &[
            r"\bevery (video|post) .* starts\b",
            r"\bit all (starts|started)\b",
            r"\bthe (real )?reason\b",
        ],
    ),
    (
        "The Deadline",
        &[
            r"\b(this|next) (week|month|year)\b",
            r"\bis changing\b",
            r"\bno longer\b",
            r"\bas of\b",
        ],
    ),
    (
        "The Direct Address",
        &[
            r"^if you\b",
            r"\bfor (anyone|everyone|people) who\b",
            r"\byou specifically\b",
        ],
    ),
];

fn tip(weakest: &str) -> &'static str {
    match weakest {
        "SPECIFICITY" => "swap one adjective for a number, a name or a date",
        "ADDRESS" => {
            "say 'you' (or its equivalent in the requested language) in the first six words"
        }
        "STAKES" => "name what it costs them to keep doing it the current way",
        "CURIOSITY" => "cut the half of the sentence that answers itself",
        _ => "9 to 24 words. Read it out loud and stop where you run out of breath",
    }
}

struct Compiled {
    concrete: Prog,
    address: Prog,
    stake: Prog,
    curiosity: Prog,
    luar_biasa: Prog,
    because: Prog,
    formulas: Vec<(&'static str, Vec<Prog>)>,
}

fn compiled() -> &'static Compiled {
    static CELL: OnceLock<Compiled> = OnceLock::new();
    CELL.get_or_init(|| Compiled {
        concrete: Prog::compile(CONCRETE_SRC),
        address: Prog::compile(ADDRESS_SRC),
        stake: Prog::compile(STAKE_SRC),
        curiosity: Prog::compile(CURIOSITY_SRC),
        luar_biasa: Prog::compile(LUAR_BIASA_SRC),
        because: Prog::compile(BECAUSE_SRC),
        formulas: FORMULAS
            .iter()
            .map(|(name, patterns)| (*name, patterns.iter().map(|p| Prog::compile(p)).collect()))
            .collect(),
    })
}

/// `str.isspace()` Python: whitespace Unicode + `\x1c`..=`\x1f`.
pub(crate) fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// `str.split()` Python tanpa argumen.
pub(crate) fn py_split(text: &str) -> Vec<&str> {
    text.split(is_py_space)
        .filter(|part| !part.is_empty())
        .collect()
}

/// Padanan `hook.score(text)`: objek JSON
/// `{verdict, band, weakest, tip, formula}` urutan key sama.
pub fn score(text: &str) -> Value {
    let re = compiled();
    let chars: Vec<char> = text.chars().collect();
    // words = re.findall(r"[a-z0-9'%$.]+", text.lower())
    let lower = text.to_lowercase();
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '\'' | '%' | '$' | '.') {
            current.push(c);
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        words.push(current);
    }

    let split = py_split(text);
    let specificity = if words.is_empty() {
        0
    } else {
        let vague = words.iter().filter(|w| VAGUE.contains(&w.as_str())).count() as i64
            + re.luar_biasa.count(&chars) as i64;
        let filler = words
            .iter()
            .filter(|w| FILLER.contains(&w.as_str()))
            .count() as i64;
        let capitals = split
            .iter()
            .skip(1)
            .filter(|w| w.chars().next().is_some_and(|c| c.is_uppercase()))
            .count() as i64;
        34 + re.concrete.count(&chars) as i64 * 22 - vague * 16 - filler * 5
            + (6 * capitals).min(18)
    };
    let n = words.len() as i64;
    let brevity = if n == 0 {
        0
    } else if (9..=24).contains(&n) {
        100
    } else if n < 9 {
        (100 - (9 - n) * 11).max(30)
    } else {
        (100 - (n - 24) * 7).max(10)
    };
    let first_six: Vec<char> = split
        .iter()
        .take(6)
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    let parts: [(&str, i64); 5] = [
        ("SPECIFICITY", specificity),
        (
            "ADDRESS",
            26 + re.address.count(&chars) as i64 * 20
                + if re.address.search(&first_six) { 30 } else { 0 },
        ),
        (
            "STAKES",
            22 + re.stake.count(&chars) as i64 * 26
                + if re.concrete.search(&chars) { 14 } else { 0 },
        ),
        (
            "CURIOSITY",
            24 + re.curiosity.count(&chars) as i64 * 17
                + if text.trim_matches(is_py_space).ends_with('?') {
                    18
                } else {
                    0
                }
                - if re.because.search(&chars) { 18 } else { 0 },
        ),
        ("BREVITY", brevity),
    ];
    let parts: Vec<(&str, i64)> = parts
        .into_iter()
        .map(|(name, value)| (name, value.clamp(0, 100)))
        .collect();
    let mean = parts.iter().map(|(_, v)| *v as f64).sum::<f64>() / parts.len() as f64;
    let minimum = parts.iter().map(|(_, v)| *v).min().unwrap_or(0) as f64;
    // round() Python: ties-to-even.
    let verdict = (0.6 * mean + 0.4 * minimum).round_ties_even() as i64;
    // min(parts, key=parts.get): yang pertama bila seri, urutan dict asli.
    let weakest = parts
        .iter()
        .min_by_key(|(_, v)| *v)
        .map(|(name, _)| *name)
        .unwrap_or("SPECIFICITY");
    let mut formula = "Unclassified";
    let mut hits = 0usize;
    for (name, patterns) in &re.formulas {
        let matched = patterns.iter().filter(|p| p.search(&chars)).count();
        if matched > hits {
            formula = name;
            hits = matched;
        }
    }
    json!({
        "verdict": verdict,
        "band": if verdict >= 72 { "STRONG" } else if verdict >= 55 { "WORKABLE" } else { "WEAK" },
        "weakest": weakest,
        "tip": tip(weakest),
        "formula": formula,
    })
}

// ---- Mini regex backtracking (subset pola hook.py + hooks.json) ----

#[derive(Clone, Debug)]
enum ClassItem {
    Ch(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Clone, Debug)]
enum Inst {
    Char(char),
    Any,
    Class(usize),
    Split(usize, usize), // coba cabang pertama dulu (greedy/alternasi kiri)
    Jmp(usize),
    AssertStart,
    AssertEnd,
    WordBoundary(bool),
    Match,
}

#[derive(Debug)]
struct Prog {
    insts: Vec<Inst>,
    classes: Vec<(bool, Vec<ClassItem>)>, // (negated, items)
}

enum Atom {
    Char(char),
    Any,
    Class(bool, Vec<ClassItem>),
    AssertStart,
    AssertEnd,
    WordBoundary(bool),
    Group(Vec<Vec<Repeat>>),
}

struct Repeat {
    atom: Atom,
    min: u32,
    max: Option<u32>,
    lazy: bool,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }
    fn parse_alts(&mut self) -> Vec<Vec<Repeat>> {
        let mut alts = vec![self.parse_seq()];
        while self.peek() == Some('|') {
            self.pos += 1;
            alts.push(self.parse_seq());
        }
        alts
    }
    fn parse_seq(&mut self) -> Vec<Repeat> {
        let mut seq = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.parse_atom();
            let (mut min, mut max) = (1u32, Some(1u32));
            match self.peek() {
                Some('?') => {
                    self.pos += 1;
                    min = 0;
                }
                Some('*') => {
                    self.pos += 1;
                    min = 0;
                    max = None;
                }
                Some('+') => {
                    self.pos += 1;
                    max = None;
                }
                Some('{') => {
                    if let Some((lo, hi, len)) = self.try_brace() {
                        self.pos += len;
                        min = lo;
                        max = hi;
                    }
                }
                _ => {}
            }
            let lazy = if self.peek() == Some('?') && (min, max) != (1, Some(1)) {
                self.pos += 1;
                true
            } else {
                false
            };
            seq.push(Repeat {
                atom,
                min,
                max,
                lazy,
            });
        }
        seq
    }
    /// `{n}` / `{n,}` / `{n,m}` di posisi sekarang; None = kurung literal.
    fn try_brace(&self) -> Option<(u32, Option<u32>, usize)> {
        let rest: String = self.chars[self.pos..].iter().collect();
        let close = rest.find('}')?;
        let inner = &rest[1..close];
        let (lo, hi) = match inner.split_once(',') {
            Some((a, "")) => (a.parse().ok()?, None),
            Some((a, b)) => (a.parse().ok()?, Some(b.parse().ok()?)),
            None => {
                let n: u32 = inner.parse().ok()?;
                (n, Some(n))
            }
        };
        Some((lo, hi, close + 1))
    }
    fn parse_atom(&mut self) -> Atom {
        match self.bump().unwrap_or('\0') {
            '.' => Atom::Any,
            '^' => Atom::AssertStart,
            '$' => Atom::AssertEnd,
            '(' => {
                // (?:...) dan (?P<name>...) diperlakukan grup biasa.
                if self.peek() == Some('?') {
                    self.pos += 1;
                    if self.peek() == Some(':') {
                        self.pos += 1;
                    }
                }
                let alts = self.parse_alts();
                if self.peek() == Some(')') {
                    self.pos += 1;
                }
                Atom::Group(alts)
            }
            '[' => self.parse_class(),
            '\\' => match self.bump().unwrap_or('\\') {
                'b' => Atom::WordBoundary(true),
                'B' => Atom::WordBoundary(false),
                'd' => Atom::Class(false, vec![ClassItem::Digit(true)]),
                'D' => Atom::Class(false, vec![ClassItem::Digit(false)]),
                'w' => Atom::Class(false, vec![ClassItem::Word(true)]),
                'W' => Atom::Class(false, vec![ClassItem::Word(false)]),
                's' => Atom::Class(false, vec![ClassItem::Space(true)]),
                'S' => Atom::Class(false, vec![ClassItem::Space(false)]),
                'n' => Atom::Char('\n'),
                't' => Atom::Char('\t'),
                'r' => Atom::Char('\r'),
                other => Atom::Char(other),
            },
            other => Atom::Char(other),
        }
    }
    fn parse_class(&mut self) -> Atom {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut items = Vec::new();
        let mut first = true;
        while let Some(c) = self.peek() {
            if c == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            self.pos += 1;
            let lo = if c == '\\' {
                match self.bump().unwrap_or('\\') {
                    'd' => {
                        items.push(ClassItem::Digit(true));
                        continue;
                    }
                    'w' => {
                        items.push(ClassItem::Word(true));
                        continue;
                    }
                    's' => {
                        items.push(ClassItem::Space(true));
                        continue;
                    }
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    other => other,
                }
            } else {
                c
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|&n| n != ']') {
                self.pos += 1; // '-'
                let hi = self.bump().unwrap_or('-');
                let hi = if hi == '\\' {
                    self.bump().unwrap_or('\\')
                } else {
                    hi
                };
                items.push(ClassItem::Range(lo, hi));
            } else {
                items.push(ClassItem::Ch(lo));
            }
        }
        Atom::Class(negated, items)
    }
}

impl Prog {
    fn compile(src: &str) -> Prog {
        let mut parser = Parser {
            chars: src.chars().collect(),
            pos: 0,
        };
        let alts = parser.parse_alts();
        let mut prog = Prog {
            insts: Vec::new(),
            classes: Vec::new(),
        };
        prog.emit_alts(&alts);
        prog.insts.push(Inst::Match);
        prog
    }

    fn emit_alts(&mut self, alts: &[Vec<Repeat>]) {
        if alts.len() == 1 {
            self.emit_seq(&alts[0]);
            return;
        }
        // Split ke alt pertama; alt lain sesudah Jmp melewati sisa.
        let mut jmp_fixups = Vec::new();
        for (i, alt) in alts.iter().enumerate() {
            if i + 1 < alts.len() {
                let split_at = self.insts.len();
                self.insts.push(Inst::Split(split_at + 1, usize::MAX));
                self.emit_seq(alt);
                jmp_fixups.push(self.insts.len());
                self.insts.push(Inst::Jmp(usize::MAX));
                let next_alt = self.insts.len();
                if let Inst::Split(_, ref mut second) = self.insts[split_at] {
                    *second = next_alt;
                }
            } else {
                self.emit_seq(alt);
            }
        }
        let end = self.insts.len();
        for at in jmp_fixups {
            if let Inst::Jmp(ref mut target) = self.insts[at] {
                *target = end;
            }
        }
    }

    fn emit_seq(&mut self, seq: &[Repeat]) {
        for repeat in seq {
            self.emit_repeat(repeat);
        }
    }

    fn emit_repeat(&mut self, repeat: &Repeat) {
        for _ in 0..repeat.min {
            self.emit_atom(&repeat.atom);
        }
        match repeat.max {
            Some(max) if max == repeat.min => {}
            Some(max) => {
                // (max-min) salinan opsional bersarang: (a (a (a)?)?)?
                let optional = max - repeat.min;
                let mut splits = Vec::new();
                for _ in 0..optional {
                    splits.push(self.insts.len());
                    self.insts.push(Inst::Split(usize::MAX, usize::MAX));
                    let body = self.insts.len();
                    let split_at = *splits.last().unwrap();
                    if let Inst::Split(ref mut first, ref mut second) = self.insts[split_at] {
                        if repeat.lazy {
                            *second = body;
                        } else {
                            *first = body;
                        }
                    }
                    self.emit_atom(&repeat.atom);
                }
                let end = self.insts.len();
                for split_at in splits {
                    if let Inst::Split(ref mut first, ref mut second) = self.insts[split_at] {
                        if repeat.lazy {
                            *first = end;
                        } else {
                            *second = end;
                        }
                    }
                }
            }
            None => {
                // Bintang atas satu salinan: L: Split(body, end); body; Jmp L; end:
                let split_at = self.insts.len();
                self.insts.push(Inst::Split(usize::MAX, usize::MAX));
                let body = self.insts.len();
                self.emit_atom(&repeat.atom);
                self.insts.push(Inst::Jmp(split_at));
                let end = self.insts.len();
                if let Inst::Split(ref mut first, ref mut second) = self.insts[split_at] {
                    if repeat.lazy {
                        *first = end;
                        *second = body;
                    } else {
                        *first = body;
                        *second = end;
                    }
                }
            }
        }
    }

    fn emit_atom(&mut self, atom: &Atom) {
        match atom {
            Atom::Char(c) => self.insts.push(Inst::Char(*c)),
            Atom::Any => self.insts.push(Inst::Any),
            Atom::Class(negated, items) => {
                self.classes.push((*negated, items.clone()));
                self.insts.push(Inst::Class(self.classes.len() - 1));
            }
            Atom::AssertStart => self.insts.push(Inst::AssertStart),
            Atom::AssertEnd => self.insts.push(Inst::AssertEnd),
            Atom::WordBoundary(want) => self.insts.push(Inst::WordBoundary(*want)),
            Atom::Group(alts) => self.emit_alts(alts),
        }
    }

    /// Match terikat di `start`; Some(end) = match pertama ala Python.
    fn match_at(&self, text: &[char], start: usize) -> Option<usize> {
        let mut seen = HashSet::new();
        self.run(0, start, text, &mut seen)
    }

    fn run(
        &self,
        pc: usize,
        pos: usize,
        text: &[char],
        seen: &mut HashSet<(usize, usize)>,
    ) -> Option<usize> {
        match &self.insts[pc] {
            Inst::Match => Some(pos),
            Inst::Char(want) => {
                if pos < text.len() && char_eq_ci(text[pos], *want) {
                    self.run(pc + 1, pos + 1, text, seen)
                } else {
                    None
                }
            }
            Inst::Any => {
                if pos < text.len() && text[pos] != '\n' {
                    self.run(pc + 1, pos + 1, text, seen)
                } else {
                    None
                }
            }
            Inst::Class(index) => {
                if pos < text.len() && class_matches(&self.classes[*index], text[pos]) {
                    self.run(pc + 1, pos + 1, text, seen)
                } else {
                    None
                }
            }
            Inst::AssertStart => {
                if pos == 0 {
                    self.run(pc + 1, pos, text, seen)
                } else {
                    None
                }
            }
            Inst::AssertEnd => {
                // $ Python: akhir teks, atau sebelum \n terakhir.
                if pos == text.len() || (pos + 1 == text.len() && text[pos] == '\n') {
                    self.run(pc + 1, pos, text, seen)
                } else {
                    None
                }
            }
            Inst::WordBoundary(want) => {
                let before = pos > 0 && is_word_char(text[pos - 1]);
                let after = pos < text.len() && is_word_char(text[pos]);
                if (before != after) == *want {
                    self.run(pc + 1, pos, text, seen)
                } else {
                    None
                }
            }
            Inst::Jmp(target) => {
                if !seen.insert((pc, pos)) {
                    return None;
                }
                let result = self.run(*target, pos, text, seen);
                seen.remove(&(pc, pos));
                result
            }
            Inst::Split(first, second) => {
                if !seen.insert((pc, pos)) {
                    return None;
                }
                let result = self
                    .run(*first, pos, text, seen)
                    .or_else(|| self.run(*second, pos, text, seen));
                seen.remove(&(pc, pos));
                result
            }
        }
    }

    fn search(&self, text: &[char]) -> bool {
        (0..=text.len()).any(|start| self.match_at(text, start).is_some())
    }

    /// `len(pattern.findall(text))`: match tak-tumpang-tindih kiri-ke-kanan.
    fn count(&self, text: &[char]) -> usize {
        let mut total = 0;
        let mut pos = 0;
        while pos <= text.len() {
            match self.match_at(text, pos) {
                Some(end) if end > pos => {
                    total += 1;
                    pos = end;
                }
                Some(_) => {
                    total += 1;
                    pos += 1;
                }
                None => pos += 1,
            }
        }
        total
    }
}

pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn char_eq_ci(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase()) || a.to_uppercase().eq(b.to_uppercase())
}

fn class_matches(class: &(bool, Vec<ClassItem>), c: char) -> bool {
    let (negated, items) = class;
    let hit = items.iter().any(|item| match item {
        ClassItem::Ch(want) => char_eq_ci(c, *want),
        ClassItem::Range(lo, hi) => {
            (*lo <= c && c <= *hi)
                || c.to_lowercase().any(|l| *lo <= l && l <= *hi)
                || c.to_uppercase().any(|u| *lo <= u && u <= *hi)
        }
        ClassItem::Digit(want) => c.is_numeric() == *want,
        ClassItem::Word(want) => is_word_char(c) == *want,
        ClassItem::Space(want) => is_py_space(c) == *want,
    });
    hit != *negated
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict_band_weakest_formula(text: &str) -> (i64, String, String, String) {
        let result = score(text);
        (
            result["verdict"].as_i64().unwrap(),
            result["band"].as_str().unwrap().to_string(),
            result["weakest"].as_str().unwrap().to_string(),
            result["formula"].as_str().unwrap().to_string(),
        )
    }

    #[test]
    fn english_upstream_parity_check_py() {
        // Kasus test_hook_rules check.py.
        let cases = [
            (
                "Why do your videos die at 30 seconds when the topic is fine?",
                65,
                "WORKABLE",
                "SPECIFICITY",
                "The Question",
            ),
            (
                "Your first 30 seconds are why nobody finishes your videos.",
                56,
                "WORKABLE",
                "STAKES",
                "Unclassified",
            ),
            (
                "Hey guys welcome to my amazing channel",
                18,
                "WEAK",
                "SPECIFICITY",
                "Unclassified",
            ),
            (
                "You lose $500 before you stop making this mistake",
                64,
                "WORKABLE",
                "CURIOSITY",
                "The Warning",
            ),
            (
                "I tested this for 30 days so you don't have to",
                40,
                "WEAK",
                "CURIOSITY",
                "I Tried It",
            ),
        ];
        for (text, verdict, band, weakest, formula) in cases {
            assert_eq!(
                verdict_band_weakest_formula(text),
                (verdict, band.into(), weakest.into(), formula.into()),
                "{text}"
            );
            assert!(!score(text)["tip"].as_str().unwrap().is_empty());
        }
    }

    #[test]
    fn indonesian_regression_check_py() {
        for (text, verdict) in [
            ("Kenapa kamu rugi 30 juta sebelum tahun depan?", 67),
            ("halo gaes keren banget sih dong", 17),
            ("Kamu gagal 3 kali tapi kenapa berhenti sekarang?", 69),
        ] {
            assert_eq!(score(text)["verdict"].as_i64().unwrap(), verdict, "{text}");
        }
        assert!(
            score("ini luar biasa")["verdict"].as_i64().unwrap()
                < score("ini cukup biasa")["verdict"].as_i64().unwrap()
        );
        assert_eq!(score("")["band"], "WEAK");
    }
}
