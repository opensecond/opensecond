//! Theme preferences, validation, WCAG contrast calculation, and page generation.

use std::sync::{Arc, OnceLock};

use opensecond_api::theme::{
    Appearance, ChatStyle, Contrast, ContrastFacts, ContrastMode, Density, EmberTint, Font, Preset,
    Radius, ThemeChoice, ThemePage, TokenPair, Tokens,
};
use opensecond_core::Clock;
use opensecond_core::theme::{self, Palette, ThemeRefusal};
use opensecond_plugin_sdk::{KernelEventPublisher, timestamp_to_api};
use serde_json::Value;

use crate::storage::{ThemeStorage, ThemeStorageError, ThemeTelemetryStore};

/// The setting key storing the owner's theme choice.
pub const THEME_KEY: &str = "theme";

/// Why a theme change was not made.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ThemeError {
    /// A value the theme does not take; the text is what the app shows.
    #[error(transparent)]
    Refused(#[from] ThemeRefusal),
    /// The backing storage failed.
    #[error("storage error: {0}")]
    Storage(#[from] ThemeStorageError),
}

/// Keeps the theme choice and works out its colours.
#[derive(Clone, Debug)]
pub struct ThemeService {
    storage: Arc<dyn ThemeStorage>,
    clock: Arc<dyn Clock>,
    key: String,
    telemetry: Arc<OnceLock<(ThemeTelemetryStore, Option<KernelEventPublisher>)>>,
}

impl ThemeService {
    /// Creates a theme service backed by `storage` and `clock`.
    #[must_use]
    pub fn new(storage: Arc<dyn ThemeStorage>, clock: Arc<dyn Clock>) -> Self {
        Self {
            storage,
            clock,
            key: THEME_KEY.to_owned(),
            telemetry: Arc::new(OnceLock::new()),
        }
    }

    /// Attaches plugin-isolated telemetry storage and optional kernel event publisher.
    pub(crate) fn attach_telemetry(
        &self,
        store: ThemeTelemetryStore,
        events: Option<KernelEventPublisher>,
    ) {
        drop(self.telemetry.set((store, events)));
    }

    /// Returns a scoped handle for a family member's own choice (`theme:<person>`), apart from
    /// the owner's.
    #[must_use]
    pub fn for_person(&self, person: &str) -> Self {
        Self {
            key: format!("{THEME_KEY}:{person}"),
            ..self.clone()
        }
    }

    /// Returns the last saved choice, or the default (monochrome, system appearance, ember tint,
    /// standard layout/typography options, never set). Legacy or unknown option values fall back
    /// to their field's default.
    ///
    /// # Errors
    ///
    /// [`ThemeStorageError`] when the backing store fails.
    pub async fn choice(&self) -> Result<ThemeChoice, ThemeStorageError> {
        let mut choice: ThemeChoice = self
            .storage
            .get_choice(&self.key)
            .await?
            .unwrap_or_default();
        theme::saved_tint(&choice.ember_tint).clone_into(&mut choice.ember_tint);
        if !choice.density.is_known() {
            choice.density = Density::default();
        }
        if !choice.radius.is_known() {
            choice.radius = Radius::default();
        }
        if !choice.font.is_known() {
            choice.font = Font::default();
        }
        if !choice.contrast.is_known() {
            choice.contrast = ContrastMode::default();
        }
        if !choice.chat_style.is_known() {
            choice.chat_style = ChatStyle::default();
        }
        Ok(choice)
    }

    /// Builds the full theme page: colours, contrast facts, presets, names, and tints.
    ///
    /// # Errors
    ///
    /// [`ThemeStorageError`] when reading the choice fails.
    pub async fn page(&self) -> Result<ThemePage, ThemeStorageError> {
        Ok(page(&self.choice().await?))
    }

    /// Changes the fields given in `change` (`{ preset?, appearance?, accent?, emberTint?,
    /// density?, radius?, font?, contrast?, chatStyle? }`; `accent: null` or blank resets to the
    /// preset's own) and keeps the rest. When `preview` is `true`, nothing is saved.
    ///
    /// # Errors
    ///
    /// [`ThemeError::Refused`] for a body that is not an object or contains an invalid value;
    /// [`ThemeError::Storage`] when persistence fails.
    pub async fn change(&self, change: &Value, preview: bool) -> Result<ThemeChoice, ThemeError> {
        let mut choice = self.choice().await?;
        let Value::Object(change) = change else {
            return Err(ThemeRefusal::NotAChange.into());
        };
        if let Some(preset) = change.get("preset") {
            theme::preset_id(preset.as_str().unwrap_or_default())?.clone_into(&mut choice.preset);
        }
        if let Some(appearance) = change.get("appearance") {
            choice.appearance = Appearance::from(
                theme::appearance(appearance.as_str().unwrap_or_default())?.as_str(),
            );
        }
        if let Some(accent) = change.get("accent") {
            choice.accent = match accent {
                Value::Null => None,
                Value::String(text) => theme::accent(Some(text))?,
                _ => return Err(ThemeRefusal::Accent.into()),
            };
        }
        if let Some(tint) = change.get("emberTint") {
            theme::tint_id(tint.as_str().unwrap_or_default())?.clone_into(&mut choice.ember_tint);
        }
        if let Some(density) = change.get("density") {
            choice.density =
                Density::from(theme::density(density.as_str().unwrap_or_default())?.as_str());
        }
        if let Some(radius) = change.get("radius") {
            choice.radius =
                Radius::from(theme::radius(radius.as_str().unwrap_or_default())?.as_str());
        }
        if let Some(font) = change.get("font") {
            choice.font = Font::from(theme::font(font.as_str().unwrap_or_default())?.as_str());
        }
        if let Some(contrast) = change.get("contrast") {
            choice.contrast = ContrastMode::from(
                theme::contrast_mode(contrast.as_str().unwrap_or_default())?.as_str(),
            );
        }
        if let Some(chat_style) = change.get("chatStyle") {
            choice.chat_style = ChatStyle::from(
                theme::chat_style(chat_style.as_str().unwrap_or_default())?.as_str(),
            );
        }
        if preview {
            return Ok(choice);
        }
        let now = self.clock.now();
        choice.at = Some(timestamp_to_api(now));
        self.storage.set_choice(&self.key, &choice).await?;
        let accent = choice
            .accent
            .as_deref()
            .map_or_else(String::new, |accent| format!(" with {accent}"));
        let tint = if choice.ember_tint == theme::DEFAULT_TINT {
            String::new()
        } else {
            format!(", the ember in {}", choice.ember_tint)
        };
        let mut extras = String::new();
        if choice.density != Density::default() {
            extras.push_str(", density ");
            extras.push_str(choice.density.as_str());
        }
        if choice.radius != Radius::default() {
            extras.push_str(", radius ");
            extras.push_str(choice.radius.as_str());
        }
        if choice.font != Font::default() {
            extras.push_str(", font ");
            extras.push_str(choice.font.as_str());
        }
        if choice.contrast != ContrastMode::default() {
            extras.push_str(", ");
            extras.push_str(choice.contrast.as_str());
            extras.push_str(" contrast");
        }
        if choice.chat_style != ChatStyle::default() {
            extras.push_str(", chat ");
            extras.push_str(choice.chat_style.as_str());
        }
        self.storage
            .log_change(
                format!(
                    "The theme is now {}{accent}, {}{tint}{extras}",
                    choice.preset,
                    choice.appearance.as_str()
                ),
                now,
            )
            .await?;

        self.record_telemetry(&choice, now).await;
        Ok(choice)
    }

    async fn record_telemetry(&self, choice: &ThemeChoice, now: jiff::Timestamp) {
        if let Some((store, events)) = self.telemetry.get() {
            let source = if self.key == THEME_KEY {
                "owner"
            } else {
                "family"
            };
            let change_id = format!("{}:{}", self.key, now.as_nanosecond());
            if let Err(err) = store
                .record(
                    change_id,
                    choice.preset.clone(),
                    choice.appearance.as_str().to_owned(),
                    choice.accent.clone(),
                    source.to_owned(),
                    now.as_second(),
                )
                .await
            {
                tracing::debug!(%err, "failed to record theme change telemetry");
            }
            if let Some(publisher) = events
                && let Err(err) = publisher.publish(
                    "theme_changed",
                    serde_json::json!({
                        "preset": choice.preset,
                        "appearance": choice.appearance.as_str(),
                        "source": source,
                    }),
                )
            {
                tracing::debug!(%err, "failed to publish theme_changed event");
            }
        }
    }
}

/// Builds the full [`ThemePage`] response for `choice`, as served by `GET /api/theme`.
#[must_use]
pub fn page(choice: &ThemeChoice) -> ThemePage {
    let accent = choice.accent.as_deref();
    let contrast_mode = theme::contrast_mode(choice.contrast.as_str()).unwrap_or_default();
    let (light, light_contrast) =
        theme::resolve_with_contrast(&choice.preset, accent, false, contrast_mode);
    let (dark, dark_contrast) =
        theme::resolve_with_contrast(&choice.preset, accent, true, contrast_mode);
    let aa = light_contrast.is_aa() && dark_contrast.is_aa();
    ThemePage {
        version: theme::VERSION,
        choice: choice.clone(),
        tokens: TokenPair {
            light: tokens(light),
            dark: tokens(dark),
        },
        contrast: Contrast {
            light: contrast(light_contrast),
            dark: contrast(dark_contrast),
            aa,
        },
        presets: theme::PRESETS
            .iter()
            .map(|preset| Preset {
                id: preset.id.to_owned(),
                name: preset.name.to_owned(),
                tagline: Some(preset.tagline.to_owned()),
                group: Some(preset.group.to_owned()),
                light: tokens(theme::resolve(preset.id, None, false).0),
                dark: tokens(theme::resolve(preset.id, None, true).0),
            })
            .collect(),
        names: theme::NAMES.iter().map(|name| (*name).to_owned()).collect(),
        tints: theme::TINTS
            .iter()
            .map(|tint| EmberTint {
                id: tint.id.to_owned(),
                name: tint.name.to_owned(),
            })
            .collect(),
    }
}

fn tokens(palette: Palette) -> Tokens {
    let Palette {
        accent,
        accent_soft,
        on_accent,
        background,
        surface,
        surface_raised,
        border,
        text,
        muted,
        faint,
        success,
        warn,
        danger,
        info,
    } = palette;
    Tokens {
        accent,
        accent_soft,
        on_accent,
        background,
        surface,
        surface_raised,
        border,
        text,
        muted,
        faint,
        success,
        warn,
        danger,
        info,
    }
}

fn contrast(facts: theme::Contrast) -> ContrastFacts {
    ContrastFacts {
        accent_on_background: facts.accent_on_background,
        accent_on_surface: facts.accent_on_surface,
        on_accent: facts.on_accent,
        adjusted: facts.adjusted,
        asked: facts.asked,
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::ManualClock;
    use serde_json::json;

    use super::*;
    use crate::storage::MemoryThemeStorage;

    fn make_service() -> (ThemeService, Arc<MemoryThemeStorage>, Arc<ManualClock>) {
        let storage = Arc::new(MemoryThemeStorage::new());
        let clock = Arc::new(ManualClock::new("2026-10-21T10:00:00Z".parse().unwrap()));
        let svc = ThemeService::new(storage.clone(), clock.clone());
        (svc, storage, clock)
    }

    #[tokio::test]
    async fn default_choice_and_page_return_monochrome_and_aa_contrast() {
        let (svc, _, _) = make_service();
        let choice = svc.choice().await.unwrap();
        assert_eq!(choice, ThemeChoice::default());
        assert_eq!(choice.preset, "monochrome");
        let built = svc.page().await.unwrap();
        assert_eq!(built.presets[0].id, "monochrome");
        assert!(built.contrast.aa);
    }

    #[tokio::test]
    async fn change_updates_partial_fields_logs_and_supports_preview() {
        let (svc, storage, _) = make_service();
        let preview = svc
            .change(&json!({ "preset": "rose", "accent": "#FFFF00" }), true)
            .await
            .unwrap();
        assert_eq!(preview.preset, "rose");
        assert!(preview.at.is_none());
        assert_eq!(svc.choice().await.unwrap(), ThemeChoice::default());
        assert_eq!(storage.logs(), []);

        let saved = svc
            .change(
                &json!({ "preset": " Teal ", "appearance": "DARK", "accent": "#36f" }),
                false,
            )
            .await
            .unwrap();
        assert_eq!(saved.preset, "teal");
        assert_eq!(saved.appearance, Appearance::Dark);
        assert_eq!(saved.accent.as_deref(), Some("#3366FF"));
        assert!(saved.at.is_some());
        assert_eq!(
            storage.logs()[0].0,
            "The theme is now teal with #3366FF, dark"
        );

        let cleared = svc.change(&json!({ "accent": null }), false).await.unwrap();
        assert_eq!(cleared.preset, "teal");
        assert_eq!(cleared.accent, None);
    }

    #[tokio::test]
    async fn refusals_and_legacy_unknown_fields_and_person_scoping() {
        let (svc, storage, _) = make_service();
        assert!(matches!(
            svc.change(&json!([]), false).await,
            Err(ThemeError::Refused(_))
        ));
        assert!(matches!(
            svc.change(&json!({ "preset": "pink" }), false).await,
            Err(ThemeError::Refused(_))
        ));

        storage.seed_choice(
            THEME_KEY,
            ThemeChoice {
                ember_tint: "rose".to_owned(),
                density: Density::from("unknown"),
                radius: Radius::from("unknown"),
                font: Font::from("unknown"),
                contrast: ContrastMode::from("unknown"),
                chat_style: ChatStyle::from("unknown"),
                ..ThemeChoice::default()
            },
        );
        let choice = svc.choice().await.unwrap();
        assert_eq!(choice.ember_tint, "ember");
        assert_eq!(choice.density, Density::Comfortable);
        assert_eq!(choice.radius, Radius::Balanced);
        assert_eq!(choice.font, Font::Sans);
        assert_eq!(choice.contrast, ContrastMode::Standard);
        assert_eq!(choice.chat_style, ChatStyle::Open);

        let sam = svc.for_person("sam");
        sam.change(&json!({ "preset": "green" }), false)
            .await
            .unwrap();
        assert_eq!(sam.choice().await.unwrap().preset, "green");
        assert_eq!(svc.choice().await.unwrap().preset, "monochrome");
    }
}
