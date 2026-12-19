//! One SHA-256 over the whole result: ids, settings and connected pairs, in a fixed order. The
//! genome itself cannot be saved yet, so this is what two runs are compared by.

use sha2::{Digest, Sha256};

/// Feeds values to a SHA-256 in a fixed form: text with its length, numbers little endian
pub struct ResultDigest(Sha256);

impl Default for ResultDigest {
    fn default() -> Self {
        Self::new()
    }
}

impl ResultDigest {
    pub fn new() -> Self {
        Self(Sha256::new())
    }

    pub fn text(&mut self, text: &str) {
        self.0.update((text.len() as u64).to_le_bytes());
        self.0.update(text.as_bytes());
    }

    pub fn number(&mut self, number: u64) {
        self.0.update(number.to_le_bytes());
    }

    pub fn float(&mut self, number: f32) {
        self.0.update(number.to_bits().to_le_bytes());
    }

    pub fn flag(&mut self, flag: bool) {
        self.0.update([u8::from(flag)]);
    }

    /// The digest as lowercase hex
    pub fn finish(self) -> String {
        self.0.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
    }
}
