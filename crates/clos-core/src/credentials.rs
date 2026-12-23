//! Keys that the operator gives to CLOS for the time it runs.

use alloc::vec::Vec;
use core::fmt;

use crate::grants::Credential;

/// Most bytes that a file with a key can have.
pub const MAX_LENGTH: usize = 1024;

/// A key. It is overwritten when it is no longer needed and never shown, not even
/// in debug output.
pub struct Secret(Vec<u8>);

impl Secret {
    /// Accepts the content of a file with a key, with or without a final newline.
    pub fn from_file(mut content: Vec<u8>) -> Option<Self> {
        let trimmed = content.trim_ascii();
        // Anything else would let a file add headers to a request.
        let is_valid = !trimmed.is_empty()
            && content.len() <= MAX_LENGTH
            && trimmed.iter().all(u8::is_ascii_graphic);
        let secret = is_valid.then(|| Self(trimmed.to_vec()));
        content.fill(0);
        secret
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.fill(0);
        // Keeps the compiler from removing a write that nothing reads.
        core::hint::black_box(&self.0);
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

#[derive(Debug, Default)]
pub struct Credentials(Vec<(Credential, Secret)>);

impl Credentials {
    pub fn add(&mut self, which: Credential, secret: Secret) {
        self.0.retain(|(other, _)| *other != which);
        self.0.push((which, secret));
    }

    pub fn get(&self, which: Credential) -> Option<&Secret> {
        self.0
            .iter()
            .find_map(|(other, secret)| (*other == which).then_some(secret))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_trimmed_and_checked() {
        let read =
            |text: &str| Secret::from_file(text.into()).map(|secret| secret.as_bytes().to_vec());
        assert_eq!(read("  key-123\r\n").unwrap(), b"key-123");
        let long = "x".repeat(MAX_LENGTH + 1);
        for text in [
            "",
            " \n",
            "a b",
            "a\nX-Header: b",
            "clave\u{f1}",
            long.as_str(),
        ] {
            assert_eq!(read(text), None);
        }
    }

    #[test]
    fn keys_do_not_show_up_in_debug_output() {
        let mut keys = Credentials::default();
        keys.add(
            Credential::Anthropic,
            Secret::from_file(b"very-secret".into()).unwrap(),
        );
        assert!(!format!("{keys:?}").contains("very"));
        assert!(keys.get(Credential::OpenAi).is_none());
        assert_eq!(
            keys.get(Credential::Anthropic).unwrap().as_bytes(),
            b"very-secret"
        );
    }
}
