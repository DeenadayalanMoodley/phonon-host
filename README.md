# phonon-host

The engine program that lets ScanMaster speak with the Phonon voices from the Phonon NVDA add-on
(https://github.com/OnjLouis/phononNVDA). ScanMaster starts `phonon-host.exe` and talks to it over a named pipe
(protocol 1, described in ScanMaster's `catalog/ENGINE-HOSTS.md`); it is delivered only through ScanMaster's signed
add-on list. It contains no Phonon model, voices or library: you import your own `phonon-*.nvda-addon`.

## Licence

GPL-3.0-or-later (see `LICENSE`). Code ported from the Phonon SAPI voice (https://github.com/onjlouis/phononSAPI,
GPL-3.0) will live here with its copyright notices. Parts that came from ScanMaster (MIT, Copyright (c) 2026
Deenadayalan Moodley) keep that notice (`LICENSE-MIT-ScanMaster`) and are used here under GPL-3.0 terms.
ScanMaster itself stays MIT and contains none of this code.

## What it does beyond speaking

| Feature | Where | Came from |
| --- | --- | --- |
| Voices, language packs, import folder, rate, pitch, volume boost, treble gain, voice variation, pause length, GPU choice | `phonon.rs`, `phonon_logic.rs` | Written for ScanMaster (MIT, Deenadayalan Moodley) from the behaviour of the Phonon NVDA add-on (https://github.com/OnjLouis/phononNVDA, Andre Louis) |
| Pipe protocol 1 server, engine options, pitch/speed shifting, file hashing | `server.rs`, `engine_options.rs`, `pitch.rs`, `hash.rs` | ScanMaster (MIT, see `LICENSE-MIT-ScanMaster`) |
| A request that is one character is said as its name (letters, digits in any script, Arabic look-alikes incl. hamza above alif); standalone "Ctrl" read "Control" | `spelling.rs`, `spelling_data.rs` | Rust port of `src/Spelling.h`, `src/SpellingData.h`, `tests/Spelling.cpp` of the Phonon SAPI voice (https://github.com/OnjLouis/phononSAPI, GPL-3.0-or-later, Andre Louis) |
| Smooth Say All: the quiet end of a single short word is trimmed | `smooth.rs` | Rust port of `src/BookmarkTail.h`, `tests/bookmark_tail.cpp` and `shortWord` in `src/engine.cpp` of the same project |
| A voice that is gone is replaced by the default voice | `phonon_logic.rs` (`pick_voice`) | Behaviour of the same project's removed-voice fallback |

Not ported, and why: the SAPI project's pause-length code (the add-on-derived code here already uses the same
constants), bookmarks and language tags (a SAPI feature: ScanMaster's protocol carries a voice id and plain text),
the output-device check (this program never opens an audio device; ScanMaster plays the audio), the UK-English
regional reading and English-number patches (they patch the Phonon library itself; this program uses the library
from the user's own add-on, which does not have them).

## State

Standalone crate (`cargo test --release`; the live test needs a folder with the add-on in its `import` folder:
`PHONON_DIR=... cargo test --release live -- --ignored --nocapture`). Status: private, no release published.
