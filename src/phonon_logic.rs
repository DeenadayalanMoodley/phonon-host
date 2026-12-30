//! The Phonon voices (Gradium's Phonon model, run by the native library of the "Phonon" NVDA add-on): what
//! the add-on does around the library, ported so the engine program (`phonon-host`) sounds as the add-on
//! does. The voice list and its languages, the add-on's rate and pitch scales, its pause lengths, the removal
//! of a click the decoder makes before speech, and the voices a user imported.

use std::path::{Path, PathBuf};

pub const SAMPLE_RATE: u32 = 24_000;
/// The longest text the library takes in one request, in characters.
pub const MAX_INPUT: usize = 4096;
/// The languages the main model speaks (`ptts_set_language`).
pub const LANGUAGES: [&str; 5] = ["en", "fr", "de", "es", "pt"];

/// The ten optional language packs (add-on 2.0): each is a model of its own, with its own voices, taken from
/// the add-on's `language-packs-v1` release. `(language code, locale, word the model is warmed up with, voices)`.
/// Pinned by size and SHA-256 below, so only the files the add-on publishes are accepted.
pub const PACK_VOICES: [(&str, &str, &str, &[&str]); 10] = [
    ("ar", "ar", "\u{646}\u{639}\u{645}", &["Asma", "Zainab", "Tala", "Ammar", "Bilal", "Suhaib"]),
    ("fi", "fi-FI", "Hei", &["Emmi", "Aino", "Sami", "Petri", "Juha"]),
    ("hi", "hi-IN", "\u{939}\u{901}", &["Neha", "Priya", "Shreya", "Siddharth", "Aditya", "Rahul"]),
    ("it", "it-IT", "Ciao", &["Giulia", "Martina", "Francesca", "Luca", "Matteo", "Corrado"]),
    ("ja", "ja-JP", "\u{306f}\u{3044}", &["Yui", "Rina", "Haruka", "Kenji", "Takumi", "Haruto"]),
    ("ko", "ko-KR", "\u{c548}\u{b155}", &["Yerin", "Mijin", "Hyesun", "Hyunwoo", "Jinwoo", "Kyungmin"]),
    ("nl", "nl-NL", "Hallo", &["Ingrid", "Eva", "Annemiek", "Thijs", "Rutger", "Maarten"]),
    ("no", "nb-NO", "Hei", &["Hanne", "Marte", "Eirik", "Morten", "Kjetil"]),
    ("pl", "pl-PL", "Tak", &["Karolina", "Marta", "Natalia", "Pawe\u{142}", "\u{141}ukasz", "Micha\u{142}"]),
    ("sv", "sv-SE", "Hej", &["Mattias", "Gustav", "Fredrik", "Lovisa", "Maja", "Saga"]),
];

/// `(code, size, SHA-256)` of each pack's `phonon-<code>.zip`, from the add-on's `phonon-language-packs.json` (2.0.9).
pub const PACK_FILES: [(&str, u64, &str); 10] = [
    ("ar", 105007720, "ffa63f9eb6c6b9aeefd621bb8b0d2e3daa4c26d27fafeae54f62c798849a2ae2"),
    ("fi", 104755239, "4e3c27dc9849b5849af4609ab0e31bc3b389d064cfac6c34b45c866ccef754d2"),
    ("hi", 105004256, "28e2d464bd29b8da21355158048a3c16186f3f40de78b5a0cc1af94f71dcc76d"),
    ("it", 104829570, "71f14e2eef76833c97525aa16ccf06afe7dd541e507aeb126d42768bbcd79336"),
    ("ja", 104985227, "df8744099cdb01569e80cb9bf37afe557b934ca4ee10ca7f5d66e6443701f7d2"),
    ("ko", 104990532, "11c3a4e13e67b3e6bb0a79849d54421eee3ebb4aa48295443b7663c34180dd0f"),
    ("nl", 104916131, "bf954884f1149aa8a9834a888be7834e9a4a5f066b350fcedf7cf920abb46fe7"),
    ("no", 104745431, "f4c4f50003ce893b8a3e6bcb2d226d9e5424bbdbd063873927fd897c74288940"),
    ("pl", 104999166, "6c9638c57c7ffd0a27f4bbf9b4882170c95eddab205ba038933aea9b5255ba83"),
    ("sv", 104998197, "e8b6f8cc672672e957573a95bffe0a0cacf673aa83dbe083c8ed5da28fdf3cd7"),
];

/// The files a language pack holds (besides `voices/<name>.safetensors` for each of its voices).
pub const PACK_MEMBERS: [&str; 7] = ["config.json", "tokenizer.json", "model.safetensors", "default-voice.safetensors", "NOTICE.txt", "LICENSE-model.txt", "LICENSE-voices.txt"];

/// The pack of a language code (`ar`, ... `sv`), if it is one.
pub fn pack(code: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static [&'static str])> {
    PACK_VOICES.iter().find(|p| p.0 == code)
}

/// The names of every file a pack must hold (and nothing else), relative to its folder.
pub fn pack_members(code: &str) -> Option<Vec<String>> {
    let p = pack(code)?;
    Some(PACK_MEMBERS.iter().map(|m| m.to_string()).chain(p.3.iter().map(|n| format!("voices/{n}.safetensors"))).collect())
}

/// The add-on's treble gain (2.0.10): a 3.5 kHz high shelf (slope 1) of `db` (0, 3 or 6) over the whole utterance, whose peaks
/// above 26000 of 32767 are bent smoothly towards 32000, so it never clips. Float samples in, float samples out.
pub fn treble_gain(pcm: &mut [f32], db: f64) {
    if db == 0.0 {
        return;
    }
    const KNEE: f64 = 26000.0;
    const SPAN: f64 = 32000.0 - KNEE;
    let a = 10f64.powf(db / 40.0);
    let omega = 2.0 * std::f64::consts::PI * 3500.0 / SAMPLE_RATE as f64;
    let (cos, r) = (omega.cos(), (2.0 * a).sqrt() * omega.sin());
    let (h, k) = (a + 1.0, a - 1.0);
    let a0 = h - k * cos + r;
    let b = [a * (h + k * cos + r) / a0, -2.0 * a * (k + h * cos) / a0, a * (h + k * cos - r) / a0];
    let (a1, a2) = (2.0 * (k - h * cos) / a0, (h - k * cos - r) / a0);
    let (mut u, mut v) = (0.0f64, 0.0f64);
    for s in pcm.iter_mut() {
        let x = *s as f64 * 32767.0;
        let mut y = b[0] * x + u;
        u = b[1] * x - a1 * y + v;
        v = b[2] * x - a2 * y;
        if y.abs() > KNEE {
            let excess = y.abs() - KNEE;
            y = y.signum() * (KNEE + SPAN * excess / (SPAN + excess));
        }
        *s = (y.round() / 32767.0) as f32;
    }
}

/// The add-on's "Volume boost": a gain of 1.5 that bends smoothly towards -1 dBFS (29204 of 32767) above 60 % of
/// full scale, so it never clips.
pub fn boost_volume(pcm: &mut [f32]) {
    const KNEE: i64 = 19660;
    const CEILING: i64 = 29204;
    const SPAN: i64 = CEILING - KNEE;
    for s in pcm.iter_mut() {
        let v = (*s * 32768.0).round().clamp(-32768.0, 32767.0) as i64;
        let mut peak = v.abs() * 3 / 2;
        if peak > KNEE {
            let excess = peak - KNEE;
            peak = KNEE + SPAN * excess / (SPAN + excess);
        }
        *s = (if v < 0 { -peak } else { peak }) as f32 / 32768.0;
    }
}

/// Voice names per locale, from Gradium's published catalogue as the add-on lists them (Apache-2.0). The
/// character voices are English without a region.
pub const CATALOGUE: [(&str, &[&str]); 8] = [
    ("en", &["Captain Silas Blackwater", "Morwenna of the Deep", "Old Mortlake", "Azgorath", "Fennick the Young Elf", "The Thing Under the Stairs", "Vyrmathrax the Ancient", "Grub the Ogre", "Master Aldric", "The Snow Queen", "Sir Bramwell", "Fairy Godmother"]),
    ("de-DE", &["Nele", "Jette", "Annika", "Jule", "Lotta", "Josefine", "Anton", "Mirko", "Mats", "Henrik", "Leon", "Mika", "Svea"]),
    ("en-GB", &["Maeve", "Freya", "Pippa", "Elodie-Rose", "Imogen", "Lottie", "Alfie", "Hugh", "Edwin", "Spencer", "Toby", "Teddy", "Bryony", "Reuben", "Tilly"]),
    ("en-US", &["Zoey", "Juniper", "Everly", "Harper", "Hadley", "Delia", "Easton", "Micah", "Trevor", "Russell", "Preston", "Miles", "Sterling", "Marlowe", "Brooklyn"]),
    ("es-ES", &["Noa", "Luc\u{ed}a-Sol", "Candela", "Celia", "Alba", "Alicia", "Marcos", "Borja", "Iker", "Nuno", "Izan", "Guillermo", "Nerea"]),
    ("es-MX", &["Rebeca", "Regina", "Danae", "Azucena", "Jimena", "Ximena", "Lalo", "Aldo", "Yael", "Ulises", "Leonel", "Nico"]),
    ("fr-FR", &["No\u{e9}mie", "Coralie", "Tiphaine", "Ma\u{eb}lys", "Orianne", "Sol\u{e8}ne", "Augustin", "Arnaud", "Jules", "Baptiste", "Lucien", "Marius", "Ninon", "Lilou", "H\u{e9}l\u{e8}ne"]),
    ("pt-BR", &["Manuela-Lu", "Isadora", "D\u{e9}bora", "Rafaela", "Clarice", "Fl\u{e1}via", "Davi", "Igor", "Kau\u{e3}", "Vitor", "Ot\u{e1}vio", "Marcelo"]),
];

/// The voice the add-on starts with.
pub const DEFAULT_VOICE: &str = "Freya";

/// The voice asked for, or (flag true) the one used instead when it is gone: the default voice, else the first one.
/// As in the Phonon SAPI voice, a removed voice or one whose language pack was taken away is replaced, not an error.
pub fn pick_voice(voices: Vec<Voice>, id: &str) -> Option<(Voice, bool)> {
    if let Some(i) = voices.iter().position(|v| v.id == id) {
        return voices.into_iter().nth(i).map(|v| (v, false));
    }
    let i = voices.iter().position(|v| v.id == DEFAULT_VOICE).or(if voices.is_empty() { None } else { Some(0) })?;
    voices.into_iter().nth(i).map(|v| (v, true))
}

/// A voice the engine offers: a catalogue voice (id = its name) or an imported one (with the file to load).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    pub id: String,
    pub name: String,
    /// BCP-47, e.g. `fr-FR`.
    pub locale: String,
    /// The voice file of an imported voice.
    pub imported: Option<PathBuf>,
    /// The language pack (`ar`, `it`, ...) whose model speaks this voice; none for the main model.
    pub pack: Option<&'static str>,
}

/// The library's language for a locale such as `fr-FR` (English when it is not one of its five).
pub fn language_of(locale: &str) -> &'static str {
    let mut primary = locale.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    if primary == "nb" {
        primary = "no".into();
    }
    LANGUAGES.iter().copied().chain(PACK_VOICES.iter().map(|p| p.0)).find(|l| *l == primary).unwrap_or("en")
}

/// The catalogue voices whose files are present in `voices_dir` (`<name>.safetensors`), in catalogue order.
pub fn stock_voices(voices_dir: &Path) -> Vec<Voice> {
    let files: std::collections::HashMap<String, String> = std::fs::read_dir(voices_dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "safetensors"))
                .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .map(|stem| (stem.to_lowercase(), stem))
                .collect()
        })
        .unwrap_or_default();
    CATALOGUE
        .iter()
        .flat_map(|(locale, names)| names.iter().map(move |n| (*locale, *n)))
        .filter_map(|(locale, name)| files.get(&name.to_lowercase()).map(|stem| Voice { id: stem.clone(), name: name.to_string(), locale: locale.to_string(), imported: None, pack: None }))
        .collect()
}

/// The voices of an installed language pack (`<pack folder>/voices/<name>.safetensors`), in the pack's order.
pub fn pack_stock_voices(code: &str, pack_dir: &Path) -> Vec<Voice> {
    let Some(p) = pack(code) else { return Vec::new() };
    p.3.iter()
        .filter(|n| pack_dir.join("voices").join(format!("{n}.safetensors")).is_file())
        .map(|n| Voice { id: n.to_string(), name: n.to_string(), locale: p.1.to_string(), imported: None, pack: Some(p.0) })
        .collect()
}

const IMPORT_LIMIT: u64 = 4 * 1024 * 1024;

fn voice_file_ok(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() <= IMPORT_LIMIT)
}

/// The imported voices in `dir`, in two layouts: the add-on's own (`imported-<32 hex>/voice.json` with the
/// name and locale, and `voice.safetensors`; copy the add-on's `phononLocalVoices` folder here), and plain files
/// named `Name.fr_FR.safetensors` (without a locale, British English). Sorted by name.
pub fn imported_voices(dir: &Path) -> Vec<Voice> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    let known: Vec<&str> = CATALOGUE.iter().map(|(l, _)| *l).filter(|l| *l != "en").collect();
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            let id_part = file_name.strip_prefix("imported-").unwrap_or("");
            if id_part.len() != 32 || !id_part.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)) {
                continue;
            }
            let tensor = path.join("voice.safetensors");
            let Ok(text) = std::fs::read_to_string(path.join("voice.json")) else { continue };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
            let name = value["name"].as_str().unwrap_or("").trim().to_string();
            let locale = value["locale"].as_str().unwrap_or("").replace('_', "-");
            if !name.is_empty() && name.chars().count() <= 80 && !name.chars().any(char::is_control) && known.contains(&locale.as_str()) && voice_file_ok(&tensor) {
                out.push(Voice { id: file_name, name, locale, imported: Some(tensor), pack: None });
            }
        } else if path.extension().is_some_and(|x| x == "safetensors") && voice_file_ok(&path) {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let (name, locale) = match stem.rsplit_once('.') {
                Some((n, l)) if known.contains(&l.replace('_', "-").as_str()) => (n.to_string(), l.replace('_', "-")),
                _ => (stem.clone(), "en-GB".to_string()),
            };
            if !name.trim().is_empty() {
                out.push(Voice { id: format!("file:{stem}"), name: name.trim().to_string(), locale, imported: Some(path), pack: None });
            }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    out
}

/// The add-on's rate scale for its 0..100 slider: 1.0 in the middle; above it `3 ^ position` (three times as
/// fast at 100), below it `2 ^ position` (half as fast at 0), where position is -1..1. With its "Rate boost",
/// `2 ^ (position + 1)`: 1.0 at 0, four times as fast at 100.
pub fn speed_for_slider(slider: i32, boost: bool) -> f32 {
    let position = (slider.clamp(0, 100) - 50) as f32 / 50.0;
    if boost {
        2f32.powf(position + 1.0)
    } else {
        (if position > 0.0 { 3.0f32 } else { 2.0 }).powf(position)
    }
}

/// The add-on's pitch scale, as semitones: its 0..100 slider is a pitch factor of `2 ^ ((slider - 50) / 100)`.
pub fn semitones_for_slider(slider: i32) -> f32 {
    12.0 * (slider.clamp(0, 100) - 50) as f32 / 100.0
}

/// The add-on's slider for the pipe protocol's rate percentage (`50 + 3 * ScanMaster's -50..50 rate`): the
/// middle (ScanMaster 0) is the add-on's default, 50.
pub fn slider_for_protocol_rate(percent: i32) -> i32 {
    (50.0 + (percent - 50) as f32 / 3.0).round().clamp(0.0, 100.0) as i32
}

/// The add-on's slider for ScanMaster's pitch (-50..50), which the protocol sends as it is.
pub fn slider_for_pitch(pitch: i32) -> i32 {
    (50 + pitch).clamp(0, 100)
}

/// The three "Pause length" choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseLength {
    Shorter,
    Default,
    Longer,
}

impl PauseLength {
    pub fn from_value(value: &str) -> Option<Self> {
        match value {
            "shorter" => Some(Self::Shorter),
            "default" => Some(Self::Default),
            "longer" => Some(Self::Longer),
            _ => None,
        }
    }
}

const FRAME: usize = (SAMPLE_RATE as usize) * 5 / 1000;
const QUIET_PEAK: f32 = 96.0 / 32767.0;
const SHORT_HEAD_FRAMES: usize = 95 / 5;
const SHORT_TAIL_FRAMES: usize = 25 / 5;
const LONG_MIN_FRAMES: usize = 120 / 5;
const LONG_EXTRA_FRAMES: usize = 80 / 5;

/// The add-on's pause adjuster: it changes long quiet gaps inside the speech, not the punctuation. Shorter keeps
/// the first 95 ms and the last 25 ms of a pause; Longer adds 80 ms to a pause of 120 ms or more.
pub fn adjust_pauses(pcm: &[f32], mode: PauseLength) -> Vec<f32> {
    if mode == PauseLength::Default {
        return pcm.to_vec();
    }
    let mut out = Vec::with_capacity(pcm.len());
    let mut heard = false;
    let mut quiet = 0usize;
    let mut tail: std::collections::VecDeque<&[f32]> = Default::default();
    let end = pcm.len() - pcm.len() % FRAME;
    for frame in pcm[..end].chunks(FRAME) {
        if frame.iter().any(|s| s.abs() > QUIET_PEAK) {
            if mode == PauseLength::Shorter {
                for f in tail.drain(..) {
                    out.extend_from_slice(f);
                }
            } else if quiet >= LONG_MIN_FRAMES {
                out.extend(std::iter::repeat_n(0.0, LONG_EXTRA_FRAMES * FRAME));
            }
            quiet = 0;
            heard = true;
        } else if heard {
            quiet += 1;
            if mode == PauseLength::Shorter && quiet > SHORT_HEAD_FRAMES {
                // Both edges of the pause stay; only its quiet middle goes.
                if tail.len() == SHORT_TAIL_FRAMES {
                    tail.pop_front();
                }
                tail.push_back(frame);
                continue;
            }
        }
        out.extend_from_slice(frame);
    }
    for f in tail {
        out.extend_from_slice(f);
    }
    out.extend_from_slice(&pcm[end..]);
    out
}

/// The waveform the model's decoder puts before speech, as the add-on recognises it: `(sample index, value)` in
/// 16-bit units, on the audio before any speed or pitch change.
const DECODER_CLICK: [(usize, i32); 10] = [(0, -35), (2, -66), (4, -170), (10, -244), (21, -192), (32, 70), (49, 66), (64, 84), (80, 2), (110, -16)];
const CLICK_TOLERANCE: f32 = 16.0;

pub fn starts_with_decoder_click(raw: &[f32]) -> bool {
    raw.len() > DECODER_CLICK[DECODER_CLICK.len() - 1].0 && DECODER_CLICK.iter().all(|&(i, v)| (raw[i] * 32767.0 - v as f32).abs() <= CLICK_TOLERANCE)
}

/// Silences the click in the first 20 ms of the finished audio, only when 5 ms of quiet separate it from speech.
pub fn quiet_decoder_click(pcm: &mut [f32]) {
    let scan = (SAMPLE_RATE as usize) * 20 / 1000;
    let quiet_needed = (SAMPLE_RATE as usize) * 5 / 1000;
    let mut quiet = 0;
    for i in 0..pcm.len().min(scan) {
        let peak = pcm[i].abs() * 32767.0;
        if peak > 512.0 {
            return;
        }
        quiet = if peak <= 31.0 { quiet + 1 } else { 0 };
        if quiet == quiet_needed {
            let cutoff = i + 1 - quiet;
            pcm[..cutoff].iter_mut().for_each(|s| *s = 0.0);
            return;
        }
    }
}

/// Cuts text into pieces of at most `limit` characters, at spaces where it can (the add-on's rule).
pub fn chunks(text: &str, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest: Vec<char> = text.replace('\0', " ").trim().chars().collect();
    while rest.len() > limit {
        let cut = rest[..=limit].iter().rposition(|c| *c == ' ').filter(|&i| i >= limit / 2).unwrap_or(limit);
        out.push(rest[..cut].iter().collect::<String>());
        let after: String = rest[cut..].iter().collect();
        rest = after.trim_start().chars().collect();
    }
    if !rest.is_empty() {
        out.push(rest.iter().collect());
    }
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// The marker file a pack folder carries: the SHA-256 of the pack it was made from.
pub const PACK_MARKER: &str = ".pack-sha256";

/// Unpacks one language pack (`phonon-<code>.zip`) into `<engine_dir>/languages/<code>`. The file must be exactly one
/// of the published packs (size and SHA-256 are checked before anything is read as a zip), must hold exactly the
/// files of that pack, and is unpacked to a temporary folder that replaces the old one only when complete.
/// Returns the pack's language code.
pub fn import_pack_file(engine_dir: &Path, file: &Path, mut progress: impl FnMut(&str)) -> Result<&'static str, String> {
    let size = file.metadata().map_err(|e| format!("cannot read {}: {e}", file.display()))?.len();
    let by_size: Vec<_> = PACK_FILES.iter().filter(|p| p.1 == size).collect();
    if by_size.is_empty() {
        return Err(format!("{} is not one of the Phonon language packs (phonon-ar.zip, phonon-it.zip, ...).", file.display()));
    }
    progress("checking the file");
    let digest = crate::hash::sha256_hex_file(file)?;
    let Some(entry) = by_size.into_iter().find(|p| p.2.eq_ignore_ascii_case(&digest)) else {
        return Err(format!("{} is not the language pack Phonon publishes (its checksum does not match).", file.display()));
    };
    install_pack(engine_dir, file, entry.0, entry.2, progress)?;
    Ok(entry.0)
}

/// Unpacks a zip already known to be the pack `code` (by its published SHA-256 `sha256`).
pub fn install_pack(engine_dir: &Path, file: &Path, code: &str, sha256: &str, mut progress: impl FnMut(&str)) -> Result<(), String> {
    let Some(mut wanted) = pack_members(code) else { return Err(format!("{code} is not a Phonon language pack.")) };
    wanted.sort();
    let zip_file = std::fs::File::open(file).map_err(|e| format!("cannot open {}: {e}", file.display()))?;
    let mut zip = zip::ZipArchive::new(zip_file).map_err(|e| format!("{} is not a zip file: {e}", file.display()))?;
    let mut names: Vec<String> = (0..zip.len()).filter_map(|i| zip.by_index(i).ok().and_then(|e| e.enclosed_name()).map(|n| n.to_string_lossy().replace('\\', "/"))).collect();
    names.sort();
    if names != wanted {
        return Err("The language pack does not hold the files it should.".into());
    }
    let languages = engine_dir.join("languages");
    let stage = languages.join(format!(".incoming-{code}"));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(stage.join("voices")).map_err(|e| format!("cannot create {}: {e}", stage.display()))?;
    let unpacked = (|| -> Result<(), String> {
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
            if entry.is_dir() || entry.encrypted() {
                return Err("The language pack holds something it should not.".into());
            }
            // Refuses absolute paths and "..".
            let Some(relative) = entry.enclosed_name() else { return Err("The language pack holds an unsafe path.".into()) };
            let target = relative.to_string_lossy().replace('\\', "/").split('/').fold(stage.clone(), |p, part| p.join(part));
            progress(&relative.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            let mut out = std::fs::File::create(&target).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        }
        std::fs::write(stage.join(PACK_MARKER), sha256).map_err(|e| e.to_string())
    })();
    if let Err(e) = unpacked {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(e);
    }
    let target = languages.join(code);
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&stage, &target).map_err(|e| format!("cannot install the language pack: {e}"))
}

/// Written into a pack folder that was unpacked from a file in `language-packs`.
pub const FROM_FILE_MARKER: &str = ".from-language-packs";

/// A pack unpacked from a file in `language-packs` whose file is gone was removed (ScanMaster's Plugin Manager removes
/// the file): its folder goes too. A pack that came from NVDA's folder or was imported by hand has no such mark and
/// is never touched.
pub fn forget_removed_packs(engine_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(engine_dir.join("languages")) else { return };
    for entry in entries.flatten() {
        let dir = entry.path();
        let Some(code) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        if PACK_FILES.iter().any(|p| p.0 == code) && dir.join(FROM_FILE_MARKER).is_file() && !engine_dir.join("language-packs").join(format!("phonon-{code}.zip")).exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// Whether `<engine_dir>/languages/<code>` is the published pack (its marker carries the published SHA-256).
fn pack_installed(engine_dir: &Path, code: &str, sha: &str) -> bool {
    std::fs::read(engine_dir.join("languages").join(code).join(PACK_MARKER)).is_ok_and(|m| m == sha.as_bytes())
}

/// The folder NVDA's Phonon add-on keeps downloaded language packs in (`<code>-<sha256>` folders).
pub fn nvda_packs_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Phonon").join("language-packs"))
}

/// Copies the language packs downloaded in NVDA beside the engine. Only a folder whose name and marker carry the
/// published SHA-256 of its pack and that holds exactly the pack's files is taken. Returns the codes copied.
pub fn copy_nvda_packs(engine_dir: &Path, nvda_packs: &Path) -> Vec<&'static str> {
    let mut copied = Vec::new();
    for &(code, _, sha) in PACK_FILES.iter() {
        let source = nvda_packs.join(format!("{code}-{sha}"));
        let Some(members) = pack_members(code) else { continue };
        if std::fs::read(source.join(PACK_MARKER)).map_or(true, |m| m != sha.as_bytes()) || !members.iter().all(|m| source.join(m).is_file()) {
            continue;
        }
        if pack_installed(engine_dir, code, sha) {
            continue;
        }
        let stage = engine_dir.join("languages").join(format!(".incoming-{code}"));
        let _ = std::fs::remove_dir_all(&stage);
        let ok = std::fs::create_dir_all(stage.join("voices")).is_ok()
            && members.iter().all(|m| std::fs::copy(source.join(m), stage.join(m)).is_ok())
            && std::fs::write(stage.join(PACK_MARKER), sha).is_ok();
        let target = engine_dir.join("languages").join(code);
        if ok {
            let _ = std::fs::remove_dir_all(&target);
            if std::fs::rename(&stage, &target).is_ok() {
                copied.push(code);
                continue;
            }
        }
        let _ = std::fs::remove_dir_all(&stage);
    }
    copied
}

/// What the engine program does by itself when it starts, so language packs need nothing from ScanMaster: packs
/// downloaded in NVDA are copied, and published pack files (`phonon-<code>.zip`) put in `<engine_dir>/language-packs`
/// are verified and unpacked. Returns the codes installed.
pub fn sync_packs(engine_dir: &Path) -> Vec<&'static str> {
    forget_removed_packs(engine_dir);
    let mut done = nvda_packs_dir().map_or_else(Vec::new, |d| copy_nvda_packs(engine_dir, &d));
    let Ok(entries) = std::fs::read_dir(engine_dir.join("language-packs")) else { return done };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        let Some(code) = name.strip_prefix("phonon-").and_then(|n| n.strip_suffix(".zip")) else { continue };
        let Some(&(code, size, sha)) = PACK_FILES.iter().find(|p| p.0 == code) else { continue };
        if pack_installed(engine_dir, code, sha) || !path.metadata().is_ok_and(|m| m.is_file() && m.len() == size) {
            continue;
        }
        if import_pack_file(engine_dir, &path, |_| {}).is_ok_and(|c| c == code) {
            // Remember where it came from, so that removing the file (ScanMaster's Plugin Manager does that) removes it.
            let _ = std::fs::write(engine_dir.join("languages").join(code).join(FROM_FILE_MARKER), b"");
            done.push(code);
        }
    }
    done
}

/// The add-on's own limit for an imported voice file.
const VOICE_LIMIT: u64 = 4 * 1024 * 1024;

/// Where a file of the Phonon NVDA add-on goes under the engine's folder; `None` for files that are not needed.
fn target_for(name: &str) -> Option<String> {
    let plain = |rest: &str| !rest.is_empty() && !rest.contains('/');
    if let Some(dll) = name.strip_prefix("synthDrivers/phononLocal/bin/").filter(|r| plain(r)) {
        return Some(format!("bin/{dll}"));
    }
    if let Some(rest) = name.strip_prefix("data/phonon/").filter(|r| !r.is_empty()) {
        return Some(format!("model/{rest}"));
    }
    if let Some(doc) = name.strip_prefix("doc/en/Licenses/").filter(|r| plain(r)) {
        return Some(format!("licenses/{doc}"));
    }
    matches!(name, "LICENSE.txt" | "CATALOGUE-LICENSE.txt").then(|| format!("licenses/{name}"))
}

/// Unpacks the library, the model, the voices and the licences from the add-on into `engine_dir`. Returns how many
/// files were written. Nothing outside the folder can be written (absolute paths and `..` are refused).
pub fn import_addon_file(engine_dir: &Path, addon: &Path) -> Result<usize, String> {
    let file = std::fs::File::open(addon).map_err(|e| format!("cannot open {}: {e}", addon.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{} is not an NVDA add-on: {e}", addon.display()))?;
    if zip.by_name("synthDrivers/phononLocal/bin/ptts_ffi.dll").is_err() || zip.by_name("data/phonon/model.safetensors").is_err() {
        return Err(format!("{} is not the Phonon add-on (it has no speech library and model).", addon.display()));
    }
    let mut count = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let Some(relative) = entry.enclosed_name() else { continue };
        let name = relative.to_string_lossy().replace('\\', "/");
        let Some(target) = target_for(&name) else { continue };
        let target = target.split('/').fold(engine_dir.to_path_buf(), |p, part| p.join(part));
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let mut out = std::fs::File::create(&target).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        count += 1;
    }
    Ok(count)
}

/// The folder NVDA's Phonon add-on keeps imported voices in.
pub fn nvda_voices_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("nvda").join("phononLocalVoices"))
}

/// Copies the voices imported in NVDA beside the engine, where they travel with a portable ScanMaster. Returns how
/// many were copied.
pub fn copy_nvda_voices(engine_dir: &Path, nvda_voices: &Path) -> usize {
    let target = engine_dir.join("imported-voices");
    let Ok(entries) = std::fs::read_dir(nvda_voices) else { return 0 };
    let mut copied = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let source = entry.path();
        if !name.starts_with("imported-") || !source.is_dir() {
            continue;
        }
        let (meta, tensor) = (source.join("voice.json"), source.join("voice.safetensors"));
        if !meta.is_file() || !tensor.metadata().is_ok_and(|m| m.len() > 0 && m.len() <= VOICE_LIMIT) {
            continue;
        }
        let destination = target.join(&name);
        if destination.join("voice.safetensors").is_file() {
            continue;
        }
        if std::fs::create_dir_all(&destination).is_ok() && std::fs::copy(&meta, destination.join("voice.json")).is_ok() && std::fs::copy(&tensor, destination.join("voice.safetensors")).is_ok() {
            copied += 1;
        }
    }
    copied
}

/// Adds one voice file (`Anna.fr_FR.safetensors`: the language comes from the name, British English without).
pub fn import_voice_file(engine_dir: &Path, file: &Path) -> Result<String, String> {
    if !file.extension().is_some_and(|x| x.eq_ignore_ascii_case("safetensors")) {
        return Err("A voice file ends in .safetensors.".into());
    }
    let size = file.metadata().map_err(|e| format!("cannot read {}: {e}", file.display()))?.len();
    if size == 0 || size > VOICE_LIMIT {
        return Err("A Phonon voice file is at most 4 MB.".into());
    }
    let name = file.file_name().ok_or("that file has no name")?;
    let target = engine_dir.join("imported-voices");
    std::fs::create_dir_all(&target).map_err(|e| format!("cannot create {}: {e}", target.display()))?;
    std::fs::copy(file, target.join(name)).map_err(|e| format!("cannot copy the voice: {e}"))?;
    Ok(name.to_string_lossy().into_owned())
}

/// What the engine program does by itself when it starts: files the user put in `<engine_dir>/import` (the Plugin
/// Manager's Import button puts them there) are taken in and removed from it: the Phonon NVDA add-on
/// (`phonon-*.nvda-addon`), a language pack (`phonon-xx.zip`) or a voice (`*.safetensors`). A file that cannot be used is
/// renamed `*.rejected` with the reason in `import-log.txt`, so a failure is explained rather than silent. Returns the lines
/// of what was done.
pub fn sync_import_folder(engine_dir: &Path) -> Vec<String> {
    let folder = engine_dir.join("import");
    let mut said = Vec::new();
    let Ok(entries) = std::fs::read_dir(&folder) else { return said };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !path.is_file() {
            continue;
        }
        let result: Result<String, String> = match ext.as_str() {
            "nvda-addon" => import_addon_file(engine_dir, &path).map(|n| format!("{name}: {n} files imported")),
            "zip" => import_pack_file(engine_dir, &path, |_| {}).map(|c| format!("{name}: language pack {c} installed")),
            "safetensors" => import_voice_file(engine_dir, &path).map(|n| format!("{name}: voice {n} added")),
            _ => continue,
        };
        match result {
            Ok(line) => {
                let _ = std::fs::remove_file(&path);
                said.push(line);
            }
            Err(e) => {
                let _ = std::fs::rename(&path, folder.join(format!("{name}.rejected")));
                said.push(format!("{name}: not imported: {e}"));
            }
        }
    }
    if !said.is_empty() {
        let _ = std::fs::write(folder.join("import-log.txt"), said.join("\r\n"));
        if let Some(d) = nvda_voices_dir() {
            copy_nvda_voices(engine_dir, &d);
        }
    }
    said
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_missing_voice_is_replaced_by_the_default_one() {
        let v = |id: &str| Voice { id: id.into(), name: id.into(), locale: "en-GB".into(), imported: None, pack: None };
        let (voice, replaced) = pick_voice(vec![v("Maeve"), v(DEFAULT_VOICE)], "Gone").unwrap();
        assert!(replaced && voice.id == DEFAULT_VOICE);
        let (voice, replaced) = pick_voice(vec![v("Maeve"), v(DEFAULT_VOICE)], "Maeve").unwrap();
        assert!(!replaced && voice.id == "Maeve");
        let (voice, replaced) = pick_voice(vec![v("Maeve")], "Gone").unwrap();
        assert!(replaced && voice.id == "Maeve");
        assert!(pick_voice(vec![], "x").is_none());
    }

    use super::*;

    #[test]
    fn the_rate_is_the_addons_scale() {
        assert!((speed_for_slider(50, false) - 1.0).abs() < 1e-6);
        assert!((speed_for_slider(100, false) - 3.0).abs() < 1e-5);
        assert!((speed_for_slider(0, false) - 0.5).abs() < 1e-6);
        assert!((speed_for_slider(75, false) - 3f32.sqrt()).abs() < 1e-5);
        assert!((speed_for_slider(25, false) - 0.5f32.sqrt()).abs() < 1e-5);
        assert!((speed_for_slider(50, true) - 2.0).abs() < 1e-6);
        assert!((speed_for_slider(100, true) - 4.0).abs() < 1e-5);
        assert!((speed_for_slider(0, true) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_pitch_is_the_addons_scale() {
        assert_eq!(semitones_for_slider(50), 0.0);
        assert!((semitones_for_slider(100) - 6.0).abs() < 1e-5);
        assert!((semitones_for_slider(0) + 6.0).abs() < 1e-5);
        assert_eq!((slider_for_pitch(0), slider_for_pitch(50), slider_for_pitch(-50), slider_for_pitch(99)), (50, 100, 0, 100));
    }

    #[test]
    fn the_protocol_rate_maps_back_to_the_slider() {
        // ScanMaster sends 50 + 3 * rate for its -50..50 units: that comes back as the slider 50 + rate.
        for rate in -50..=50 {
            let percent = (50 + 3 * rate).clamp(-100, 200);
            assert_eq!(slider_for_protocol_rate(percent), 50 + rate);
        }
    }

    #[test]
    fn locales_give_the_librarys_language() {
        for (locale, language) in [("en-GB", "en"), ("fr-FR", "fr"), ("de_DE", "de"), ("es-MX", "es"), ("pt-BR", "pt"), ("en", "en"), ("zu-ZA", "en"), ("nb-NO", "no"), ("it-IT", "it"), ("ja_JP", "ja"), ("ar", "ar")] {
            assert_eq!(language_of(locale), language, "{locale}");
        }
    }

    #[test]
    fn the_catalogue_has_the_addons_hundred_and_seven_voices() {
        let total: usize = CATALOGUE.iter().map(|(_, n)| n.len()).sum();
        assert_eq!(total, 107);
        let mut seen = std::collections::HashSet::new();
        assert!(CATALOGUE.iter().flat_map(|(_, n)| n.iter()).all(|n| seen.insert(n.to_lowercase())), "no name twice");
        assert!(CATALOGUE.iter().any(|(l, n)| *l == "en-GB" && n.contains(&DEFAULT_VOICE)));
    }

    #[test]
    fn stock_voices_are_the_catalogue_voices_whose_files_are_there() {
        let dir = std::env::temp_dir().join(format!("sm-phonon-stock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["Freya.safetensors", "H\u{e9}l\u{e8}ne.safetensors", "Nobody.safetensors", "notes.txt"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let v = stock_voices(&dir);
        assert_eq!(v.iter().map(|v| (v.id.as_str(), v.locale.as_str())).collect::<Vec<_>>(), vec![("Freya", "en-GB"), ("H\u{e9}l\u{e8}ne", "fr-FR")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn imported_voices_come_from_both_layouts() {
        let dir = std::env::temp_dir().join(format!("sm-phonon-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let nvda = dir.join("imported-0123456789abcdef0123456789abcdef");
        std::fs::create_dir_all(&nvda).unwrap();
        std::fs::write(nvda.join("voice.json"), r#"{"name":"My Voice","locale":"fr_FR"}"#).unwrap();
        std::fs::write(nvda.join("voice.safetensors"), b"tensor").unwrap();
        std::fs::write(dir.join("Zed.de_DE.safetensors"), b"tensor").unwrap();
        std::fs::write(dir.join("Plain.safetensors"), b"tensor").unwrap();
        std::fs::write(dir.join("empty.safetensors"), b"").unwrap();
        std::fs::create_dir_all(dir.join("imported-nothex")).unwrap();
        let v = imported_voices(&dir);
        assert_eq!(v.iter().map(|v| (v.name.as_str(), v.locale.as_str())).collect::<Vec<_>>(), vec![("My Voice", "fr-FR"), ("Plain", "en-GB"), ("Zed", "de-DE")]);
        assert!(v.iter().all(|v| v.imported.is_some()));
        assert!(imported_voices(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tone(ms: usize, level: f32) -> Vec<f32> {
        (0..SAMPLE_RATE as usize * ms / 1000).map(|i| level * (i as f32 * 0.2).sin()).collect()
    }

    #[test]
    fn shorter_pauses_keep_both_edges_and_longer_ones_add_eighty_ms() {
        let mut audio = tone(100, 0.5);
        audio.extend(vec![0.0; SAMPLE_RATE as usize * 400 / 1000]);
        audio.extend(tone(100, 0.5));
        let ms = |v: &Vec<f32>| v.len() * 1000 / SAMPLE_RATE as usize;
        assert_eq!(adjust_pauses(&audio, PauseLength::Default), audio);
        // 400 ms of quiet becomes 95 + 25 ms.
        let shorter = adjust_pauses(&audio, PauseLength::Shorter);
        assert!(ms(&shorter).abs_diff(200 + 120) <= 10, "{} ms", ms(&shorter));
        let longer = adjust_pauses(&audio, PauseLength::Longer);
        assert!(ms(&longer).abs_diff(600 + 80) <= 10, "{} ms", ms(&longer));
        // A short gap (60 ms) is left alone.
        let mut short_gap = tone(100, 0.5);
        short_gap.extend(vec![0.0; SAMPLE_RATE as usize * 60 / 1000]);
        short_gap.extend(tone(100, 0.5));
        assert_eq!(adjust_pauses(&short_gap, PauseLength::Longer).len(), short_gap.len());
        assert_eq!(adjust_pauses(&short_gap, PauseLength::Shorter).len(), short_gap.len());
    }

    #[test]
    fn the_decoder_click_is_recognised_and_silenced_only_when_quiet_follows() {
        let mut raw = vec![0.0f32; 2000];
        for &(i, v) in &DECODER_CLICK {
            raw[i] = v as f32 / 32767.0;
        }
        assert!(starts_with_decoder_click(&raw));
        assert!(!starts_with_decoder_click(&vec![0.0; 2000]));
        assert!(!starts_with_decoder_click(&raw[..50]));
        // Click, then quiet: the click goes, later audio stays.
        let mut audio = vec![0.0f32; 1000];
        audio[..40].iter_mut().for_each(|s| *s = 300.0 / 32767.0);
        audio[600..].iter_mut().for_each(|s| *s = 0.4);
        quiet_decoder_click(&mut audio);
        assert!(audio[..40].iter().all(|&s| s == 0.0) && audio[700] == 0.4);
        // Loud at once: nothing is touched.
        let mut loud = vec![0.4f32; 1000];
        quiet_decoder_click(&mut loud);
        assert!(loud.iter().all(|&s| s == 0.4));
    }

    #[test]
    fn the_volume_boost_is_the_addons_curve() {
        // Quiet samples get 1.5 times the gain; loud ones bend towards -1 dBFS and never reach full scale.
        let mut pcm = [0.1f32, -0.1, 0.0, 1.0, -1.0, 0.6];
        boost_volume(&mut pcm);
        assert!((pcm[0] - 0.15).abs() < 1e-3 && (pcm[1] + 0.15).abs() < 1e-3 && pcm[2] == 0.0);
        // Full scale comes out at 26870 of 32768; 0.6 is past the knee (19660) and is bent to about 0.75.
        assert!((pcm[3] - 26870.0 / 32768.0).abs() < 1e-3 && pcm[4] == -pcm[3], "{} {}", pcm[3], pcm[4]);
        assert!((pcm[5] - 0.748).abs() < 0.005, "{}", pcm[5]);
        let mut ramp: Vec<f32> = (0..2000).map(|i| i as f32 / 2000.0).collect();
        boost_volume(&mut ramp);
        assert!(ramp.windows(2).all(|w| w[1] >= w[0]) && ramp.iter().all(|s| *s < 29205.0 / 32768.0));
    }

    #[test]
    fn the_treble_gain_lifts_highs_and_leaves_lows() {
        let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
        let tone = |hz: f32| -> Vec<f32> { (0..24_000).map(|i| 0.1 * (i as f32 * hz * std::f32::consts::TAU / SAMPLE_RATE as f32).sin()).collect() };
        for (db, ratio) in [(3.0f64, 1.41f32), (6.0, 1.99)] {
            let (mut high, mut low) = (tone(9000.0), tone(100.0));
            let (h0, l0) = (rms(&high), rms(&low));
            treble_gain(&mut high, db);
            treble_gain(&mut low, db);
            assert!((rms(&high[2000..]) / h0 - ratio).abs() < 0.08, "{db} dB high: {}", rms(&high[2000..]) / h0);
            assert!((rms(&low[2000..]) / l0 - 1.0).abs() < 0.05, "{db} dB low");
        }
        let mut untouched = tone(9000.0);
        let before = untouched.clone();
        treble_gain(&mut untouched, 0.0);
        assert_eq!(untouched, before);
        let mut loud: Vec<f32> = (0..2000).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }).collect();
        treble_gain(&mut loud, 6.0);
        assert!(loud.iter().all(|s| s.abs() <= 32000.0 / 32767.0 + 1e-3));
    }

    #[test]
    fn a_pack_unpacked_from_a_removed_file_goes_but_other_packs_stay() {
        let dir = std::env::temp_dir().join(format!("sm-phonon-forget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for code in ["it", "sv", "fi", "xx"] {
            std::fs::create_dir_all(dir.join("languages").join(code)).unwrap();
            std::fs::write(dir.join("languages").join(code).join("model.safetensors"), b"x").unwrap();
        }
        std::fs::create_dir_all(dir.join("language-packs")).unwrap();
        // it: from a file that is gone; sv: from a file that is still there; fi: copied from NVDA or imported (no mark);
        // xx: not a pack code at all.
        for code in ["it", "sv", "xx"] {
            std::fs::write(dir.join("languages").join(code).join(FROM_FILE_MARKER), b"").unwrap();
        }
        std::fs::write(dir.join("language-packs").join("phonon-sv.zip"), b"x").unwrap();
        forget_removed_packs(&dir);
        assert!(!dir.join("languages/it").exists(), "removed with its file");
        assert!(dir.join("languages/sv").exists() && dir.join("languages/fi").exists() && dir.join("languages/xx").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_language_packs_are_the_addons_ten_languages() {
        assert_eq!(PACK_VOICES.len(), 10);
        assert_eq!(PACK_VOICES.iter().map(|p| p.3.len()).sum::<usize>(), 58);
        for (code, size, sha) in PACK_FILES {
            assert!(pack(code).is_some() && size > 100_000_000 && sha.len() == 64 && sha.chars().all(|c| c.is_ascii_hexdigit()), "{code}");
            let members = pack_members(code).unwrap();
            assert!(members.contains(&"model.safetensors".to_string()) && members.iter().any(|m| m.starts_with("voices/")));
            assert_eq!(language_of(pack(code).unwrap().1), code, "{code}");
        }
        assert!(pack("en").is_none() && pack_members("fr").is_none());
        let dir = std::env::temp_dir().join(format!("sm-phonon-packvoices-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("voices")).unwrap();
        std::fs::write(dir.join("voices").join("Giulia.safetensors"), b"x").unwrap();
        std::fs::write(dir.join("voices").join("Luca.safetensors"), b"x").unwrap();
        let voices = pack_stock_voices("it", &dir);
        assert_eq!(voices.iter().map(|v| (v.id.as_str(), v.locale.as_str(), v.pack)).collect::<Vec<_>>(), vec![("Giulia", "it-IT", Some("it")), ("Luca", "it-IT", Some("it"))]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_import_folder_takes_in_what_it_can_and_explains_what_it_cannot() {
        let dir = std::env::temp_dir().join(format!("sm-phonon-importdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("import")).unwrap();
        std::fs::write(dir.join("import").join("Anna.fr_FR.safetensors"), b"tensor").unwrap();
        std::fs::write(dir.join("import").join("phonon-bad.nvda-addon"), b"not a zip").unwrap();
        std::fs::write(dir.join("import").join("phonon-it.zip"), b"too small to be a pack").unwrap();
        std::fs::write(dir.join("import").join("notes.txt"), b"left alone").unwrap();
        let said = sync_import_folder(&dir);
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(dir.join("imported-voices").join("Anna.fr_FR.safetensors").is_file());
        assert!(!dir.join("import").join("Anna.fr_FR.safetensors").exists(), "taken in");
        assert!(dir.join("import").join("phonon-bad.nvda-addon.rejected").is_file() && dir.join("import").join("phonon-it.zip.rejected").is_file());
        assert!(dir.join("import").join("notes.txt").is_file());
        assert!(std::fs::read_to_string(dir.join("import").join("import-log.txt")).unwrap().contains("not imported"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_needed_files_of_the_addon_are_taken_and_never_outside_the_folder() {
        assert_eq!(target_for("synthDrivers/phononLocal/bin/ptts_ffi.dll").as_deref(), Some("bin/ptts_ffi.dll"));
        assert_eq!(target_for("data/phonon/model.safetensors").as_deref(), Some("model/model.safetensors"));
        assert_eq!(target_for("data/phonon/voices/Freya.safetensors").as_deref(), Some("model/voices/Freya.safetensors"));
        assert_eq!(target_for("LICENSE.txt").as_deref(), Some("licenses/LICENSE.txt"));
        for name in ["synthDrivers/phononLocal/__init__.py", "globalPlugins/x/y.py", "manifest.ini", "data/phonon/", "synthDrivers/phononLocal/bin/sub/x.dll"] {
            assert_eq!(target_for(name), None, "{name}");
        }
    }

    #[test]
    fn long_text_is_cut_at_spaces() {
        let text = "word ".repeat(2000);
        let pieces = chunks(&text, MAX_INPUT);
        assert!(pieces.len() >= 3 && pieces.iter().all(|p| p.chars().count() <= MAX_INPUT));
        assert_eq!(pieces.join(" "), text.trim());
        assert!(chunks("  ", MAX_INPUT).is_empty());
    }
}
