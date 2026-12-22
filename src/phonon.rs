//! The Phonon engine program: the native library of the "Phonon" NVDA add-on (`ptts_ffi.dll`) behind the pipe
//! server. Everything is in the add-on's folder (`--models <folder>`), so it works from a portable ScanMaster:
//!
//!   bin\ptts_ffi.dll, bin\libunwind.dll   the library (imported from the user's own phonon-*.nvda-addon)
//!   model\                                config.json, tokenizer.json, model.safetensors, voices\
//!   imported-voices\                      voices the user added (see `crate::phonon_logic`)
//!
//! What the add-on does around the library is done here the same way (`crate::phonon_logic`): its rate and
//! pitch scales (applied to the whole utterance in one pass, as its Sonic stream does), rate boost, pause
//! length, voice variation (the model's temperature), the graphics card (Vulkan, with the processor as the
//! fallback) and the choice of graphics adapter. Volume is ScanMaster's (the same plain gain). No `WORDS` are
//! reported (the library gives none), so ScanMaster estimates them from the audio.

use crate::server::{Args, Engine, VoiceInfo};
use libloading::os::windows::{Library, LOAD_WITH_ALTERED_SEARCH_PATH};
use crate::engine_options::{EngineOption, NATIVE_PITCH};
use crate::phonon_logic::{self as phonon, PauseLength, Voice};
use crate::{smooth, spelling};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};

type Handle = *mut c_void;
type FrameFn = unsafe extern "C" fn(*const f32, usize, *mut c_void) -> bool;
type AdapterFn = unsafe extern "C" fn(*const u8, *const c_char, *mut c_void);

#[repr(C)]
#[derive(Default)]
struct SpeakResult {
    frames: u32,
    samples: usize,
    ttfa_ms: f64,
    total_ms: f64,
}

const UNIT_CPU: u32 = 0;
const ADAPTER_ID_BYTES: usize = 16;

#[derive(Clone, Copy)]
struct Api {
    new: unsafe extern "C" fn(*const c_char, u32, *const c_char) -> Handle,
    new_vulkan: unsafe extern "C" fn(*const c_char, *const c_char, *const u8) -> Handle,
    vulkan_adapters: unsafe extern "C" fn(AdapterFn, *mut c_void) -> bool,
    vulkan_name: unsafe extern "C" fn(Handle) -> *const c_char,
    speak: unsafe extern "C" fn(Handle, *const c_char, FrameFn, *mut c_void, *mut SpeakResult) -> bool,
    set_voice: unsafe extern "C" fn(Handle, *const c_char) -> bool,
    set_language: unsafe extern "C" fn(Handle, *const c_char) -> bool,
    set_temperature: unsafe extern "C" fn(Handle, f32) -> bool,
    last_error: unsafe extern "C" fn(Handle) -> *const c_char,
    free: unsafe extern "C" fn(Handle),
    set_imported_voice: Option<unsafe extern "C" fn(Handle, *const u8, usize) -> bool>,
}

fn load_api(bin: &Path) -> Result<(Library, Api), String> {
    let dll = bin.join("ptts_ffi.dll");
    if !dll.is_file() {
        return Err("Phonon's engine files are not imported yet. In the Plugin Manager choose Phonon, then Import engine, and pick the phonon-*.nvda-addon file.".into());
    }
    // The altered search path finds libunwind.dll beside the library.
    let lib = unsafe { Library::load_with_flags(&dll, LOAD_WITH_ALTERED_SEARCH_PATH) }.map_err(|e| format!("cannot load {}: {e}", dll.display()))?;
    macro_rules! get {
        ($name:literal) => {
            unsafe { *lib.get(concat!($name, "\0").as_bytes()).map_err(|e| format!("{} is missing from ptts_ffi.dll: {e}", $name))? }
        };
    }
    let api = Api {
        new: get!("ptts_new"),
        new_vulkan: get!("ptts_new_vulkan"),
        vulkan_adapters: get!("ptts_vulkan_adapters"),
        vulkan_name: get!("ptts_vulkan_name"),
        speak: get!("ptts_speak"),
        set_voice: get!("ptts_set_voice"),
        set_language: get!("ptts_set_language"),
        set_temperature: get!("ptts_set_temperature"),
        last_error: get!("ptts_last_error"),
        free: get!("ptts_free"),
        set_imported_voice: unsafe { lib.get(b"ptts_set_imported_voice\0").ok().map(|s| *s) },
    };
    Ok((lib, api))
}

unsafe extern "C" fn collect(pcm: *const f32, count: usize, user: *mut c_void) -> bool {
    if !pcm.is_null() && count > 0 {
        let out = &mut *(user as *mut Vec<f32>);
        out.extend_from_slice(std::slice::from_raw_parts(pcm, count));
    }
    true
}

unsafe extern "C" fn visit_adapter(id: *const u8, name: *const c_char, user: *mut c_void) {
    if id.is_null() || name.is_null() {
        return;
    }
    let list = &mut *(user as *mut Vec<(String, String)>);
    let id = std::slice::from_raw_parts(id, ADAPTER_ID_BYTES).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let label = CStr::from_ptr(name).to_string_lossy().trim().to_string();
    if !label.is_empty() {
        list.push((id, label));
    }
}

/// Whether the Vulkan loader that comes with graphics drivers is there (without it the library's graphics
/// calls cannot be made).
fn vulkan_present() -> bool {
    let Some(root) = std::env::var_os("SystemRoot") else { return false };
    let path = PathBuf::from(root).join("System32").join("vulkan-1.dll");
    path.is_file() && unsafe { Library::load_with_flags(&path, LOAD_WITH_ALTERED_SEARCH_PATH) }.map(std::mem::forget).is_ok()
}

fn hex_to_bytes(hex: &str) -> Option<[u8; ADAPTER_ID_BYTES]> {
    if hex.len() != ADAPTER_ID_BYTES * 2 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; ADAPTER_ID_BYTES];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// The settings ScanMaster sends with `SET`; the defaults are the add-on's.
#[derive(Debug, Clone, PartialEq)]
struct Settings {
    volume_boost: bool,
    treble: f64,
    /// Trim the quiet end of single short words (see `smooth`).
    smooth_say_all: bool,
    /// Say a request that is one character as that character's name (see `spelling`).
    name_characters: bool,
    gpu: bool,
    adapter: String,
    boost: bool,
    pause: PauseLength,
    temperature: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { volume_boost: false, treble: 0.0, smooth_say_all: false, name_characters: true, gpu: true, adapter: String::new(), boost: false, pause: PauseLength::Default, temperature: 0.3 }
    }
}

/// "Voice variation": the add-on's three temperatures (how much the sampling varies; not a speaking style).
fn temperature_for(value: &str) -> Option<f32> {
    match value {
        "less" => Some(0.1),
        "default" => Some(0.3),
        "more" => Some(0.7),
        _ => None,
    }
}

struct Phonon {
    _lib: Library,
    api: Api,
    dir: PathBuf,
    settings: Settings,
    /// The open model, and the graphics settings it was opened with.
    handle: Handle,
    opened_with: (bool, String, Option<&'static str>),
    /// The imported voice loaded into the model, if any (loading it again is not needed).
    loaded_import: Option<String>,
    adapters: Vec<(String, String)>,
}

impl Drop for Phonon {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn open_phonon(args: &Args) -> Result<Box<dyn Engine>, String> {
    Ok(Box::new(Phonon::new(&args.models)?))
}

impl Phonon {
    fn new(dir: &Path) -> Result<Self, String> {
        #[cfg(target_arch = "x86_64")]
        if !std::arch::is_x86_feature_detected!("avx2") {
            return Err("Phonon needs a processor with AVX2.".into());
        }
        // Files the user handed over (the Plugin Manager's Import puts them in <folder>\import) are taken in first, so
        // the engine can be set up with nothing but this program.
        for line in phonon::sync_import_folder(dir) {
            eprintln!("[phonon] {line}");
        }
        let model = dir.join("model");
        for file in ["config.json", "tokenizer.json", "model.safetensors"] {
            if !model.join(file).is_file() {
                return Err("Phonon's model is not imported yet. In the Plugin Manager choose Phonon, then Import engine, and pick the phonon-*.nvda-addon file (or put the file in the import folder of the Phonon folder).".into());
            }
        }
        // Language packs need nothing from ScanMaster: those downloaded in NVDA are copied, and published pack files put
        // in <folder>\language-packs are verified and unpacked.
        for code in phonon::sync_packs(dir) {
            eprintln!("[phonon] language pack {code} installed");
        }
        let (lib, api) = load_api(&dir.join("bin"))?;
        let mut adapters: Vec<(String, String)> = Vec::new();
        if vulkan_present() {
            unsafe {
                (api.vulkan_adapters)(visit_adapter, &mut adapters as *mut _ as *mut c_void);
            }
        }
        Ok(Phonon { _lib: lib, api, dir: dir.to_path_buf(), settings: Settings::default(), handle: std::ptr::null_mut(), opened_with: (false, String::new(), None), loaded_import: None, adapters })
    }

    fn model_dir(&self) -> PathBuf {
        self.dir.join("model")
    }

    /// The folder of an installed language pack (`languages/<code>`): a model of its own.
    fn pack_dir(&self, code: &str) -> PathBuf {
        self.dir.join("languages").join(code)
    }

    /// The model folder for the main model (`None`) or a language pack.
    fn model_for(&self, pack: Option<&str>) -> PathBuf {
        pack.map_or_else(|| self.model_dir(), |code| self.pack_dir(code))
    }

    fn all_voices(&self) -> Vec<Voice> {
        let mut voices = phonon::stock_voices(&self.model_dir().join("voices"));
        for (code, ..) in phonon::PACK_VOICES.iter() {
            let dir = self.pack_dir(code);
            if ["config.json", "tokenizer.json", "model.safetensors"].iter().all(|f| dir.join(f).is_file()) {
                voices.extend(phonon::pack_stock_voices(code, &dir));
            }
        }
        voices.extend(phonon::imported_voices(&self.dir.join("imported-voices")));
        voices
    }

    fn error(&self) -> String {
        if self.handle.is_null() {
            return "Phonon could not be started.".into();
        }
        unsafe {
            let p = (self.api.last_error)(self.handle);
            if p.is_null() {
                "unknown error in the Phonon library".into()
            } else {
                CStr::from_ptr(p).to_string_lossy().chars().take(512).collect()
            }
        }
    }

    fn close(&mut self) {
        if !self.handle.is_null() {
            unsafe { (self.api.free)(self.handle) };
            self.handle = std::ptr::null_mut();
        }
        self.loaded_import = None;
    }

    fn raw_speak(&self, text: &str) -> Result<Vec<f32>, String> {
        let text = CString::new(text.replace('\0', " ")).map_err(|e| e.to_string())?;
        let mut pcm: Vec<f32> = Vec::new();
        let mut result = SpeakResult::default();
        let ok = unsafe { (self.api.speak)(self.handle, text.as_ptr(), collect, &mut pcm as *mut _ as *mut c_void, &mut result) };
        if ok {
            Ok(pcm)
        } else {
            Err(self.error())
        }
    }

    /// The model, opened for the current graphics settings: on the graphics card when asked (checked by a real
    /// short synthesis, as the add-on does), else on the processor.
    fn ensure_open(&mut self, pack: Option<&'static str>) -> Result<(), String> {
        let wanted = (self.settings.gpu, self.settings.adapter.clone(), pack);
        if !self.handle.is_null() && self.opened_with == wanted {
            return Ok(());
        }
        self.close();
        let path = CString::new(self.model_for(pack).to_string_lossy().into_owned()).map_err(|e| e.to_string())?;
        let english = CString::new(pack.unwrap_or("en")).unwrap();
        // The word the model is tried with: a pack's own language, with its first installed voice.
        let (first_voice, warm_up) = match pack.and_then(phonon::pack) {
            Some(p) => (phonon::pack_stock_voices(p.0, &self.pack_dir(p.0)).first().map_or_else(|| p.3[0].to_string(), |v| v.id.clone()), p.2),
            None => (phonon::DEFAULT_VOICE.to_string(), "A"),
        };
        if self.settings.gpu && vulkan_present() {
            let adapter = hex_to_bytes(&self.settings.adapter);
            let pointer = adapter.as_ref().map_or(std::ptr::null(), |a| a.as_ptr());
            self.handle = unsafe { (self.api.new_vulkan)(path.as_ptr(), english.as_ptr(), pointer) };
            if !self.handle.is_null() {
                let voice = CString::new(first_voice).unwrap();
                let primed = unsafe { (self.api.set_voice)(self.handle, voice.as_ptr()) } && self.raw_speak(warm_up).is_ok_and(|pcm| !pcm.is_empty());
                if !primed {
                    self.close();
                }
            }
        }
        if self.handle.is_null() {
            self.handle = unsafe { (self.api.new)(path.as_ptr(), UNIT_CPU, english.as_ptr()) };
            if self.handle.is_null() {
                return Err("Phonon could not load its model.".into());
            }
        }
        self.opened_with = wanted;
        Ok(())
    }

    /// The graphics adapter's name when the model runs on one.
    fn gpu_name(&self) -> Option<String> {
        if self.handle.is_null() {
            return None;
        }
        let p = unsafe { (self.api.vulkan_name)(self.handle) };
        (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()).filter(|n| !n.is_empty())
    }

    fn select_voice(&mut self, voice: &Voice) -> Result<(), String> {
        if let Some(file) = &voice.imported {
            if self.loaded_import.as_deref() == Some(voice.id.as_str()) {
                return Ok(());
            }
            let loaded = self.api.set_imported_voice.is_some_and(|set| std::fs::read(file).is_ok_and(|data| unsafe { set(self.handle, data.as_ptr(), data.len()) }));
            if loaded {
                self.loaded_import = Some(voice.id.clone());
                return Ok(());
            }
            // As the add-on does: an imported voice the library refuses is replaced by the default one.
            eprintln!("[phonon] the imported voice {} cannot be used; using {}", voice.name, phonon::DEFAULT_VOICE);
            return self.select_stock(phonon::DEFAULT_VOICE);
        }
        self.select_stock(&voice.id)
    }

    fn select_stock(&mut self, id: &str) -> Result<(), String> {
        self.loaded_import = None;
        let name = CString::new(id).map_err(|e| e.to_string())?;
        if unsafe { (self.api.set_voice)(self.handle, name.as_ptr()) } {
            Ok(())
        } else {
            Err(format!("Phonon could not select the voice {id}: {}", self.error()))
        }
    }
}

impl Engine for Phonon {
    fn voices(&mut self) -> Vec<VoiceInfo> {
        self.all_voices().into_iter().map(|v| VoiceInfo { id: v.id, name: v.name, locale: v.locale, gender: String::new() }).collect()
    }

    fn speak(&mut self, voice: &str, rate_percent: i32, text: &str) -> Result<(Vec<f32>, u32), String> {
        self.speak_pitched(voice, rate_percent, 0, text)
    }

    fn speak_pitched(&mut self, voice: &str, rate_percent: i32, pitch: i32, text: &str) -> Result<(Vec<f32>, u32), String> {
        let (voice, replaced) = phonon::pick_voice(self.all_voices(), voice).ok_or_else(|| format!("{voice} is not one of the Phonon voices, and there is no voice to use instead."))?;
        if replaced {
            eprintln!("[phonon] the voice asked for is not there (removed, or its language pack is not installed); using {}", voice.name);
        }
        let language_code = phonon::language_of(&voice.locale);
        let american = voice.locale.eq_ignore_ascii_case("en-US");
        // A request that is one character is named (letters, digits, Arabic look-alikes); "Ctrl" is read "Control".
        let said = if self.settings.name_characters { spelling::spelling_prompt(text, language_code, american) } else { text.to_string() };
        let said = spelling::expand_control(&said, language_code);
        let text = said.as_str();
        let pieces = phonon::chunks(text, phonon::MAX_INPUT);
        if pieces.is_empty() {
            return Ok((Vec::new(), phonon::SAMPLE_RATE));
        }
        self.ensure_open(voice.pack)?;
        if !unsafe { (self.api.set_temperature)(self.handle, self.settings.temperature) } {
            return Err(format!("Phonon could not set the voice variation: {}", self.error()));
        }
        self.select_voice(&voice)?;
        let language = CString::new(phonon::language_of(&voice.locale)).unwrap();
        if !unsafe { (self.api.set_language)(self.handle, language.as_ptr()) } {
            return Err(format!("Phonon could not select the language: {}", self.error()));
        }
        let mut raw = Vec::new();
        for piece in &pieces {
            raw.extend(self.raw_speak(piece)?);
        }
        let click = phonon::starts_with_decoder_click(&raw);
        let speed = phonon::speed_for_slider(phonon::slider_for_protocol_rate(rate_percent), self.settings.boost);
        let semitones = phonon::semitones_for_slider(phonon::slider_for_pitch(pitch));
        let mut pcm = crate::pitch::speed_and_pitch(&raw, phonon::SAMPLE_RATE, speed, semitones);
        if click {
            phonon::quiet_decoder_click(&mut pcm);
        }
        let mut pcm = phonon::adjust_pauses(&pcm, self.settings.pause);
        // The add-on's order: pitch and rate, pauses, treble, then volume boost.
        phonon::treble_gain(&mut pcm, self.settings.treble);
        if self.settings.volume_boost {
            phonon::boost_volume(&mut pcm);
        }
        if self.settings.smooth_say_all && smooth::is_short_word(text) {
            smooth::trim_quiet_tail(&mut pcm, 100);
        }
        Ok((pcm, phonon::SAMPLE_RATE))
    }

    fn options(&mut self) -> Vec<EngineOption> {
        let mut adapters: Vec<(&str, &str)> = vec![("", "Automatic")];
        adapters.extend(self.adapters.iter().map(|(id, name)| (id.as_str(), name.as_str())));
        let mut options = vec![
            EngineOption::check("rate_boost", "Rate &boost (the middle rate is twice as fast, the fastest four times)", false),
            EngineOption::choice("treble", "&Treble gain (every voice; the add-on keeps it per voice)", &[("0", "0 dB"), ("3", "+3 dB"), ("6", "+6 dB")], "0"),
            EngineOption::check("volume_boost", "&Volume boost (louder, without clipping)", false),
            EngineOption::check("smooth_say_all", "&Smooth Say All (shorten the gap after a single spoken word)", false),
            EngineOption::check("name_characters", "&Name single characters (a letter or digit alone is said as its name)", true),
            EngineOption::choice("pause_length", "Pa&use length", &[("shorter", "Shorter"), ("default", "Default"), ("longer", "Longer")], "default"),
            EngineOption::choice("voice_variation", "Voice variatio&n", &[("less", "Less"), ("default", "Default"), ("more", "More")], "default"),
            EngineOption::check("gpu", "Use the &graphics card (Vulkan) when there is one", true),
        ];
        if !self.adapters.is_empty() {
            options.push(EngineOption::choice("gpu_adapter", "Graphics &adapter", &adapters, ""));
        }
        options.push(EngineOption::capability(NATIVE_PITCH));
        options
    }

    fn set_option(&mut self, id: &str, value: &str) -> Result<(), String> {
        let bad = || format!("{value} is not a value of {id}");
        let flag = |v: &str| match v {
            "1" => Ok(true),
            "0" => Ok(false),
            _ => Err(bad()),
        };
        match id {
            "rate_boost" => self.settings.boost = flag(value)?,
            "volume_boost" => self.settings.volume_boost = flag(value)?,
            "smooth_say_all" => self.settings.smooth_say_all = flag(value)?,
            "name_characters" => self.settings.name_characters = flag(value)?,
            "treble" => self.settings.treble = match value {
                "0" => 0.0,
                "3" => 3.0,
                "6" => 6.0,
                _ => return Err(bad()),
            },
            "gpu" => self.settings.gpu = flag(value)?,
            "pause_length" => self.settings.pause = PauseLength::from_value(value).ok_or_else(bad)?,
            "voice_variation" => self.settings.temperature = temperature_for(value).ok_or_else(bad)?,
            "gpu_adapter" => {
                if !value.is_empty() && hex_to_bytes(value).is_none() {
                    return Err(bad());
                }
                self.settings.adapter = value.to_string();
            }
            // Not a setting: says which graphics card is in use, for the log.
            other => return Err(format!("Phonon has no setting called {other}")),
        }
        Ok(())
    }
}

impl Phonon {
    /// For the tests: the backend in use after a first `speak`.
    #[allow(dead_code)]
    pub fn backend(&self) -> String {
        self.gpu_name().map_or_else(|| "CPU".to_string(), |n| format!("GPU ({n})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_ids_are_32_hex_digits() {
        assert_eq!(hex_to_bytes("000102030405060708090a0b0c0d0e0f"), Some([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]));
        assert!(hex_to_bytes("zz").is_none() && hex_to_bytes("").is_none() && hex_to_bytes(&"0".repeat(31)).is_none());
    }

    #[test]
    fn the_variation_choices_are_the_addons_temperatures() {
        assert_eq!((temperature_for("less"), temperature_for("default"), temperature_for("more")), (Some(0.1), Some(0.3), Some(0.7)));
        assert!(temperature_for("x").is_none());
    }

    /// The real library and model (`PHONON_DIR`: a folder with `bin` and `model`), every voice language, the
    /// options and the add-on's scales: cargo test -p scanmaster-speech-hosts --release phonon::tests::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live() {
        let dir = PathBuf::from(std::env::var("PHONON_DIR").expect("PHONON_DIR"));
        let mut engine = Phonon::new(&dir).expect("open");
        let voices = Engine::voices(&mut engine);
        println!("{} voices", voices.len());
        assert!(voices.len() >= 107);
        let samples = [
            ("Freya", "The quick brown fox jumps over the lazy dog, and then it goes home."),
            ("Zoey", "The quick brown fox jumps over the lazy dog, and then it goes home."),
            ("Nele", "Der schnelle braune Fuchs springt über den faulen Hund."),
            ("Coralie", "Le renard brun rapide saute par-dessus le chien paresseux."),
            ("Noa", "El rápido zorro marrón salta sobre el perro perezoso."),
            ("Davi", "A rápida raposa marrom salta sobre o cachorro preguiçoso."),
        ];
        let run = |engine: &mut Phonon, voice: &str, rate: i32, pitch: i32, text: &str| -> f32 {
            let started = std::time::Instant::now();
            let (pcm, sr) = engine.speak_pitched(voice, rate, pitch, text).expect("speak");
            let seconds = pcm.len() as f32 / sr as f32;
            let peak = pcm.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            println!("{voice} rate% {rate} pitch {pitch}: {seconds:.2} s, peak {peak:.2}, {:.1?} on {}", started.elapsed(), engine.backend());
            assert!(peak > 0.03 && seconds > 0.3, "silent");
            seconds
        };
        for (voice, text) in samples {
            run(&mut engine, voice, 50, 0, text);
        }
        let text = samples[0].1;
        // Temperature is random sampling, so durations vary: compare with a wide margin.
        let normal = run(&mut engine, "Freya", 50, 0, text);
        let fast = run(&mut engine, "Freya", 200, 0, text);
        let slow = run(&mut engine, "Freya", -100, 0, text);
        assert!(fast < normal * 0.55 && slow > normal * 1.5, "rate: {fast} {normal} {slow}");
        run(&mut engine, "Freya", 50, 50, text);
        run(&mut engine, "Freya", 50, -50, text);
        engine.set_option("rate_boost", "1").unwrap();
        let boosted = run(&mut engine, "Freya", 50, 0, text);
        assert!(boosted < normal * 0.7, "boost: {boosted} of {normal}");
        engine.set_option("rate_boost", "0").unwrap();
        for (key, value) in [("pause_length", "shorter"), ("pause_length", "longer"), ("voice_variation", "less"), ("voice_variation", "more"), ("gpu", "0")] {
            engine.set_option(key, value).unwrap();
            println!("set {key}={value}");
            run(&mut engine, "Freya", 50, 0, "One. Two. Three, and then four.");
        }
        assert!(engine.set_option("pause_length", "huge").is_err());
        // A voice that is gone is replaced by the default one, not an error.
        let (gone, _) = engine.speak("nobody", 50, "Hello there.").expect("falls back to the default voice");
        assert!(gone.iter().any(|s| s.abs() > 0.03));
        // The new behaviours, as audio (WAV files in PHONON_OUT when it is set, to listen to).
        let out = std::env::var_os("PHONON_OUT").map(PathBuf::from);
        let save = |name: &str, pcm: &[f32]| {
            if let Some(dir) = &out {
                let _ = std::fs::create_dir_all(dir);
                let mut wav = Vec::new();
                let data: Vec<u8> = pcm.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
                wav.extend(b"RIFF");
                wav.extend((36 + data.len() as u32).to_le_bytes());
                wav.extend(b"WAVEfmt ");
                wav.extend(16u32.to_le_bytes());
                wav.extend(1u16.to_le_bytes());
                wav.extend(1u16.to_le_bytes());
                wav.extend(phonon::SAMPLE_RATE.to_le_bytes());
                wav.extend((phonon::SAMPLE_RATE * 2).to_le_bytes());
                wav.extend(2u16.to_le_bytes());
                wav.extend(16u16.to_le_bytes());
                wav.extend(b"data");
                wav.extend((data.len() as u32).to_le_bytes());
                wav.extend(data);
                std::fs::write(dir.join(format!("{name}.wav")), wav).unwrap();
            }
        };
        engine.set_option("pause_length", "default").unwrap();
        engine.set_option("voice_variation", "default").unwrap();
        engine.set_option("gpu", "1").unwrap();
        let (named, _) = engine.speak_pitched("Freya", 50, 0, "G").unwrap();
        engine.set_option("name_characters", "0").unwrap();
        let (literal, _) = engine.speak_pitched("Freya", 50, 0, "G").unwrap();
        engine.set_option("name_characters", "1").unwrap();
        save("char-g-named-jee", &named);
        save("char-g-literal", &literal);
        println!("G named: {:.2} s, literal: {:.2} s", named.len() as f32 / 24000.0, literal.len() as f32 / 24000.0);
        assert!(named.iter().any(|s| s.abs() > 0.03) && literal.iter().any(|s| s.abs() > 0.03));
        assert_ne!(named.len(), literal.len(), "the character is named, not spoken as written");
        let (ctrl, _) = engine.speak_pitched("Freya", 50, 0, "Press Ctrl.").unwrap();
        save("ctrl-read-control", &ctrl);
        let (plain, _) = engine.speak_pitched("Freya", 50, 0, "hello").unwrap();
        engine.set_option("smooth_say_all", "1").unwrap();
        let (smooth, _) = engine.speak_pitched("Freya", 50, 0, "hello").unwrap();
        engine.set_option("smooth_say_all", "0").unwrap();
        save("word-hello-plain", &plain);
        save("word-hello-smooth", &smooth);
        println!("hello plain {:.3} s, smooth {:.3} s", plain.len() as f32 / 24000.0, smooth.len() as f32 / 24000.0);
        assert!(smooth.len() <= plain.len() + 4800, "smooth: {} plain: {}", smooth.len(), plain.len());
        engine.set_option("treble", "6").unwrap();
        let (bright, _) = engine.speak_pitched("Freya", 50, 0, "The quick brown fox jumps.").unwrap();
        save("treble-6", &bright);
        engine.set_option("treble", "0").unwrap();
        for option in Engine::options(&mut engine) {
            println!("option {}", option.to_line());
        }
    }
}
