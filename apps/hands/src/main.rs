//! `opensecond-hands`: the helper's binary. On macOS it serves the server until it is stopped; it is
//! built elsewhere only so the workspace builds everywhere, and says so when run.

#[cfg(target_os = "macos")]
mod serve;

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    // SAFETY: first thing in `main`, before the helper starts any thread or reads a setting.
    #[expect(
        unsafe_code,
        reason = "reads EMBERHUT_* settings from before the rename; sound before any thread starts"
    )]
    let legacy = unsafe { opensecond_env::adopt() };
    serve::run(&legacy)
}

#[cfg(not(target_os = "macos"))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!(
        "OpenSecond Hands runs on macOS only: it uses the Mac's Accessibility and Screen Recording"
    )
}
