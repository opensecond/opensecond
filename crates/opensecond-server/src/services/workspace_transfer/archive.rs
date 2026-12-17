//! Consistent sealed workspace archive creation, staged verification, atomic swap, and
//! LIFO rollback on failure.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use jiff::Timestamp;
use opensecond_api::workspace::{FORMAT_VERSION, WorkspaceManifest, WorkspaceManifestEntry};
use opensecond_core::RandomSource;
use opensecond_core::workspace_transfer::{hex_lower, manifest_digest};
use opensecond_identity::MachineId;
use sha2::{Digest, Sha256};

use crate::services::backup::{DATA_ENTRIES, DATABASE_MEMBER};
use crate::services::transfer::MACHINE_KEY;

use super::crypto::{CryptoError, DecryptingReader, EncryptingWriter, random_bytes};

const MANIFEST_ENTRY: &str = "manifest.json";
const IDENTITY_KEY_ENTRY: &str = "identity/machine.key";
const IDENTITY_ENVELOPE_ENTRY: &str = "identity/envelope.json";
const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;
const MAX_RESTORE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_TAR_TRAILING_BYTES: u64 = 1024 * 1024;
const DARK_DB_NAME: &str = "dark.db";

/// Live host directories and files bundled/restored by workspace transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspacePaths {
    /// Path to `opensecond.db`.
    pub db_file: PathBuf,
    /// Data directory containing `opensecond.db` and `DATA_ENTRIES` (`uploads`, `files`, ...).
    pub data_dir: PathBuf,
    /// Directory containing sealed secrets (`connections-vault-key`, push/messaging secrets).
    pub secrets_dir: PathBuf,
    /// Path to `machine.key`.
    pub machine_key_path: PathBuf,
}

impl WorkspacePaths {
    /// Derives [`WorkspacePaths`] from the database file path, secrets directory, and optional
    /// explicit machine key override.
    #[must_use]
    pub fn from_locations(
        db_file: PathBuf,
        secrets_dir: PathBuf,
        machine_key_path: Option<PathBuf>,
    ) -> Self {
        let data_dir = db_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let machine_key_path = machine_key_path.unwrap_or_else(|| data_dir.join(MACHINE_KEY));
        Self {
            db_file,
            data_dir,
            secrets_dir,
            machine_key_path,
        }
    }
}

/// Optional continuity metadata bundled when `include_machine_key` is requested.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityEnvelope {
    /// Machine id of the exported primary.
    pub machine_id: String,
    /// Base32-encoded Ed25519 public key of the exported primary.
    pub public_key: String,
}

/// Errors while creating, verifying, swapping, or rolling back a workspace archive.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ArchiveError {
    /// Cryptographic stream validation failure (wrong key, tampering, truncation).
    #[error("sealed bundle decryption failed: {0}")]
    Crypto(#[from] CryptoError),
    /// Archive structure, manifest digest, path safety, or SQLite integrity failed verification.
    #[error("invalid workspace archive: {0}")]
    Corrupt(String),
    /// Database snapshot or verification error.
    #[error("workspace database error: {0}")]
    Database(String),
    /// Filesystem I/O error during packaging, staging, or swap.
    #[error("workspace filesystem error: {0}")]
    Io(#[from] io::Error),
}

struct PendingEntry {
    archive_path: String,
    source_path: Option<PathBuf>,
    inline_bytes: Option<Vec<u8>>,
}

struct HashingReader<R: Read> {
    inner: R,
    hasher: Sha256,
    read_bytes: u64,
}

impl<R: Read> HashingReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            read_bytes: 0,
        }
    }

    fn finish(self) -> (u64, String) {
        let digest: [u8; 32] = self.hasher.finalize().into();
        (self.read_bytes, hex_lower(&digest))
    }
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(dst)?;
        if n > 0 {
            self.hasher.update(&dst[..n]);
            self.read_bytes = self.read_bytes.saturating_add(n as u64);
        }
        Ok(n)
    }
}

fn is_excluded_file_name(name: &str) -> bool {
    name == DARK_DB_NAME || name.starts_with(&format!("{DARK_DB_NAME}-"))
}

fn collect_tree(
    disk_dir: &Path,
    archive_prefix: &str,
    out: &mut Vec<PendingEntry>,
) -> Result<(), ArchiveError> {
    let meta = match fs::symlink_metadata(disk_dir) {
        Ok(m) => m,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    if !meta.file_type().is_dir() {
        return Ok(());
    }
    let mut children: Vec<PathBuf> = fs::read_dir(disk_dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    children.sort();
    for child in children {
        let Some(name_os) = child.file_name() else {
            continue;
        };
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if is_excluded_file_name(name) || name.starts_with(".opensecond-") {
            continue;
        }
        let child_meta = fs::symlink_metadata(&child)?;
        if child_meta.file_type().is_symlink() {
            continue;
        }
        let next_prefix = format!("{archive_prefix}/{name}");
        if child_meta.file_type().is_dir() {
            collect_tree(&child, &next_prefix, out)?;
        } else if child_meta.file_type().is_file() {
            out.push(PendingEntry {
                archive_path: next_prefix,
                source_path: Some(child),
                inline_bytes: None,
            });
        }
    }
    Ok(())
}

/// Parameters for [`write_sealed_archive`].
#[derive(Debug)]
pub struct SealedArchiveSpec<'a> {
    /// Host workspace directories and files.
    pub paths: &'a WorkspacePaths,
    /// Consistent SQLite snapshot file created via `VACUUM INTO`.
    pub staged_db: &'a Path,
    /// Ephemeral 256-bit AEAD master key for encrypting the stream.
    pub master_key: &'a [u8; 32],
    /// CSPRNG source for the stream header salt.
    pub random: &'a dyn RandomSource,
    /// Bundle creation timestamp stored in `manifest.json`.
    pub created_at: Timestamp,
    /// Optional server identity continuity envelope.
    pub identity_envelope: Option<&'a IdentityEnvelope>,
    /// Whether `machine.key` should be bundled into `identity/`.
    pub include_machine_key: bool,
}

/// Packages `staged_db`, `DATA_ENTRIES`, `secrets_dir`, optional `machine.key` continuity
/// material, and a verified `manifest.json` into an encrypted gzipped tar stream written to
/// `writer`.
///
/// # Errors
///
/// [`ArchiveError`] if reading inputs or encrypting/writing the archive fails.
pub fn write_sealed_archive<W: io::Write>(
    writer: W,
    spec: &SealedArchiveSpec<'_>,
) -> Result<WorkspaceManifest, ArchiveError> {
    let mut pending = vec![PendingEntry {
        archive_path: DATABASE_MEMBER.to_owned(),
        source_path: Some(spec.staged_db.to_path_buf()),
        inline_bytes: None,
    }];

    for dir_name in DATA_ENTRIES {
        collect_tree(
            &spec.paths.data_dir.join(dir_name),
            &format!("data/{dir_name}"),
            &mut pending,
        )?;
    }
    collect_tree(&spec.paths.secrets_dir, "secrets", &mut pending)?;

    let mut bundled_machine_key = false;
    if spec.include_machine_key
        && fs::symlink_metadata(&spec.paths.machine_key_path)
            .is_ok_and(|meta| meta.file_type().is_file())
    {
        bundled_machine_key = true;
        pending.push(PendingEntry {
            archive_path: IDENTITY_KEY_ENTRY.to_owned(),
            source_path: Some(spec.paths.machine_key_path.clone()),
            inline_bytes: None,
        });
        if let Some(envelope) = spec.identity_envelope {
            let encoded = serde_json::to_vec(envelope)
                .map_err(|err| ArchiveError::Corrupt(err.to_string()))?;
            pending.push(PendingEntry {
                archive_path: IDENTITY_ENVELOPE_ENTRY.to_owned(),
                source_path: None,
                inline_bytes: Some(encoded),
            });
        }
    }

    pending.sort_by(|a, b| a.archive_path.cmp(&b.archive_path));

    let enc = EncryptingWriter::new(writer, spec.master_key, spec.random)?;
    let gz = GzEncoder::new(enc, Compression::default());
    let mut tar_builder = tar::Builder::new(gz);

    let mut manifest_entries = Vec::with_capacity(pending.len());
    let mut total_bytes = 0_u64;

    for item in pending {
        let entry = append_item(&mut tar_builder, &item)?;
        total_bytes = total_bytes.saturating_add(entry.size);
        manifest_entries.push(entry);
    }

    let digest_inputs: Vec<(&str, u64, &str)> = manifest_entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry.size, entry.sha256.as_str()))
        .collect();
    let sha256 = manifest_digest(&digest_inputs);
    let manifest = WorkspaceManifest {
        format_version: FORMAT_VERSION,
        created_at: spec.created_at.to_string(),
        source_machine_id: spec.identity_envelope.map(|env| env.machine_id.clone()),
        includes_machine_key: bundled_machine_key,
        entries: manifest_entries,
        total_bytes,
        sha256,
    };

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|err| ArchiveError::Corrupt(err.to_string()))?;
    let mut header = tar::Header::new_gnu();
    header.set_size(manifest_bytes.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    tar_builder.append_data(&mut header, MANIFEST_ENTRY, manifest_bytes.as_slice())?;

    tar_builder.finish()?;
    let gz = tar_builder.into_inner()?;
    let enc = gz.finish()?;
    let mut out = enc.finish()?;
    out.flush()?;
    Ok(manifest)
}

fn append_item<W: io::Write>(
    builder: &mut tar::Builder<W>,
    item: &PendingEntry,
) -> Result<WorkspaceManifestEntry, ArchiveError> {
    let (size, sha256) = if let Some(bytes) = &item.inline_bytes {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o600);
        header.set_cksum();
        let mut reader = HashingReader::new(bytes.as_slice());
        builder.append_data(&mut header, &item.archive_path, &mut reader)?;
        reader.finish()
    } else if let Some(path) = &item.source_path {
        let file = File::open(path)?;
        let expected_len = file.metadata()?.len();
        let mut header = tar::Header::new_gnu();
        header.set_size(expected_len);
        let mode = if item.archive_path.starts_with("secrets/")
            || item.archive_path == IDENTITY_KEY_ENTRY
        {
            0o600
        } else {
            0o644
        };
        header.set_mode(mode);
        header.set_cksum();
        let mut reader = HashingReader::new(file);
        builder.append_data(&mut header, &item.archive_path, &mut reader)?;
        let (written_len, digest) = reader.finish();
        if written_len != expected_len {
            return Err(ArchiveError::Corrupt(format!(
                "concurrent modification while archiving {}",
                item.archive_path
            )));
        }
        (written_len, digest)
    } else {
        return Err(ArchiveError::Corrupt("missing entry source".to_owned()));
    };
    Ok(WorkspaceManifestEntry {
        path: item.archive_path.clone(),
        size,
        sha256,
    })
}

/// Verified, extracted workspace payload ready for atomic live swap.
#[derive(Debug)]
pub struct StagedRestore {
    staging_dir: PathBuf,
    /// Verified manifest from the bundle.
    pub manifest: WorkspaceManifest,
    /// Whether `identity/machine.key` is present inside `staging_dir`.
    pub has_machine_key: bool,
    /// Optional parsed continuity envelope.
    pub identity_envelope: Option<IdentityEnvelope>,
}

impl Drop for StagedRestore {
    fn drop(&mut self) {
        ignore_dir_cleanup(&self.staging_dir);
    }
}

/// Validates and normalizes an archive-relative POSIX path, rejecting traversal or unknown prefixes.
fn validate_archive_path(raw: &str) -> Result<String, ArchiveError> {
    if raw.is_empty() || raw.contains(['\\', '\0']) || raw.starts_with('/') {
        return Err(ArchiveError::Corrupt(format!(
            "disallowed archive path: {raw}"
        )));
    }
    let normalized = raw.trim_start_matches("./");
    if normalized.is_empty() {
        return Err(ArchiveError::Corrupt("empty archive path".to_owned()));
    }
    let path = Path::new(normalized);
    let mut clean_parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let s = part
                    .to_str()
                    .ok_or_else(|| ArchiveError::Corrupt("non-UTF-8 archive path".to_owned()))?;
                if is_excluded_file_name(s) {
                    return Err(ArchiveError::Corrupt(format!(
                        "excluded database member present: {normalized}"
                    )));
                }
                clean_parts.push(s);
            }
            _ => {
                return Err(ArchiveError::Corrupt(format!(
                    "unsafe path component in {normalized}"
                )));
            }
        }
    }
    let joined = clean_parts.join("/");
    let allowed = joined == DATABASE_MEMBER
        || joined == MANIFEST_ENTRY
        || joined == IDENTITY_KEY_ENTRY
        || joined == IDENTITY_ENVELOPE_ENTRY
        || (joined.starts_with("secrets/") && clean_parts.len() >= 2)
        || (joined.starts_with("data/")
            && clean_parts.len() >= 3
            && DATA_ENTRIES.contains(&clean_parts[1]));
    if !allowed {
        return Err(ArchiveError::Corrupt(format!(
            "unexpected archive prefix: {joined}"
        )));
    }
    Ok(joined)
}

fn copy_verified<R: Read, W: io::Write>(
    mut reader: R,
    mut writer: W,
    total_written: &mut u64,
) -> Result<(u64, String), ArchiveError> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 32 * 1024];
    let mut entry_len = 0_u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|err| ArchiveError::Corrupt(err.to_string()))?;
        if n == 0 {
            break;
        }
        *total_written = total_written
            .checked_add(n as u64)
            .filter(|&sum| sum <= MAX_RESTORE_BYTES)
            .ok_or_else(|| {
                ArchiveError::Corrupt("archive exceeds maximum allowed size".to_owned())
            })?;
        writer.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        entry_len = entry_len.saturating_add(n as u64);
    }
    writer.flush()?;
    let digest: [u8; 32] = hasher.finalize().into();
    Ok((entry_len, hex_lower(&digest)))
}

fn extract_blocking(
    ciphertext_path: &Path,
    staging_dir: &Path,
    master_key: &[u8; 32],
) -> Result<(WorkspaceManifest, Option<IdentityEnvelope>), ArchiveError> {
    let file = File::open(ciphertext_path)?;
    let dec = DecryptingReader::new(file, master_key)?;
    let gz = GzDecoder::new(dec);
    let mut archive = tar::Archive::new(gz);

    let mut seen_paths = HashSet::new();
    let mut observed: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let mut manifest: Option<WorkspaceManifest> = None;
    let mut envelope: Option<IdentityEnvelope> = None;
    let mut total_written = 0_u64;

    for raw_entry in archive
        .entries()
        .map_err(|err| ArchiveError::Corrupt(err.to_string()))?
    {
        let entry = raw_entry.map_err(|err| ArchiveError::Corrupt(err.to_string()))?;
        let entry_type = entry.header().entry_type();
        let entry_path = entry
            .path()
            .map_err(|err| ArchiveError::Corrupt(err.to_string()))?;
        let rel = validate_archive_path(
            entry_path
                .to_str()
                .ok_or_else(|| ArchiveError::Corrupt("non-UTF-8 archive path".to_owned()))?,
        )?;
        if entry_type.is_dir() {
            continue;
        }
        if !entry_type.is_file() {
            return Err(ArchiveError::Corrupt(format!(
                "disallowed non-regular tar entry {rel}"
            )));
        }
        if !seen_paths.insert(rel.clone()) {
            return Err(ArchiveError::Corrupt(format!(
                "duplicate archive entry {rel}"
            )));
        }

        if rel == MANIFEST_ENTRY {
            let mut raw = Vec::new();
            let mut limited = entry.take(MAX_MANIFEST_BYTES as u64 + 1);
            limited
                .read_to_end(&mut raw)
                .map_err(|err| ArchiveError::Corrupt(err.to_string()))?;
            if raw.len() > MAX_MANIFEST_BYTES {
                return Err(ArchiveError::Corrupt(
                    "manifest exceeds maximum size".to_owned(),
                ));
            }
            let parsed: WorkspaceManifest = serde_json::from_slice(&raw)
                .map_err(|err| ArchiveError::Corrupt(format!("malformed manifest: {err}")))?;
            manifest = Some(parsed);
            continue;
        }

        let dest = staging_dir.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out_file = File::create(&dest)?;
        let (size, sha256) = copy_verified(entry, &mut out_file, &mut total_written)?;
        drop(out_file);
        if rel.starts_with("secrets/") || rel == IDENTITY_KEY_ENTRY {
            set_file_mode(&dest, 0o600)?;
        }
        if rel == IDENTITY_ENVELOPE_ENTRY {
            let raw_env = fs::read(&dest)?;
            let parsed: IdentityEnvelope = serde_json::from_slice(&raw_env).map_err(|err| {
                ArchiveError::Corrupt(format!("malformed identity envelope: {err}"))
            })?;
            envelope = Some(parsed);
        }
        observed.insert(rel, (size, sha256));
    }

    // Drain gzip trailer padding and verify the AEAD final authenticated frame and exact EOF.
    let mut gz = archive.into_inner();
    let drained = io::copy(
        &mut (&mut gz).take(MAX_TAR_TRAILING_BYTES + 1),
        &mut io::sink(),
    )
    .map_err(|err| ArchiveError::Corrupt(err.to_string()))?;
    if drained > MAX_TAR_TRAILING_BYTES {
        return Err(ArchiveError::Corrupt(
            "excessive trailing tar padding".to_owned(),
        ));
    }
    let dec = gz.into_inner();
    dec.verify_eof()?;

    let manifest =
        manifest.ok_or_else(|| ArchiveError::Corrupt("missing manifest.json".to_owned()))?;
    verify_manifest_integrity(&manifest, &observed)?;
    if manifest.includes_machine_key {
        let key_bytes = observed.get(IDENTITY_KEY_ENTRY).ok_or_else(|| {
            ArchiveError::Corrupt("manifest claims machine.key without payload".to_owned())
        })?;
        if key_bytes.0 != 32 {
            return Err(ArchiveError::Corrupt(
                "invalid machine.key length in archive".to_owned(),
            ));
        }
    }
    Ok((manifest, envelope))
}

fn verify_manifest_integrity(
    manifest: &WorkspaceManifest,
    observed: &BTreeMap<String, (u64, String)>,
) -> Result<(), ArchiveError> {
    if manifest.format_version != FORMAT_VERSION {
        return Err(ArchiveError::Corrupt(format!(
            "unsupported workspace bundle format version {}",
            manifest.format_version
        )));
    }
    if !observed.contains_key(DATABASE_MEMBER) {
        return Err(ArchiveError::Corrupt(
            "archive missing opensecond.db snapshot".to_owned(),
        ));
    }
    if manifest.entries.len() != observed.len() {
        return Err(ArchiveError::Corrupt(format!(
            "manifest entry count mismatch: expected {}, got {}",
            manifest.entries.len(),
            observed.len()
        )));
    }
    let mut expected_total = 0_u64;
    let mut digest_inputs = Vec::with_capacity(manifest.entries.len());
    for entry in &manifest.entries {
        let Some((actual_size, actual_sha)) = observed.get(&entry.path) else {
            return Err(ArchiveError::Corrupt(format!(
                "missing file listed in manifest: {}",
                entry.path
            )));
        };
        if *actual_size != entry.size || *actual_sha != entry.sha256 {
            return Err(ArchiveError::Corrupt(format!(
                "checksum or size mismatch for {}",
                entry.path
            )));
        }
        expected_total = expected_total.saturating_add(entry.size);
        digest_inputs.push((entry.path.as_str(), entry.size, entry.sha256.as_str()));
    }
    if manifest.total_bytes != expected_total {
        return Err(ArchiveError::Corrupt(
            "manifest totalBytes mismatch".to_owned(),
        ));
    }
    let computed_root = manifest_digest(&digest_inputs);
    if manifest.sha256 != computed_root {
        return Err(ArchiveError::Corrupt("manifest sha256 mismatch".to_owned()));
    }
    Ok(())
}

/// Decrypts `ciphertext_path` into a staging directory inside `paths.data_dir`, verifies all
/// SHA-256 manifest digests, and validates SQLite integrity (`PRAGMA integrity_check` + schema)
/// BEFORE touching any live workspace state.
///
/// # Errors
///
/// [`ArchiveError`] on decryption failure, manifest mismatch, unsafe paths, or corrupt SQLite DB.
pub async fn stage_and_verify(
    ciphertext_path: &Path,
    paths: &WorkspacePaths,
    master_key: [u8; 32],
    random: &dyn RandomSource,
) -> Result<StagedRestore, ArchiveError> {
    fs::create_dir_all(&paths.data_dir)?;
    let suffix = hex_lower(
        &random_bytes::<8>(random)
            .map_err(|err| ArchiveError::Io(io::Error::other(err.to_string())))?,
    );
    let staging_dir = paths
        .data_dir
        .join(format!(".opensecond-restore-stage-{suffix}"));
    fs::create_dir_all(&staging_dir)?;

    let cipher = ciphertext_path.to_path_buf();
    let stage_clone = staging_dir.clone();
    let extract_res =
        tokio::task::spawn_blocking(move || extract_blocking(&cipher, &stage_clone, &master_key))
            .await
            .map_err(|err| ArchiveError::Io(io::Error::other(err.to_string())))?;

    let (manifest, identity_envelope) = match extract_res {
        Ok(ok) => ok,
        Err(err) => {
            ignore_dir_cleanup(&staging_dir);
            return Err(err);
        }
    };

    let staged_db = staging_dir.join(DATABASE_MEMBER);
    if let Err(err) = opensecond_db::verify_sqlite_integrity(&staged_db).await {
        ignore_dir_cleanup(&staging_dir);
        return Err(ArchiveError::Database(err.to_string()));
    }

    let has_machine_key = staging_dir.join(IDENTITY_KEY_ENTRY).is_file();
    Ok(StagedRestore {
        staging_dir,
        manifest,
        has_machine_key,
        identity_envelope,
    })
}

#[derive(Debug)]
struct SwapJournalEntry {
    live_path: PathBuf,
    backup_path: Option<PathBuf>,
}

/// Uncommitted live workspace swap backed by a LIFO rollback journal.
///
/// Dropping a [`PendingSwap`] without calling [`PendingSwap::commit`] automatically restores the
/// exact pre-swap state.
#[derive(Debug)]
pub struct PendingSwap {
    staged: StagedRestore,
    backup_dir: PathBuf,
    journal: Vec<SwapJournalEntry>,
    committed: bool,
    /// Whether `machine.key` was replaced from the staged archive.
    pub machine_key_restored: bool,
}

impl PendingSwap {
    /// Applies the staged workspace atomically over `paths`, recording every mutation so any
    /// partial error or later promotion refusal can roll back cleanly.
    ///
    /// # Errors
    ///
    /// [`ArchiveError`] if moving live or staged files fails (prior live state is rolled back
    /// automatically before returning).
    pub fn apply(
        staged: StagedRestore,
        paths: &WorkspacePaths,
        restore_machine_key: bool,
        random: &dyn RandomSource,
    ) -> Result<Self, ArchiveError> {
        let suffix = hex_lower(
            &random_bytes::<8>(random)
                .map_err(|err| ArchiveError::Io(io::Error::other(err.to_string())))?,
        );
        let backup_dir = paths
            .data_dir
            .join(format!(".opensecond-restore-backup-{suffix}"));
        fs::create_dir_all(&backup_dir)?;

        let mut pending = Self {
            staged,
            backup_dir,
            journal: Vec::new(),
            committed: false,
            machine_key_restored: false,
        };
        if let Err(err) = pending.apply_inner(paths, restore_machine_key) {
            pending.rollback_in_place();
            return Err(err);
        }
        Ok(pending)
    }

    fn apply_inner(
        &mut self,
        paths: &WorkspacePaths,
        restore_machine_key: bool,
    ) -> Result<(), ArchiveError> {
        // 1. Replace `opensecond.db` and stash any existing SQLite WAL/SHM sidecars.
        self.swap_item(
            &self.staged.staging_dir.join(DATABASE_MEMBER),
            &paths.db_file,
            &self.backup_dir.join(DATABASE_MEMBER),
        )?;
        for suffix in ["-wal", "-shm"] {
            let sidecar = PathBuf::from(format!("{}{suffix}", paths.db_file.display()));
            if sidecar.exists() {
                let backup_sidecar = self.backup_dir.join(format!("{DATABASE_MEMBER}{suffix}"));
                move_path(&sidecar, &backup_sidecar)?;
                self.journal.push(SwapJournalEntry {
                    live_path: sidecar,
                    backup_path: Some(backup_sidecar),
                });
            }
        }

        // 2. Replace `DATA_ENTRIES` folders cleanly (move absent dirs back as removals if needed).
        for dir_name in DATA_ENTRIES {
            let staged_entry = self.staged.staging_dir.join("data").join(dir_name);
            let live_entry = paths.data_dir.join(dir_name);
            let backup_entry = self.backup_dir.join("data").join(dir_name);
            if staged_entry.exists() {
                self.swap_item(&staged_entry, &live_entry, &backup_entry)?;
            } else if live_entry.exists() {
                if let Some(parent) = backup_entry.parent() {
                    fs::create_dir_all(parent)?;
                }
                move_path(&live_entry, &backup_entry)?;
                self.journal.push(SwapJournalEntry {
                    live_path: live_entry,
                    backup_path: Some(backup_entry),
                });
            }
        }

        // 3. Replace secrets directory contents cleanly with strict 0700/0600 permissions.
        let staged_secrets = self.staged.staging_dir.join("secrets");
        if staged_secrets.exists() {
            let backup_secrets = self.backup_dir.join("secrets");
            self.swap_item(&staged_secrets, &paths.secrets_dir, &backup_secrets)?;
            set_dir_tree_private(&paths.secrets_dir)?;
        }

        // 4. Optionally replace `machine.key` when requested and bundled.
        let staged_key = self.staged.staging_dir.join(IDENTITY_KEY_ENTRY);
        if restore_machine_key && staged_key.is_file() {
            let backup_key = self.backup_dir.join(MACHINE_KEY);
            self.swap_item(&staged_key, &paths.machine_key_path, &backup_key)?;
            set_file_mode(&paths.machine_key_path, 0o600)?;
            self.machine_key_restored = true;
        }
        Ok(())
    }

    fn swap_item(
        &mut self,
        staged_src: &Path,
        live_dst: &Path,
        backup_dst: &Path,
    ) -> Result<(), ArchiveError> {
        let backup_recorded = if live_dst.exists() {
            if let Some(parent) = backup_dst.parent() {
                fs::create_dir_all(parent)?;
            }
            move_path(live_dst, backup_dst)?;
            Some(backup_dst.to_path_buf())
        } else {
            None
        };
        if let Some(parent) = live_dst.parent() {
            fs::create_dir_all(parent)?;
        }
        if let Err(err) = move_path(staged_src, live_dst) {
            if let Some(backup) = backup_recorded
                && let Err(restore_err) = move_path(&backup, live_dst)
            {
                tracing::warn!(%restore_err, "failed restoring swapped item during inline error");
            }
            return Err(err.into());
        }
        self.journal.push(SwapJournalEntry {
            live_path: live_dst.to_path_buf(),
            backup_path: backup_recorded,
        });
        Ok(())
    }

    fn rollback_in_place(&mut self) {
        while let Some(entry) = self.journal.pop() {
            if let Err(err) = remove_any(&entry.live_path) {
                tracing::warn!(%err, path = %entry.live_path.display(), "rollback remove failed");
            }
            if let Some(backup) = entry.backup_path {
                if let Some(parent) = entry.live_path.parent()
                    && let Err(err) = fs::create_dir_all(parent)
                {
                    tracing::warn!(%err, "rollback parent dir failed");
                }
                if let Err(err) = move_path(&backup, &entry.live_path) {
                    tracing::warn!(%err, path = %entry.live_path.display(), "rollback move failed");
                }
            }
        }
        ignore_dir_cleanup(&self.backup_dir);
    }

    /// Consumes the swap cleanly and removes pre-restore backups.
    #[must_use]
    pub fn commit(mut self) -> WorkspaceManifest {
        self.committed = true;
        ignore_dir_cleanup(&self.backup_dir);
        self.staged.manifest.clone()
    }

    /// Explicitly rolls back all swapped files to their prior state.
    pub fn rollback(mut self) {
        self.committed = true;
        self.rollback_in_place();
    }

    /// Manifest verified from the staged archive.
    #[must_use]
    pub fn manifest(&self) -> &WorkspaceManifest {
        &self.staged.manifest
    }

    /// Optional continuity envelope from the archive.
    #[must_use]
    pub fn identity_envelope(&self) -> Option<&IdentityEnvelope> {
        self.staged.identity_envelope.as_ref()
    }
}

impl Drop for PendingSwap {
    fn drop(&mut self) {
        if !self.committed {
            self.rollback_in_place();
        }
    }
}

/// Persists post-restore `MACHINE_ID` / role settings inside the newly swapped database before
/// starting or restarting the server.
///
/// # Errors
///
/// [`ArchiveError`] if opening or updating the restored SQLite database fails.
pub async fn update_restored_settings(
    db_file: &Path,
    machine_id: Option<&MachineId>,
    workspace_role: Option<&str>,
    primary_machine_id: Option<&MachineId>,
) -> Result<(), ArchiveError> {
    let url = opensecond_db::DatabaseUrl::from_path(db_file)
        .map_err(|err| ArchiveError::Database(err.to_string()))?;
    let db = opensecond_db::Database::connect(&url)
        .await
        .map_err(|err| ArchiveError::Database(err.to_string()))?;
    let settings = db.settings();
    if let Some(id) = machine_id {
        settings
            .set(&opensecond_db::MACHINE_ID, &id.to_string())
            .await
            .map_err(|err| ArchiveError::Database(err.to_string()))?;
    }
    if let Some(role) = workspace_role {
        settings
            .set(&opensecond_db::WORKSPACE_ROLE, &role.to_owned())
            .await
            .map_err(|err| ArchiveError::Database(err.to_string()))?;
    }
    if let Some(primary_id) = primary_machine_id {
        settings
            .set(&opensecond_db::PRIMARY_MACHINE_ID, &primary_id.to_string())
            .await
            .map_err(|err| ArchiveError::Database(err.to_string()))?;
    }
    db.close()
        .await
        .map_err(|err| ArchiveError::Database(err.to_string()))?;
    Ok(())
}

fn remove_any(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn ignore_dir_cleanup(path: &Path) {
    if let Err(err) = fs::remove_dir_all(path)
        && err.kind() != io::ErrorKind::NotFound
    {
        tracing::debug!(%err, path = %path.display(), "failed cleaning up temporary folder");
    }
}

fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    if fs::rename(src, dst).is_err() {
        // Cross-device rename fallback: copy recursively and delete source.
        copy_recursive(src, dst)?;
        remove_any(src)?;
    }
    Ok(())
}

fn copy_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
    } else if meta.file_type().is_file() {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_file_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_file_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

fn set_dir_tree_private(dir: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return Ok(());
    }
    set_file_mode(dir, 0o700)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let m = fs::symlink_metadata(&path)?;
        if m.file_type().is_dir() {
            set_dir_tree_private(&path)?;
        } else if m.file_type().is_file() {
            set_file_mode(&path, 0o600)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use opensecond_core::OsRandom;
    use opensecond_db::{Database, DatabaseUrl};

    use super::*;

    async fn make_source_workspace(dir: &Path) -> (WorkspacePaths, PathBuf) {
        let data_dir = dir.join("data");
        let secrets_dir = dir.join("secrets");
        fs::create_dir_all(data_dir.join("uploads")).unwrap();
        fs::create_dir_all(data_dir.join("files")).unwrap();
        fs::create_dir_all(&secrets_dir).unwrap();

        fs::write(data_dir.join("uploads/note.txt"), b"hello upload").unwrap();
        fs::write(data_dir.join("files/report.txt"), b"quarterly data").unwrap();
        fs::write(secrets_dir.join("connections-vault-key"), [0x77_u8; 32]).unwrap();
        fs::write(data_dir.join("machine.key"), [0x55_u8; 32]).unwrap();

        let db_file = data_dir.join("opensecond.db");
        let url = DatabaseUrl::from_path(&db_file).unwrap();
        let db = Database::connect(&url).await.unwrap();
        db.settings()
            .set(&opensecond_db::WORKSPACE_ROLE, &"source_value".to_owned())
            .await
            .unwrap();
        let snap = dir.join("snapshot.db");
        db.backups().snapshot_into(&snap).await.unwrap();
        db.close().await.unwrap();

        let paths = WorkspacePaths::from_locations(db_file, secrets_dir, None);
        (paths, snap)
    }

    #[tokio::test]
    async fn sealed_archive_round_trip_and_rollback_preserve_live_state() {
        let src_tmp = tempfile::tempdir().unwrap();
        let dst_tmp = tempfile::tempdir().unwrap();
        let (src_paths, snap) = make_source_workspace(src_tmp.path()).await;

        let key = [0x9a_u8; 32];
        let cipher_path = dst_tmp.path().join("bundle.oswt");
        let cipher_file = File::create(&cipher_path).unwrap();
        let manifest = write_sealed_archive(
            cipher_file,
            &SealedArchiveSpec {
                paths: &src_paths,
                staged_db: &snap,
                master_key: &key,
                random: &OsRandom,
                created_at: Timestamp::UNIX_EPOCH,
                identity_envelope: Some(&IdentityEnvelope {
                    machine_id: "src_id".to_owned(),
                    public_key: "src_pub".to_owned(),
                }),
                include_machine_key: true,
            },
        )
        .unwrap();
        assert!(manifest.includes_machine_key);
        assert!(
            manifest
                .entries
                .iter()
                .any(|e| e.path == "secrets/connections-vault-key")
        );

        let (dst_paths, dst_data, dst_secrets, dst_db) =
            seed_target_workspace(dst_tmp.path()).await;

        // 1. Explicit rollback restores exact prior live state.
        let staged_for_rollback = stage_and_verify(&cipher_path, &dst_paths, key, &OsRandom)
            .await
            .unwrap();
        let pending_rollback =
            PendingSwap::apply(staged_for_rollback, &dst_paths, true, &OsRandom).unwrap();
        pending_rollback.rollback();
        assert_eq!(
            fs::read(dst_data.join("uploads/old.txt")).unwrap(),
            b"keep me on rollback"
        );
        assert!(!dst_data.join("uploads/note.txt").exists());
        assert_eq!(
            fs::read(dst_secrets.join("connections-vault-key")).unwrap(),
            b"old_vault"
        );
        assert_eq!(read_role(&dst_db).await.as_deref(), Some("original"));

        // 2. Commit swaps DB, DATA_ENTRIES, secrets, and machine.key.
        let staged_for_commit = stage_and_verify(&cipher_path, &dst_paths, key, &OsRandom)
            .await
            .unwrap();
        let pending_commit =
            PendingSwap::apply(staged_for_commit, &dst_paths, true, &OsRandom).unwrap();
        assert!(pending_commit.machine_key_restored);
        let _committed = pending_commit.commit();
        assert_eq!(
            fs::read(dst_data.join("uploads/note.txt")).unwrap(),
            b"hello upload"
        );
        assert_eq!(
            fs::read(dst_secrets.join("connections-vault-key")).unwrap(),
            &[0x77_u8; 32]
        );
        assert_eq!(
            fs::read(dst_data.join("machine.key")).unwrap(),
            &[0x55_u8; 32]
        );
        assert_eq!(read_role(&dst_db).await.as_deref(), Some("source_value"));

        // 3. Corrupt ciphertext byte fails stage_and_verify cleanly.
        let mut raw = fs::read(&cipher_path).unwrap();
        raw[40] ^= 0xff;
        let bad_path = dst_tmp.path().join("bad.oswt");
        fs::write(&bad_path, raw).unwrap();
        assert!(
            stage_and_verify(&bad_path, &dst_paths, key, &OsRandom)
                .await
                .is_err()
        );
    }

    async fn seed_target_workspace(root: &Path) -> (WorkspacePaths, PathBuf, PathBuf, PathBuf) {
        let dst_data = root.join("live");
        let dst_secrets = root.join("live_secrets");
        fs::create_dir_all(dst_data.join("uploads")).unwrap();
        fs::create_dir_all(&dst_secrets).unwrap();
        let dst_db = dst_data.join("opensecond.db");
        let orig_db = Database::connect(&DatabaseUrl::from_path(&dst_db).unwrap())
            .await
            .unwrap();
        orig_db
            .settings()
            .set(&opensecond_db::WORKSPACE_ROLE, &"original".to_owned())
            .await
            .unwrap();
        orig_db.close().await.unwrap();
        fs::write(dst_data.join("uploads/old.txt"), b"keep me on rollback").unwrap();
        fs::write(dst_secrets.join("connections-vault-key"), b"old_vault").unwrap();
        let dst_paths = WorkspacePaths::from_locations(dst_db.clone(), dst_secrets.clone(), None);
        (dst_paths, dst_data, dst_secrets, dst_db)
    }

    async fn read_role(db_path: &Path) -> Option<String> {
        let db = Database::connect(&DatabaseUrl::from_path(db_path).unwrap())
            .await
            .unwrap();
        let val = db
            .settings()
            .get(&opensecond_db::WORKSPACE_ROLE)
            .await
            .unwrap();
        db.close().await.unwrap();
        val
    }
}
