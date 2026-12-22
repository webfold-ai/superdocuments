//! `X-Api-Key` authentication.
//!
//! Keys come from a file whose path is a setting (`api_keys_file`): one key per
//! line, blank lines and `#` comments ignored. A key is never logged and never
//! echoed in an error: handlers compare against this set and the refusal is a
//! fixed message.
//!
//! Resolution order for the file: `$SUPERDOCUMENTS_API_KEYS_FILE`, else the
//! `api_keys_file` setting, else none (no key is accepted). Anonymous access
//! exists only when `allow_anonymous = true`.

use std::path::Path;

/// The accepted API keys, compared in constant time per key.
#[derive(Clone, Default)]
pub struct ApiKeys {
    keys: Vec<String>,
}

impl ApiKeys {
    /// An empty set: no key is accepted.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Read the key file. A missing file is an error (an operator who named a
    /// file expects it to be read), and so is a file with no keys in it.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("api keys file {}: {error}", path.display()))?;
        let keys: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_string)
            .collect();
        if keys.is_empty() {
            return Err(format!("api keys file {} holds no keys", path.display()));
        }
        Ok(Self { keys })
    }

    /// Build a set from already-read keys (tests).
    pub fn from_keys(keys: impl IntoIterator<Item = String>) -> Self {
        Self {
            keys: keys.into_iter().collect(),
        }
    }

    /// How many keys are configured (never which).
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether no key is configured.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Whether `candidate` is one of the configured keys. Every configured key
    /// is compared (in full, byte by byte) so the time taken does not depend on
    /// where the candidate stops matching.
    pub fn accepts(&self, candidate: &str) -> bool {
        let candidate = candidate.as_bytes();
        let mut accepted = 0u8;
        for key in &self.keys {
            accepted |= constant_time_eq(key.as_bytes(), candidate);
        }
        accepted == 1
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> u8 {
    // A length mismatch is folded into the same accumulator, so the comparison
    // walks the shorter side either way and returns 1 only for an exact match.
    let mut diff: u8 = (a.len() != b.len()) as u8;
    for index in 0..a.len().min(b.len()) {
        diff |= a[index] ^ b[index];
    }
    (diff == 0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_configured_key_is_accepted_and_nothing_else_is() {
        let keys = ApiKeys::from_keys(["first-key".to_string(), "second-key".to_string()]);
        assert!(keys.accepts("first-key"));
        assert!(keys.accepts("second-key"));
        assert!(!keys.accepts("third-key"));
        assert!(!keys.accepts(""));
        assert!(!keys.accepts("first-ke"));
        assert_eq!(keys.len(), 2);
    }

    #[test]
    fn an_empty_set_accepts_nothing() {
        assert!(!ApiKeys::empty().accepts(""));
        assert!(!ApiKeys::empty().accepts("any"));
    }
}
