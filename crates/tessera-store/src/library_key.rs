//! The library key, and the recovery words that are it.
//!
//! The whole database — every caption, every place, every name, every
//! share — and every file the library makes are encrypted under one key:
//! 256 random bits, shown to the owner once as 24 words to write down
//! (BIP 39's English list, the last word carrying a checksum, so a word
//! misheard or mistyped is caught rather than tried).
//!
//! The words *are* the key, and the key never changes. So the words open
//! this library on this computer when its keychain has lost the key, on
//! another computer it was moved to, and in every backup of it ever made,
//! from any day. The keychain only saves the owner typing them.
//!
//! Face templates are sealed again inside it, under the face key, which has
//! no words: turning faces off destroys that key, so even a backup opened
//! with the words gives up no template made before.

use bip39::{Language, Mnemonic};
use zeroize::Zeroizing;

use tessera_core::sealed::FileKey;
use tessera_core::{Error, Result};

/// Words in a library's recovery words.
pub const WORDS: usize = 24;

/// What every key made from the library key is made for, so none can stand
/// in for another.
const DATABASE: &str = "tessera library database key v1";
const FILES: &str = "tessera library file key v1";

/// The library key: 256 bits, wiped from memory when dropped, never
/// printed except as the owner's recovery words.
#[derive(Clone)]
pub struct LibrarySecret(Zeroizing<[u8; 32]>);

impl LibrarySecret {
    /// A new key from the operating system's random source.
    pub fn generate() -> Result<Self> {
        let mut key = Zeroizing::new([0u8; 32]);
        getrandom::fill(key.as_mut())
            .map_err(|e| Error::InvalidData(format!("no randomness for a library key: {e}")))?;
        Ok(LibrarySecret(key))
    }

    /// A key as [`LibrarySecret::to_hex`] wrote it.
    pub fn from_hex(hex: &str) -> Result<Self> {
        let hex = hex.trim();
        let bad = || Error::InvalidData("a library key is 64 hex digits".into());
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let mut key = Zeroizing::new([0u8; 32]);
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
        }
        Ok(LibrarySecret(key))
    }

    /// The key as hex, for the keychain to keep. Wiped when dropped.
    pub fn to_hex(&self) -> Zeroizing<String> {
        let mut out = Zeroizing::new(String::with_capacity(64));
        for b in self.0.iter() {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    /// The recovery words, space-separated.
    pub fn words(&self) -> Zeroizing<String> {
        let mnemonic = Mnemonic::from_entropy_in(Language::English, self.0.as_ref())
            .expect("32 bytes make 24 words");
        Zeroizing::new(mnemonic.to_string())
    }

    /// The key the words say, as someone typed them: split by spaces,
    /// commas, numbers or anything else, any case, each word whole or its
    /// first four letters or more where only one word starts so.
    pub fn from_words(text: &str) -> Result<Self> {
        let list = Language::English.word_list();
        let mut words = Vec::with_capacity(WORDS);
        for w in text
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|w| !w.is_empty())
        {
            let w = w.to_ascii_lowercase();
            let word = if let Some(i) = Language::English.find_word(&w) {
                list[i as usize]
            } else {
                match (w.len() >= 4, Language::English.words_by_prefix(&w)) {
                    (true, [one]) => one,
                    _ => {
                        return Err(Error::InvalidData(format!(
                            "“{w}” is not one of the recovery words"
                        )))
                    }
                }
            };
            words.push(word);
        }
        if words.len() != WORDS {
            return Err(Error::InvalidData(format!(
                "the recovery words are {WORDS} words; that was {}",
                words.len()
            )));
        }
        let mnemonic = Mnemonic::parse_in_normalized(Language::English, &words.join(" "))
            .map_err(|_| {
                Error::InvalidData(
                    "those words do not add up — one is wrong, or two are swapped".into(),
                )
            })?;
        let entropy = Zeroizing::new(mnemonic.to_entropy());
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(&entropy);
        Ok(LibrarySecret(key))
    }

    /// The database's key, as SQLCipher takes a raw one: `x'…'`.
    pub(crate) fn database_key(&self) -> Zeroizing<String> {
        let key = Zeroizing::new(blake3::derive_key(DATABASE, self.0.as_ref()));
        let mut out = Zeroizing::new(String::with_capacity(67));
        out.push_str("x'");
        for b in key.iter() {
            out.push_str(&format!("{b:02x}"));
        }
        out.push('\'');
        out
    }

    /// The key the library's own files are sealed under.
    pub fn file_key(&self) -> FileKey {
        FileKey::from_bytes(blake3::derive_key(FILES, self.0.as_ref()))
    }
}

impl std::fmt::Debug for LibrarySecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LibrarySecret(…)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_are_the_key_however_they_are_typed() {
        let key = LibrarySecret::generate().unwrap();
        let words = key.words();
        assert_eq!(words.split(' ').count(), WORDS);
        let back = LibrarySecret::from_words(&words).unwrap();
        assert_eq!(back.to_hex().as_str(), key.to_hex().as_str());
        // Numbered, upper case, four letters each.
        let typed: Vec<String> = words
            .split(' ')
            .enumerate()
            .map(|(i, w)| format!("{}. {}", i + 1, w[..w.len().min(4)].to_uppercase()))
            .collect();
        let back = LibrarySecret::from_words(&typed.join("\n")).unwrap();
        assert_eq!(back.to_hex().as_str(), key.to_hex().as_str());
        assert_eq!(back.database_key().as_str(), key.database_key().as_str());

        // A word short, a word not on the list.
        let list: Vec<&str> = words.split(' ').collect();
        assert!(LibrarySecret::from_words(&list[1..].join(" ")).is_err());
        assert!(LibrarySecret::from_words(&format!("{} qwertyuiop", list[1..].join(" "))).is_err());
    }

    #[test]
    fn two_words_swapped_are_caught() {
        // A fixed key, so the checksum's verdict is the same every run.
        let key = LibrarySecret::from_hex(&"3c".repeat(32)).unwrap();
        let words = key.words();
        let mut list: Vec<&str> = words.split(' ').collect();
        let other = list.iter().position(|w| *w != list[0]).unwrap();
        list.swap(0, other);
        assert!(LibrarySecret::from_words(&list.join(" ")).is_err());
    }
}
