//! Streaming Aho–Corasick secret redactor (`SecretMasker`) for batch run logs.
//!
//! Replaces every registered secret (at least [`MIN_SECRET_BYTES`] bytes) with `[secret]` using
//! leftmost-longest matching in linear time without regular expressions. A chunked stream fed via
//! [`SecretMasker::feed`] and finalized via [`SecretMasker::finish`] produces the exact same bytes
//! as masking the entire log in one call.

use std::collections::{BTreeSet, VecDeque};

use sha2::{Digest as _, Sha256};

/// Minimum length in bytes for a value to be treated as a secret (shorter tokens collide with
/// ordinary text).
pub const MIN_SECRET_BYTES: usize = 8;

/// Whole-file secrets longer than this are indexed line-by-line only (e.g. long PEM chains).
pub const MAX_WHOLE_SECRET_BYTES: usize = 4 * 1024;

/// Maximum individual secret input size accepted (protects automaton memory from stray blobs).
pub const MAX_SECRET_INPUT_BYTES: usize = 64 * 1024;

/// Replacement placeholder emitted in place of masked secrets.
pub const REDACTION_TOKEN: &[u8] = b"[secret]";

/// Extracts indexable secret byte patterns from raw secret values (full text when `<= 4 KiB`, plus
/// every individual line of length `>= 8` bytes). Binary inputs (containing NUL bytes) and inputs
/// larger than [`MAX_SECRET_INPUT_BYTES`] are skipped.
#[must_use]
pub fn expand_secret_patterns(raw_values: &[String]) -> Vec<Vec<u8>> {
    let mut unique = BTreeSet::new();
    for raw in raw_values {
        let bytes = raw.as_bytes();
        if bytes.len() < MIN_SECRET_BYTES
            || bytes.len() > MAX_SECRET_INPUT_BYTES
            || bytes.contains(&0)
        {
            continue;
        }
        let trimmed = raw.trim_matches(['\r', '\n']);
        if trimmed.len() >= MIN_SECRET_BYTES && trimmed.len() <= MAX_WHOLE_SECRET_BYTES {
            unique.insert(trimmed.as_bytes().to_vec());
        }
        for line in raw.lines() {
            let line = line.trim_end_matches('\r');
            if line.len() >= MIN_SECRET_BYTES {
                unique.insert(line.as_bytes().to_vec());
            }
        }
    }
    unique.into_iter().collect()
}

/// Computes a deterministic keyed SHA-256 hex fingerprint over the active secret patterns so a
/// restarted runner can verify that a run's secret set did not change before re-reading raw output.
#[must_use]
pub fn secrets_fingerprint(key: &str, patterns: &[Vec<u8>]) -> String {
    let mut sorted: Vec<&[u8]> = patterns.iter().map(Vec::as_slice).collect();
    sorted.sort_unstable();
    sorted.dedup();
    let mut hasher = Sha256::new();
    hasher.update(b"opensecond-runner-secrets-v1\0");
    hasher.update(key.as_bytes());
    hasher.update(b"\0");
    for pat in sorted {
        let len = u64::try_from(pat.len()).unwrap_or(u64::MAX);
        hasher.update(len.to_be_bytes());
        hasher.update(pat);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        write!(&mut out, "{b:02x}").ok();
    }
    out
}

#[derive(Clone, Debug, Default)]
struct AcNode {
    /// Sorted `(byte, next_state)` transitions (compact, zero-unsafe, deterministic).
    edges: Vec<(u8, usize)>,
    fail: usize,
    /// Lengths of all patterns ending at this state (descending).
    matches: Vec<usize>,
}

impl AcNode {
    fn get_edge(&self, byte: u8) -> Option<usize> {
        self.edges
            .binary_search_by_key(&byte, |(b, _)| *b)
            .ok()
            .map(|idx| self.edges[idx].1)
    }

    fn insert_edge(&mut self, byte: u8, target: usize) {
        match self.edges.binary_search_by_key(&byte, |(b, _)| *b) {
            Ok(idx) => self.edges[idx].1 = target,
            Err(idx) => self.edges.insert(idx, (byte, target)),
        }
    }
}

/// Compiled Aho–Corasick automaton used to redact secrets in one pass.
#[derive(Clone, Debug)]
pub struct SecretAutomaton {
    nodes: Vec<AcNode>,
    max_pat_len: usize,
}

impl SecretAutomaton {
    /// Builds an automaton from raw secret strings (expanded via [`expand_secret_patterns`]).
    #[must_use]
    pub fn from_raw_secrets(raw_values: &[String]) -> Self {
        let patterns = expand_secret_patterns(raw_values);
        Self::from_patterns(&patterns)
    }

    /// Builds an automaton from already-expanded byte patterns.
    #[must_use]
    pub fn from_patterns(patterns: &[Vec<u8>]) -> Self {
        let mut nodes = vec![AcNode::default()];
        let mut max_pat_len = 0usize;

        for pat in patterns {
            if pat.is_empty() {
                continue;
            }
            max_pat_len = max_pat_len.max(pat.len());
            let mut state = 0usize;
            for &byte in pat {
                if let Some(next) = nodes[state].get_edge(byte) {
                    state = next;
                } else {
                    let next = nodes.len();
                    nodes.push(AcNode::default());
                    nodes[state].insert_edge(byte, next);
                    state = next;
                }
            }
            if !nodes[state].matches.contains(&pat.len()) {
                nodes[state].matches.push(pat.len());
            }
        }

        // BFS to build failure links and propagate output lengths.
        let mut queue = VecDeque::new();
        let root_edges: Vec<(u8, usize)> = nodes[0].edges.clone();
        for (_, child) in root_edges {
            nodes[child].fail = 0;
            queue.push_back(child);
        }

        while let Some(state) = queue.pop_front() {
            let edges = nodes[state].edges.clone();
            for (byte, child) in edges {
                let mut f = nodes[state].fail;
                while f != 0 && nodes[f].get_edge(byte).is_none() {
                    f = nodes[f].fail;
                }
                let fail_target = nodes[f].get_edge(byte).unwrap_or(0);
                nodes[child].fail = fail_target;
                let inherited = nodes[fail_target].matches.clone();
                for len in inherited {
                    if !nodes[child].matches.contains(&len) {
                        nodes[child].matches.push(len);
                    }
                }
                nodes[child].matches.sort_unstable_by(|a, b| b.cmp(a));
                queue.push_back(child);
            }
        }

        for node in &mut nodes {
            node.matches.sort_unstable_by(|a, b| b.cmp(a));
        }

        Self { nodes, max_pat_len }
    }

    /// Returns `true` if no secret patterns are loaded.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.max_pat_len == 0
    }

    /// Longest secret pattern length in bytes.
    #[must_use]
    pub const fn max_pattern_len(&self) -> usize {
        self.max_pat_len
    }

    fn step(&self, mut state: usize, byte: u8) -> usize {
        while state != 0 && self.nodes[state].get_edge(byte).is_none() {
            state = self.nodes[state].fail;
        }
        self.nodes[state].get_edge(byte).unwrap_or(0)
    }

    /// Finds all leftmost-longest non-overlapping matches `(start, end)` in `buf`.
    fn find_leftmost_longest(&self, buf: &[u8]) -> Vec<(usize, usize)> {
        if self.is_empty() || buf.is_empty() {
            return Vec::new();
        }
        // Record the longest match length starting at each index.
        let mut best_end_at: Vec<usize> = vec![0; buf.len()];
        let mut state = 0usize;
        for (i, &byte) in buf.iter().enumerate() {
            state = self.step(state, byte);
            let end = i + 1;
            for &pat_len in &self.nodes[state].matches {
                let start = end - pat_len;
                if end > best_end_at[start] {
                    best_end_at[start] = end;
                }
            }
        }

        let mut spans = Vec::new();
        let mut pos = 0usize;
        while pos < buf.len() {
            let end = best_end_at[pos];
            if end > pos {
                spans.push((pos, end));
                pos = end;
            } else {
                pos += 1;
            }
        }
        spans
    }

    /// Masks all secrets in `input` in one pass.
    #[must_use]
    pub fn mask_all(&self, input: &[u8]) -> Vec<u8> {
        let mut masker = SecretMasker::new(self.clone());
        let mut out = masker.feed(input);
        out.extend_from_slice(&masker.finish());
        out
    }
}

/// Stateful streaming masker that guarantees identical output regardless of how input is chunked.
#[derive(Clone, Debug)]
pub struct SecretMasker {
    automaton: SecretAutomaton,
    pending: Vec<u8>,
}

impl SecretMasker {
    /// Creates a new streaming masker over `automaton`.
    #[must_use]
    pub const fn new(automaton: SecretAutomaton) -> Self {
        Self {
            automaton,
            pending: Vec::new(),
        }
    }

    /// Feeds one chunk of raw bytes and returns the safely finalized, redacted prefix.
    ///
    /// At most `max_pattern_len - 1` trailing bytes are held back in `pending` so any secret
    /// straddling the chunk boundary (or growing into a longer secret) is masked identically to
    /// one-shot masking.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<u8> {
        if self.automaton.is_empty() {
            return chunk.to_vec();
        }
        if chunk.is_empty() {
            return Vec::new();
        }
        self.pending.extend_from_slice(chunk);

        let holdback = self.automaton.max_pattern_len().saturating_sub(1);
        if self.pending.len() <= holdback {
            return Vec::new();
        }

        // Safe emit horizon: any match starting at `start` can extend at most `max_pat_len` bytes,
        // so matches whose `end <= safe_limit` cannot be superseded by a longer match starting at
        // the same position, and plain bytes before `safe_limit` cannot start a match that ends
        // beyond `self.pending.len()`.
        let safe_limit = self.pending.len() - holdback;
        let spans = self.automaton.find_leftmost_longest(&self.pending);

        let mut out = Vec::with_capacity(safe_limit);
        let mut cursor = 0usize;

        for (start, end) in spans {
            if start >= safe_limit {
                break;
            }
            // If a longer pattern could still start at `start` and finish past `pending.len()`,
            // hold back from `start` until more bytes arrive (or `finish()`).
            if start + self.automaton.max_pattern_len() > self.pending.len() {
                if start > cursor {
                    out.extend_from_slice(&self.pending[cursor..start]);
                    cursor = start;
                }
                self.pending.drain(..cursor);
                return out;
            }
            if start > cursor {
                out.extend_from_slice(&self.pending[cursor..start]);
            }
            out.extend_from_slice(REDACTION_TOKEN);
            cursor = end;
        }

        if cursor < safe_limit {
            out.extend_from_slice(&self.pending[cursor..safe_limit]);
            cursor = safe_limit;
        }

        self.pending.drain(..cursor);
        out
    }

    /// Flushes all remaining buffered bytes at EOF.
    pub fn finish(&mut self) -> Vec<u8> {
        if self.pending.is_empty() {
            return Vec::new();
        }
        if self.automaton.is_empty() {
            return std::mem::take(&mut self.pending);
        }
        let buf = std::mem::take(&mut self.pending);
        let spans = self.automaton.find_leftmost_longest(&buf);
        let mut out = Vec::with_capacity(buf.len());
        let mut cursor = 0usize;
        for (start, end) in spans {
            if start > cursor {
                out.extend_from_slice(&buf[cursor..start]);
            }
            out.extend_from_slice(REDACTION_TOKEN);
            cursor = end;
        }
        if cursor < buf.len() {
            out.extend_from_slice(&buf[cursor..]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_matches_one_shot_across_every_chunk_size() {
        let secrets = vec![
            "SECRET_TOKEN_ALPHA".to_owned(),
            "SECRET_TOKEN_ALPHA_EXTENDED".to_owned(),
            "zzzzMIDDLE12".to_owned(),
            "MIDDLE12345678".to_owned(),
            "short7".to_owned(), // ignored (< 8 bytes)
        ];
        let automaton = SecretAutomaton::from_raw_secrets(&secrets);
        let input = "ok ✓ prefix SECRET_TOKEN_ALPHA_EXTENDED mid SECRET_TOKEN_ALPHA overlap zzzzMIDDLE12345678 short7 اختبار end".as_bytes();
        let expected = automaton.mask_all(input);

        let expected_str = String::from_utf8(expected.clone()).expect("valid utf8");
        assert_eq!(
            expected_str,
            "ok ✓ prefix [secret] mid [secret] overlap [secret]345678 short7 اختبار end"
        );

        for chunk_size in 1..=32 {
            let mut masker = SecretMasker::new(automaton.clone());
            let mut actual = Vec::new();
            for chunk in input.chunks(chunk_size) {
                actual.extend_from_slice(&masker.feed(chunk));
            }
            actual.extend_from_slice(&masker.finish());
            assert_eq!(
                actual,
                expected,
                "mismatch for chunk_size={chunk_size}: got {:?}",
                String::from_utf8_lossy(&actual)
            );
        }
    }

    #[test]
    fn large_40kb_secret_and_multiline_pem_mask_cleanly() {
        let huge = "A".repeat(40_000);
        let multiline = "MULTILINE_SECRET_HEADER\nLINE_SECRET_ONE_12345\nLINE_SECRET_TWO_67890\nMULTILINE_SECRET_FOOTER".to_owned();
        let automaton = SecretAutomaton::from_raw_secrets(&[huge.clone(), multiline]);

        let text = format!("before {huge} middle LINE_SECRET_TWO_67890 after");
        let masked = String::from_utf8(automaton.mask_all(text.as_bytes())).expect("utf8");
        assert_eq!(masked, "before [secret] middle [secret] after");
    }

    #[test]
    fn fingerprint_changes_when_secret_changes_and_is_order_independent() {
        let p1 = expand_secret_patterns(&["secret_alpha_1".to_owned(), "secret_beta_2".to_owned()]);
        let p2 = expand_secret_patterns(&["secret_beta_2".to_owned(), "secret_alpha_1".to_owned()]);
        let p3 =
            expand_secret_patterns(&["secret_alpha_1".to_owned(), "secret_gamma_3".to_owned()]);

        assert_eq!(
            secrets_fingerprint("tok", &p1),
            secrets_fingerprint("tok", &p2)
        );
        assert_ne!(
            secrets_fingerprint("tok", &p1),
            secrets_fingerprint("tok", &p3)
        );
    }
}
