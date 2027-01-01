//! `GET /api/theme` and `POST /api/theme`: the page, changing the choice, previews, refusals,
//! and the state's `theme`.

use opensecond_api::error::ErrorBody;
use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_api::theme::{
    Appearance, ChatStyle, ContrastMode, Density, Font, Radius, ThemeChoice, ThemePage,
    ThemeSetReply,
};
use opensecond_db::Database;
use serde_json::json;

use crate::common::{Call, TestApp, fixture};

#[tokio::test]
pub(crate) async fn the_theme_page_matches_its_fixture() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let answer = app.call(Call::get("/api/theme").token(&session)).await;
    assert_eq!(answer.status, 200);
    let page: ThemePage = answer.read_as();
    assert_eq!(
        page.choice,
        ThemeChoice::default(),
        "monochrome, as the system is, never set"
    );
    assert_eq!(page.version, 3);
    assert_eq!(page.choice.preset, "monochrome");
    assert_eq!(page.presets[0].id, "monochrome", "the default first");
    assert_eq!(
        page.presets[0].tagline.as_deref(),
        Some("Quiet ink on white & warm charcoal")
    );
    assert_eq!(page.presets[0].group.as_deref(), Some("quiet"));
    assert!(page.contrast.aa);

    // The fixture's page for blue in dark mode, colour for colour.
    let reply: ThemeSetReply = app
        .call(
            Call::post(paths::THEME)
                .token(&session)
                .json(&json!({ "preset": "blue", "appearance": "dark" })),
        )
        .await
        .read_as();
    let expected: ThemePage = serde_json::from_value(fixture("theme_page.json")).unwrap();
    let ThemePage {
        version,
        choice,
        tokens,
        contrast,
        presets,
        names,
        tints,
    } = reply.page;
    assert_eq!(version, expected.version);
    assert_eq!(tokens, expected.tokens);
    assert_eq!(contrast, expected.contrast);
    assert_eq!(presets.len(), 17);
    for preset in &expected.presets {
        assert_eq!(
            presets.iter().find(|ours| ours.id == preset.id),
            Some(preset),
            "the fixture's presets, as listed there"
        );
    }
    assert_eq!(names, expected.names);
    assert_eq!(tints, expected.tints, "every tint, the default first");
    assert_eq!(
        (
            choice.preset,
            choice.appearance,
            choice.accent,
            choice.density,
            choice.radius,
            choice.font,
            choice.contrast,
            choice.chat_style
        ),
        (
            expected.choice.preset,
            expected.choice.appearance,
            expected.choice.accent,
            expected.choice.density,
            expected.choice.radius,
            expected.choice.font,
            expected.choice.contrast,
            expected.choice.chat_style
        )
    );
}

#[tokio::test]
pub(crate) async fn a_change_is_kept_and_the_state_carries_it() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    assert_eq!(state.theme, Some(ThemeChoice::default()));

    let answer = app
        .call(
            Call::post(paths::THEME)
                .token(&session)
                .json(&json!({ "preset": " Teal ", "appearance": "DARK", "accent": "#36f" })),
        )
        .await;
    assert_eq!(answer.status, 200);
    let reply: ThemeSetReply = answer.read_as();
    assert!(reply.ok);
    let choice = reply.page.choice.clone();
    assert_eq!(choice.preset, "teal");
    assert_eq!(choice.appearance, Appearance::Dark);
    assert_eq!(choice.accent.as_deref(), Some("#3366FF"));
    assert!(choice.at.is_some(), "a saved change has its time");
    assert_eq!(reply.page.contrast.dark.asked, "#3366FF");

    let page: ThemePage = app
        .call(Call::get(paths::THEME).token(&session))
        .await
        .read_as();
    assert_eq!(page.choice, choice);
    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    assert_eq!(state.theme, Some(choice.clone()), "the state's theme");

    // Only the fields given change; `accent: null` (or blank) is the preset's own again.
    app.advance_minutes(1);
    let reply: ThemeSetReply = app
        .call(
            Call::post(paths::THEME)
                .token(&session)
                .json(&json!({ "accent": null })),
        )
        .await
        .read_as();
    assert_eq!(reply.page.choice.preset, "teal");
    assert_eq!(reply.page.choice.appearance, Appearance::Dark);
    assert_eq!(reply.page.choice.accent, None);
    assert_ne!(
        reply.page.choice.at, choice.at,
        "a newer at: other devices fetch"
    );

    let db = Database::connect(&app.url).await.unwrap();
    let log: Vec<String> = db
        .log()
        .recent(10)
        .await
        .unwrap()
        .into_iter()
        .map(|line| line.text)
        .collect();
    assert!(
        log.iter()
            .any(|line| line == "The theme is now teal with #3366FF, dark"),
        "{log:?}"
    );
}

#[tokio::test]
pub(crate) async fn the_embers_tint_is_kept_with_the_theme() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let page: ThemePage = app
        .call(Call::get(paths::THEME).token(&session))
        .await
        .read_as();
    assert_eq!(page.choice.ember_tint, "ember", "the brand's own colours");
    let ids: Vec<&str> = page.tints.iter().map(|tint| tint.id.as_str()).collect();
    assert_eq!(ids, ["ember", "amber", "coral", "blue"]);

    let reply: ThemeSetReply = app
        .call(
            Call::post(paths::THEME)
                .token(&session)
                .json(&json!({ "preset": "green" })),
        )
        .await
        .read_as();
    assert_eq!(reply.page.choice.ember_tint, "ember", "kept by a preset");
    let reply: ThemeSetReply = app
        .call(
            Call::post(paths::THEME)
                .token(&session)
                .json(&json!({ "emberTint": " Coral " })),
        )
        .await
        .read_as();
    let choice = reply.page.choice;
    assert_eq!(
        (choice.preset.as_str(), choice.ember_tint.as_str()),
        ("green", "coral"),
        "the tint changes, the preset stays"
    );
    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    assert_eq!(
        state.theme.map(|theme| theme.ember_tint).as_deref(),
        Some("coral")
    );

    let db = Database::connect(&app.url).await.unwrap();
    let log: Vec<String> = db
        .log()
        .recent(10)
        .await
        .unwrap()
        .into_iter()
        .map(|line| line.text)
        .collect();
    assert!(
        log.iter()
            .any(|line| line == "The theme is now green, system, the ember in coral"),
        "{log:?}"
    );
    // Rose and Sage, the first tints, are no longer offered: asked, they are refused; saved,
    // they read as Ember.
    let refused = app
        .call(
            Call::post(paths::THEME)
                .token(&session)
                .json(&json!({ "emberTint": "sage" })),
        )
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text);
    let saved = ThemeChoice {
        ember_tint: "rose".to_owned(),
        ..ThemeChoice::default()
    };
    db.plugin_store("theme")
        .unwrap()
        .settings()
        .set("theme", &saved)
        .await
        .unwrap();
    let page: ThemePage = app
        .call(Call::get(paths::THEME).token(&session))
        .await
        .read_as();
    assert_eq!(
        page.choice.ember_tint, "ember",
        "an early tint reads as the default"
    );
}

#[tokio::test]
pub(crate) async fn a_preview_saves_nothing() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let reply: ThemeSetReply = app
        .call(
            Call::post(paths::THEME)
                .token(&session)
                .json(&json!({ "preset": "rose", "accent": "#FFFF00", "preview": true })),
        )
        .await
        .read_as();
    assert_eq!(reply.page.choice.preset, "rose");
    assert_eq!(reply.page.choice.at, None, "not saved: no time");
    assert!(
        reply.page.contrast.light.adjusted,
        "yellow is darkened to read on light"
    );
    assert_ne!(reply.page.tokens.light.accent, "#FFFF00");
    let page: ThemePage = app
        .call(Call::get(paths::THEME).token(&session))
        .await
        .read_as();
    assert_eq!(page.choice, ThemeChoice::default());
}

#[tokio::test]
pub(crate) async fn a_value_the_theme_does_not_take_is_400_and_changes_nothing() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    for (body, error) in [
        (
            json!({ "preset": "pink" }),
            "preset: one of monochrome, pure-black, liquid-glass, linear, raycast, arc, obsidian, nord, emerald, paper, graphite, blue, teal, green, orange, rose, purple",
        ),
        (
            json!({ "preset": 5 }),
            "preset: one of monochrome, pure-black, liquid-glass, linear, raycast, arc, obsidian, nord, emerald, paper, graphite, blue, teal, green, orange, rose, purple",
        ),
        (
            json!({ "appearance": "dim" }),
            "appearance: system, light or dark",
        ),
        (
            json!({ "preset": "green", "accent": "red" }),
            "accent: a hex colour like #3366FF (or null for the preset's own)",
        ),
        (
            json!({ "accent": 12 }),
            "accent: a hex colour like #3366FF (or null for the preset's own)",
        ),
        (
            json!({ "emberTint": "teal" }),
            "emberTint: one of ember, amber, coral, blue",
        ),
        (
            json!({ "emberTint": null }),
            "emberTint: one of ember, amber, coral, blue",
        ),
        (
            json!({ "density": "tiny" }),
            "density: compact, comfortable or spacious",
        ),
        (
            json!({ "density": null }),
            "density: compact, comfortable or spacious",
        ),
        (
            json!({ "radius": "pill" }),
            "radius: sharp, balanced or rounded",
        ),
        (
            json!({ "font": "serif" }),
            "font: sans, geometric, editorial or mono",
        ),
        (json!({ "contrast": "ultra" }), "contrast: standard or high"),
        (
            json!({ "chatStyle": "cards" }),
            "chatStyle: open or bubbles",
        ),
        (
            json!([]),
            "theme: { preset?, appearance?, accent?, emberTint?, density?, radius?, font?, contrast?, chatStyle? }",
        ),
    ] {
        let answer = app
            .call(Call::post(paths::THEME).token(&session).json(&body))
            .await;
        assert_eq!(answer.status, 400, "{body}");
        assert_eq!(
            answer.json(),
            json!({ "ok": false, "error": error }),
            "{body}"
        );
    }
    let page: ThemePage = app
        .call(Call::get(paths::THEME).token(&session))
        .await
        .read_as();
    assert_eq!(page.choice, ThemeChoice::default(), "nothing was saved");

    let huge = json!({ "preset": "x".repeat(3 * 1024 * 1024) }).to_string();
    let too_large = app
        .call(Call::post(paths::THEME).token(&session).raw(&huge))
        .await;
    assert_eq!(too_large.status, 413);
}

#[tokio::test]
pub(crate) async fn the_theme_needs_a_session() {
    let app = TestApp::new().await;
    for call in [
        Call::get(paths::THEME),
        Call::post(paths::THEME).json(&json!({ "preset": "teal" })),
    ] {
        let refused = app.call(call).await;
        assert_eq!(refused.status, 401);
        assert_eq!(
            refused.read_as::<ErrorBody>(),
            ErrorBody::sign_in_required()
        );
    }
}

#[tokio::test]
pub(crate) async fn appearance_options_partial_updates_high_contrast_and_legacy_db_rows() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let initial: ThemePage = app
        .call(Call::get(paths::THEME).token(&session))
        .await
        .read_as();

    let first: ThemeSetReply = app
        .call(Call::post(paths::THEME).token(&session).json(&json!({
            "preset": " Arc ",
            "density": " Compact ",
            "radius": "SHARP",
            "font": " Mono ",
            "contrast": "HIGH",
            "chatStyle": " Bubbles "
        })))
        .await
        .read_as();
    assert_eq!(first.page.choice.preset, "arc");
    assert_eq!(first.page.choice.density, Density::Compact);
    assert_eq!(first.page.choice.radius, Radius::Sharp);
    assert_eq!(first.page.choice.font, Font::Mono);
    assert_eq!(first.page.choice.contrast, ContrastMode::High);
    assert_eq!(first.page.choice.chat_style, ChatStyle::Bubbles);
    assert!(first.page.contrast.aa);

    // Partial update keeps untouched appearance options.
    let second: ThemeSetReply = app
        .call(
            Call::post(paths::THEME)
                .token(&session)
                .json(&json!({ "preset": "linear", "font": "editorial" })),
        )
        .await
        .read_as();
    assert_eq!(second.page.choice.preset, "linear");
    assert_eq!(second.page.choice.density, Density::Compact);
    assert_eq!(second.page.choice.radius, Radius::Sharp);
    assert_eq!(second.page.choice.font, Font::Editorial);
    assert_eq!(second.page.choice.contrast, ContrastMode::High);
    assert_eq!(second.page.choice.chat_style, ChatStyle::Bubbles);

    // High contrast boosts border, muted, and faint in both light and dark tokens.
    assert_ne!(second.page.tokens.light.border, initial.tokens.light.border);
    assert_ne!(second.page.tokens.light.muted, initial.tokens.light.muted);
    assert_ne!(second.page.tokens.light.faint, initial.tokens.light.faint);
    assert_ne!(second.page.tokens.dark.border, initial.tokens.dark.border);
    assert_ne!(second.page.tokens.dark.muted, initial.tokens.dark.muted);
    assert_ne!(second.page.tokens.dark.faint, initial.tokens.dark.faint);
    assert!(second.page.contrast.aa);

    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    assert_eq!(state.theme, Some(second.page.choice));

    // Legacy v1 DB row lacking emberTint and the 5 new appearance options loads cleanly.
    let db = Database::connect(&app.url).await.unwrap();
    db.plugin_store("theme")
        .unwrap()
        .settings()
        .set(
            "theme",
            &json!({
                "preset": "paper",
                "appearance": "dark",
                "accent": null,
                "at": null
            }),
        )
        .await
        .unwrap();
    let legacy_page: ThemePage = app
        .call(Call::get(paths::THEME).token(&session))
        .await
        .read_as();
    assert_eq!(legacy_page.choice.preset, "paper");
    assert_eq!(legacy_page.choice.appearance, Appearance::Dark);
    assert_eq!(legacy_page.choice.ember_tint, "ember");
    assert_eq!(legacy_page.choice.density, Density::Comfortable);
    assert_eq!(legacy_page.choice.radius, Radius::Balanced);
    assert_eq!(legacy_page.choice.font, Font::Sans);
    assert_eq!(legacy_page.choice.contrast, ContrastMode::Standard);
    assert_eq!(legacy_page.choice.chat_style, ChatStyle::Open);
}
