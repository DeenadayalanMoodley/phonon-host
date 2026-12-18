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

## State

`snapshot-scanmaster-2.83.0/` is the code as it was in ScanMaster 2.83.0 (builds v5 of the program, MIT at that point).
It does not build on its own yet: it still uses ScanMaster's `scanmaster-core` helpers (engine options, pitch,
sha256, text splitting). Next: make it a standalone crate, then port the SAPI behaviours (output device check,
spelling prompts, Smooth Say All, fallback voices). Status: private, not released.
