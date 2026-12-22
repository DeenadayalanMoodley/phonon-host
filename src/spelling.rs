// SPDX-License-Identifier: GPL-3.0-or-later
//! How single characters are said (letters, digits, isolated Arabic letters) and how "Ctrl" is read.
//!
//! Behaviour and test cases ported from `src/Spelling.h` and `tests/Spelling.cpp` of the Phonon SAPI voice
//! (https://github.com/OnjLouis/phononSAPI, GPL-3.0-or-later, by Andre Louis), rewritten in Rust. The data is in
//! `spelling_data.rs`.
use crate::spelling_data::{table, DECIMAL_STARTS};

/// "hamza above alif", said in Arabic, for the isolated characters U+0623 and U+0627 U+0654.
const HAMZA_ABOVE_ALIF_NAME: &str = "\u{647}\u{64e}\u{645}\u{652}\u{632}\u{64e}\u{629} \u{641}\u{64e}\u{648}\u{652}\u{642}\u{64e} \u{627}\u{644}\u{623}\u{64e}\u{644}\u{650}\u{641}!";

fn is_hamza_above_alif(text: &str, language: &str) -> bool {
    language == "ar" && (text == "\u{623}" || text == "\u{627}\u{654}")
}

/// What an isolated Arabic character that has more than one look-alike is called, or `None`.
pub fn isolated_arabic_prompt(text: &str, language: &str) -> Option<&'static str> {
    if language != "ar" {
        return None;
    }
    if is_hamza_above_alif(text, language) {
        return Some(HAMZA_ABOVE_ALIF_NAME);
    }
    match text {
        // ta marbuta
        "\u{629}" => Some("\u{62a}\u{64e}\u{627}\u{621}\u{652} \u{645}\u{64e}\u{631}\u{652}\u{628}\u{64f}\u{648}\u{637}\u{64e}\u{629}!"),
        // alif maqsura
        "\u{649}" => Some("\u{623}\u{64e}\u{644}\u{650}\u{641}\u{652} \u{645}\u{64e}\u{642}\u{652}\u{635}\u{64f}\u{648}\u{631}\u{64e}\u{629}!"),
        _ => None,
    }
}

/// The text to speak for a request that is one character; anything longer, or a character with no entry, comes
/// back unchanged. `american_english` makes Z "zee" instead of "zed".
pub fn spelling_prompt(text: &str, language: &str, american_english: bool) -> String {
    if let Some(name) = isolated_arabic_prompt(text, language) {
        return name.to_string();
    }
    let mut chars = text.chars();
    let (Some(first), None) = (chars.next(), chars.next()) else { return text.to_string() };
    let mut glyph = first;
    let code = glyph as u32;
    for zero in DECIMAL_STARTS {
        if code >= *zero && code <= zero + 9 {
            glyph = char::from(b'0' + (code - zero) as u8);
            break;
        }
    }
    let code = glyph as u32;
    if (0xff21..=0xff3a).contains(&code) || (0xff41..=0xff5a).contains(&code) {
        glyph = char::from_u32(code - 0xfee0).unwrap_or(glyph);
    }
    if american_english && language == "en" && (glyph == 'z' || glyph == 'Z') {
        return "zee!".to_string();
    }
    if let Some(rows) = table(language) {
        if let Some((_, prompt)) = rows.iter().find(|(glyphs, _)| glyphs.contains(glyph)) {
            return (*prompt).to_string();
        }
    }
    text.to_string()
}

fn matches_ignore_case(chars: &[char], at: usize, word: &str) -> bool {
    word.chars().enumerate().all(|(i, w)| chars.get(at + i).is_some_and(|c| c.to_ascii_lowercase() == w))
}

/// Whether what follows `at` is not part of a longer word or a key combination: nothing, or space that is not
/// followed by "+".
fn ends_the_word(chars: &[char], at: usize) -> bool {
    match chars.get(at) {
        None => true,
        Some(c) if c.is_whitespace() => {
            let mut j = at;
            while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                j += 1;
            }
            chars.get(j) != Some(&'+')
        }
        Some(_) => false,
    }
}

/// English only: a standalone "Ctrl" (optionally in brackets, optionally followed by one punctuation mark) is read
/// "Control". "Ctrl+A", "Ctrl + A", "ctrl.exe" and "path/ctrl" are left alone.
pub fn expand_control(text: &str, language: &str) -> String {
    if language != "en" || !text.chars().any(|c| c == 'c' || c == 'C') {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 8);
    let mut i = 0;
    while i < chars.len() {
        // The word starts at the start of the text (nothing consumed) or after one white-space character.
        let starts: &[usize] = if i == 0 && !chars[0].is_whitespace() {
            &[0]
        } else if i == 0 {
            &[0, 1]
        } else if chars[i].is_whitespace() {
            &[1]
        } else {
            &[]
        };
        let mut found = None;
        'tries: for skip in starts {
            let mut p = i + skip;
            let open = matches!(chars.get(p), Some('[') | Some('('));
            if open {
                p += 1;
            }
            if !matches_ignore_case(&chars, p, "ctrl") {
                continue;
            }
            p += 4;
            let close_possible = matches!(chars.get(p), Some(']') | Some(')'));
            for take_close in [close_possible, false] {
                let q = p + usize::from(take_close);
                let punct_possible = matches!(chars.get(q), Some('.' | ',' | ';' | ':' | '!' | '?'));
                for take_punct in [punct_possible, false] {
                    let end = q + usize::from(take_punct);
                    if ends_the_word(&chars, end) {
                        found = Some((i + skip, open, p, end));
                        break 'tries;
                    }
                }
            }
        }
        match found {
            Some((word_start, open, ctrl_end, end)) => {
                out.extend(&chars[i..word_start]);
                if open {
                    out.push(chars[word_start]);
                }
                out.push_str("Control");
                out.extend(&chars[ctrl_end..end]);
                i = end.max(i + 1);
            }
            None => {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_letters_and_digits_are_named() {
        assert_eq!(spelling_prompt("G", "en", false), "jee!");
        assert_eq!(spelling_prompt("U", "en", false), "you!");
        assert_eq!(spelling_prompt("Z", "en", false), "zed!");
        assert_eq!(spelling_prompt("Z", "en", true), "zee!");
        assert_eq!(spelling_prompt("\u{667}", "pl", false), "siedem!");
        assert_eq!(spelling_prompt("6", "no", false), "seks!!");
        assert_eq!(spelling_prompt("?", "en", true), "?");
        assert_eq!(spelling_prompt("12", "en", true), "12");
        // Full-width letters are the ordinary ones.
        assert_eq!(spelling_prompt("\u{ff27}", "en", false), "jee!");
    }

    #[test]
    fn arabic_letters_and_the_look_alikes_have_names() {
        assert_eq!(spelling_prompt("\u{62f}", "ar", false), "\u{62f}\u{64e}\u{627}\u{644}\u{652}!");
        assert_eq!(spelling_prompt("\u{623}", "ar", false), HAMZA_ABOVE_ALIF_NAME);
        assert_eq!(spelling_prompt("\u{627}\u{654}", "ar", false), HAMZA_ABOVE_ALIF_NAME);
        assert_eq!(spelling_prompt("\u{629}", "ar", false), isolated_arabic_prompt("\u{629}", "ar").unwrap());
        assert_eq!(spelling_prompt("\u{629}", "en", false), "\u{629}");
        assert_eq!(spelling_prompt("\u{645}\u{639}\u{649}", "ar", false), "\u{645}\u{639}\u{649}");
        assert!(isolated_arabic_prompt("\u{645}\u{62f}\u{631}\u{633}\u{629} \u{62d}\u{62a}\u{649}", "ar").is_none());
        assert!(isolated_arabic_prompt("\u{649}", "en").is_none());
    }

    #[test]
    fn every_language_of_the_voices_has_a_table() {
        for code in ["ar", "de", "en", "es", "fi", "fr", "hi", "it", "ja", "ko", "nl", "no", "pl", "pt", "sv"] {
            assert!(table(code).is_some_and(|t| t.len() > 20), "{code}");
        }
        assert!(table("xx").is_none());
    }

    #[test]
    fn ctrl_is_read_control_only_when_it_stands_alone() {
        assert_eq!(expand_control("Hold CTRL (or tap Ctrl).", "en"), "Hold Control (or tap Control).");
        assert_eq!(expand_control("Ctrl Ctrl", "en"), "Control Control");
        let unchanged = "Ctrl+A Ctrl + A Dr St ctrl.exe path/ctrl";
        assert_eq!(expand_control(unchanged, "en"), unchanged);
        assert_eq!(expand_control("Ctrl.", "de"), "Ctrl.");
        assert_eq!(expand_control("[ctrl]", "en"), "[Control]");
    }
}
