//! Recall orchestration: source document builders, ADR 0034 tombstone filtering, forgetting
//! word rarity analysis, rank-fusion deduplication, and DTO formatting.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::RoomId;
use opensecond_core::memory::cut;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::forget::{Rarity, Tombstone, distinctive};
use opensecond_core::memory::iso;
use opensecond_core::memory::notes::{NoteAuthor, hour_minute};
use opensecond_core::memory::recall::{
    Doc, Found, NewDoc, UNCONFIRMED, fuse_with_recency, sameness, source, trust,
};
use opensecond_core::messaging::voice::{VoiceNote, VoiceSource};

use crate::dto::{MemoryRecallHitView, MemoryRecallSearchResponse};

/// Filters out candidate recall documents that match any forgotten tombstone.
#[must_use]
pub fn admit_docs(mut docs: Vec<NewDoc>, tombstones: &[Tombstone]) -> Vec<NewDoc> {
    if !tombstones.is_empty() {
        docs.retain(|doc| {
            let said = format!("{}\n{}", doc.title, doc.text);
            !tombstones.iter().any(|tomb| tomb.matches(&said))
        });
    }
    docs
}

/// Computes distinctive and key words for `fact` given index piece count and per-word document
/// frequencies.
#[must_use]
pub fn classify_forget_words<S: BuildHasher>(
    fact: &Fact,
    total_pieces: u64,
    word_counts: &HashMap<String, u64, S>,
) -> (Vec<String>, Vec<String>) {
    let said = [
        Some(fact.title.as_str()),
        Some(fact.text.as_str()),
        fact.now.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n");
    let (rare_below, key_below) = ((total_pieces / 100).max(20), (total_pieces / 1000).max(5));
    distinctive(&said, |word| {
        let count = word_counts.get(word).copied().unwrap_or(0);
        if count <= key_below {
            Rarity::Key
        } else if count <= rare_below {
            Rarity::Rare
        } else {
            Rarity::Common
        }
    })
}

/// Filters candidate FTS matches down to non-fact record pieces matching the distinctive
/// tombstone rule.
#[must_use]
pub fn filter_saying_docs(candidates: Vec<Doc>, words: &[String], keys: &[String]) -> Vec<Doc> {
    if words.is_empty() {
        return Vec::new();
    }
    let tomb = Tombstone::new("", words, keys);
    candidates
        .into_iter()
        .filter(|doc| doc.source != source::FACT)
        .filter(|doc| tomb.matches(&format!("{}\n{}", doc.title, doc.text)))
        .collect()
}

/// Applies reciprocal rank fusion across candidate lists, with a gentle recency boost seen from
/// `now` (`fuse_with_recency`), and deduplicates near-identical text: at most `limit` hits,
/// best first, each with its score.
#[must_use]
pub fn rank_and_dedup<S: BuildHasher>(
    lists: &[Vec<i64>],
    docs: &HashMap<i64, Doc, S>,
    limit: usize,
    now: Timestamp,
) -> Vec<(Doc, f64)> {
    let ranked = fuse_with_recency(lists, |id| docs.get(&id).and_then(|doc| doc.at), now);
    let mut seen = HashSet::new();
    let mut hits = Vec::new();
    for (id, score) in ranked {
        if hits.len() >= limit {
            break;
        }
        let Some(doc) = docs.get(&id) else {
            continue;
        };
        if seen.insert(sameness(&doc.text)) {
            hits.push((doc.clone(), score));
        }
    }
    hits
}

/// [`rank_and_dedup`]'s hits without their scores.
#[must_use]
pub fn fuse_and_dedup<S: BuildHasher>(
    lists: &[Vec<i64>],
    docs: &HashMap<i64, Doc, S>,
    limit: usize,
    now: Timestamp,
) -> Vec<Doc> {
    rank_and_dedup(lists, docs, limit, now)
        .into_iter()
        .map(|(doc, _)| doc)
        .collect()
}

/// Builds a recall [`NewDoc`] representing a quick note or assistant diary entry.
#[must_use]
pub fn build_note_doc(
    uid: &str,
    who: NoteAuthor,
    day: &str,
    at: Timestamp,
    text: String,
    zone: &TimeZone,
) -> NewDoc {
    let title = match who {
        NoteAuthor::Assistant => format!("The assistant's diary entry for {day}"),
        NoteAuthor::Owner => format!("Quick note, {day} {}", hour_minute(at, zone)),
    };
    NewDoc {
        source: source::NOTE.to_owned(),
        reference: format!("note:{uid}"),
        at: Some(at),
        title,
        place: format!("note {day} (notes tool)"),
        text,
    }
}

/// Builds a recall [`NewDoc`] representing a context-folder fact.
#[must_use]
pub fn build_fact_doc(fact: Fact) -> NewDoc {
    let text = [Some(fact.text.as_str()), fact.now.as_deref()]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    NewDoc {
        source: source::FACT.to_owned(),
        at: fact.updated.parse().ok(),
        title: format!(
            "{}{}: {}",
            if fact.pending { UNCONFIRMED } else { "" },
            fact.category,
            fact.title
        ),
        place: format!("fact {}", fact.id),
        reference: fact.id,
        text,
    }
}

/// Builds a recall [`NewDoc`] representing a chat message (tagging guest replies with explicit
/// `"Guest agent"` provenance so [`opensecond_core::memory::recall::trust`] returns `"guest"`).
#[must_use]
pub fn build_chat_doc(
    message_id: i64,
    mine: bool,
    is_guest: bool,
    room: RoomId,
    room_name: &str,
    at: Timestamp,
    text: String,
) -> NewDoc {
    let who = if mine {
        "User to assistant"
    } else if is_guest {
        "Guest agent in room"
    } else {
        "Assistant to user"
    };
    let room_label = if room == RoomId::MAIN {
        String::new()
    } else {
        format!(" ({room_name} room)")
    };
    NewDoc {
        source: source::CHAT.to_owned(),
        reference: format!("chat:{message_id}"),
        at: Some(at),
        title: format!("{who}{room_label}"),
        place: format!("chat #{message_id}"),
        text,
    }
}

/// Builds a recall [`NewDoc`] representing a task summary.
#[must_use]
pub fn build_task_doc(
    key: &str,
    title: &str,
    status: &str,
    body: Option<String>,
    updated: Timestamp,
) -> NewDoc {
    NewDoc {
        source: source::TASK.to_owned(),
        reference: key.to_owned(),
        at: Some(updated),
        title: format!("{key} {title} ({status})"),
        place: format!("task {key}"),
        text: format!("{title}\n{}", body.unwrap_or_default()),
    }
}

/// Builds a recall [`NewDoc`] representing one line of task history.
#[must_use]
pub fn build_task_line_doc(
    task_key: &str,
    task_title: &str,
    line_id: i64,
    who: &str,
    at: Timestamp,
    text: String,
) -> NewDoc {
    NewDoc {
        source: source::TASK.to_owned(),
        reference: format!("{task_key}@{line_id}"),
        at: Some(at),
        title: format!("{task_key} {task_title} · {who}"),
        place: format!("task {task_key}"),
        text,
    }
}

/// Builds a recall [`NewDoc`] representing a transcribed voice note.
#[must_use]
pub fn build_voice_doc(note: VoiceNote) -> NewDoc {
    let from = match note.source {
        VoiceSource::Slack => "Slack",
        VoiceSource::WhatsApp => "WhatsApp",
        VoiceSource::IMessage => "iMessage",
    };
    let sender = note.sender.clone().unwrap_or_else(|| "someone".to_owned());
    let chat = note.chat_name.clone().filter(|chat| !chat.is_empty());
    let within = chat
        .as_ref()
        .filter(|chat| **chat != sender)
        .map_or_else(String::new, |chat| format!(" in {chat}"));
    let place = chat
        .as_ref()
        .map_or_else(String::new, |chat| format!(" ({from}: {chat})"));
    NewDoc {
        source: source::VOICE.to_owned(),
        reference: note.id.clone(),
        at: note.msg_at.or(note.done_at),
        title: format!("Voice note from {sender}{within} ({from})"),
        place: format!("voice note {}{place}", note.id),
        text: note.text.unwrap_or_default(),
    }
}

/// Converts a core [`Found`] recall response into [`MemoryRecallSearchResponse`].
#[must_use]
pub fn format_search_response(
    query: &str,
    found: Found,
    latency_ms: u64,
) -> MemoryRecallSearchResponse {
    let hits = found
        .hits
        .into_iter()
        .map(|doc| {
            let trust_label = trust(&doc).to_owned();
            MemoryRecallHitView {
                id: doc.id,
                source: doc.source,
                reference: doc.reference,
                title: doc.title,
                text: cut(&doc.text, 900).to_owned(),
                place: doc.place,
                trust: trust_label,
                at: doc.at.map(iso),
                space_id: None,
                retrievability: None,
                graph_boost: None,
            }
        })
        .collect();
    MemoryRecallSearchResponse {
        query: query.to_owned(),
        meaning: found.meaning,
        indexed: found.indexed,
        embedded: found.embedded,
        latency_ms,
        hits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admit_docs_filters_forgotten_tombstone_matches() {
        let (words, keys) = distinctive("ferritin iron tablets", |_| Rarity::Key);
        let tomb = Tombstone::new("2026-12-06T00:00:00Z", &words, &keys);
        let docs = vec![
            NewDoc {
                source: source::CHAT.to_owned(),
                reference: "chat:1".to_owned(),
                at: None,
                title: "User to assistant".to_owned(),
                text: "My ferritin is low so I take iron tablets".to_owned(),
                place: "chat #1".to_owned(),
            },
            NewDoc {
                source: source::CHAT.to_owned(),
                reference: "chat:2".to_owned(),
                at: None,
                title: "User to assistant".to_owned(),
                text: "Remind me to buy bread".to_owned(),
                place: "chat #2".to_owned(),
            },
        ];
        let kept = admit_docs(docs, &[tomb]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].reference, "chat:2");
    }

    #[test]
    fn newer_pieces_win_near_ties_and_the_same_words_come_once() {
        let doc = |id: i64, at: &str, text: &str| Doc {
            id,
            source: source::CHAT.to_owned(),
            reference: format!("chat:{id}"),
            at: at.parse().ok(),
            title: "User to assistant".to_owned(),
            text: text.to_owned(),
            place: format!("chat #{id}"),
        };
        let docs: HashMap<i64, Doc> = [
            doc(1, "2026-03-01T00:00:00Z", "We keep the old monolith"),
            doc(2, "2026-12-08T00:00:00Z", "We split the harness out"),
            doc(3, "2026-12-08T00:00:00Z", "We split the harness out"),
        ]
        .into_iter()
        .map(|doc| (doc.id, doc))
        .collect();
        let now: Timestamp = "2026-12-09T00:00:00Z".parse().unwrap();
        let ranked = rank_and_dedup(&[vec![1, 2, 3]], &docs, 5, now);
        let ids: Vec<i64> = ranked.iter().map(|(doc, _)| doc.id).collect();
        assert_eq!(ids, [2, 1], "the newer decision first, its copy once");
        assert!(ranked[0].1 > ranked[1].1);
        assert_eq!(fuse_and_dedup(&[vec![1, 2, 3]], &docs, 1, now).len(), 1);
    }
}
