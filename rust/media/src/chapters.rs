//! Tracklists from text: the chapter timestamps in a YouTube description
//! ("00:00 Intro", "[12:34] Artist - Title", "1:02:03 – Song"), and
//! song lines in a pasted list ("1. Artist - Title", "Title by Artist").
//! Shared by the bridge (YouTube chapters of a mix) and the app core
//! (Mix Chapters, Tracklist Import).

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Chapter {
    pub start: f64,
    pub title: String,
}

/// Finds a timestamp in `line`: (seconds, byte range).
fn find_timestamp(line: &str) -> Option<(f64, usize, usize)> {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() && (i == 0 || !b[i - 1].is_ascii_digit() && b[i - 1] != b':' && b[i - 1] != b'.') {
            // Up to three groups of digits separated by ':'.
            let start = i;
            let mut groups: Vec<u32> = Vec::new();
            let mut j = i;
            loop {
                let gs = j;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                if j - gs == 0 || j - gs > 2 && !groups.is_empty() || j - gs > 3 {
                    break;
                }
                groups.push(line[gs..j].parse().ok()?);
                if j < b.len() && b[j] == b':' && j + 1 < b.len() && b[j + 1].is_ascii_digit() && groups.len() < 3 {
                    j += 1;
                } else {
                    break;
                }
            }
            let ok_end = j >= b.len() || !b[j].is_ascii_digit();
            if groups.len() >= 2 && ok_end {
                let secs_ok = groups[1..].iter().all(|g| *g < 60);
                let tail_two_digits = line[start..j].rsplit(':').next().is_some_and(|s| s.len() == 2);
                if secs_ok && tail_two_digits {
                    let t = groups.iter().fold(0u64, |acc, g| acc * 60 + *g as u64) as f64;
                    return Some((t, start, j));
                }
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    None
}

const TRIM: &[char] = &[' ', '\t', '-', '–', '—', '|', ':', '•', '·', '.', ')', '(', '[', ']', '>', '~', '/', '*', '#'];

fn clean_title(s: &str) -> String {
    let s = s.trim_matches(TRIM).trim();
    // Leading "01." / "1)" / "#3" numbering.
    let mut t = s;
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 3 {
        let rest = &t[digits..];
        if rest.starts_with(['.', ')', ' ']) {
            t = rest.trim_start_matches(['.', ')']).trim();
        }
    }
    t.trim_matches(TRIM).trim().to_string()
}

/// Chapters from description text. Needs at least 3 ascending timestamps,
/// the first within the first minute (else none: it's not a tracklist).
/// `duration`: the video's length (0 = unknown); later stamps are dropped.
pub fn parse_chapters(text: &str, duration: f64) -> Vec<Chapter> {
    let mut out: Vec<Chapter> = Vec::new();
    for line in text.lines() {
        let Some((t, s, e)) = find_timestamp(line) else { continue };
        if duration > 0.0 && t >= duration {
            continue;
        }
        if out.last().is_some_and(|c| t <= c.start) {
            // Not ascending: a second list (e.g. "timestamps of the best bits"). Stop.
            break;
        }
        let title = clean_title(&format!("{} {}", &line[..s], &line[e..]));
        out.push(Chapter { start: t, title: if title.is_empty() { format!("Part {}", out.len() + 1) } else { title } });
    }
    if out.len() < 3 || out[0].start > 60.0 {
        return Vec::new();
    }
    if out[0].start > 0.0 {
        out[0].start = 0.0;
    }
    out
}

/// "Artist - Title" / "Title by Artist" / "Artist: Title" → (artist, title).
/// None for the artist when the line has no separator.
pub fn split_artist_title(line: &str) -> (Option<String>, String) {
    let l = line.trim();
    for sep in [" - ", " – ", " — ", " ~ ", " | "] {
        if let Some(i) = l.find(sep) {
            let (a, t) = (l[..i].trim(), l[i + sep.len()..].trim());
            if !a.is_empty() && !t.is_empty() {
                return (Some(a.trim_matches('"').to_string()), t.trim_matches('"').to_string());
            }
        }
    }
    let lower = l.to_lowercase();
    if let Some(i) = lower.rfind(" by ") {
        let (t, a) = (l[..i].trim(), l[i + 4..].trim());
        if !a.is_empty() && !t.is_empty() && a.split_whitespace().count() <= 5 {
            return (Some(a.to_string()), t.trim_matches(['"', '“', '”']).to_string());
        }
    }
    if let Some(i) = l.find(": ") {
        let (a, t) = (l[..i].trim(), l[i + 2..].trim());
        if !a.is_empty() && !t.is_empty() && a.split_whitespace().count() <= 4 {
            return (Some(a.to_string()), t.to_string());
        }
    }
    (None, l.trim_matches(['"', '“', '”']).to_string())
}

/// One song line of a pasted list, without its numbering / timestamp.
/// None for blank lines and headings ("Tracklist:", "Side A").
pub fn clean_song_line(line: &str) -> Option<String> {
    let mut l = line.trim().to_string();
    if l.ends_with(':') {
        return None;
    }
    if let Some((_, s, e)) = find_timestamp(&l) {
        l = format!("{} {}", &l[..s], &l[e..]);
    }
    let l = clean_title(&l);
    let lower = l.to_lowercase();
    let heading = lower == "tracklist" || lower.starts_with("side ") && lower.len() <= 7 || lower.starts_with("disc ") && lower.len() <= 7;
    // Drop bullet markers and "feat." noise kept for matching later.
    let l = l.trim_start_matches(['•', '-', '*', '–', '·']).trim().to_string();
    (!l.is_empty() && !heading && l.chars().any(|c| c.is_alphanumeric())).then_some(l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_description() {
        let d = "Best of 2024 mix!\n\nTracklist:\n00:00 Intro\n03:15 Daft Punk - One More Time\n[7:02] 3. Justice – D.A.N.C.E\n1:02:03 | Outro\n\nFollow me 10:00 tomorrow";
        let c = parse_chapters(d, 4000.0);
        assert_eq!(c.len(), 4, "{c:?}");
        assert_eq!(c[0], Chapter { start: 0.0, title: "Intro".into() });
        assert_eq!(c[1], Chapter { start: 195.0, title: "Daft Punk - One More Time".into() });
        assert_eq!(c[2], Chapter { start: 422.0, title: "Justice – D.A.N.C.E".into() });
        assert_eq!(c[3].start, 3723.0);
        assert_eq!(c[3].title, "Outro");
    }

    #[test]
    fn rejects_non_lists() {
        assert!(parse_chapters("Premiere at 12:30\nlive 13:45", 0.0).is_empty());
        assert!(parse_chapters("05:00 a\n06:00 b\n07:00 c", 0.0).is_empty());
        // Beyond the video's length is dropped.
        let c = parse_chapters("0:00 a\n1:00 b\n2:00 c\n9:00 d", 300.0);
        assert_eq!(c.len(), 3);
        // Not times: 1.5:00, 12:345, scores.
        assert!(find_timestamp("version 1.5:00").is_none());
        assert!(find_timestamp("12:345").is_none());
        assert_eq!(find_timestamp("at 1:05:09!").map(|x| x.0), Some(3909.0));
    }

    #[test]
    fn song_lines() {
        assert_eq!(split_artist_title("Daft Punk - One More Time"), (Some("Daft Punk".into()), "One More Time".into()));
        assert_eq!(split_artist_title("\"Levitating\" by Dua Lipa"), (Some("Dua Lipa".into()), "Levitating".into()));
        assert_eq!(split_artist_title("Stand by Me"), (Some("Me".into()), "Stand".into()));
        assert_eq!(split_artist_title("Bohemian Rhapsody"), (None, "Bohemian Rhapsody".into()));
        assert_eq!(clean_song_line("  12. Queen - Bohemian Rhapsody (3:45)").as_deref(), Some("Queen - Bohemian Rhapsody"));
        assert_eq!(clean_song_line("• Tame Impala – Let It Happen").as_deref(), Some("Tame Impala – Let It Happen"));
        assert_eq!(clean_song_line("Tracklist:"), None);
        assert_eq!(clean_song_line("   "), None);
        assert_eq!(clean_song_line("Side A"), None);
    }
}
