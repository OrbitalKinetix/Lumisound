//! A–Z sections for the library's long lists (Songs, Artists) and their
//! index rail. One rule everywhere: a title files under the first letter
//! of its first word, with styled and full-width forms, accents and case
//! folded away ("𝐁" and "Ｂ" are B, "Émilie" is E), leading symbols skipped
//! ("~*Smile!*~" is S) and a leading "The " ignored ("The Weeknd" is W).
//! Digits, other scripts and empty titles go to "#". Sections come back
//! A to Z with "#" last, so the rail never shows letters out of order.

use unicode_normalization::UnicodeNormalization;

/// The index letter for a title (see the module notes).
#[uniffi::export]
pub fn index_letter(title: String) -> String {
    letter_of(&title)
}

fn letter_of(title: &str) -> String {
    let folded: String = title
        .nfkd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect();
    let trimmed = folded.trim_start_matches(|c: char| !c.is_alphanumeric());
    let trimmed = trimmed.strip_prefix("the ").map(|t| t.trim_start_matches(|c: char| !c.is_alphanumeric())).filter(|t| !t.is_empty()).unwrap_or(trimmed);
    match trimmed.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase().to_string(),
        _ => "#".into(),
    }
}

/// One letter's items, as positions in the list that was passed in (kept in
/// that list's order).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct IndexSection {
    pub letter: String,
    pub indices: Vec<u32>,
}

/// Groups `titles` (already in display order) into A–Z sections, "#" last.
#[uniffi::export]
pub fn index_sections(titles: Vec<String>) -> Vec<IndexSection> {
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); 27];
    for (i, t) in titles.iter().enumerate() {
        let l = letter_of(t);
        let slot = l.bytes().next().filter(u8::is_ascii_uppercase).map(|b| (b - b'A') as usize).unwrap_or(26);
        buckets[slot].push(i as u32);
    }
    buckets
        .into_iter()
        .enumerate()
        .filter(|(_, v)| !v.is_empty())
        .map(|(slot, indices)| IndexSection { letter: if slot == 26 { "#".into() } else { ((b'A' + slot as u8) as char).to_string() }, indices })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_fold_and_skip_what_isnt_a_letter() {
        for (t, l) in [("𝐁lue", "B"), ("Ｂｌｕｅ", "B"), ("Émilie", "E"), ("~*Smile!*~", "S"), ("The Weeknd", "W"), ("the", "T"),
                       ("  apple", "A"), ("2Pac", "#"), ("ずっと", "#"), ("왕", "#"), ("", "#"), ("...", "#"), ("ß", "#")] {
            assert_eq!(letter_of(t), l, "{t}");
        }
    }

    #[test]
    fn sections_are_a_to_z_then_hash_and_keep_list_order() {
        let titles = ["Mariah", "~*Smile!*~", "ずっと", "Abba", "maaroslés", "Zed", "5 Seconds", "Mika"].map(String::from).to_vec();
        let s = index_sections(titles);
        let letters: Vec<&str> = s.iter().map(|x| x.letter.as_str()).collect();
        assert_eq!(letters, ["A", "M", "S", "Z", "#"]);
        assert_eq!(s[1].indices, vec![0, 4, 7], "list order kept inside a letter");
        assert_eq!(s[4].indices, vec![2, 6]);
        assert!(index_sections(vec![]).is_empty());
    }
}
