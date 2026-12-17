//! Streaming authenticated encryption (`CHACHA20_POLY1305`) for sealed workspace bundles.
//!
//! Format (`OSWT` version 1):
//! - Header (25 bytes): `MAGIC ("OSWT")` | `VERSION (1)` | `salt (16)` | `chunk_size_be (u32)`
//! - Sequence of frames: `len_be (u32)` | `flags (u8: 0 = intermediate, 1 = final)` | `ciphertext || tag (len bytes)`
//!
//! Every frame is authenticated with an explicit chunk index, header bytes, and final flag as
//! AAD so reordering, truncation, header modification, wrong keys, and trailing bytes after the
//! final frame are all rejected.

use std::fmt;
use std::io::{self, Read, Write};

use opensecond_core::{RandomError, RandomSource};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// 4-byte stream magic header.
pub const STREAM_MAGIC: &[u8; 4] = b"OSWT";

/// Current wire encryption version.
pub const STREAM_VERSION: u8 = 1;

/// Fixed 25-byte stream header length.
pub const HEADER_LEN: usize = 25;

/// Default plaintext chunk size (64 KiB).
pub const DEFAULT_CHUNK_SIZE: usize = 64 * 1024;

/// Maximum accepted chunk size on decode (1 MiB).
pub const MAX_CHUNK_SIZE: usize = 1024 * 1024;

const SALT_LEN: usize = 16;
const TAG_LEN: usize = 16;
const FLAG_MORE: u8 = 0;
const FLAG_FINAL: u8 = 1;
const SUBKEY_DOMAIN: &[u8] = b"opensecond-oswt-subkey-v1\0";
const NONCE_DOMAIN: &[u8] = b"opensecond-oswt-nonce-v1\0";

/// Errors during sealed stream encryption or decryption.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CryptoError {
    /// Failed to obtain CSPRNG entropy for the per-stream salt.
    #[error("could not obtain stream randomness: {0}")]
    Random(#[from] RandomError),
    /// Invalid AEAD key material or framing error.
    #[error("sealed stream authentication or format error: {0}")]
    InvalidStream(String),
    /// Underlying I/O failure.
    #[error("stream I/O error: {0}")]
    Io(#[from] io::Error),
}

fn derive_stream_key(
    master_key: &[u8; 32],
    header: &[u8; HEADER_LEN],
) -> Result<LessSafeKey, CryptoError> {
    let mut hasher = Sha256::new();
    hasher.update(SUBKEY_DOMAIN);
    hasher.update(master_key);
    hasher.update(header);
    let subkey = Zeroizing::new(<[u8; 32]>::from(hasher.finalize()));
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, &*subkey)
        .map_err(|_| CryptoError::InvalidStream("invalid AEAD subkey".to_owned()))?;
    Ok(LessSafeKey::new(unbound))
}

fn chunk_nonce(salt: &[u8; SALT_LEN], index: u64, flag: u8) -> Nonce {
    let mut hasher = Sha256::new();
    hasher.update(NONCE_DOMAIN);
    hasher.update(salt);
    hasher.update(index.to_be_bytes());
    hasher.update([flag]);
    let digest: [u8; 32] = hasher.finalize().into();
    let mut nonce = [0_u8; NONCE_LEN];
    nonce.copy_from_slice(&digest[..NONCE_LEN]);
    Nonce::assume_unique_for_key(nonce)
}

fn chunk_aad(header: &[u8; HEADER_LEN], index: u64, flag: u8) -> [u8; HEADER_LEN + 9] {
    let mut aad = [0_u8; HEADER_LEN + 9];
    aad[..HEADER_LEN].copy_from_slice(header);
    aad[HEADER_LEN..HEADER_LEN + 8].copy_from_slice(&index.to_be_bytes());
    aad[HEADER_LEN + 8] = flag;
    aad
}

fn io_invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.to_owned())
}

pub(super) fn random_bytes<const N: usize>(
    random: &dyn RandomSource,
) -> Result<[u8; N], RandomError> {
    let mut buf = [0_u8; N];
    random.fill(&mut buf)?;
    Ok(buf)
}

/// Chunked AEAD writer wrapping any [`Write`] sink.
pub struct EncryptingWriter<W: Write> {
    inner: W,
    key: LessSafeKey,
    header: [u8; HEADER_LEN],
    salt: [u8; SALT_LEN],
    chunk_size: usize,
    buf: Vec<u8>,
    index: u64,
    finished: bool,
}

impl<W: Write> fmt::Debug for EncryptingWriter<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptingWriter")
            .field("chunk_size", &self.chunk_size)
            .field("index", &self.index)
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl<W: Write> EncryptingWriter<W> {
    /// Writes the 25-byte `OSWT` header and prepares a [`EncryptingWriter`] with
    /// [`DEFAULT_CHUNK_SIZE`].
    ///
    /// # Errors
    ///
    /// [`CryptoError`] on entropy or initial header write failure.
    pub fn new(
        mut inner: W,
        master_key: &[u8; 32],
        random: &dyn RandomSource,
    ) -> Result<Self, CryptoError> {
        let salt = random_bytes::<SALT_LEN>(random)?;
        let chunk_size = DEFAULT_CHUNK_SIZE;
        let chunk_size_u32 = u32::try_from(chunk_size)
            .map_err(|_| CryptoError::InvalidStream("chunk size overflow".to_owned()))?;
        let mut header = [0_u8; HEADER_LEN];
        header[..4].copy_from_slice(STREAM_MAGIC);
        header[4] = STREAM_VERSION;
        header[5..21].copy_from_slice(&salt);
        header[21..25].copy_from_slice(&chunk_size_u32.to_be_bytes());
        inner.write_all(&header)?;
        let key = derive_stream_key(master_key, &header)?;
        Ok(Self {
            inner,
            key,
            header,
            salt,
            chunk_size,
            buf: Vec::with_capacity(chunk_size),
            index: 0,
            finished: false,
        })
    }

    fn emit_chunk(&mut self, plaintext: &[u8], flag: u8) -> io::Result<()> {
        let mut in_out = Vec::with_capacity(plaintext.len() + CHACHA20_POLY1305.tag_len());
        in_out.extend_from_slice(plaintext);
        let nonce = chunk_nonce(&self.salt, self.index, flag);
        let aad = chunk_aad(&self.header, self.index, flag);
        self.key
            .seal_in_place_append_tag(nonce, Aad::from(&aad), &mut in_out)
            .map_err(|_| io::Error::other("AEAD encryption failed"))?;
        let frame_len = u32::try_from(in_out.len())
            .map_err(|_| io_invalid("encrypted chunk exceeds u32 length"))?;
        self.inner.write_all(&frame_len.to_be_bytes())?;
        self.inner.write_all(&[flag])?;
        self.inner.write_all(&in_out)?;
        self.index = self
            .index
            .checked_add(1)
            .ok_or_else(|| io_invalid("chunk counter overflow"))?;
        Ok(())
    }

    /// Emits the authenticated final frame and flushes the inner writer.
    ///
    /// # Errors
    ///
    /// [`CryptoError`] on encryption or write failure.
    pub fn finish(mut self) -> Result<W, CryptoError> {
        let trailing = std::mem::take(&mut self.buf);
        self.emit_chunk(&trailing, FLAG_FINAL)?;
        self.inner.flush()?;
        self.finished = true;
        Ok(self.inner)
    }
}

impl<W: Write> Write for EncryptingWriter<W> {
    fn write(&mut self, src: &[u8]) -> io::Result<usize> {
        if self.finished {
            return Err(io::Error::other("write after EncryptingWriter::finish"));
        }
        let mut remaining = src;
        while !remaining.is_empty() {
            if self.buf.len() == self.chunk_size {
                let full = std::mem::replace(&mut self.buf, Vec::with_capacity(self.chunk_size));
                self.emit_chunk(&full, FLAG_MORE)?;
            }
            let space = self.chunk_size - self.buf.len();
            let take = space.min(remaining.len());
            self.buf.extend_from_slice(&remaining[..take]);
            remaining = &remaining[take..];
        }
        Ok(src.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Chunked AEAD reader verifying every frame and exact stream termination.
pub struct DecryptingReader<R: Read> {
    inner: R,
    key: LessSafeKey,
    header: [u8; HEADER_LEN],
    salt: [u8; SALT_LEN],
    chunk_size: usize,
    plain_buf: Vec<u8>,
    plain_pos: usize,
    index: u64,
    eof_verified: bool,
}

impl<R: Read> fmt::Debug for DecryptingReader<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecryptingReader")
            .field("chunk_size", &self.chunk_size)
            .field("index", &self.index)
            .field("eof_verified", &self.eof_verified)
            .finish_non_exhaustive()
    }
}

impl<R: Read> DecryptingReader<R> {
    /// Reads and validates the 25-byte `OSWT` header and derives the stream subkey.
    ///
    /// # Errors
    ///
    /// [`CryptoError`] if the header is missing, malformed, or uses an unsupported version.
    pub fn new(mut inner: R, master_key: &[u8; 32]) -> Result<Self, CryptoError> {
        let mut header = [0_u8; HEADER_LEN];
        inner.read_exact(&mut header).map_err(|err| {
            CryptoError::InvalidStream(format!("failed reading stream header: {err}"))
        })?;
        if &header[..4] != STREAM_MAGIC {
            return Err(CryptoError::InvalidStream(
                "unexpected sealed stream magic header".to_owned(),
            ));
        }
        if header[4] != STREAM_VERSION {
            return Err(CryptoError::InvalidStream(format!(
                "unsupported sealed stream version {}",
                header[4]
            )));
        }
        let mut salt = [0_u8; SALT_LEN];
        salt.copy_from_slice(&header[5..21]);
        let mut cs_bytes = [0_u8; 4];
        cs_bytes.copy_from_slice(&header[21..25]);
        let chunk_size = usize::try_from(u32::from_be_bytes(cs_bytes))
            .map_err(|_| CryptoError::InvalidStream("invalid chunk size".to_owned()))?;
        if chunk_size == 0 || chunk_size > MAX_CHUNK_SIZE {
            return Err(CryptoError::InvalidStream(format!(
                "invalid stream chunk size {chunk_size}"
            )));
        }
        let key = derive_stream_key(master_key, &header)?;
        Ok(Self {
            inner,
            key,
            header,
            salt,
            chunk_size,
            plain_buf: Vec::new(),
            plain_pos: 0,
            index: 0,
            eof_verified: false,
        })
    }

    fn read_next_chunk(&mut self) -> io::Result<()> {
        if self.eof_verified {
            return Ok(());
        }
        let mut len_bytes = [0_u8; 4];
        match self.inner.read_exact(&mut len_bytes) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated sealed stream before final authenticated frame",
                ));
            }
            Err(err) => return Err(err),
        }
        let frame_len = usize::try_from(u32::from_be_bytes(len_bytes))
            .map_err(|_| io_invalid("frame length overflow"))?;
        if frame_len < TAG_LEN || frame_len > self.chunk_size + TAG_LEN {
            return Err(io_invalid("sealed chunk length out of bounds"));
        }
        let mut flag_byte = [0_u8; 1];
        self.inner.read_exact(&mut flag_byte)?;
        let flag = flag_byte[0];
        if flag != FLAG_MORE && flag != FLAG_FINAL {
            return Err(io_invalid("unknown sealed chunk flag"));
        }
        let mut cipher = vec![0_u8; frame_len];
        self.inner.read_exact(&mut cipher)?;

        let nonce = chunk_nonce(&self.salt, self.index, flag);
        let aad = chunk_aad(&self.header, self.index, flag);
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(&aad), &mut cipher)
            .map_err(|_| io_invalid("AEAD tag verification failed (wrong key or tampered data)"))?;
        let plain_len = plain.len();
        self.plain_buf.clear();
        self.plain_buf.extend_from_slice(plain);
        self.plain_pos = 0;
        self.index = self
            .index
            .checked_add(1)
            .ok_or_else(|| io_invalid("chunk counter overflow"))?;

        if flag == FLAG_FINAL {
            let mut trailing = [0_u8; 1];
            if self.inner.read(&mut trailing)? != 0 {
                return Err(io_invalid(
                    "unexpected trailing bytes after final sealed frame",
                ));
            }
            self.eof_verified = true;
        } else if plain_len != self.chunk_size {
            return Err(io_invalid("non-final sealed chunk has short length"));
        }
        Ok(())
    }

    /// Ensures the final authenticated frame and exact underlying EOF were reached.
    ///
    /// # Errors
    ///
    /// [`CryptoError`] if unconsumed ciphertext, missing final frame, or trailing bytes are found.
    pub fn verify_eof(mut self) -> Result<(), CryptoError> {
        while !self.eof_verified {
            self.read_next_chunk()?;
            if self.plain_pos < self.plain_buf.len() {
                return Err(CryptoError::InvalidStream(
                    "unexpected trailing plaintext after archive end".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for DecryptingReader<R> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        if dst.is_empty() {
            return Ok(0);
        }
        while self.plain_pos >= self.plain_buf.len() {
            if self.eof_verified {
                return Ok(0);
            }
            self.read_next_chunk()?;
        }
        let available = &self.plain_buf[self.plain_pos..];
        let take = available.len().min(dst.len());
        dst[..take].copy_from_slice(&available[..take]);
        self.plain_pos += take;
        Ok(take)
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::OsRandom;

    use super::*;

    fn seal(data: &[u8], key: &[u8; 32]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut writer = EncryptingWriter::new(&mut out, key, &OsRandom).unwrap();
        writer.write_all(data).unwrap();
        writer.finish().unwrap();
        out
    }

    fn open_all(ciphertext: &[u8], key: &[u8; 32]) -> Result<Vec<u8>, CryptoError> {
        let mut reader = DecryptingReader::new(ciphertext, key)?;
        let mut out = Vec::new();
        reader.read_to_end(&mut out)?;
        reader.verify_eof()?;
        Ok(out)
    }

    #[test]
    fn round_trips_empty_exact_boundary_and_multi_chunk_payloads() {
        let key = [0x42_u8; 32];
        for size in [0, 17, DEFAULT_CHUNK_SIZE, DEFAULT_CHUNK_SIZE * 3 + 519] {
            let plain: Vec<u8> = (0..size).map(|i| u8::try_from(i % 251).unwrap()).collect();
            let sealed = seal(&plain, &key);
            assert_eq!(open_all(&sealed, &key).unwrap(), plain, "size={size}");
        }
    }

    #[test]
    fn rejects_wrong_key_tampering_truncation_and_trailing_bytes() {
        let key = [0x11_u8; 32];
        let wrong_key = [0x12_u8; 32];
        let plain = vec![0x5a_u8; DEFAULT_CHUNK_SIZE + 256];
        let sealed = seal(&plain, &key);

        assert!(open_all(&sealed, &wrong_key).is_err());

        // Flip header byte (salt).
        let mut bad_header = sealed.clone();
        bad_header[8] ^= 0xff;
        assert!(open_all(&bad_header, &key).is_err());

        // Flip magic.
        let mut bad_magic = sealed.clone();
        bad_magic[0] = b'X';
        assert!(open_all(&bad_magic, &key).is_err());

        // Flip ciphertext byte.
        let mut bad_cipher = sealed.clone();
        bad_cipher[HEADER_LEN + 12] ^= 0x01;
        assert!(open_all(&bad_cipher, &key).is_err());

        // Truncate before end.
        let truncated = &sealed[..sealed.len() - 4];
        assert!(open_all(truncated, &key).is_err());

        // Append trailing byte after final frame.
        let mut trailing = sealed.clone();
        trailing.push(0x00);
        assert!(open_all(&trailing, &key).is_err());
    }
}
