//! Settings, the activity log and events against a real SQLite database.

use opensecond_core::RoomId;
use opensecond_core::event::NewEvent;
use opensecond_db::{DbError, SettingKey};
use serde::{Deserialize, Serialize};

use crate::common::{at, database};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Shown {
    hide_goals: bool,
}

const SHOWN: SettingKey<Shown> = SettingKey::new("shown");

#[tokio::test]
async fn a_setting_is_kept_as_its_type_until_it_changes() {
    let (_dir, db) = database().await;
    let settings = db.settings();
    assert_eq!(settings.get(&SHOWN).await.unwrap(), None);
    settings
        .set(&SHOWN, &Shown { hide_goals: true })
        .await
        .unwrap();
    assert_eq!(
        settings.get(&SHOWN).await.unwrap(),
        Some(Shown { hide_goals: true })
    );
    settings
        .set(&SHOWN, &Shown { hide_goals: false })
        .await
        .unwrap();
    assert_eq!(
        settings
            .get_or(&SHOWN, Shown { hide_goals: true })
            .await
            .unwrap(),
        Shown { hide_goals: false }
    );
    assert!(settings.remove(&SHOWN).await.unwrap());
    assert!(!settings.remove(&SHOWN).await.unwrap());
    assert_eq!(settings.get(&SHOWN).await.unwrap(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_update_reads_and_writes_at_once_so_a_taken_entry_goes_to_one_caller() {
    let (_dir, db) = database().await;
    let links: SettingKey<Vec<String>> = SettingKey::new("links");
    let settings = db.settings();
    let added = settings
        .update(&links, Vec::new(), |all| {
            all.push("one".to_owned());
            all.len()
        })
        .await
        .unwrap();
    assert_eq!(added, 1, "the fallback stands in for a value never set");
    let takers = (0..8).map(|_| {
        let settings = db.settings();
        let links = links.clone();
        tokio::spawn(async move { settings.update(&links, Vec::new(), Vec::pop).await.unwrap() })
    });
    let mut taken = Vec::new();
    for taker in takers {
        taken.extend(taker.await.unwrap());
    }
    assert_eq!(taken, ["one"]);
    assert_eq!(settings.get(&links).await.unwrap(), Some(Vec::new()));
}

#[tokio::test]
async fn null_is_no_value_and_a_value_of_another_type_is_an_error() {
    let (_dir, db) = database().await;
    let settings = db.settings();
    let raw: SettingKey<Option<u32>> = SettingKey::new("shown");
    settings.set(&raw, &None).await.unwrap();
    assert_eq!(settings.get(&SHOWN).await.unwrap(), None);
    settings.set(&raw, &Some(3)).await.unwrap();
    assert!(matches!(
        settings.get(&SHOWN).await,
        Err(DbError::Setting { key, .. }) if key == "shown"
    ));
    let per_person: SettingKey<u32> = SettingKey::named(format!("count:{}", "guest"));
    settings.set(&per_person, &7).await.unwrap();
    assert_eq!(settings.get(&per_person).await.unwrap(), Some(7));
}

#[tokio::test]
async fn the_log_lists_the_newest_first() {
    let (_dir, db) = database().await;
    let log = db.log();
    let first = log.add("Paused the assistant", at(1)).await.unwrap();
    log.add("Resumed it", at(2)).await.unwrap();
    let lines = log.recent(40).await.unwrap();
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, ["Resumed it", "Paused the assistant"]);
    assert_eq!(lines[1], first);
    assert_eq!(lines[1].at, at(1));
    assert_eq!(log.recent(1).await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_event_with_a_key_happens_once() {
    let (_dir, db) = database().await;
    let events = db.events();
    let event = NewEvent::new(RoomId::MAIN, "plan", "The build is ready").once("build:7");
    let stored = events.add(event.clone(), at(1)).await.unwrap().unwrap();
    assert_eq!(stored.key.as_deref(), Some("build:7"));
    assert_eq!(stored.at, at(1));
    assert!(!stored.handled);
    assert_eq!(events.add(event, at(2)).await.unwrap(), None);
    assert!(events.exists("build:7").await.unwrap());
    assert!(!events.exists("build:8").await.unwrap());
    // Without a key, every event is stored.
    let plain = NewEvent::new(RoomId::MAIN, "plan", "Again");
    assert!(events.add(plain.clone(), at(3)).await.unwrap().is_some());
    assert!(events.add(plain, at(4)).await.unwrap().is_some());
    assert_eq!(events.count_waiting().await.unwrap(), 3);
}

#[tokio::test]
async fn a_room_reads_its_waiting_events_once() {
    let (_dir, db) = database().await;
    let events = db.events();
    let first = events
        .add(NewEvent::new(RoomId::MAIN, "fact", "One"), at(1))
        .await
        .unwrap()
        .unwrap();
    let mut quiet = NewEvent::new(RoomId::MAIN, "fact", "Kept quiet");
    quiet.handled = true;
    events.add(quiet, at(2)).await.unwrap();
    let second = events
        .add(NewEvent::new(RoomId::MAIN, "whatsapp", "Two"), at(3))
        .await
        .unwrap()
        .unwrap();
    let waiting = events.waiting(RoomId::MAIN, 100).await.unwrap();
    assert_eq!(waiting, [first.clone(), second.clone()]);
    assert_eq!(
        events.handle_through(RoomId::MAIN, first.id).await.unwrap(),
        1
    );
    assert_eq!(events.waiting(RoomId::MAIN, 100).await.unwrap(), [second]);
    assert_eq!(events.handle_kind("whatsapp").await.unwrap(), 1);
    assert_eq!(events.count_waiting().await.unwrap(), 0);
    // An event for a room that does not exist is refused.
    assert!(
        events
            .add(NewEvent::new(RoomId::new(99), "fact", "Nowhere"), at(4))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_rooms_whose_news_waits_longest_come_first_and_a_failed_wake_puts_events_back() {
    let (_dir, db) = database().await;
    let events = db.events();
    let blog = db.rooms().create("Blog", at(0)).await.unwrap().id;
    let told = |room: RoomId, text: &'static str, n: i64| {
        let events = events.clone();
        async move {
            events
                .add(NewEvent::new(room, "thread", text), at(n))
                .await
                .unwrap()
                .unwrap()
        }
    };
    let first = told(blog, "The redesign is done", 1).await;
    let main = told(RoomId::MAIN, "A recheck", 2).await;
    let second = told(blog, "The math note is done", 3).await;
    assert_eq!(
        events.waiting_rooms().await.unwrap(),
        [(blog, first.id), (RoomId::MAIN, main.id)],
        "Blog's news is the oldest, whatever the rooms' own order"
    );

    // A wake read Blog's two events, then could not start: both wait again, and only they.
    assert_eq!(events.handle_through(blog, second.id).await.unwrap(), 2);
    assert_eq!(
        events.waiting_rooms().await.unwrap(),
        [(RoomId::MAIN, main.id)]
    );
    assert_eq!(
        events
            .unhandle(blog, &[first.id, second.id, main.id])
            .await
            .unwrap(),
        2,
        "another room's event is left as it was"
    );
    assert_eq!(
        events.waiting(blog, 10).await.unwrap(),
        [first.clone(), second]
    );
    assert_eq!(events.unhandle(blog, &[]).await.unwrap(), 0);
    assert_eq!(
        events.waiting_rooms().await.unwrap(),
        [(blog, first.id), (RoomId::MAIN, main.id)]
    );
}

#[tokio::test]
async fn room_target_agent_session_and_hut_unattended_keys_round_trip() {
    let (_dir, db) = database().await;
    let settings = db.settings();
    let room = RoomId::new(3);
    let target_key: SettingKey<String> = opensecond_db::room_target_key(room);
    let session_key: SettingKey<String> = opensecond_db::agent_session_key(room);
    let unattended_key = opensecond_db::hut_unattended_key("workstation");

    assert_eq!(target_key.name(), "roomTarget:3");
    assert_eq!(session_key.name(), "agentSession:3");
    assert_eq!(unattended_key.name(), "hutUnattended:workstation");

    settings.set(&target_key, &"auto".to_owned()).await.unwrap();
    settings
        .set(&session_key, &"r-1234".to_owned())
        .await
        .unwrap();
    settings.set(&unattended_key, &true).await.unwrap();

    assert_eq!(
        settings.get(&target_key).await.unwrap().as_deref(),
        Some("auto")
    );
    assert_eq!(
        settings.get(&session_key).await.unwrap().as_deref(),
        Some("r-1234")
    );
    assert_eq!(settings.get(&unattended_key).await.unwrap(), Some(true));
}

#[tokio::test]
async fn usage_accounts_round_trip_provider_and_opt_in() {
    use opensecond_core::account::{AccountUse, PROVIDER_CLAUDE};

    let (_dir, db) = database().await;
    let usage = db.usage();
    let claude = AccountUse::new("build", "max-1", "Max 1");
    let mut api_key = AccountUse::new("build", "openrouter", "OpenRouter");
    api_key.provider = "api".to_owned();
    api_key.opt_in = true;
    api_key.logged_in = true;

    usage
        .replace("build", &[claude, api_key], at(10))
        .await
        .unwrap();
    let stored = usage.all().await.unwrap();
    assert_eq!(stored.len(), 2);
    let first = stored.iter().find(|a| a.id == "max-1").unwrap();
    assert_eq!(first.provider, PROVIDER_CLAUDE);
    assert!(!first.opt_in);
    let second = stored.iter().find(|a| a.id == "openrouter").unwrap();
    assert_eq!(second.provider, "api");
    assert!(second.opt_in);
}

#[tokio::test]
async fn deleting_an_account_forgets_it_on_one_machine_or_all() {
    use opensecond_core::account::AccountUse;

    let (_dir, db) = database().await;
    let usage = db.usage();
    let on = |machine: &str, id: &str| AccountUse::new(machine, id, id);
    usage
        .replace(
            "build",
            &[on("build", "max-1"), on("build", "max-2")],
            at(10),
        )
        .await
        .unwrap();
    usage
        .replace("laptop", &[on("laptop", "max-1")], at(10))
        .await
        .unwrap();

    assert_eq!(
        usage.delete_account("max-1", Some("build")).await.unwrap(),
        1
    );
    let left: Vec<(String, String)> = usage
        .all()
        .await
        .unwrap()
        .into_iter()
        .map(|a| (a.machine, a.id))
        .collect();
    assert_eq!(
        left,
        [
            ("build".to_owned(), "max-2".to_owned()),
            ("laptop".to_owned(), "max-1".to_owned())
        ]
    );
    assert_eq!(usage.delete_account("max-1", None).await.unwrap(), 1);
    assert_eq!(usage.delete_account("max-1", None).await.unwrap(), 0);
    assert_eq!(usage.all().await.unwrap().len(), 1);
}

#[tokio::test]
async fn external_memory_settings_default_off_and_round_trip() {
    use opensecond_core::SpaceId;
    use opensecond_core::memory::external::ExternalMemorySettings;

    let (_dir, db) = database().await;
    let settings = db.settings();
    let initial = settings.external_memory_settings().await.unwrap();
    assert!(!initial.external_memory_enabled);
    assert_eq!(initial.allowed_spaces, []);

    let updated = ExternalMemorySettings {
        external_memory_enabled: true,
        allowed_spaces: vec![
            SpaceId::new(2),
            SpaceId::new(2),
            SpaceId::new(0),
            SpaceId::PERSONAL,
        ],
    };
    settings
        .set_external_memory_settings(&updated)
        .await
        .unwrap();
    assert_eq!(
        settings.external_memory_settings().await.unwrap(),
        ExternalMemorySettings {
            external_memory_enabled: true,
            allowed_spaces: vec![SpaceId::new(2), SpaceId::PERSONAL],
        }
    );

    settings
        .set_external_memory_settings(&ExternalMemorySettings {
            external_memory_enabled: false,
            allowed_spaces: vec![SpaceId::new(2)],
        })
        .await
        .unwrap();
    let disabled = settings.external_memory_settings().await.unwrap();
    assert!(!disabled.external_memory_enabled);
    assert_eq!(disabled.allowed_spaces, vec![SpaceId::new(2)]);
    assert!(!disabled.allows_space(SpaceId::new(2)));
}
