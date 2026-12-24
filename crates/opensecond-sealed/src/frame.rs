//! Frames: a `u16` length, then that many bytes (`docs/sealed.md`, "Frames"), and the buffer a
//! side reads its byte stream into.

use std::ops::RangeInclusive;

/// A handshake message's frame length for `Noise_XX` (version 1).
pub const HANDSHAKE_FRAME: RangeInclusive<usize> = 32..=4096;
/// A `Noise_IK` (version 2) flight-1 frame length: carries Noise overhead, timestamp, hello,
/// and up to 8,192 bytes of early data.
pub const IK_HANDSHAKE_FRAME: RangeInclusive<usize> = 96..=12_288;
/// A record's frame length: a plaintext of 3 to 16,384 bytes, and the 16-byte tag.
pub const RECORD_FRAME: RangeInclusive<usize> = 19..=16_400;

/// A frame length outside its range: the reader stops at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a frame of {0} bytes is out of range")]
pub struct FrameError(pub usize);

/// Appends `body` to `out` as one frame. Every caller frames a body its own limits bound, far
/// below a `u16`'s length.
pub(crate) fn push_frame(body: &[u8], out: &mut Vec<u8>) {
    debug_assert!(
        u16::try_from(body.len()).is_ok(),
        "a frame's body fits its length"
    );
    let length = u16::try_from(body.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(body);
}

/// The bytes a side has read and not yet used, in order. Message boundaries mean nothing: the
/// reader concatenates whatever arrives.
#[derive(Debug, Default)]
pub(crate) struct Inbox {
    bytes: Vec<u8>,
    start: usize,
}

impl Inbox {
    /// Adds bytes that arrived.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        if self.start > 0 && self.start == self.bytes.len() {
            self.bytes.clear();
            self.start = 0;
        } else if self.start > 64 * 1024 {
            self.bytes.drain(..self.start);
            self.start = 0;
        }
        self.bytes.extend_from_slice(bytes);
    }

    /// The bytes not yet used.
    pub(crate) fn unread(&self) -> &[u8] {
        &self.bytes[self.start..]
    }

    /// Whether every byte has been used.
    pub(crate) fn is_empty(&self) -> bool {
        self.unread().is_empty()
    }

    /// The next `n` bytes, once they have all arrived.
    pub(crate) fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.unread().len() < n {
            return None;
        }
        let at = self.start;
        self.start += n;
        Some(&self.bytes[at..at + n])
    }

    /// Looks at the next `n` bytes without using them.
    pub(crate) fn peek(&self, n: usize) -> Option<&[u8]> {
        self.unread().get(..n)
    }

    /// The next frame's body, once it has all arrived, checking its length against `range` as
    /// soon as the length is known.
    pub(crate) fn frame(
        &mut self,
        range: &RangeInclusive<usize>,
    ) -> Result<Option<Vec<u8>>, FrameError> {
        let Some(head) = self.peek(2) else {
            return Ok(None);
        };
        let length = usize::from(u16::from_be_bytes([head[0], head[1]]));
        if !range.contains(&length) {
            return Err(FrameError(length));
        }
        if self.unread().len() < 2 + length {
            return Ok(None);
        }
        self.start += 2;
        Ok(self.take(length).map(<[u8]>::to_vec))
    }

    /// Drops every byte not yet used.
    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        self.start = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_arrive_in_pieces_and_are_checked_early() {
        let mut inbox = Inbox::default();
        let mut framed = Vec::new();
        push_frame(&[7; 40], &mut framed);
        inbox.push(&framed[..1]);
        assert_eq!(inbox.frame(&HANDSHAKE_FRAME), Ok(None));
        inbox.push(&framed[1..10]);
        assert_eq!(inbox.frame(&HANDSHAKE_FRAME), Ok(None));
        inbox.push(&framed[10..]);
        assert_eq!(inbox.frame(&HANDSHAKE_FRAME), Ok(Some(vec![7; 40])));
        assert!(inbox.is_empty());
        inbox.push(&[0x10, 0x01]);
        assert_eq!(inbox.frame(&HANDSHAKE_FRAME), Err(FrameError(4097)));
        let mut short = Inbox::default();
        short.push(&[0, 18]);
        assert_eq!(short.frame(&RECORD_FRAME), Err(FrameError(18)));
    }
}
