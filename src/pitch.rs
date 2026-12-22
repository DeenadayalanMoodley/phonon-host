//! Changing the pitch of speech without changing how long it takes.
//!
//! The speech engines have no pitch control of their own (SAPI's pitch is a tag few voices honour, and the
//! neural engines have none), so a style's pitch is made here, on the audio: the sound is first stretched in
//! time by the pitch factor with WSOLA (overlapping windows of the sound, each placed where it matches what came
//! before best, so the voice does not warble), and then played back faster or slower by that same factor, which
//! shifts the pitch and gives back the original length.

/// What a pitch setting (-50 to 50 units, as on the speech sliders; 5 units were a step of 0.4 semitone) means in
/// semitones: four either way at the ends, about a fifth of the way up or down a voice's range, which keeps speech
/// natural.
pub fn semitones_for_setting(setting: i32) -> f32 {
    setting.clamp(-50, 50) as f32 * 0.08
}

/// `samples` (mono) with the pitch moved by `semitones`, as long as before.
pub fn shift(samples: &[f32], sample_rate: u32, semitones: f32) -> Vec<f32> {
    let factor = 2f32.powf(semitones / 12.0);
    let frame = ((sample_rate as f32 * 0.03) as usize).max(64) & !1;
    if semitones.abs() < 0.05 || samples.len() < frame * 4 {
        return samples.to_vec();
    }
    let stretched = stretch(samples, frame, factor);
    // Played back `factor` times faster, so the pitch rises by `factor` and the length is the original again.
    let mut out = Vec::with_capacity(samples.len());
    for i in 0..samples.len() {
        let at = i as f32 * factor;
        let i0 = at as usize;
        if i0 + 1 >= stretched.len() {
            break;
        }
        let frac = at - i0 as f32;
        out.push(stretched[i0] * (1.0 - frac) + stretched[i0 + 1] * frac);
    }
    // The last bit, where the stretched sound ran out, is quiet.
    out.resize(samples.len(), 0.0);
    out
}

/// `samples` (mono) spoken `speed` times as fast (2.0 = twice as fast, half as long), at the same pitch.
pub fn speed(samples: &[f32], sample_rate: u32, speed: f32) -> Vec<f32> {
    speed_and_pitch(samples, sample_rate, speed, 0.0)
}

/// `samples` (mono) spoken `speed` times as fast with the pitch moved by `semitones`, in one pass (the way
/// NVDA's Sonic does it): stretched in time by `pitch factor / speed`, then played back at the pitch factor,
/// which moves the pitch and leaves a length of `1 / speed` times the original.
pub fn speed_and_pitch(samples: &[f32], sample_rate: u32, speed: f32, semitones: f32) -> Vec<f32> {
    let frame = ((sample_rate as f32 * 0.03) as usize).max(64) & !1;
    let speed = if speed <= 0.0 || (speed - 1.0).abs() < 0.005 { 1.0 } else { speed };
    let semitones = if semitones.abs() < 0.05 { 0.0 } else { semitones };
    if (speed == 1.0 && semitones == 0.0) || samples.len() < frame * 4 {
        return samples.to_vec();
    }
    let factor = 2f32.powf(semitones / 12.0);
    let stretched = stretch(samples, frame, factor / speed);
    let target = (samples.len() as f32 / speed) as usize;
    let mut out = Vec::with_capacity(target);
    for i in 0..target {
        let at = i as f32 * factor;
        let i0 = at as usize;
        if i0 + 1 >= stretched.len() {
            break;
        }
        let frac = at - i0 as f32;
        out.push(stretched[i0] * (1.0 - frac) + stretched[i0 + 1] * frac);
    }
    // The last bit, where the stretched sound ran out, is quiet.
    out.resize(target, 0.0);
    out
}

/// `samples` lasting `factor` times as long, at the same pitch (WSOLA).
fn stretch(samples: &[f32], frame: usize, factor: f32) -> Vec<f32> {
    let n = samples.len();
    let half = frame / 2;
    // Each output frame starts `half` after the last; its input comes from `half / factor` after the last.
    let analysis_hop = half as f32 / factor;
    let search = (frame / 3).max(8);
    let out_len = (n as f32 * factor) as usize + frame;
    let mut out = vec![0.0f32; out_len];
    let mut weight = vec![0.0f32; out_len];
    let window: Vec<f32> = (0..frame).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * (i as f32 + 0.5) / frame as f32).cos()).collect();

    // Where the sound would carry on from the last frame taken, if it were played straight on.
    let mut natural = 0usize;
    let mut k = 0usize;
    loop {
        let out_at = k * half;
        if out_at + frame > out_len {
            break;
        }
        let nominal = (k as f32 * analysis_hop) as usize;
        if nominal + frame > n {
            break;
        }
        let start = if k == 0 {
            0
        } else {
            // The place near `nominal` where the next `frame` of sound best carries on from the last one.
            let low = nominal.saturating_sub(search);
            let high = (nominal + search).min(n - frame);
            let mut best = nominal.min(high);
            let mut best_score = f32::MIN;
            let reference = &samples[natural..(natural + frame).min(n)];
            let mut candidate = low;
            while candidate <= high {
                let mut score = 0.0f32;
                // Every second sample is enough to find the best match, and half the work.
                let mut i = 0;
                while i < reference.len().min(frame) {
                    score += reference[i] * samples[candidate + i];
                    i += 2;
                }
                if score > best_score {
                    best_score = score;
                    best = candidate;
                }
                candidate += 1;
            }
            best
        };
        for i in 0..frame {
            out[out_at + i] += window[i] * samples[start + i];
            weight[out_at + i] += window[i];
        }
        natural = (start + half).min(n.saturating_sub(frame));
        k += 1;
    }
    for (o, w) in out.iter_mut().zip(&weight) {
        if *w > 1e-3 {
            *o /= *w;
        }
    }
    let used = (k * half + frame).min(out_len);
    out.truncate(used);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f32, seconds: f32, rate: u32) -> Vec<f32> {
        (0..(seconds * rate as f32) as usize).map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * 0.8).collect()
    }

    /// Rises through zero: counted over the length, the pitch.
    fn frequency(samples: &[f32], rate: u32) -> f32 {
        let crossings = samples.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        crossings as f32 * rate as f32 / samples.len() as f32
    }

    #[test]
    fn the_pitch_moves_by_the_semitones_and_the_length_stays() {
        let rate = 24_000;
        let tone = sine(200.0, 1.5, rate);
        for (semitones, expected) in [(4.0f32, 252.0), (-4.0, 158.7), (2.0, 224.5)] {
            let shifted = shift(&tone, rate, semitones);
            assert_eq!(shifted.len(), tone.len(), "as long as before");
            // Leave out the ends, where the first and last windows are only partly filled.
            let middle = &shifted[rate as usize / 4..shifted.len() - rate as usize / 4];
            let hz = frequency(middle, rate);
            assert!((hz - expected).abs() < expected * 0.03, "{semitones} semitones: {hz} Hz, expected about {expected}");
            let peak = middle.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((0.6..=1.0).contains(&peak), "the loudness is kept: {peak}");
        }
    }

    #[test]
    fn speed_changes_the_length_and_keeps_the_pitch() {
        let rate = 24_000;
        let tone = sine(200.0, 2.0, rate);
        for speed_factor in [0.5f32, 0.7, 1.5, 2.0] {
            let out = speed(&tone, rate, speed_factor);
            let expected = tone.len() as f32 / speed_factor;
            assert!((out.len() as f32 - expected).abs() < expected * 0.06, "x{speed_factor}: {} samples, expected about {expected}", out.len());
            let middle = &out[rate as usize / 4..out.len() - rate as usize / 4];
            let hz = frequency(middle, rate);
            assert!((hz - 200.0).abs() < 6.0, "x{speed_factor}: {hz} Hz");
        }
        assert_eq!(speed(&tone, rate, 1.0), tone);
    }

    #[test]
    fn speed_and_pitch_together_set_the_length_and_the_pitch() {
        let rate = 24_000;
        let tone = sine(200.0, 2.0, rate);
        for (speed_factor, semitones) in [(2.0f32, 6.0f32), (0.5, -6.0), (1.0, 3.0), (1.5, -3.0)] {
            let out = speed_and_pitch(&tone, rate, speed_factor, semitones);
            let expected_len = tone.len() as f32 / speed_factor;
            assert!((out.len() as f32 - expected_len).abs() < expected_len * 0.06, "x{speed_factor} {semitones}st: {} samples", out.len());
            let middle = &out[rate as usize / 4..out.len() - rate as usize / 4];
            let expected_hz = 200.0 * 2f32.powf(semitones / 12.0);
            let hz = frequency(middle, rate);
            assert!((hz - expected_hz).abs() < expected_hz * 0.04, "x{speed_factor} {semitones}st: {hz} Hz, expected about {expected_hz}");
        }
    }

    #[test]
    fn no_change_and_sounds_too_short_to_shift_come_back_as_they_were() {
        let tone = sine(200.0, 1.0, 24_000);
        assert_eq!(shift(&tone, 24_000, 0.0), tone);
        let tiny = sine(200.0, 0.01, 24_000);
        assert_eq!(shift(&tiny, 24_000, 3.0), tiny);
        assert!(shift(&[], 24_000, 3.0).is_empty());
    }

    #[test]
    fn a_setting_is_four_semitones_at_the_ends() {
        assert_eq!(semitones_for_setting(50), 4.0);
        assert_eq!(semitones_for_setting(-50), -4.0);
        assert_eq!(semitones_for_setting(0), 0.0);
        assert_eq!(semitones_for_setting(99), 4.0);
        assert!((semitones_for_setting(1) - 0.08).abs() < 1e-6);
    }
}
