//! Lyrics romanization and translation.
//!
//! Done on the device: Japanese kana (Hepburn), Korean Hangul (Revised
//! Romanization with the common sound changes), Cyrillic and Greek.
//! Chinese characters and Japanese kanji need a dictionary, so lines with
//! them — and translations — come from Aria on the bridge
//! (`/api/lyrics/translate`), cached on the device per song and language.

use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

// ---- Japanese kana -----------------------------------------------------------------------

fn kana_base(c: char) -> Option<&'static str> {
    // Hiragana; katakana is mapped to hiragana first.
    Some(match c {
        'あ' => "a", 'い' => "i", 'う' => "u", 'え' => "e", 'お' => "o",
        'か' => "ka", 'き' => "ki", 'く' => "ku", 'け' => "ke", 'こ' => "ko",
        'が' => "ga", 'ぎ' => "gi", 'ぐ' => "gu", 'げ' => "ge", 'ご' => "go",
        'さ' => "sa", 'し' => "shi", 'す' => "su", 'せ' => "se", 'そ' => "so",
        'ざ' => "za", 'じ' => "ji", 'ず' => "zu", 'ぜ' => "ze", 'ぞ' => "zo",
        'た' => "ta", 'ち' => "chi", 'つ' => "tsu", 'て' => "te", 'と' => "to",
        'だ' => "da", 'ぢ' => "ji", 'づ' => "zu", 'で' => "de", 'ど' => "do",
        'な' => "na", 'に' => "ni", 'ぬ' => "nu", 'ね' => "ne", 'の' => "no",
        'は' => "ha", 'ひ' => "hi", 'ふ' => "fu", 'へ' => "he", 'ほ' => "ho",
        'ば' => "ba", 'び' => "bi", 'ぶ' => "bu", 'べ' => "be", 'ぼ' => "bo",
        'ぱ' => "pa", 'ぴ' => "pi", 'ぷ' => "pu", 'ぺ' => "pe", 'ぽ' => "po",
        'ま' => "ma", 'み' => "mi", 'む' => "mu", 'め' => "me", 'も' => "mo",
        'や' => "ya", 'ゆ' => "yu", 'よ' => "yo",
        'ら' => "ra", 'り' => "ri", 'る' => "ru", 'れ' => "re", 'ろ' => "ro",
        'わ' => "wa", 'ゐ' => "i", 'ゑ' => "e", 'を' => "o", 'ん' => "n",
        'ゔ' => "vu",
        'ぁ' => "a", 'ぃ' => "i", 'ぅ' => "u", 'ぇ' => "e", 'ぉ' => "o",
        'ゃ' => "ya", 'ゅ' => "yu", 'ょ' => "yo", 'ゎ' => "wa",
        _ => return None,
    })
}

fn to_hiragana(c: char) -> char {
    match c as u32 {
        0x30A1..=0x30F6 => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        _ => c,
    }
}

fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3041..=0x3096 | 0x30A1..=0x30FA | 0x30FC)
}

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x20000..=0x2A6DF)
}

/// Kana run -> Hepburn.
fn kana_romaji(s: &[char]) -> String {
    let h: Vec<char> = s.iter().map(|c| to_hiragana(*c)).collect();
    let mut out = String::new();
    let mut i = 0;
    let mut geminate = false;
    while i < h.len() {
        let c = h[i];
        if c == 'っ' {
            geminate = true;
            i += 1;
            continue;
        }
        if c == 'ー' || s[i] == 'ー' {
            if let Some(v) = out.chars().last().filter(|v| "aeiou".contains(*v)) {
                out.push(v);
            }
            i += 1;
            continue;
        }
        let Some(base) = kana_base(c) else {
            out.push(s[i]);
            i += 1;
            continue;
        };
        let mut syl = base.to_string();
        // Small ya/yu/yo after an i-row kana: kya, sha, cho…
        if let Some(next) = h.get(i + 1).copied().filter(|n| matches!(n, 'ゃ' | 'ゅ' | 'ょ')) {
            if syl.ends_with('i') && syl.len() > 1 {
                let v = &kana_base(next).unwrap()[1..];
                syl.pop();
                if syl == "sh" || syl == "ch" || syl == "j" {
                    syl.push_str(v);
                } else {
                    syl.push('y');
                    syl.push_str(v);
                }
                i += 1;
            }
        } else if let Some(next) = h.get(i + 1).copied().filter(|n| matches!(n, 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ')) {
            // Katakana loanword sounds: fa, ti, di, wi, she, che, je, vu…
            let v = kana_base(next).unwrap();
            let head = match base {
                "fu" => Some("f"),
                "te" => Some("t"),
                "de" => Some("d"),
                "u" => Some("w"),
                "vu" => Some("v"),
                "shi" => Some("sh"),
                "chi" => Some("ch"),
                "ji" => Some("j"),
                "tsu" => Some("ts"),
                _ => None,
            };
            if let Some(hd) = head {
                syl = format!("{hd}{v}");
                i += 1;
            }
        }
        if geminate {
            let first = syl.chars().next().unwrap_or('t');
            if syl.starts_with("ch") {
                out.push('t');
            } else if !"aeiou".contains(first) {
                out.push(first);
            }
            geminate = false;
        }
        // ん before a vowel or y: n'.
        if syl == "n" {
            let next_vowel = h.get(i + 1).and_then(|n| kana_base(*n)).is_some_and(|b| b.starts_with(['a', 'e', 'i', 'o', 'u', 'y']));
            out.push_str(if next_vowel { "n'" } else { "n" });
        } else {
            out.push_str(&syl);
        }
        i += 1;
    }
    out
}

// ---- Korean Hangul -------------------------------------------------------------------------

const INITIAL: [&str; 19] = ["g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h"];
const MEDIAL: [&str; 21] = ["a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu", "eu", "ui", "i"];
/// Final consonant at the end of a syllable (before a consonant / at the end).
const FINAL: [&str; 28] = ["", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p", "t", "t", "ng", "t", "t", "k", "t", "p", "t"];
/// Final consonant carried onto a following silent ㅇ (liaison).
const FINAL_LIAISON: [&str; 28] = ["", "g", "kk", "ks", "n", "nj", "nh", "d", "r", "lg", "lm", "lb", "ls", "lt", "lp", "lh", "m", "b", "bs", "s", "ss", "ng", "j", "ch", "k", "t", "p", "h"];

fn hangul_parts(c: char) -> Option<(usize, usize, usize)> {
    let u = c as u32;
    if !(0xAC00..=0xD7A3).contains(&u) {
        return None;
    }
    let s = (u - 0xAC00) as usize;
    Some((s / 588, (s % 588) / 28, s % 28))
}

fn hangul_romaji(s: &[char]) -> String {
    let parts: Vec<(usize, usize, usize)> = s.iter().filter_map(|c| hangul_parts(*c)).collect();
    let mut out = String::new();
    for (i, (ini, med, fin)) in parts.iter().enumerate() {
        let next = parts.get(i + 1);
        // Initial ㄹ at the start of a word is "r" before a vowel; keep RR's "r".
        out.push_str(INITIAL[*ini]);
        out.push_str(MEDIAL[*med]);
        if *fin != 0 {
            match next {
                // Liaison: the final moves to the next silent initial.
                Some((11, _, _)) if FINAL_LIAISON[*fin] != "ng" => out.push_str(FINAL_LIAISON[*fin]),
                // Nasal assimilation before ㄴ/ㅁ: ㄱ→ng, ㄷ→n, ㅂ→m.
                Some((2 | 6, _, _)) if FINAL[*fin] == "k" => out.push_str("ng"),
                Some((2 | 6, _, _)) if FINAL[*fin] == "t" => out.push('n'),
                Some((2 | 6, _, _)) if FINAL[*fin] == "p" => out.push('m'),
                // ㄹㄹ is "ll".
                Some((5, _, _)) if FINAL[*fin] == "l" || FINAL[*fin] == "n" => out.push('l'),
                _ => out.push_str(FINAL[*fin]),
            }
        }
    }
    // ㄹㄹ / ㄴㄹ → "ll": fix "lr" left by the simple pass.
    out.replace("lr", "ll")
}

// ---- Cyrillic / Greek ----------------------------------------------------------------------

fn cyrillic(c: char) -> Option<&'static str> {
    let lower = c.to_lowercase().next()?;
    Some(match lower {
        'а' => "a", 'б' => "b", 'в' => "v", 'г' => "g", 'ґ' => "g", 'д' => "d", 'е' => "e", 'ё' => "yo", 'є' => "ye",
        'ж' => "zh", 'з' => "z", 'и' => "i", 'і' => "i", 'ї' => "yi", 'й' => "y", 'к' => "k", 'л' => "l", 'м' => "m",
        'н' => "n", 'о' => "o", 'п' => "p", 'р' => "r", 'с' => "s", 'т' => "t", 'у' => "u", 'ў' => "w", 'ф' => "f",
        'х' => "kh", 'ц' => "ts", 'ч' => "ch", 'ш' => "sh", 'щ' => "shch", 'ъ' => "", 'ы' => "y", 'ь' => "",
        'э' => "e", 'ю' => "yu", 'я' => "ya", 'ђ' => "đ", 'ј' => "j", 'љ' => "lj", 'њ' => "nj", 'ћ' => "ć", 'џ' => "dž",
        _ => return None,
    })
}

fn greek(c: char) -> Option<&'static str> {
    let base = c.nfd().next()?;
    let lower = base.to_lowercase().next()?;
    Some(match lower {
        'α' => "a", 'β' => "v", 'γ' => "g", 'δ' => "d", 'ε' => "e", 'ζ' => "z", 'η' => "i", 'θ' => "th", 'ι' => "i",
        'κ' => "k", 'λ' => "l", 'μ' => "m", 'ν' => "n", 'ξ' => "x", 'ο' => "o", 'π' => "p", 'ρ' => "r", 'σ' | 'ς' => "s",
        'τ' => "t", 'υ' => "y", 'φ' => "f", 'χ' => "ch", 'ψ' => "ps", 'ω' => "o",
        _ => return None,
    })
}

fn cap(s: &str, upper: bool) -> String {
    if !upper {
        return s.to_string();
    }
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Run {
    Kana,
    Hangul,
    Other,
}

fn run_of(c: char) -> Run {
    if is_kana(c) {
        Run::Kana
    } else if hangul_parts(c).is_some() {
        Run::Hangul
    } else {
        Run::Other
    }
}

/// The line in Latin letters, or None when there's nothing to romanize
/// (already Latin) or it needs a dictionary (Chinese characters / kanji).
#[uniffi::export]
pub fn lyrics_romanize_line(line: String) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    if chars.iter().any(|c| is_han(*c)) {
        return None;
    }
    let mut changed = false;
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let r = run_of(chars[i]);
        let mut j = i;
        while j < chars.len() && run_of(chars[j]) == r {
            j += 1;
        }
        let run = &chars[i..j];
        match r {
            Run::Kana => {
                changed = true;
                if out.chars().last().is_some_and(|l| !l.is_whitespace() && !matches!(l, '(' | '"' | '\'' | '[')) {
                    out.push(' ');
                }
                out.push_str(&kana_romaji(run));
                if chars.get(j).is_some_and(|n| n.is_alphanumeric()) {
                    out.push(' ');
                }
            }
            Run::Hangul => {
                changed = true;
                out.push_str(&hangul_romaji(run));
            }
            Run::Other => {
                for c in run {
                    if let Some(t) = cyrillic(*c).or_else(|| greek(*c)) {
                        changed = true;
                        out.push_str(&cap(t, c.is_uppercase()));
                    } else {
                        // Japanese / CJK punctuation -> ASCII.
                        out.push(match c {
                            '、' => ',',
                            '。' => '.',
                            '！' => '!',
                            '？' => '?',
                            '「' | '」' | '『' | '』' => '"',
                            '　' => ' ',
                            '～' | '〜' => '~',
                            _ => *c,
                        });
                    }
                }
            }
        }
        i = j;
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    changed.then_some(out)
}

/// Romanization for every line (None where there's nothing to do).
#[uniffi::export]
pub fn lyrics_romanize(lines: Vec<String>) -> Vec<Option<String>> {
    lines.into_iter().map(lyrics_romanize_line).collect()
}

/// The lyrics have lines in another script (show the romanization option).
#[uniffi::export]
pub fn lyrics_has_foreign_script(lines: Vec<String>) -> bool {
    lines.iter().any(|l| l.chars().any(|c| is_han(c) || is_kana(c) || hangul_parts(c).is_some() || cyrillic(c).is_some() || greek(c).is_some()))
}

// ---- translation (Aria on the bridge) ------------------------------------------------------

const NS: &str = "lyrics_translations_v1";
const MAX_CACHED: usize = 300;

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LyricsTranslation {
    /// Same length as the input lines; empty strings for blank lines.
    pub translated: Vec<String>,
    /// Romanization per line (device first, Aria for Chinese / kanji).
    pub romanized: Vec<Option<String>>,
    /// Language code it was translated into.
    pub language: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    entries: HashMap<String, (f64, LyricsTranslation)>,
}

fn cache_key(song_key: &str, lang: &str, lines: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for l in lines {
        h.update(l.as_bytes());
        h.update([0]);
    }
    format!("{song_key}|{lang}|{}", &hex::encode(h.finalize())[..16])
}

/// Translate the lyrics (and romanize lines with Chinese characters) via
/// Aria. `language`: a language code like "en" (the device language).
/// `translate`: false = only fill in romanization. Cached per song.
#[uniffi::export]
pub async fn lyrics_translate(song_id: String, lines: Vec<String>, language: String, translate: bool) -> Option<LyricsTranslation> {
    let lang = if language.trim().is_empty() { "en".to_string() } else { language.trim().to_lowercase() };
    let mode = if translate { lang.clone() } else { format!("rom:{lang}") };
    let key = cache_key(&crate::extras::song_key(&song_id), &mode, &lines);
    if let Some((_, t)) = store::load_shared::<Cache>(NS).entries.get(&key) {
        return Some(t.clone());
    }
    let local = lyrics_romanize(lines.clone());
    let needs_aria = translate || lines.iter().any(|l| l.chars().any(is_han));
    let mut result = LyricsTranslation { translated: vec![String::new(); lines.len()], romanized: local.clone(), language: lang.clone() };
    if needs_aria {
        let body = serde_json::json!({"lines": lines, "language": lang, "translate": translate});
        let resp = crate::on_rt(async move { crate::bridge::call("POST", "/api/lyrics/translate", serde_json::to_vec(&body).ok(), 60.0).await }).await;
        #[derive(Deserialize)]
        struct R {
            translated: Vec<String>,
            romanized: Vec<String>,
        }
        match resp {
            Ok((200, b)) => {
                let r: R = serde_json::from_slice(&b).ok()?;
                if r.translated.len() == lines.len() {
                    result.translated = r.translated;
                }
                if r.romanized.len() == lines.len() {
                    for (i, rom) in r.romanized.into_iter().enumerate() {
                        if result.romanized[i].is_none() && !rom.trim().is_empty() && rom.trim() != lines[i].trim() {
                            result.romanized[i] = Some(rom);
                        }
                    }
                }
            }
            _ => {
                if translate {
                    return None;
                }
            }
        }
    }
    let mut c: Cache = store::load(NS);
    if c.entries.len() >= MAX_CACHED {
        if let Some(oldest) = c.entries.iter().min_by(|a, b| a.1.0.total_cmp(&b.1.0)).map(|(k, _)| k.clone()) {
            c.entries.remove(&oldest);
        }
    }
    c.entries.insert(key, (store::now(), result.clone()));
    store::save(NS, &c);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> String {
        lyrics_romanize_line(s.into()).unwrap_or_default()
    }

    #[test]
    fn kana() {
        assert_eq!(r("ありがとう"), "arigatou");
        assert_eq!(r("きゃりーぱみゅぱみゅ"), "kyariipamyupamyu");
        assert_eq!(r("ちょっと"), "chotto");
        assert_eq!(r("まっちゃ"), "matcha");
        assert_eq!(r("しんゆう"), "shin'yuu");
        assert_eq!(r("コーヒー"), "koohii");
        assert_eq!(r("パーティー"), "paatii");
        assert_eq!(r("ファン"), "fan");
        assert_eq!(r("さようなら、またね。"), "sayounara, matane.");
        assert_eq!(r("Love ソング"), "Love songu");
    }

    #[test]
    fn hangul() {
        assert_eq!(r("사랑해"), "saranghae");
        assert_eq!(r("안녕하세요"), "annyeonghaseyo");
        assert_eq!(r("한국어"), "hangugeo");
        assert_eq!(r("감사합니다"), "gamsahamnida");
        assert_eq!(r("서울"), "seoul");
    }

    #[test]
    fn cyrillic_and_greek() {
        assert_eq!(r("Привет мир"), "Privet mir");
        assert_eq!(r("Щука"), "Shchuka");
        assert_eq!(r("Καλημέρα"), "Kalimera");
    }

    #[test]
    fn latin_and_han_lines() {
        assert_eq!(lyrics_romanize_line("Hello world".into()), None);
        assert_eq!(lyrics_romanize_line("夜に駆ける".into()), None);
        assert!(lyrics_has_foreign_script(vec!["hello".into(), "夜".into()]));
        assert!(!lyrics_has_foreign_script(vec!["hello".into(), "Café".into()]));
    }
}
