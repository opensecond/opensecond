//! The request types' validation rules (the `validate` feature).

use garde::Validate;
use opensecond_api::answers::AnswerRequest;
use opensecond_api::auth::{PairRequest, RefreshRequest};
use opensecond_api::chat::HistoryQuery;
use opensecond_api::chrome::ChromeAction;
use opensecond_api::ids::{MessageId, RoomId, TaskId};
use opensecond_api::live::RoomQuery;
use opensecond_api::runner::pairing::{NewRunnerCode, PairRunner};
use opensecond_api::seen::SeenRequest;
use opensecond_api::settings::SettingsRequest;
use opensecond_api::switches::SwitchAction;
use opensecond_api::talk::TalkRequest;
use opensecond_api::theme::{AccentChange, ThemeChange};
use opensecond_api::uploads::UploadQuery;
use opensecond_api::wake::EventRequest;
use serde_json::json;

use crate::support::{from_value, read};

/// The fixture with one field replaced fails validation.
fn fails<T: Validate<Context = ()> + serde::de::DeserializeOwned>(
    name: &str,
    field: &str,
    value: &serde_json::Value,
) {
    let mut body = crate::support::fixture(name);
    body[field] = value.clone();
    let request: T = from_value(body);
    assert!(
        request.validate().is_err(),
        "{name} with {field} = {value} should be refused"
    );
}

#[test]
fn the_fixtures_are_valid() {
    read::<PairRequest>("pair_request.json").validate().unwrap();
    read::<RefreshRequest>("refresh_request.json")
        .validate()
        .unwrap();
    read::<TalkRequest>("talk_request.json").validate().unwrap();
    read::<SeenRequest>("seen_request.json").validate().unwrap();
    read::<AnswerRequest>("answer_request.json")
        .validate()
        .unwrap();
    read::<ThemeChange>("theme_change.json").validate().unwrap();
    for name in ["settings_fact_set.json", "settings_task_set.json"] {
        read::<SettingsRequest>(name).validate().unwrap();
    }
    read::<SwitchAction>("switch_request.json")
        .validate()
        .unwrap();
    read::<ChromeAction>("chrome_request.json")
        .validate()
        .unwrap();
}

#[test]
fn a_change_names_what_it_changes() {
    fails::<SwitchAction>("switch_request.json", "name", &json!("  "));
    fails::<ChromeAction>("chrome_request.json", "label", &json!(""));
    fails::<ChromeAction>("chrome_request.json", "label", &json!("x".repeat(25)));
    fails::<ChromeAction>("chrome_request.json", "label", &json!("!!!"));
    fails::<ChromeAction>("chrome_request.json", "id", &json!(0));
    let mut fact = crate::support::fixture("settings_fact_set.json");
    fact["factSet"]["text"] = json!(" ");
    assert!(from_value::<SettingsRequest>(fact).validate().is_err());
}

#[test]
fn talk_needs_text_or_a_file() {
    use opensecond_api::talk::{MAX_REPLY_QUOTES, QuoteInput};

    TalkRequest::text(RoomId::MAIN, "Hello").validate().unwrap();
    assert!(TalkRequest::text(RoomId::MAIN, "  \n").validate().is_err());
    let mut with_file: TalkRequest = read("talk_request.json");
    with_file.text = String::new();
    with_file.validate().unwrap();
    fails::<TalkRequest>("talk_request.json", "room", &json!(0));
    fails::<TalkRequest>("talk_request.json", "replyTo", &json!(-1));
    fails::<TalkRequest>("talk_request.json", "text", &json!("x".repeat(100_001)));

    let max_quote = "q".repeat(opensecond_api::talk::REPLY_QUOTE_MAX);
    TalkRequest::text(RoomId::MAIN, "Ok")
        .with_reply_to(MessageId::new(1))
        .with_reply_quote(max_quote.clone())
        .validate()
        .unwrap();
    let mut too_long = TalkRequest::text(RoomId::MAIN, "Too long").with_reply_to(MessageId::new(1));
    too_long.reply_quote = Some("q".repeat(opensecond_api::talk::REPLY_QUOTE_MAX + 1));
    assert!(too_long.validate().is_err());

    let ok_steer = opensecond_api::task_thread::ThreadSteerRequest {
        text: "Steer".to_owned(),
        files: Vec::new(),
        reply_to: Some(MessageId::new(1)),
        reply_quote: Some(max_quote.clone()),
        quotes: Vec::new(),
    };
    ok_steer.validate().unwrap();
    let bad_steer = opensecond_api::task_thread::ThreadSteerRequest {
        reply_quote: Some("q".repeat(opensecond_api::talk::REPLY_QUOTE_MAX + 1)),
        ..ok_steer
    };
    assert!(bad_steer.validate().is_err());

    let eight_quotes: Vec<QuoteInput> = (1..=MAX_REPLY_QUOTES)
        .map(|i| QuoteInput::excerpt(MessageId::new(i64::try_from(i).unwrap()), max_quote.clone()))
        .collect();
    TalkRequest::text(RoomId::MAIN, "Eight quotes ok")
        .with_quotes(eight_quotes.clone())
        .validate()
        .unwrap();

    let mut nine_quotes = eight_quotes.clone();
    nine_quotes.push(QuoteInput::message(MessageId::new(9)));
    assert!(
        TalkRequest::text(RoomId::MAIN, "Nine quotes rejected")
            .with_quotes(nine_quotes.clone())
            .validate()
            .is_err()
    );
    assert!(
        TalkRequest::text(RoomId::MAIN, "Bad id rejected")
            .with_quotes(vec![QuoteInput::message(MessageId::new(0))])
            .validate()
            .is_err()
    );
    assert!(
        TalkRequest::text(RoomId::MAIN, "Too long excerpt rejected")
            .with_quotes(vec![QuoteInput::excerpt(
                MessageId::new(1),
                "q".repeat(opensecond_api::talk::REPLY_QUOTE_MAX + 1),
            )])
            .validate()
            .is_err()
    );

    let ok_multi_steer = opensecond_api::task_thread::ThreadSteerRequest {
        text: "Steer multi".to_owned(),
        files: Vec::new(),
        reply_to: None,
        reply_quote: None,
        quotes: eight_quotes,
    };
    ok_multi_steer.validate().unwrap();
    let too_many_steer = opensecond_api::task_thread::ThreadSteerRequest {
        quotes: nine_quotes,
        ..ok_multi_steer
    };
    assert!(too_many_steer.validate().is_err());
}

#[test]
fn talk_may_be_only_commented_quotes() {
    use opensecond_api::talk::{QUOTE_COMMENT_MAX, QuoteInput};

    let commented = vec![QuoteInput::excerpt(MessageId::new(1), "a line").with_comment("why?")];
    TalkRequest::text(RoomId::MAIN, "")
        .with_quotes(commented.clone())
        .validate()
        .unwrap();
    assert!(
        TalkRequest::text(RoomId::MAIN, " ")
            .with_quotes(vec![QuoteInput::excerpt(MessageId::new(1), "a line")])
            .validate()
            .is_err()
    );
    assert!(
        TalkRequest::text(RoomId::MAIN, "")
            .with_quotes(vec![QuoteInput {
                comment: Some("  ".to_owned()),
                ..QuoteInput::message(MessageId::new(1))
            }])
            .validate()
            .is_err()
    );
    assert!(
        TalkRequest::text(RoomId::MAIN, "Too long comment")
            .with_quotes(vec![QuoteInput {
                comment: Some("c".repeat(QUOTE_COMMENT_MAX + 1)),
                ..QuoteInput::message(MessageId::new(1))
            }])
            .validate()
            .is_err()
    );
    opensecond_api::task_thread::ThreadSteerRequest {
        text: String::new(),
        files: Vec::new(),
        reply_to: None,
        reply_quote: None,
        quotes: commented,
    }
    .validate()
    .unwrap();
}

#[test]
fn talk_files_are_the_servers_own() {
    let mut body = crate::support::fixture("talk_request.json");
    body["files"][0]["path"] = json!("/data/uploads/../secrets");
    assert!(from_value::<TalkRequest>(body.clone()).validate().is_err());
    body["files"][0].as_object_mut().unwrap().remove("path");
    assert!(
        from_value::<TalkRequest>(body).validate().is_err(),
        "a file sent back needs its path"
    );
}

#[test]
fn pairing_needs_a_code_and_short_names() {
    fails::<PairRequest>("pair_request.json", "code", &json!("   "));
    fails::<PairRequest>("pair_request.json", "code", &json!("A".repeat(33)));
    fails::<PairRequest>("pair_request.json", "install", &json!("i".repeat(65)));
    fails::<PairRequest>("pair_request.json", "name", &json!("n".repeat(61)));
    fails::<PairRequest>("pair_request.json", "model", &json!("m".repeat(41)));
    let mut body = crate::support::fixture("pair_request.json");
    body["name"] = json!("😀".repeat(30));
    from_value::<PairRequest>(body).validate().unwrap();
}

#[test]
fn a_runner_pairs_with_a_code_a_name_and_an_address() {
    read::<PairRunner>("runner_pair_request.json")
        .validate()
        .unwrap();
    fails::<PairRunner>("runner_pair_request.json", "code", &json!(" "));
    fails::<PairRunner>("runner_pair_request.json", "code", &json!("A".repeat(33)));
    fails::<PairRunner>("runner_pair_request.json", "name", &json!("build box"));
    fails::<PairRunner>("runner_pair_request.json", "name", &json!("codes"));
    fails::<PairRunner>(
        "runner_pair_request.json",
        "url",
        &json!("build.example.com"),
    );
    for connect_only in ["", "connect"] {
        let mut body = crate::support::fixture("runner_pair_request.json");
        body["url"] = json!(connect_only);
        from_value::<PairRunner>(body).validate().unwrap();
    }
    fails::<PairRunner>("runner_pair_request.json", "url", &json!("connected"));
    fails::<PairRunner>("runner_pair_request.json", "place", &json!("p".repeat(61)));
    fails::<PairRunner>("runner_pair_request.json", "place", &json!("Build\nbox"));
    fails::<PairRunner>(
        "runner_pair_request.json",
        "platform",
        &json!("p".repeat(41)),
    );
    fails::<PairRunner>("runner_pair_request.json", "platform", &json!(" "));
    fails::<PairRunner>(
        "runner_pair_request.json",
        "version",
        &json!("v".repeat(41)),
    );
    fails::<PairRunner>("runner_pair_request.json", "version", &json!("1.4\n"));
    from_value::<NewRunnerCode>(json!({})).validate().unwrap();
    from_value::<NewRunnerCode>(json!({ "server": "http://192.0.2.10:18990" }))
        .validate()
        .unwrap();
    for bad in [
        "opensecond.example.com",
        "https://opensecond.example.com/?a=1",
        "https://",
    ] {
        assert!(
            from_value::<NewRunnerCode>(json!({ "server": bad }))
                .validate()
                .is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_refresh_needs_a_token() {
    fails::<RefreshRequest>("refresh_request.json", "refresh", &json!(""));
}

#[test]
fn rooms_and_tasks_are_positive_ids() {
    fails::<SeenRequest>("seen_request.json", "room", &json!(-3));
    fails::<AnswerRequest>("answer_request.json", "taskDecide", &json!(0));
    fails::<AnswerRequest>("answer_request.json", "choice", &json!(" "));
    assert!(
        HistoryQuery::before(RoomId::MAIN, MessageId::new(0))
            .validate()
            .is_err()
    );
    HistoryQuery::after(RoomId::new(2), MessageId::new(7))
        .validate()
        .unwrap();
    assert!(RoomQuery::new(RoomId::new(0)).validate().is_err());
    RoomQuery::default().validate().unwrap();
    AnswerRequest::new(TaskId::new(1), "Done")
        .validate()
        .unwrap();
}

#[test]
fn a_theme_change_is_checked() {
    fails::<ThemeChange>("theme_change.json", "appearance", &json!("sepia"));
    fails::<ThemeChange>("theme_change.json", "accent", &json!("blue"));
    fails::<ThemeChange>("theme_change.json", "preset", &json!(""));
    fails::<ThemeChange>("theme_change.json", "emberTint", &json!(""));
    fails::<ThemeChange>("theme_change.json", "emberTint", &json!("x".repeat(33)));
    fails::<ThemeChange>("theme_change.json", "density", &json!("dense"));
    fails::<ThemeChange>("theme_change.json", "radius", &json!("pill"));
    fails::<ThemeChange>("theme_change.json", "font", &json!("comic"));
    fails::<ThemeChange>("theme_change.json", "contrast", &json!("ultra"));
    fails::<ThemeChange>("theme_change.json", "chatStyle", &json!("cards"));
    let change = ThemeChange {
        accent: AccentChange::Set("#36f".to_owned()),
        ..ThemeChange::default()
    };
    change.validate().unwrap();
}

#[test]
fn any_upload_name_is_taken() {
    UploadQuery::new("photo.png").validate().unwrap();
    let unnamed: UploadQuery = serde_json::from_value(json!({})).unwrap();
    assert_eq!(unnamed.name, "file");
    unnamed.validate().unwrap();
}

#[test]
fn a_project_change_and_a_device_sign_out_need_real_ids() {
    use opensecond_api::auth::RevokeRequest;
    use opensecond_api::projects::ProjectSetRequest;

    read::<ProjectSetRequest>("project_set_request.json")
        .validate()
        .unwrap();
    read::<RevokeRequest>("auth_revoke_request.json")
        .validate()
        .unwrap();
    fails::<RevokeRequest>("auth_revoke_request.json", "authRevoke", &json!(0));
    let mut body = crate::support::fixture("project_set_request.json");
    body["projectSet"]["id"] = json!(0);
    assert!(from_value::<ProjectSetRequest>(body).validate().is_err());
}

#[test]
fn a_chrome_name_and_a_pause_of_up_to_ten_minutes_pass() {
    let mut body = crate::support::fixture("chrome_request.json");
    body["label"] = json!("  My   work laptop 2026  ");
    from_value::<ChromeAction>(body).validate().unwrap();
    for minutes in [0, 10] {
        let pause: ChromeAction =
            from_value(json!({ "kind": "pause", "id": 2, "minutes": minutes }));
        pause.validate().unwrap();
    }
    let longer: ChromeAction = from_value(json!({ "kind": "pause", "id": 2, "minutes": 11 }));
    assert!(longer.validate().is_err());
    let stop: ChromeAction = from_value(json!({ "kind": "stop", "id": 2 }));
    assert!(matches!(stop, ChromeAction::Pause { minutes: None, .. }));
}

#[test]
fn a_dark_request_needs_text() {
    use opensecond_api::dark::DarkRequest;

    read::<DarkRequest>("dark_request.json").validate().unwrap();
    fails::<DarkRequest>("dark_request.json", "text", &json!("\n"));
}

#[test]
fn an_event_has_bounded_text_and_a_plain_kind() {
    let event = |body: serde_json::Value| -> EventRequest { from_value(body) };
    event(json!({ "text": "The backup finished", "kind": "backup_2" }))
        .validate()
        .unwrap();
    event(json!({ "text": "é".repeat(100_000) }))
        .validate()
        .unwrap();
    assert!(
        event(json!({ "text": "é".repeat(100_001) }))
            .validate()
            .is_err()
    );
    event(json!({ "text": "x", "kind": "k".repeat(32) }))
        .validate()
        .unwrap();
    for kind in [
        "k".repeat(33),
        "x] done\n- [checkin".to_owned(),
        "Backup".to_owned(),
        "a b".to_owned(),
    ] {
        assert!(
            event(json!({ "text": "x", "kind": kind }))
                .validate()
                .is_err(),
            "{kind}"
        );
    }
}

#[test]
fn task_thread_requests_validate_text_and_bounds() {
    use opensecond_api::task_thread::{BranchTaskRequest, ThreadSteerRequest, TrackSessionRequest};

    BranchTaskRequest::default().validate().unwrap();
    let long_title = BranchTaskRequest {
        title: Some("a".repeat(501)),
        ..BranchTaskRequest::default()
    };
    assert!(long_title.validate().is_err());

    let track_default = TrackSessionRequest::default();
    track_default.validate().unwrap();
    let bad_room = TrackSessionRequest {
        room: RoomId::new(0),
        title: None,
    };
    assert!(bad_room.validate().is_err());

    let blank_steer = ThreadSteerRequest {
        text: "   ".to_owned(),
        files: Vec::new(),
        reply_to: None,
        reply_quote: None,
        quotes: Vec::new(),
    };
    assert!(blank_steer.validate().is_err());
    let ok_steer = ThreadSteerRequest {
        text: "Please check logs".to_owned(),
        files: Vec::new(),
        reply_to: None,
        reply_quote: None,
        quotes: Vec::new(),
    };
    ok_steer.validate().unwrap();
}

#[test]
fn node_card_and_link_requests_validate_bounds() {
    use opensecond_api::node::{
        CARD_MAX_CHARS, LINK_NOTE_MAX_CHARS, LinkKind, SetNodeCardRequest, SetNodeLinkRequest,
    };

    SetNodeCardRequest {
        summary: "Goal: ship cursor pagination".to_owned(),
    }
    .validate()
    .unwrap();
    assert!(
        SetNodeCardRequest {
            summary: "   \n ".to_owned(),
        }
        .validate()
        .is_err()
    );
    assert!(
        SetNodeCardRequest {
            summary: "é".repeat(CARD_MAX_CHARS + 1),
        }
        .validate()
        .is_err()
    );
    SetNodeCardRequest {
        summary: "é".repeat(CARD_MAX_CHARS),
    }
    .validate()
    .unwrap();

    SetNodeLinkRequest {
        to: RoomId::new(2),
        kind: LinkKind::DependsOn,
        note: Some("é".repeat(LINK_NOTE_MAX_CHARS)),
    }
    .validate()
    .unwrap();
    assert!(
        SetNodeLinkRequest {
            to: RoomId::new(0),
            kind: LinkKind::DependsOn,
            note: None,
        }
        .validate()
        .is_err()
    );
    assert!(
        SetNodeLinkRequest {
            to: RoomId::new(2),
            kind: LinkKind::Informs,
            note: Some("é".repeat(LINK_NOTE_MAX_CHARS + 1)),
        }
        .validate()
        .is_err()
    );
}

#[test]
fn pool_write_history_query_and_preferences_validate_bounds() {
    use opensecond_api::pools::{FailoverHistoryQuery, PoolMemberWrite, PoolWrite};
    use opensecond_api::providers::ProviderDriver;
    use opensecond_api::providers::picker::{ModelKey, PickerChange, ProviderPreferences};

    let valid_pool = PoolWrite {
        id: Some("codex-home".to_owned()),
        label: "Codex Home".to_owned(),
        continuation_family: "codex:~/.codex".to_owned(),
        driver: ProviderDriver::Codex,
        device: Some("runner".to_owned()),
        groups: Vec::new(),
        groups_only: false,
        enabled: true,
        default_cooldown_secs: Some(300),
        relink_on_failover: Some(true),
        members: vec![PoolMemberWrite {
            instance_id: "codex-1".to_owned(),
            device: "runner".to_owned(),
            order: 0,
            groups: Vec::new(),
            groups_only: false,
            opt_in: false,
            enabled: true,
        }],
    };
    valid_pool.validate().unwrap();

    let bad_cooldown = PoolWrite {
        default_cooldown_secs: Some(10),
        ..valid_pool.clone()
    };
    assert!(bad_cooldown.validate().is_err());

    let bad_label = PoolWrite {
        label: String::new(),
        ..valid_pool
    };
    assert!(bad_label.validate().is_err());

    FailoverHistoryQuery {
        limit: Some(50),
        before: Some(10),
        ..FailoverHistoryQuery::default()
    }
    .validate()
    .unwrap();
    assert!(
        FailoverHistoryQuery {
            limit: Some(500),
            ..FailoverHistoryQuery::default()
        }
        .validate()
        .is_err()
    );

    let too_many_favs: Vec<ModelKey> = (0..33)
        .map(|i| ModelKey {
            instance_id: "personal".to_owned(),
            model: format!("m-{i}"),
        })
        .collect();
    assert!(
        ProviderPreferences {
            favorites: too_many_favs.clone(),
            ..ProviderPreferences::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        PickerChange {
            favorites: Some(too_many_favs),
            ..PickerChange::default()
        }
        .validate()
        .is_err()
    );
}
