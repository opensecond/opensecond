//! The encrypted flight-1 payload of a `Noise_IK` (version 2) handshake:
//! `client_time_ms (u64be) || hello_len (u16be) || hello || early_len (u16be) || early_data`.

use opensecond_identity::UnixMillis;

use crate::device::EARLY_DATA;
use crate::hello::{Hello, HelloError};

/// The fixed header bytes of [`IkClientPayload`]: timestamp + two `u16` lengths.
const HEADER_LEN: usize = 8 + 2 + 2;

/// The plaintext carried in flight 1 of `Noise_IK`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IkClientPayload {
    /// The client's timestamp in Unix milliseconds, checked against the replay window.
    pub client_time: UnixMillis,
    /// The device's identity key and signed static-key statement.
    pub hello: Hello,
    /// Optional 0-RTT early-data bytes (up to [`EARLY_DATA`]).
    pub early_data: Vec<u8>,
}

/// Errors decoding or encoding an [`IkClientPayload`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum IkPayloadError {
    /// The payload was truncated or carried trailing bytes.
    #[error("a Noise_IK client payload has the wrong length")]
    Length,
    /// `early_data` exceeded [`EARLY_DATA`].
    #[error("Noise_IK early data exceeds the 8,192-byte limit")]
    EarlyDataTooLarge,
    /// `client_time` is outside the representable [`UnixMillis`] range.
    #[error("a Noise_IK client timestamp is out of range")]
    Timestamp,
    /// The embedded [`Hello`] failed to parse.
    #[error(transparent)]
    Hello(#[from] HelloError),
}

impl IkClientPayload {
    /// Encodes the payload in big-endian canonical wire format.
    ///
    /// # Errors
    ///
    /// [`IkPayloadError::EarlyDataTooLarge`] if `early_data.len() > EARLY_DATA`, or
    /// [`IkPayloadError::Length`] if the encoded hello does not fit in a `u16`.
    pub fn encode(&self) -> Result<Vec<u8>, IkPayloadError> {
        if self.early_data.len() > EARLY_DATA {
            return Err(IkPayloadError::EarlyDataTooLarge);
        }
        let hello = self.hello.encode();
        let hello_len = u16::try_from(hello.len()).map_err(|_| IkPayloadError::Length)?;
        let early_len = u16::try_from(self.early_data.len()).map_err(|_| IkPayloadError::Length)?;
        let mut out = Vec::with_capacity(HEADER_LEN + hello.len() + self.early_data.len());
        out.extend_from_slice(&self.client_time.get().to_be_bytes());
        out.extend_from_slice(&hello_len.to_be_bytes());
        out.extend_from_slice(&hello);
        out.extend_from_slice(&early_len.to_be_bytes());
        out.extend_from_slice(&self.early_data);
        Ok(out)
    }

    /// Parses a canonical [`IkClientPayload`], rejecting trailing bytes and oversized early data.
    ///
    /// # Errors
    ///
    /// [`IkPayloadError`] when malformed or exceeding [`EARLY_DATA`].
    pub fn parse(bytes: &[u8]) -> Result<Self, IkPayloadError> {
        let (ts_bytes, rest) = bytes
            .split_first_chunk::<8>()
            .ok_or(IkPayloadError::Length)?;
        let (hello_len_bytes, rest) = rest
            .split_first_chunk::<2>()
            .ok_or(IkPayloadError::Length)?;
        let hello_len = usize::from(u16::from_be_bytes(*hello_len_bytes));
        let (hello_bytes, rest) = rest
            .split_at_checked(hello_len)
            .ok_or(IkPayloadError::Length)?;
        let (early_len_bytes, rest) = rest
            .split_first_chunk::<2>()
            .ok_or(IkPayloadError::Length)?;
        let early_len = usize::from(u16::from_be_bytes(*early_len_bytes));
        if early_len > EARLY_DATA {
            return Err(IkPayloadError::EarlyDataTooLarge);
        }
        if rest.len() != early_len {
            return Err(IkPayloadError::Length);
        }
        let client_time = UnixMillis::new(u64::from_be_bytes(*ts_bytes))
            .map_err(|_| IkPayloadError::Timestamp)?;
        let hello = Hello::parse(hello_bytes)?;
        Ok(Self {
            client_time,
            hello,
            early_data: rest.to_vec(),
        })
    }
}
