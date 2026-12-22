// SPDX-License-Identifier: GPL-3.0-or-later
//! "Smooth Say All": trims the quiet padding the model leaves after a short word, so words spoken one after the
//! other (a screen reader or reader that sends each word on its own) do not have a gap between them.
//!
//! Behaviour and test cases ported from `src/BookmarkTail.h`, `tests/bookmark_tail.cpp` and `shortWord` in
//! `src/engine.cpp` of the Phonon SAPI voice (https://github.com/OnjLouis/phononSAPI, GPL-3.0-or-later, by Andre
//! Louis). There the audio arrives in pieces and is held back; here a whole word is trimmed at once, with the same
//! results: speech followed by more speech is never touched; a quiet end of 80 ms or more is cut to 20 ms (plus
//! whatever is beyond 750 ms, which is a real pause); a word that is all quiet is left as it was.
use crate::phonon_logic::SAMPLE_RATE;

const QUIET_PEAK: i32 = 32;
const KEEP_SAMPLES: usize = SAMPLE_RATE as usize * 20 / 1000;
const MIN_QUIET_SAMPLES: usize = SAMPLE_RATE as usize * 80 / 1000;
const MAX_PENDING_SAMPLES: usize = SAMPLE_RATE as usize * 750 / 1000;

/// Whether `text` is one short word: at most 32 characters, no white space inside, none of the marks that end a
/// phrase (so the voice does not stop on its own there).
pub fn is_short_word(text: &str) -> bool {
    let trimmed = text.trim_matches([' ', '\t', '\r', '\n']);
    !trimmed.is_empty()
        && trimmed.chars().count() <= 32
        && !trimmed.chars().any(|c| c.is_whitespace() || ".?!,;:\u{2026}\u{3002}\u{ff01}\u{ff1f}\u{ff0c}\u{61f}\u{60c}".contains(c))
}

/// Cuts the quiet end of `pcm`. `volume_percent` (0..=100) scales what counts as quiet, as the SAPI voice does.
pub fn trim_quiet_tail(pcm: &mut Vec<f32>, volume_percent: u32) {
    let peak = ((volume_percent.min(100) as i32) * QUIET_PEAK / 100).max(1);
    let loud = |s: f32| ((s * 32767.0).round() as i32).abs() > peak;
    let Some(last_loud) = pcm.iter().rposition(|s| loud(*s)) else { return };
    let quiet = pcm.len() - (last_loud + 1);
    if quiet < MIN_QUIET_SAMPLES {
        return;
    }
    // The first 750 ms of the quiet end are the padding; what is beyond is a real pause and stays.
    let extra = quiet.saturating_sub(MAX_PENDING_SAMPLES);
    pcm.truncate(last_loud + 1 + extra + KEEP_SAMPLES);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech() -> Vec<f32> {
        [0.0, 1000.0, -1500.0, 100.0].iter().map(|s| s / 32767.0).collect()
    }
    fn quiet(samples: usize) -> Vec<f32> {
        vec![12.0 / 32767.0; samples]
    }
    fn rate() -> usize {
        SAMPLE_RATE as usize
    }

    #[test]
    fn a_quiet_end_is_cut_to_twenty_milliseconds() {
        let mut pcm = speech();
        pcm.extend(quiet(rate() / 2));
        trim_quiet_tail(&mut pcm, 100);
        assert_eq!(pcm.len(), 4 + rate() * 20 / 1000);
        assert_eq!(&pcm[..4], &speech()[..]);
    }

    #[test]
    fn quiet_between_speech_and_an_all_quiet_word_are_left_alone() {
        let mut inner = speech();
        inner.extend(quiet(rate() / 2));
        inner.extend(speech());
        let before = inner.len();
        trim_quiet_tail(&mut inner, 100);
        assert_eq!(inner.len(), before);
        let mut muted = quiet(rate() / 2);
        trim_quiet_tail(&mut muted, 100);
        assert_eq!(muted.len(), rate() / 2);
    }

    #[test]
    fn a_soft_volume_makes_the_quiet_louder_than_the_limit() {
        // At 10 % the limit is 3, so the 12 is speech and nothing is cut.
        let mut pcm = speech();
        pcm.extend(quiet(rate() / 2));
        let before = pcm.len();
        trim_quiet_tail(&mut pcm, 10);
        assert_eq!(pcm.len(), before);
    }

    #[test]
    fn a_long_quiet_end_keeps_what_is_beyond_three_quarters_of_a_second() {
        let mut pcm = speech();
        pcm.extend(quiet(rate()));
        trim_quiet_tail(&mut pcm, 100);
        assert_eq!(pcm.len(), 4 + rate() / 4 + rate() * 20 / 1000);
    }

    #[test]
    fn a_short_word_is_one_trimmed_word_without_phrase_marks() {
        assert!(is_short_word("hello"));
        assert!(is_short_word("  hello \n"));
        assert!(!is_short_word("hello there"));
        assert!(!is_short_word("hello."));
        assert!(!is_short_word(""));
        assert!(!is_short_word(&"a".repeat(33)));
        assert!(is_short_word(&"a".repeat(32)));
    }
}
