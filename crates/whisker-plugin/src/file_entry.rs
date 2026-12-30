//! Contents of a generated file.

use serde::{Deserialize, Serialize};

/// A text file, or the bytes of a binary one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileEntry {
    /// The text. Empty for a binary file.
    pub contents: String,
    /// The bytes of a binary file as base64, so that they fit in JSON.
    #[serde(default)]
    pub contents_base64: Option<String>,
    /// POSIX mode bits, `0o644` by default.
    #[serde(default)]
    pub mode: Option<u32>,
}

impl FileEntry {
    /// A text file with the default mode.
    pub fn text(contents: impl Into<String>) -> Self {
        Self {
            contents: contents.into(),
            contents_base64: None,
            mode: None,
        }
    }

    /// A binary file with the default mode.
    pub fn binary(bytes: &[u8]) -> Self {
        Self {
            contents: String::new(),
            contents_base64: Some(base64_encode(bytes)),
            mode: None,
        }
    }

    /// The bytes to write to disk.
    pub fn to_bytes(&self) -> anyhow::Result<Vec<u8>> {
        match &self.contents_base64 {
            Some(b64) => base64_decode(b64),
            None => Ok(self.contents.clone().into_bytes()),
        }
    }
}

// Written by hand because every plugin would compile a base64 crate.
fn base64_encode(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((n >> 18) & 0x3f) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Inverse of [`base64_encode`]. Rejects invalid characters / length.
fn base64_decode(input: &str) -> anyhow::Result<Vec<u8>> {
    fn val(c: u8) -> anyhow::Result<u32> {
        Ok(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a' + 26) as u32,
            b'0'..=b'9' => (c - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            other => anyhow::bail!("invalid base64 character: {other:#x}"),
        })
    }
    let bytes = input.as_bytes();
    let trimmed = bytes.iter().take_while(|&&c| c != b'=').count();
    let padded = &bytes[..trimmed];
    if !bytes[trimmed..].iter().all(|&c| c == b'=') {
        anyhow::bail!("base64 padding `=` must only appear at the end");
    }
    let mut out = Vec::with_capacity(padded.len() / 4 * 3);
    for chunk in padded.chunks(4) {
        if chunk.len() == 1 {
            anyhow::bail!("invalid base64 length");
        }
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
