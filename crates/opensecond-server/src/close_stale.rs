//! `opensecond-server runs close-stale [--dry-run]`: closes stale open runs (`ended IS NULL`)
//! on Core `runs` that have no active thread session behind them.

use std::io::Write;

use jiff::Timestamp;
use opensecond_db::Database;

use crate::RunError;
use crate::config::CloseStaleConfig;

/// Closes stale open runs in `config.database` and writes a concise summary to `out`.
///
/// # Errors
///
/// [`RunError`] when the database cannot be opened, queried, or updated, or writing to `out`
/// fails.
pub async fn run(config: &CloseStaleConfig, out: &mut dyn Write) -> Result<(), RunError> {
    let db = Database::open_existing(&config.database.url).await?;
    let now = Timestamp::now();
    let open_runs = db.runs().open_all().await?;
    let mut closed = 0_usize;
    for run in &open_runs {
        if config.dry_run {
            closed += 1;
            continue;
        }
        if db.runs().close_at(run.id, "lost", None, now).await? {
            closed += 1;
        }
    }
    let verb = if config.dry_run {
        "would close"
    } else {
        "closed"
    };
    writeln!(out, "{verb} {closed} stale run(s)").map_err(RunError::Print)?;
    db.close().await?;
    Ok(())
}
