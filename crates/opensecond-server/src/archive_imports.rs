//! The `opensecond-server archive-imports` command: exports `import_rows` and `import_files`
//! to a standalone cold SQLite archive, verifies integrity, indexes, row counts, and SHA-256
//! digests, and optionally drops those tables (and runs `VACUUM`) only after verification passes.

use std::io::Write;

use opensecond_db::{ArchiveImportsOptions, ArchiveImportsSummary, archive_imports};

use crate::RunError;
use crate::config::ArchiveImportsConfig;

/// Runs `opensecond-server archive-imports` and prints a concise JSON summary to `out`.
///
/// # Errors
///
/// [`RunError::ArchiveImports`] when archiving, verifying, or dropping fails;
/// [`RunError::Print`] when the JSON summary cannot be serialized or written.
pub async fn run(
    config: &ArchiveImportsConfig,
    out: &mut impl Write,
) -> Result<ArchiveImportsSummary, RunError> {
    let summary = archive_imports(&ArchiveImportsOptions {
        db_path: config.db.clone(),
        out_path: config.out.clone(),
        drop_after_verify: config.drop_after_verify,
        vacuum: config.vacuum,
        force: config.force,
    })
    .await?;
    let json = serde_json::to_string(&summary)
        .map_err(|error| RunError::Print(std::io::Error::other(error)))?;
    writeln!(out, "{json}").map_err(RunError::Print)?;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use opensecond_db::{Database, DatabaseUrl};
    use serde_json::Value;

    use super::*;

    #[tokio::test]
    async fn emits_concise_json_summary_with_required_fields() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("source.db");
        let out_path = dir.path().join("archive.db");
        let url = DatabaseUrl::from_path(&db_path).unwrap();
        let db = Database::connect(&url).await.unwrap();
        db.close().await.unwrap();

        let config = ArchiveImportsConfig {
            db: db_path,
            out: out_path.clone(),
            drop_after_verify: false,
            vacuum: false,
            force: false,
        };
        let mut buf = Vec::new();
        let summary = run(&config, &mut buf).await.unwrap();
        let line = String::from_utf8(buf).unwrap();
        let parsed: Value = serde_json::from_str(line.trim()).unwrap();

        assert_eq!(parsed["archive_path"], out_path.display().to_string());
        assert_eq!(parsed["import_rows"], 0);
        assert_eq!(parsed["import_files"], 0);
        assert_eq!(parsed["sha256"], summary.sha256);
        assert_eq!(parsed["verified"], true);
        assert_eq!(parsed["dropped"], false);
        assert!(parsed["before_bytes"].as_u64().unwrap() > 0);
        assert_eq!(parsed["after_bytes"], parsed["before_bytes"]);
    }
}
