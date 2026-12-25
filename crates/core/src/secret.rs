//! Secret string wrapper that redacts on Debug/Display and zeroizes memory on drop.

use std::fmt;
use std::sync::atomic::{compiler_fence, Ordering};

use crate::redact::REDACTED;

/// A string holding a credential (e.g. an OpenRouter management key or scoped run key).
/// Never formats its value in `Debug` or `Display`, and wipes its backing buffer on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose_secret(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        // SAFETY: zeroing valid UTF-8 bytes to 0x00 keeps the Vec<u8> valid UTF-8,
        // and write_volatile + SeqCst fence prevents the compiler from eliding the wipe.
        unsafe {
            let bytes = self.0.as_bytes_mut();
            for b in bytes.iter_mut() {
                std::ptr::write_volatile(b, 0);
            }
        }
        compiler_fence(Ordering::SeqCst);
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_string_redacts_debug_and_display() {
        let s = SecretString::new("sk-or-v1-super-secret-value-123456");
        assert_eq!(format!("{s:?}"), REDACTED);
        assert_eq!(format!("{s}"), REDACTED);
        assert!(!format!("{s:?}").contains("sk-or-v1"));
        assert_eq!(s.expose_secret(), "sk-or-v1-super-secret-value-123456");
    }
}
