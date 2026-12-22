// SHA-256 of a file in pieces (voice models run to gigabytes).
// Originates from ScanMaster's scanmaster-core `update_trust::sha256_of_file` (MIT, Copyright (c) 2026
// Deenadayalan Moodley; see LICENSE-MIT-ScanMaster); used here under GPL-3.0-or-later.
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

/// Lower-case hex SHA-256 of a file on disk.
pub fn sha256_hex_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("could not open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| format!("could not read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
