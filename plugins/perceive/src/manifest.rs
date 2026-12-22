//! Decoupled model manifest, `calibration.json` loader, and streaming `SHA-256` GGUF
//! artifact verifier (`ADR 0042` Phase 2d).
//!
//! Model weights are **never** bundled in this crate or repository. Instead, operators point
//! `opensecond-plugin-perceive` at an external `perceive-1.7b` `v2` GGUF artifact, its
//! accompanying `manifest.json` and/or `calibration.json`, or a Hosted Perceive endpoint.

use std::path::{Path, PathBuf};

use opensecond_perceive::{ConfidenceFeature, ConformalThresholds, PlattCalibrator};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use thiserror::Error;
use tokio::io::AsyncReadExt as _;

/// Recommended Hugging Face / registry model identifier for local constrained perception.
pub const RECOMMENDED_MODEL_ID: &str = "perceive-1.7b";

/// Recommended model family release version matching `v2` calibrated artifacts.
pub const RECOMMENDED_MODEL_VERSION: &str = "v2";

/// Recommended GGUF quantizations supported by `perceive-1.7b` `v2`.
pub const RECOMMENDED_QUANTIZATIONS: &[&str] = &["Q4_K_M", "Q8_0"];

/// Conventional filename for calibrated threshold / Platt artifacts alongside a GGUF file.
pub const DEFAULT_CALIBRATION_FILENAME: &str = "calibration.json";

/// Conventional filename for model artifact manifests alongside a GGUF file.
pub const DEFAULT_MANIFEST_FILENAME: &str = "manifest.json";

const SHA256_STREAM_CHUNK_BYTES: usize = 64 * 1024;

const fn default_l2_reg() -> f64 {
    1e-3
}

/// Errors produced when loading or verifying external Perceive manifests, `calibration.json`,
/// or GGUF files.
#[derive(Debug, Error)]
pub enum ManifestError {
    /// Reading a manifest, calibration file, or GGUF artifact from disk failed.
    #[error("failed reading perception artifact at '{path}': {source}")]
    Io {
        /// Path that could not be opened or read.
        path: PathBuf,
        /// Underlying OS I/O error.
        #[source]
        source: std::io::Error,
    },
    /// Parsing JSON for a manifest or `calibration.json` failed.
    #[error("failed parsing perception JSON{}: {source}", path.as_ref().map_or_else(String::new, |p| format!(" at '{}'", p.display())))]
    Parse {
        /// Optional path associated with the JSON payload.
        path: Option<PathBuf>,
        /// Underlying JSON syntax or schema error.
        #[source]
        source: serde_json::Error,
    },
    /// Manifest or calibration fields failed structural or mathematical validation.
    #[error("invalid perception artifact configuration: {0}")]
    Invalid(String),
    /// Streaming `SHA-256` verification of a local GGUF file failed to match the expected digest.
    #[error("SHA-256 mismatch for '{}': expected {expected}, actual {actual}", path.display())]
    ChecksumMismatch {
        /// Path to the verified GGUF file.
        path: PathBuf,
        /// Expected lowercase 64-character hex digest.
        expected: String,
        /// Actual computed lowercase 64-character hex digest.
        actual: String,
    },
}

/// Returns `true` when `hex` is a 64-character hexadecimal `SHA-256` digest.
#[must_use]
pub fn is_valid_sha256_hex(hex: &str) -> bool {
    let trimmed = hex.trim();
    trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Normalizes and validates a 64-character hexadecimal `SHA-256` digest string.
///
/// # Errors
///
/// Returns [`ManifestError::Invalid`] if `hex` is not a valid 64-hex-digit `SHA-256` digest.
pub fn normalize_sha256_hex(hex: &str) -> Result<String, ManifestError> {
    let trimmed = hex.trim();
    if !is_valid_sha256_hex(trimmed) {
        return Err(ManifestError::Invalid(format!(
            "expected 64-char hex SHA-256 digest, got '{trimmed}'"
        )));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// One GGUF artifact entry declared inside a [`ModelManifest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelArtifactEntry {
    /// GGUF filename (for example `"perceive-1.7b-v2-q4_k_m.gguf"`).
    pub filename: String,
    /// Optional quantization tag (for example `"Q4_K_M"` or `"Q8_0"`).
    #[serde(default)]
    pub quantization: Option<String>,
    /// Expected 64-character hex `SHA-256` checksum of the GGUF file.
    pub sha256: String,
    /// Optional expected file size in bytes.
    #[serde(default)]
    pub size_bytes: Option<u64>,
    /// Optional relative path to an artifact-specific `calibration.json`.
    #[serde(default)]
    pub calibration_file: Option<String>,
}

/// Decoupled model artifact manifest describing external `perceive-1.7b` `v2` weights
/// without bundling any binary weights in the repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelManifest {
    /// Optional manifest schema version.
    #[serde(default)]
    pub schema_version: Option<u32>,
    /// Model identifier (`"perceive-1.7b"`).
    pub model_id: String,
    /// Model release version (`"v2"`).
    pub model_version: String,
    /// Declared GGUF artifact entries and `SHA-256` digests.
    #[serde(default, alias = "files")]
    pub artifacts: Vec<ModelArtifactEntry>,
}

impl ModelManifest {
    /// Parses and validates a [`ModelManifest`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Parse`] on malformed JSON or [`ManifestError::Invalid`] if
    /// identifiers, checksums, or artifact entries are invalid.
    pub fn from_json_str(raw: &str) -> Result<Self, ManifestError> {
        let parsed: Self = serde_json::from_str(raw)
            .map_err(|source| ManifestError::Parse { path: None, source })?;
        parsed.validate()?;
        Ok(parsed)
    }

    /// Reads, parses, and validates a [`ModelManifest`] JSON file asynchronously, returning its
    /// lowercase `SHA-256` digest alongside the parsed manifest.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Io`], [`ManifestError::Parse`], or [`ManifestError::Invalid`].
    pub async fn from_file_with_sha256(path: &Path) -> Result<(Self, String), ManifestError> {
        let (parsed, digest) = read_json_with_sha256::<Self>(path).await?;
        parsed.validate()?;
        Ok((parsed, digest))
    }

    /// Reads, parses, and validates a [`ModelManifest`] JSON file asynchronously.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Io`], [`ManifestError::Parse`], or [`ManifestError::Invalid`].
    pub async fn from_file(path: &Path) -> Result<Self, ManifestError> {
        Self::from_file_with_sha256(path)
            .await
            .map(|(parsed, _)| parsed)
    }

    /// Validates manifest fields and `SHA-256` formats.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Invalid`] if `model_id`, `model_version`, or any artifact entry
    /// is empty or carries a malformed `SHA-256` digest.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.model_id.trim().is_empty() {
            return Err(ManifestError::Invalid(
                "manifest model_id must not be empty".to_owned(),
            ));
        }
        if self.model_version.trim().is_empty() {
            return Err(ManifestError::Invalid(
                "manifest model_version must not be empty".to_owned(),
            ));
        }
        if self.artifacts.is_empty() {
            return Err(ManifestError::Invalid(
                "manifest must declare at least one GGUF artifact".to_owned(),
            ));
        }
        for artifact in &self.artifacts {
            if artifact.filename.trim().is_empty() {
                return Err(ManifestError::Invalid(
                    "manifest artifact filename must not be empty".to_owned(),
                ));
            }
            let _ = normalize_sha256_hex(&artifact.sha256)?;
        }
        Ok(())
    }

    /// Looks up an artifact entry matching `model_path` by exact string or file basename.
    #[must_use]
    pub fn find_artifact(&self, model_path: &Path) -> Option<&ModelArtifactEntry> {
        let full = model_path.to_string_lossy();
        let basename = model_path.file_name().and_then(|s| s.to_str());
        self.artifacts.iter().find(|entry| {
            entry.filename == full.as_ref() || basename.is_some_and(|name| entry.filename == name)
        })
    }
}

/// Logistic Platt calibration parameters `P(y = 1 | s) = sigmoid(slope * s + intercept)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlattParams {
    /// Logistic slope (`a`).
    #[serde(alias = "a")]
    pub slope: f64,
    /// Logistic intercept / bias (`b`).
    #[serde(alias = "b")]
    pub intercept: f64,
    /// L2 regularization penalty applied during online SGD updates.
    #[serde(default = "default_l2_reg")]
    pub l2_reg: f64,
}

impl Default for PlattParams {
    fn default() -> Self {
        let base = PlattCalibrator::default();
        Self {
            slope: base.slope,
            intercept: base.intercept,
            l2_reg: base.l2_reg,
        }
    }
}

/// External `calibration.json` artifact defining `tau_low`, `tau_high`, Platt parameters,
/// confidence feature selection, and optional bound GGUF `SHA-256` digest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalibrationArtifact {
    /// Optional schema version (`1` or `2`).
    #[serde(default)]
    pub schema_version: Option<u32>,
    /// Target model identifier (for example `"perceive-1.7b"`).
    #[serde(default)]
    pub model_id: Option<String>,
    /// Target model release version (for example `"v2"`).
    #[serde(default)]
    pub model_version: Option<String>,
    /// Optional quantization tag (for example `"Q4_K_M"` or `"Q8_0"`).
    #[serde(default)]
    pub quantization: Option<String>,
    /// Optional expected `SHA-256` digest of the calibrated GGUF artifact.
    #[serde(default, alias = "artifact_sha256")]
    pub gguf_sha256: Option<String>,
    /// Optional decision-token confidence feature name.
    #[serde(default)]
    pub confidence_feature: Option<ConfidenceFeature>,
    /// Lower split-conformal / Bayes risk cutoff separating `Abstain` from `Escalate`.
    pub tau_low: f64,
    /// Upper split-conformal / Bayes risk cutoff separating `Escalate` from `AcceptLocal`.
    pub tau_high: f64,
    /// Target miscoverage risk level `alpha` in `(0, 1)`.
    #[serde(default)]
    pub target_risk_alpha: Option<f64>,
    /// Held-out calibration sample count used to estimate thresholds.
    #[serde(default)]
    pub calibration_n: Option<usize>,
    /// Nested Platt scaling parameters (`{ "slope": ..., "intercept": ... }`).
    #[serde(default)]
    pub platt: Option<PlattParams>,
    /// Optional flat Platt slope fallback (`platt_slope` or `slope`).
    #[serde(default, alias = "slope")]
    pub platt_slope: Option<f64>,
    /// Optional flat Platt intercept fallback (`platt_intercept` or `intercept`).
    #[serde(default, alias = "intercept")]
    pub platt_intercept: Option<f64>,
    /// Optional minimum `mutation_gate_margin` safety floor.
    #[serde(default)]
    pub min_mutation_margin: Option<f64>,
}

impl CalibrationArtifact {
    /// Parses and validates a [`CalibrationArtifact`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Parse`] on malformed JSON or [`ManifestError::Invalid`] if
    /// thresholds, risk alpha, checksum, or Platt parameters are invalid.
    pub fn from_json_str(raw: &str) -> Result<Self, ManifestError> {
        let parsed: Self = serde_json::from_str(raw)
            .map_err(|source| ManifestError::Parse { path: None, source })?;
        parsed.validate()?;
        Ok(parsed)
    }

    /// Reads, parses, and validates a `calibration.json` file asynchronously, returning its
    /// lowercase `SHA-256` digest alongside the parsed artifact.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Io`], [`ManifestError::Parse`], or [`ManifestError::Invalid`].
    pub async fn from_file_with_sha256(path: &Path) -> Result<(Self, String), ManifestError> {
        let (parsed, digest) = read_json_with_sha256::<Self>(path).await?;
        parsed.validate()?;
        Ok((parsed, digest))
    }

    /// Reads, parses, and validates a `calibration.json` file asynchronously.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Io`], [`ManifestError::Parse`], or [`ManifestError::Invalid`].
    pub async fn from_file(path: &Path) -> Result<Self, ManifestError> {
        Self::from_file_with_sha256(path)
            .await
            .map(|(parsed, _)| parsed)
    }

    /// Validates finite bounds, threshold ordering (`0 <= tau_low < tau_high <= 1`),
    /// optional `SHA-256` format, and Platt parameter validity.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Invalid`] when any threshold or calibration parameter violates
    /// mathematical invariants.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if !self.tau_low.is_finite()
            || !self.tau_high.is_finite()
            || self.tau_low < 0.0
            || self.tau_high > 1.0
            || self.tau_low >= self.tau_high
        {
            return Err(ManifestError::Invalid(format!(
                "calibration thresholds must satisfy 0.0 <= tau_low < tau_high <= 1.0 (got tau_low={}, tau_high={})",
                self.tau_low, self.tau_high
            )));
        }
        if let Some(alpha) = self.target_risk_alpha
            && (!alpha.is_finite() || alpha <= 0.0 || alpha >= 1.0)
        {
            return Err(ManifestError::Invalid(format!(
                "target_risk_alpha must lie strictly inside (0, 1), got {alpha}"
            )));
        }
        if let Some(margin) = self.min_mutation_margin
            && (!margin.is_finite() || margin < 0.0)
        {
            return Err(ManifestError::Invalid(format!(
                "min_mutation_margin must be finite and non-negative, got {margin}"
            )));
        }
        if let Some(digest) = &self.gguf_sha256 {
            let _ = normalize_sha256_hex(digest)?;
        }
        let _ = self.to_platt_calibrator()?;
        Ok(())
    }

    /// Resolves the active [`PlattParams`] from nested `platt` or flat fallback fields.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Invalid`] if only one half of a flat `(platt_slope, platt_intercept)`
    /// pair is supplied or if parameters are non-finite.
    pub fn resolved_platt(&self) -> Result<PlattParams, ManifestError> {
        if let Some(platt) = self.platt {
            return Ok(platt);
        }
        match (self.platt_slope, self.platt_intercept) {
            (Some(slope), Some(intercept)) => Ok(PlattParams {
                slope,
                intercept,
                l2_reg: default_l2_reg(),
            }),
            (None, None) => Ok(PlattParams::default()),
            _ => Err(ManifestError::Invalid(
                "platt_slope and platt_intercept must both be provided when nested platt is absent"
                    .to_owned(),
            )),
        }
    }

    /// Converts loaded Platt parameters into a [`opensecond_perceive::PlattCalibrator`].
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Invalid`] if parameters fail `PlattCalibrator::new` validation.
    pub fn to_platt_calibrator(&self) -> Result<PlattCalibrator, ManifestError> {
        let params = self.resolved_platt()?;
        PlattCalibrator::new(params.slope, params.intercept, params.l2_reg)
            .map_err(|err| ManifestError::Invalid(err.to_string()))
    }

    /// Converts loaded `tau_low` / `tau_high` values into [`opensecond_perceive::ConformalThresholds`].
    ///
    /// Note: sets `calibration_n` to at least `1` so `opensecond_perceive::decide_cascade` honors
    /// the loaded conformal cutoffs immediately.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError::Invalid`] if validation fails.
    pub fn to_conformal_thresholds(&self) -> Result<ConformalThresholds, ManifestError> {
        self.validate()?;
        Ok(ConformalThresholds {
            tau_low: self.tau_low,
            tau_high: self.tau_high,
            target_risk_alpha: self.target_risk_alpha.unwrap_or(0.10),
            calibration_n: self.calibration_n.unwrap_or(1).max(1),
        })
    }
}

/// Result of checking or hashing an external GGUF artifact on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactVerification {
    /// Configured model file path, if any.
    #[serde(default)]
    pub path: Option<String>,
    /// Expected lowercase 64-character `SHA-256` digest resolved from config/manifest/calibration.
    #[serde(default)]
    pub expected_sha256: Option<String>,
    /// Actual lowercase 64-character `SHA-256` digest computed via streaming read.
    #[serde(default)]
    pub actual_sha256: Option<String>,
    /// Observed file size in bytes.
    #[serde(default)]
    pub size_bytes: Option<u64>,
    /// `true` only when an expected `SHA-256` digest was present and matched `actual_sha256`.
    pub verified: bool,
}

/// Combined manifest, calibration, and streaming `SHA-256` verification outcome.
#[derive(Clone, Debug, Default)]
pub struct LoadedPerceiveArtifacts {
    /// Loaded external `manifest.json`, if present.
    pub manifest: Option<ModelManifest>,
    /// Path from which `manifest` was loaded, if any.
    pub manifest_path: Option<PathBuf>,
    /// Lowercase `SHA-256` digest of the loaded `manifest.json`, if present.
    pub manifest_sha256: Option<String>,
    /// Loaded external `calibration.json`, if present.
    pub calibration: Option<CalibrationArtifact>,
    /// Path from which `calibration` was loaded, if any.
    pub calibration_path: Option<PathBuf>,
    /// Lowercase `SHA-256` digest of the loaded `calibration.json`, if present.
    pub calibration_sha256: Option<String>,
    /// Local GGUF verification result.
    pub verification: ArtifactVerification,
}

/// Computes the lowercase 64-character `SHA-256` digest of `bytes`.
#[must_use]
pub fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    encode_lower_hex(&hasher.finalize())
}

async fn read_json_with_sha256<T: serde::de::DeserializeOwned>(
    path: &Path,
) -> Result<(T, String), ManifestError> {
    let raw = tokio::fs::read(path)
        .await
        .map_err(|source| ManifestError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    let digest = sha256_bytes_hex(&raw);
    let parsed: T = serde_json::from_slice(&raw).map_err(|source| ManifestError::Parse {
        path: Some(path.to_path_buf()),
        source,
    })?;
    Ok((parsed, digest))
}

/// Streams `path` in 64 KiB chunks to compute its `SHA-256` digest without loading weights into RAM.
///
/// When `expected_sha256` is `Some`, fails with [`ManifestError::ChecksumMismatch`] if the
/// computed digest differs.
///
/// # Errors
///
/// Returns [`ManifestError::Io`], [`ManifestError::Invalid`] (bad expected hex format), or
/// [`ManifestError::ChecksumMismatch`].
pub async fn verify_file_sha256(
    path: &Path,
    expected_sha256: Option<&str>,
) -> Result<ArtifactVerification, ManifestError> {
    let expected = expected_sha256.map(normalize_sha256_hex).transpose()?;

    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|source| ManifestError::Io {
            path: path.to_path_buf(),
            source,
        })?;

    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; SHA256_STREAM_CHUNK_BYTES];
    let mut size_bytes = 0_u64;

    loop {
        let read_len = file
            .read(&mut buf)
            .await
            .map_err(|source| ManifestError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        if read_len == 0 {
            break;
        }
        hasher.update(&buf[..read_len]);
        size_bytes = size_bytes.saturating_add(u64::try_from(read_len).unwrap_or(u64::MAX));
    }

    let digest = hasher.finalize();
    let actual = encode_lower_hex(&digest);

    if let Some(ref exp) = expected
        && exp != &actual
    {
        return Err(ManifestError::ChecksumMismatch {
            path: path.to_path_buf(),
            expected: exp.clone(),
            actual,
        });
    }

    let verified = expected.is_some();
    Ok(ArtifactVerification {
        path: Some(path.display().to_string()),
        expected_sha256: expected,
        actual_sha256: Some(actual),
        size_bytes: Some(size_bytes),
        verified,
    })
}

/// Loads configured or sibling `manifest.json` and `calibration.json` artifacts and verifies
/// `model_path` against the resolved `SHA-256` digest when `model_path` is provided.
///
/// # Errors
///
/// Returns [`ManifestError`] when a configured artifact file is missing/malformed or when `SHA-256`
/// verification fails.
pub async fn load_and_verify_artifacts(
    model_path: Option<&Path>,
    expected_sha256: Option<&str>,
    manifest_path: Option<&Path>,
    calibration_path: Option<&Path>,
) -> Result<LoadedPerceiveArtifacts, ManifestError> {
    let manifest_file = match manifest_path {
        Some(p) => Some(p.to_path_buf()),
        None => model_path
            .and_then(Path::parent)
            .map(|dir| dir.join(DEFAULT_MANIFEST_FILENAME))
            .filter(|candidate| candidate.is_file()),
    };

    let (manifest, manifest_sha256) = match manifest_file.as_deref() {
        Some(path) => {
            let (parsed, digest) = ModelManifest::from_file_with_sha256(path).await?;
            (Some(parsed), Some(digest))
        }
        None => (None, None),
    };

    let matched_entry = match (manifest.as_ref(), model_path) {
        (Some(m), Some(p)) => m.find_artifact(p),
        _ => None,
    };

    let resolved_cal_path = match calibration_path {
        Some(p) => Some(p.to_path_buf()),
        None => matched_entry
            .and_then(|entry| entry.calibration_file.as_deref())
            .and_then(|rel| {
                manifest_file
                    .as_deref()
                    .and_then(Path::parent)
                    .map(|dir| dir.join(rel))
            })
            .or_else(|| {
                model_path
                    .and_then(Path::parent)
                    .map(|dir| dir.join(DEFAULT_CALIBRATION_FILENAME))
                    .filter(|candidate| candidate.is_file())
            }),
    };

    let (calibration, calibration_sha256) = match resolved_cal_path.as_deref() {
        Some(path) => {
            let (parsed, digest) = CalibrationArtifact::from_file_with_sha256(path).await?;
            (Some(parsed), Some(digest))
        }
        None => (None, None),
    };

    let manifest_sha = matched_entry.map(|entry| entry.sha256.as_str());
    let calibration_sha = calibration
        .as_ref()
        .and_then(|cal| cal.gguf_sha256.as_deref());

    if let (Some(m_sha), Some(c_sha)) = (manifest_sha, calibration_sha)
        && normalize_sha256_hex(m_sha)? != normalize_sha256_hex(c_sha)?
    {
        return Err(ManifestError::Invalid(
            "manifest artifact sha256 disagrees with calibration.json gguf_sha256".to_owned(),
        ));
    }

    let resolved_expected_sha = expected_sha256.or(manifest_sha).or(calibration_sha);

    let verification = if let Some(path) = model_path {
        let ver = verify_file_sha256(path, resolved_expected_sha).await?;
        if let Some(entry) = matched_entry
            && let (Some(expected_size), Some(actual_size)) = (entry.size_bytes, ver.size_bytes)
            && expected_size != actual_size
        {
            return Err(ManifestError::Invalid(format!(
                "GGUF size mismatch for '{}': manifest expects {expected_size} bytes, got {actual_size} bytes",
                path.display()
            )));
        }
        ver
    } else {
        ArtifactVerification {
            path: None,
            expected_sha256: resolved_expected_sha
                .map(normalize_sha256_hex)
                .transpose()?,
            actual_sha256: None,
            size_bytes: None,
            verified: false,
        }
    };

    Ok(LoadedPerceiveArtifacts {
        manifest,
        manifest_path: manifest_file,
        manifest_sha256,
        calibration,
        calibration_path: resolved_cal_path,
        calibration_sha256,
        verification,
    })
}

fn encode_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_digest(byte: u8) -> String {
        let mut h = Sha256::new();
        h.update([byte; 16]);
        encode_lower_hex(&h.finalize())
    }

    #[test]
    fn parses_calibration_nested_and_flat_platt_formats() {
        let nested = r#"{
            "schema_version": 2,
            "model_id": "perceive-1.7b",
            "model_version": "v2",
            "quantization": "Q4_K_M",
            "tau_low": 0.34,
            "tau_high": 0.87,
            "target_risk_alpha": 0.08,
            "calibration_n": 240,
            "confidence_feature": "decision_composite",
            "platt": { "slope": 5.4, "intercept": -2.6, "l2_reg": 0.002 },
            "min_mutation_margin": 0.82
        }"#;
        let cal = CalibrationArtifact::from_json_str(nested).expect("nested calibration");
        let platt = cal.to_platt_calibrator().expect("platt");
        assert!((platt.slope - 5.4).abs() < 1e-9);
        assert!((platt.intercept + 2.6).abs() < 1e-9);
        let thresholds = cal.to_conformal_thresholds().expect("thresholds");
        assert!((thresholds.tau_low - 0.34).abs() < 1e-9);
        assert!((thresholds.tau_high - 0.87).abs() < 1e-9);
        assert_eq!(thresholds.calibration_n, 240);

        let flat = r#"{
            "tau_low": 0.38,
            "tau_high": 0.84,
            "platt_slope": 4.9,
            "platt_intercept": -2.3
        }"#;
        let cal2 = CalibrationArtifact::from_json_str(flat).expect("flat calibration");
        let p2 = cal2.to_platt_calibrator().expect("flat platt");
        assert!((p2.slope - 4.9).abs() < 1e-9);
        assert!((p2.intercept + 2.3).abs() < 1e-9);
        assert_eq!(cal2.to_conformal_thresholds().unwrap().calibration_n, 1);
    }

    #[test]
    fn rejects_invalid_calibration_cutoffs_and_non_finite_platt() {
        let inverted = r#"{ "tau_low": 0.90, "tau_high": 0.50 }"#;
        assert!(CalibrationArtifact::from_json_str(inverted).is_err());

        let half_platt = r#"{ "tau_low": 0.35, "tau_high": 0.85, "platt_slope": 4.0 }"#;
        assert!(CalibrationArtifact::from_json_str(half_platt).is_err());
    }

    #[tokio::test]
    async fn loads_manifest_calibration_and_verifies_sha256_streaming() {
        let dir = tempfile::tempdir().unwrap();
        let gguf_path = dir.path().join("perceive-1.7b-v2-q4_k_m.gguf");
        let payload = b"GGUF-synthetic-test-weights-not-real";
        tokio::fs::write(&gguf_path, payload).await.unwrap();

        let mut h = Sha256::new();
        h.update(payload);
        let expected_hex = encode_lower_hex(&h.finalize());

        let manifest_path = dir.path().join("manifest.json");
        let manifest_json = serde_json::json!({
            "schema_version": 2,
            "model_id": RECOMMENDED_MODEL_ID,
            "model_version": RECOMMENDED_MODEL_VERSION,
            "artifacts": [{
                "filename": "perceive-1.7b-v2-q4_k_m.gguf",
                "quantization": "Q4_K_M",
                "sha256": expected_hex,
                "size_bytes": payload.len(),
                "calibration_file": "calibration.json"
            }]
        });
        tokio::fs::write(&manifest_path, serde_json::to_vec(&manifest_json).unwrap())
            .await
            .unwrap();

        let cal_path = dir.path().join("calibration.json");
        let cal_json = serde_json::json!({
            "schema_version": 2,
            "model_id": RECOMMENDED_MODEL_ID,
            "model_version": RECOMMENDED_MODEL_VERSION,
            "gguf_sha256": expected_hex,
            "tau_low": 0.36,
            "tau_high": 0.88,
            "platt": { "slope": 5.2, "intercept": -2.4 }
        });
        tokio::fs::write(&cal_path, serde_json::to_vec(&cal_json).unwrap())
            .await
            .unwrap();

        let loaded = load_and_verify_artifacts(Some(&gguf_path), None, None, None)
            .await
            .expect("verified artifacts");
        assert!(loaded.verification.verified);
        assert_eq!(
            loaded.verification.actual_sha256.as_deref(),
            Some(expected_hex.as_str())
        );
        assert_eq!(
            loaded.manifest_path.as_deref(),
            Some(manifest_path.as_path())
        );
        assert_eq!(
            loaded.manifest_sha256.as_deref(),
            Some(sha256_bytes_hex(&tokio::fs::read(&manifest_path).await.unwrap()).as_str())
        );
        let initial_cal_sha = sha256_bytes_hex(&tokio::fs::read(&cal_path).await.unwrap());
        assert_eq!(
            loaded.calibration_sha256.as_deref(),
            Some(initial_cal_sha.as_str())
        );
        assert_eq!(loaded.calibration.as_ref().unwrap().tau_high, 0.88);

        let updated_cal = serde_json::json!({
            "schema_version": 2,
            "model_id": RECOMMENDED_MODEL_ID,
            "model_version": RECOMMENDED_MODEL_VERSION,
            "gguf_sha256": expected_hex,
            "tau_low": 0.40,
            "tau_high": 0.90,
            "platt": { "slope": 5.8, "intercept": -2.7 }
        });
        tokio::fs::write(&cal_path, serde_json::to_vec(&updated_cal).unwrap())
            .await
            .unwrap();
        let reloaded = load_and_verify_artifacts(Some(&gguf_path), None, None, None)
            .await
            .expect("reloaded artifacts");
        assert_ne!(reloaded.calibration_sha256, loaded.calibration_sha256);
        assert_eq!(
            reloaded.calibration_sha256.as_deref(),
            Some(sha256_bytes_hex(&tokio::fs::read(&cal_path).await.unwrap()).as_str())
        );

        let wrong_hex = sample_digest(9);
        let err = load_and_verify_artifacts(Some(&gguf_path), Some(&wrong_hex), None, None)
            .await
            .expect_err("checksum mismatch must fail");
        assert!(matches!(err, ManifestError::ChecksumMismatch { .. }));
    }
}
