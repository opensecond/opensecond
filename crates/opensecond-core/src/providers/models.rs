//! Models as data: what an instance offers, with the options each model takes (Claude's effort,
//! an ACP agent's thinking level), so the apps' picker renders every driver the same way and no
//! app keeps a list of models or effort levels of its own.
//!
//! A selection names an instance, a model, option values and an access mode
//! ([`ModelSelection`]); the same shape is used for rooms, tasks and sessions.

use super::modes::RuntimeMode;
use super::{DriverKind, InstanceId};

/// One choice of a select option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionChoice {
    /// The value written.
    pub value: String,
    /// Its name in words.
    pub label: String,
}

/// What an option is for: a reasoning option labels the picker's chip and right pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionRole {
    /// How hard the model thinks.
    Reasoning,
}

/// An option a model takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionDescriptor {
    /// One of a few values.
    Select {
        /// Its id, as a selection names it.
        id: String,
        /// Its name, as the picker's pane heading.
        label: String,
        /// Its values, least first.
        choices: Vec<OptionChoice>,
        /// The value when none is picked.
        default: Option<String>,
        /// What it is for.
        role: Option<OptionRole>,
    },
    /// On or off.
    Boolean {
        /// Its id.
        id: String,
        /// Its name.
        label: String,
        /// The value when none is picked.
        default: bool,
    },
}

impl OptionDescriptor {
    /// Its id.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Select { id, .. } | Self::Boolean { id, .. } => id,
        }
    }

    /// Whether `value` is one it takes.
    #[must_use]
    pub fn takes(&self, value: &str) -> bool {
        match self {
            Self::Select { choices, .. } => choices.iter().any(|c| c.value == value),
            Self::Boolean { .. } => matches!(value, "true" | "false"),
        }
    }
}

/// A model an instance offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelDescriptor {
    /// Its id, as the agent takes it.
    pub id: String,
    /// Its name in words (`Claude Opus 5.5`).
    pub name: String,
    /// Its name without its family (`Opus 5.5`), for the picker's chip.
    pub short_name: String,
    /// Whether the instance runs it when none is picked.
    pub is_default: bool,
    /// The options it takes.
    pub options: Vec<OptionDescriptor>,
}

/// An option's value in a selection.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OptionValue {
    /// The option's id.
    pub id: String,
    /// Its value (`"high"`, `"true"`).
    pub value: String,
}

/// What runs: an instance, one of its models, the model's option values, and an access mode.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct ModelSelection {
    /// The instance.
    pub instance_id: InstanceId,
    /// The model.
    pub model: String,
    /// Option values; an option left out takes its default.
    #[cfg_attr(feature = "serde", serde(default))]
    pub options: Vec<OptionValue>,
    /// The access mode asked for (none: the most the policy allows).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub mode: Option<RuntimeMode>,
}

/// The id of the reasoning option of every driver.
pub const REASONING: &str = "effort";

/// Claude Code's effort levels, least first, and the default.
pub const CLAUDE_EFFORT: [(&str, &str); 5] = [
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra high"),
    ("max", "Max"),
];

/// The effort Claude Code runs at when none is picked.
pub const CLAUDE_DEFAULT_EFFORT: &str = "high";

/// The level words an ACP agent's model ids may end with, least first, as `<model>-<level>`.
pub const ACP_LEVELS: [(&str, &str); 5] = [
    ("minimal", "Minimal"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra"),
];

/// Codex effort levels, least first, and the default.
pub const CODEX_EFFORT: [(&str, &str); 4] = [
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra high"),
];

/// The options a model of `driver` takes. `levels` are the thinking levels an ACP agent reports
/// for it (see [`acp_models`]); Claude's effort is the same for every Claude model.
#[must_use]
pub fn options_for(driver: &DriverKind, levels: &[String]) -> Vec<OptionDescriptor> {
    match driver {
        DriverKind::Claude | DriverKind::Http => vec![OptionDescriptor::Select {
            id: REASONING.to_owned(),
            label: "Effort".to_owned(),
            choices: CLAUDE_EFFORT
                .iter()
                .map(|(v, l)| OptionChoice {
                    value: (*v).to_owned(),
                    label: (*l).to_owned(),
                })
                .collect(),
            default: Some(CLAUDE_DEFAULT_EFFORT.to_owned()),
            role: Some(OptionRole::Reasoning),
        }],
        DriverKind::Codex => vec![OptionDescriptor::Select {
            id: REASONING.to_owned(),
            label: "Effort".to_owned(),
            choices: CODEX_EFFORT
                .iter()
                .map(|(v, l)| OptionChoice {
                    value: (*v).to_owned(),
                    label: (*l).to_owned(),
                })
                .collect(),
            default: Some(CLAUDE_DEFAULT_EFFORT.to_owned()),
            role: Some(OptionRole::Reasoning),
        }],
        DriverKind::Acp if !levels.is_empty() => {
            let choices: Vec<OptionChoice> = ACP_LEVELS
                .iter()
                .filter(|(v, _)| levels.iter().any(|l| l == v))
                .map(|(v, l)| OptionChoice {
                    value: (*v).to_owned(),
                    label: (*l).to_owned(),
                })
                .collect();
            let default = ["medium", "high"]
                .iter()
                .find(|d| choices.iter().any(|c| c.value == **d))
                .map(|d| (*d).to_owned())
                .or_else(|| choices.first().map(|c| c.value.clone()));
            vec![OptionDescriptor::Select {
                id: REASONING.to_owned(),
                label: "Thinking level".to_owned(),
                choices,
                default,
                role: Some(OptionRole::Reasoning),
            }]
        }
        _ => Vec::new(),
    }
}

/// The model and the level an ACP agent's id names (`gemini-4-neon-high`), when it ends in a
/// level word.
#[must_use]
pub fn acp_level(id: &str) -> Option<(&str, &'static str)> {
    ACP_LEVELS.iter().find_map(|&(level, _)| {
        id.strip_suffix(level)
            .and_then(|base| base.strip_suffix('-'))
            .filter(|base| !base.is_empty())
            .map(|base| (base, level))
    })
}

/// An ACP agent's models with their thinking levels: ids ending in a level word
/// (`gemini-4-neon-high`) fold into their base (`gemini-4-neon`) when the agent also has the
/// base or another level of it; the rest stand alone. In first-seen order.
#[must_use]
pub fn acp_models(ids: &[String]) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for id in ids {
        let folded = acp_level(id).filter(|(base, _)| {
            ids.iter().any(|o| o == base)
                || ids
                    .iter()
                    .filter(|o| *o != id)
                    .any(|o| acp_level(o).is_some_and(|(b, _)| b == *base))
        });
        let (base, level) = match folded {
            Some((b, l)) => (b.to_owned(), Some(l.to_owned())),
            None => (id.clone(), None),
        };
        let at = if let Some(i) = out.iter().position(|(b, _)| *b == base) {
            i
        } else {
            out.push((base, Vec::new()));
            out.len() - 1
        };
        if let Some(l) = level
            && !out[at].1.contains(&l)
        {
            out[at].1.push(l);
        }
    }
    out
}

/// The id an ACP agent takes for `model` at `level`: `<model>-<level>` when the agent listed
/// that id, otherwise the model as it is. A model that names a level already moves to `level`
/// (`gemini-4-neon-high` at `low` is `gemini-4-neon-low`).
#[must_use]
pub fn acp_model_at(model: &str, level: Option<&str>, available: &[String]) -> String {
    if let Some(level) = level {
        let with = format!("{model}-{level}");
        if available.contains(&with) {
            return with;
        }
        if let Some((base, _)) = acp_level(model) {
            let moved = format!("{base}-{level}");
            if available.contains(&moved) {
                return moved;
            }
        }
    }
    model.to_owned()
}

/// A model's name in words from its id: `claude-opus-5-5` → `Claude Opus 5.5`,
/// `gemini-4-neon` → `Gemini 4 Neon`, `gemini-pro-orchestrator-neon` → `Orchestrator (Neon)`.
#[must_use]
pub fn model_name(id: &str) -> String {
    let id = id.split('[').next().unwrap_or(id);
    if let Some(variant) = id.strip_prefix("gemini-pro-orchestrator-") {
        return format!("Orchestrator ({})", title(variant));
    }
    let parts: Vec<&str> = id.split('-').filter(|p| !p.is_empty()).collect();
    let mut words: Vec<String> = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let p = parts[i];
        let next_is_num = parts.get(i + 1).is_some_and(|n| n.parse::<u32>().is_ok());
        if p.parse::<u32>().is_ok() && next_is_num && parts[i + 1].len() <= 2 {
            words.push(format!("{p}.{}", parts[i + 1]));
            i += 2;
        } else {
            words.push(title(p));
            i += 1;
        }
    }
    words.join(" ")
}

/// A model's name without its family word (`Claude Opus 5.5` → `Opus 5.5`).
#[must_use]
pub fn short_name(name: &str) -> String {
    for family in ["Claude ", "Gemini ", "GPT-", "Qwen "] {
        if let Some(rest) = name.strip_prefix(family)
            && !rest.is_empty()
        {
            return rest.to_owned();
        }
    }
    name.to_owned()
}

fn title(word: &str) -> String {
    let mut c = word.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// A model of `driver` with its name worked out from its id.
#[must_use]
pub fn describe(
    driver: &DriverKind,
    id: &str,
    levels: &[String],
    is_default: bool,
) -> ModelDescriptor {
    let name = model_name(id);
    ModelDescriptor {
        id: id.to_owned(),
        short_name: short_name(&name),
        name,
        is_default,
        options: options_for(driver, levels),
    }
}

/// Keeps only the option values `model` takes, filling in each option's default. A value it
/// doesn't take is dropped, so a selection can never carry one the model would refuse.
#[must_use]
pub fn clamp_options(model: &ModelDescriptor, asked: &[OptionValue]) -> Vec<OptionValue> {
    model
        .options
        .iter()
        .filter_map(|o| {
            let id = o.id();
            let picked = asked
                .iter()
                .find(|v| v.id == id)
                .filter(|v| o.takes(&v.value))
                .map(|v| v.value.clone());
            let value = picked.or_else(|| match o {
                OptionDescriptor::Select { default, .. } => default.clone(),
                OptionDescriptor::Boolean { default, .. } => Some(default.to_string()),
            })?;
            Some(OptionValue {
                id: id.to_owned(),
                value,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn acp_levels_fold_into_their_model() {
        let ids = s(&[
            "gemini-4-neon",
            "gemini-4-neon-low",
            "gemini-4-neon-high",
            "gemini-4-carbon",
            "gemini-pro-orchestrator-neon",
            "something-high",
        ]);
        let got = acp_models(&ids);
        assert_eq!(
            got,
            vec![
                ("gemini-4-neon".to_owned(), s(&["low", "high"])),
                ("gemini-4-carbon".to_owned(), vec![]),
                ("gemini-pro-orchestrator-neon".to_owned(), vec![]),
                ("something-high".to_owned(), vec![]),
            ]
        );
        assert_eq!(
            acp_model_at("gemini-4-neon", Some("high"), &ids),
            "gemini-4-neon-high"
        );
        assert_eq!(
            acp_model_at("gemini-4-neon", Some("xhigh"), &ids),
            "gemini-4-neon"
        );
    }

    #[test]
    fn helium_is_one_model_with_its_levels() {
        for base in ["gemini-4-helium", "gemini-helium"] {
            let mut ids = s(&["gemini-pro-orchestrator-neon", base]);
            for level in ["low", "medium", "high", "xhigh"] {
                ids.push(format!("{base}-{level}"));
            }
            let got = acp_models(&ids);
            assert_eq!(
                got,
                [
                    ("gemini-pro-orchestrator-neon".to_owned(), vec![]),
                    (base.to_owned(), s(&["low", "medium", "high", "xhigh"])),
                ]
            );
            let model = describe(&DriverKind::Acp, base, &got[1].1, true);
            let OptionDescriptor::Select {
                id,
                label,
                choices,
                default,
                ..
            } = &model.options[0]
            else {
                panic!()
            };
            assert_eq!((id.as_str(), label.as_str()), (REASONING, "Thinking level"));
            assert_eq!(default.as_deref(), Some("medium"));
            let labels: Vec<&str> = choices.iter().map(|c| c.label.as_str()).collect();
            assert_eq!(labels, ["Low", "Medium", "High", "Extra"]);
            // The level words overlap (`-high` ends `-xhigh`), and none is read for another.
            assert_eq!(acp_level(&format!("{base}-xhigh")), Some((base, "xhigh")));
            assert_eq!(super::super::driver_for_model(base, None), DriverKind::Acp);
            assert_eq!(
                super::super::driver_for_model(&format!("{base}-medium"), None),
                DriverKind::Acp
            );
        }
        assert_eq!(model_name("gemini-4-helium"), "Gemini 4 Helium");
        assert_eq!(model_name("gemini-helium"), "Gemini Helium");
        assert_eq!(short_name("Gemini 4 Helium"), "4 Helium");
        assert_eq!(short_name("Gemini Helium"), "Helium");
    }

    #[test]
    fn a_model_at_a_level_moves_to_another() {
        let ids = s(&["gemini-helium", "gemini-helium-low", "gemini-helium-high"]);
        assert_eq!(
            acp_model_at("gemini-helium-high", Some("low"), &ids),
            "gemini-helium-low"
        );
        // A level the agent doesn't list leaves the model as it is.
        assert_eq!(
            acp_model_at("gemini-helium-high", Some("medium"), &ids),
            "gemini-helium-high"
        );
        assert_eq!(acp_model_at("m", None, &ids), "m");
        assert_eq!(acp_level("high"), None);
    }

    #[test]
    fn levels_without_a_base_still_fold() {
        let got = acp_models(&s(&["m-low", "m-medium", "m-high"]));
        assert_eq!(got, vec![("m".to_owned(), s(&["low", "medium", "high"]))]);
        let OptionDescriptor::Select {
            choices, default, ..
        } = &options_for(&DriverKind::Acp, &got[0].1)[0]
        else {
            panic!()
        };
        assert_eq!(choices.len(), 3);
        assert_eq!(default.as_deref(), Some("medium"));
    }

    #[test]
    fn names_read_like_words() {
        assert_eq!(model_name("claude-opus-5-5"), "Claude Opus 5.5");
        assert_eq!(model_name("claude-sonnet-5-5[1m]"), "Claude Sonnet 5.5");
        assert_eq!(model_name("gemini-4-neon"), "Gemini 4 Neon");
        assert_eq!(
            model_name("gemini-pro-orchestrator-carbon"),
            "Orchestrator (Carbon)"
        );
        assert_eq!(short_name("Gemini 4 Neon"), "4 Neon");
        assert_eq!(short_name("Claude Opus 5.5"), "Opus 5.5");
        assert_eq!(short_name("Orchestrator (Neon)"), "Orchestrator (Neon)");
    }

    #[test]
    fn options_are_clamped_to_what_the_model_takes() {
        let m = describe(&DriverKind::Claude, "claude-opus-5-5", &[], true);
        let v = |id: &str, value: &str| OptionValue {
            id: id.to_owned(),
            value: value.to_owned(),
        };
        assert_eq!(
            clamp_options(&m, &[v("effort", "max")]),
            [v("effort", "max")]
        );
        assert_eq!(
            clamp_options(&m, &[v("effort", "ludicrous"), v("other", "1")]),
            [v("effort", "high")]
        );
        assert_eq!(describe(&DriverKind::Acp, "x", &[], false).options, []);
    }
}
