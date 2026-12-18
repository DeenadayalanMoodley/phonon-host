//! The pipe server every engine program shares: one request per connection, answered with frames
//! `u8 tag, u32 length (little endian), payload` (see `catalog/ENGINE-HOSTS.md`). Requests are served one
//! after the other: the models are not shared between threads.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::PathBuf;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::Storage::FileSystem::{FlushFileBuffers, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

pub const TAG_VOICE: u8 = 1;
pub const TAG_AUDIO: u8 = 2;
pub const TAG_DONE: u8 = 3;
pub const TAG_ERROR: u8 = 4;
/// The sample rate of the audio that follows, as decimal text; without it the audio is 24 000 Hz.
pub const TAG_FORMAT: u8 = 7;
/// One setting or capability of the engine (payload: `scanmaster_core::engine_options` line), after `OPTIONS`.
pub const TAG_OPTION: u8 = 8;

/// One voice an engine offers.
#[derive(Debug, Clone)]
pub struct VoiceInfo {
    pub id: String,
    pub name: String,
    pub locale: String,
    pub gender: String,
}

/// What an engine program does.
pub trait Engine {
    fn voices(&mut self) -> Vec<VoiceInfo>;
    /// Speaks `text`; `rate_percent` is the protocol's 50 + 15 * (-10..10). Returns mono audio and its rate.
    fn speak(&mut self, voice: &str, rate_percent: i32, text: &str) -> Result<(Vec<f32>, u32), String>;
    /// Like `speak`, with the speech pitch (ScanMaster's -50..50). Only an engine that offers the `native-pitch`
    /// capability is sent one; the others make no use of it.
    fn speak_pitched(&mut self, voice: &str, rate_percent: i32, pitch: i32, text: &str) -> Result<(Vec<f32>, u32), String> {
        let _ = pitch;
        self.speak(voice, rate_percent, text)
    }
    /// What the user can set, and what the program can do (`OPTIONS`); none by default.
    fn options(&mut self) -> Vec<scanmaster_core::engine_options::EngineOption> {
        Vec::new()
    }
    /// Sets an option (`SET`); it applies from the next `SPEAK`.
    fn set_option(&mut self, id: &str, _value: &str) -> Result<(), String> {
        Err(format!("this engine has no setting called {id}"))
    }
}

/// The command line: `--pipe <name> --models <folder> [--espeak <folder>]`.
pub struct Args {
    pub pipe: String,
    pub models: PathBuf,
    pub espeak: Option<PathBuf>,
}

/// The speed the engines use for a protocol rate: ScanMaster's own `1 + 0.1 * rate`.
pub fn speed_of(rate_percent: i32) -> f32 {
    1.0 + (rate_percent - 50) as f32 / 150.0
}

fn frame(out: &mut impl Write, tag: u8, payload: &[u8]) -> std::io::Result<()> {
    out.write_all(&[tag])?;
    out.write_all(&(payload.len() as u32).to_le_bytes())?;
    out.write_all(payload)
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn serve(engine: &mut dyn Engine, file: &mut File) {
    let mut line = String::new();
    if BufReader::new(&*file).read_line(&mut line).is_err() {
        return;
    }
    let fields: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
    match fields[0] {
        "LIST" => {
            for v in engine.voices() {
                let _ = frame(file, TAG_VOICE, format!("{}\t{}\t{}\t{}", v.id, v.name, v.locale, v.gender).as_bytes());
            }
            let _ = frame(file, TAG_DONE, b"");
        }
        "OPTIONS" => {
            for option in engine.options() {
                let _ = frame(file, TAG_OPTION, option.to_line().as_bytes());
            }
            let _ = frame(file, TAG_DONE, b"");
        }
        "SET" if fields.len() >= 3 => match engine.set_option(fields[1], &unescape(fields[2])) {
            Ok(()) => {
                let _ = frame(file, TAG_DONE, b"");
            }
            Err(e) => {
                let _ = frame(file, TAG_ERROR, e.as_bytes());
            }
        },
        "SPEAK" if fields.len() >= 6 => {
            let rate = fields[2].parse::<i32>().unwrap_or(50);
            let pitch = fields[3].parse::<i32>().unwrap_or(0);
            match engine.speak_pitched(fields[1], rate, pitch, &unescape(&fields[5..].join("\t"))) {
                Ok((pcm, sample_rate)) => {
                    let bytes: Vec<u8> = pcm.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
                    let _ = frame(file, TAG_FORMAT, sample_rate.to_string().as_bytes());
                    let _ = frame(file, TAG_AUDIO, &bytes);
                    let _ = frame(file, TAG_DONE, b"");
                }
                Err(e) => {
                    let _ = frame(file, TAG_ERROR, e.as_bytes());
                }
            }
        }
        _ => {
            let _ = frame(file, TAG_ERROR, b"unknown request");
        }
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// A security descriptor that lets only the user this program runs as open the pipe.
struct OwnerOnly(PSECURITY_DESCRIPTOR);

impl OwnerOnly {
    fn new() -> Option<Self> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
            // u64s, so the TOKEN_USER at the start is aligned.
            let mut buffer = [0u64; 64];
            let mut used = 0u32;
            let got = GetTokenInformation(token, TokenUser, Some(buffer.as_mut_ptr().cast()), std::mem::size_of_val(&buffer) as u32, &mut used);
            let _ = CloseHandle(token);
            got.ok()?;
            let mut sid = PWSTR::null();
            ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut sid).ok()?;
            let text = sid.to_string();
            let _ = LocalFree(Some(HLOCAL(sid.0.cast())));
            // Protected DACL with one entry: everything, for this user.
            let sddl: Vec<u16> = format!("D:P(A;;GA;;;{})", text.ok()?).encode_utf16().chain(std::iter::once(0)).collect();
            let mut descriptor = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut descriptor, None).ok()?;
            Some(Self(descriptor))
        }
    }
}

impl Drop for OwnerOnly {
    fn drop(&mut self) {
        let _ = unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
    }
}

/// One instance of the pipe: this user only, this computer only. The first instance also fails
/// when the name already exists, so another program cannot have taken it beforehand.
fn create_instance(path: &[u16], owner: &OwnerOnly, first: bool) -> Option<File> {
    let attributes = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: owner.0 .0, bInheritHandle: false.into() };
    let open = if first { PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE } else { PIPE_ACCESS_DUPLEX };
    let handle = unsafe { CreateNamedPipeW(PCWSTR(path.as_ptr()), open, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 1 << 20, 1 << 20, 0, Some(&attributes)) };
    (!handle.is_invalid()).then(|| unsafe { File::from_raw_handle(handle.0 as *mut _) })
}

/// Runs an engine program: creates the pipe at once (so ScanMaster's first connection waits instead of
/// failing), loads the engine on the first request, and serves until it is killed.
pub fn run(open: fn(&Args) -> Result<Box<dyn Engine>, String>) {
    let argv: Vec<String> = std::env::args().collect();
    let Some(pipe) = arg(&argv, "--pipe") else {
        eprintln!("usage: <engine>-host --pipe <name> --models <folder> [--espeak <folder>]");
        std::process::exit(2);
    };
    let args = Args { pipe, models: PathBuf::from(arg(&argv, "--models").unwrap_or_else(|| ".".into())), espeak: arg(&argv, "--espeak").map(PathBuf::from) };
    let path: Vec<u16> = format!(r"\\.\pipe\{}", args.pipe).encode_utf16().chain(std::iter::once(0)).collect();
    let mut engine: Option<Result<Box<dyn Engine>, String>> = None;
    let Some(owner) = OwnerOnly::new() else {
        eprintln!("cannot work out who may use the pipe");
        std::process::exit(1);
    };
    let mut next = create_instance(&path, &owner, true);
    while let Some(mut file) = next.take() {
        let _ = unsafe { ConnectNamedPipe(HANDLE(file.as_raw_handle() as *mut _), None) };
        // The next instance is made before this one is served, so the name is never free for
        // another program to take.
        next = create_instance(&path, &owner, false);
        match engine.get_or_insert_with(|| open(&args)) {
            Ok(engine) => serve(engine.as_mut(), &mut file),
            Err(e) => {
                let _ = frame(&mut file, TAG_ERROR, e.as_bytes());
            }
        }
        let _ = file.flush();
        unsafe {
            let h = HANDLE(file.as_raw_handle() as *mut _);
            let _ = FlushFileBuffers(h);
            let _ = DisconnectNamedPipe(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pipe_cannot_be_taken_over_and_this_user_can_open_it() {
        let name = format!("ScanMasterPipeTest-{}", std::process::id());
        let path: Vec<u16> = format!(r"\\.\pipe\{name}").encode_utf16().chain(std::iter::once(0)).collect();
        let owner = OwnerOnly::new().expect("the user's SID");
        let first = create_instance(&path, &owner, true).expect("the name is free");
        assert!(create_instance(&path, &owner, true).is_none(), "a second 'first' instance is refused");
        let client = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\{name}"));
        assert!(client.is_ok(), "{client:?}");
        drop(first);
    }
}
