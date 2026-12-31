//! `opensecond spaces`: lists the owner's Spaces (Personal first).

use super::said;
use crate::exit::{CliError, Exit};
use crate::hut::Hut;
use crate::output::{Out, Tone, columns};

/// `opensecond spaces`.
pub(crate) fn run(hut: &dyn Hut, out: &mut Out) -> Result<Exit, CliError> {
    let page = hut.spaces().map_err(said(hut))?;
    if out.json() {
        out.value(&page)?;
        return Ok(Exit::Ok);
    }
    let mut rows = vec![vec![
        out.paint(Tone::Dim, "ID"),
        out.paint(Tone::Dim, "NAME"),
        out.paint(Tone::Dim, "SLUG"),
        out.paint(Tone::Dim, "KIND"),
        out.paint(Tone::Dim, "DESCRIPTION"),
    ]];
    rows.extend(page.spaces.iter().map(|sp| {
        vec![
            sp.id.to_string(),
            sp.name.clone(),
            sp.slug.clone().unwrap_or_else(|| "-".to_owned()),
            sp.kind.clone(),
            sp.description.clone().unwrap_or_default(),
        ]
    }));
    for line in columns(&rows) {
        out.line(&line)?;
    }
    Ok(Exit::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::fake::FakeHut;
    use crate::output::tests::captured;

    #[test]
    fn spaces_lists_personal_and_shared_spaces() {
        let fake = FakeHut::signed_in();
        let (mut out, stdout, _) = captured(false);
        run(&fake, &mut out).unwrap();
        let text = stdout.text();
        assert!(text.contains("Personal"), "{text}");
        assert!(text.contains("Work"), "{text}");
    }
}
