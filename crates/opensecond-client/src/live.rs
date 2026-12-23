//! Following a live stream: a room's, or a runner session's.

use std::io::BufRead;

use opensecond_api::approvals::{APPROVALS_EVENT, ApprovalsEvent};
use opensecond_api::live::{
    DELTA_EVENT, LiveEvent, MESSAGE_EVENT, PLAN_EVENT, QUEUE_EVENT, RoomStreamEvent,
    SNAPSHOT_EVENT, STEP_EVENT, SUBAGENT_EVENT, THINK_EVENT, TURN_END_EVENT, TYPING_EVENT,
};
use opensecond_api::room_context::{ROOM_CONTEXT_EVENT, RoomContextEvent};
use opensecond_api::rooms::{ROOMS_EVENT, RoomsEvent};
use serde::de::DeserializeOwned;

use crate::Error;
use crate::sse::{self, SseEvent, SseItem, SseReader};
use crate::transport::TransportError;

/// How following the live stream ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LiveEnd {
    /// The stop condition said so.
    Stopped,
    /// The server closed the stream. Follow it again after a pause.
    Closed,
}

/// One event of a room's live stream (`GET /api/live`), told apart by its `event:` name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RoomEvent {
    /// The assistant's line in the room: an event without a name (or named `message`).
    Live(Box<LiveEvent>),
    /// An approval request changed ([`APPROVALS_EVENT`]): what shows approvals fetches them
    /// again. Sent to a signed-in device's stream only.
    Approvals(ApprovalsEvent),
    /// The room's conversation context window usage updated or reset ([`ROOM_CONTEXT_EVENT`]).
    RoomContext(RoomContextEvent),
    /// A room was created, updated, archived, or restored ([`ROOMS_EVENT`]).
    Rooms(RoomsEvent),
    /// A sequenced v2 room stream event (`snapshot`, `delta`, `think`, `step`, `chat_message`,
    /// `turn_end`).
    Stream(RoomStreamEvent),
}

/// Reads a room's live stream: each line to `on_event`, until `stop` says so or the stream
/// ends; a named event (an approval's change, or one this client doesn't know) is left out.
/// `stop` is asked before each item is handed on, so a stopped follow ends at the next event or
/// ping (every 15 s at most).
pub(crate) fn follow(
    stream: impl BufRead,
    stop: impl FnMut() -> bool,
    mut on_event: impl FnMut(LiveEvent),
) -> Result<LiveEnd, Error> {
    follow_room(stream, stop, |event| {
        if let RoomEvent::Live(live) = event {
            on_event(*live);
        }
    })
}

/// Reads a room's live stream as [`follow`] does, handing on every event this client knows:
/// the lines and the approvals' changes. An event of a name it doesn't know is skipped, as a
/// newer server may send new kinds.
pub(crate) fn follow_room(
    stream: impl BufRead,
    stop: impl FnMut() -> bool,
    on_event: impl FnMut(RoomEvent),
) -> Result<LiveEnd, Error> {
    follow_decoded(stream, stop, room_event, on_event)
}

/// Reads a stream of server-sent events whose data is JSON of type `T`, as [`follow`] does: an
/// event this client can't read is skipped (logged), as a newer server may send new kinds.
pub(crate) fn follow_events<T: DeserializeOwned>(
    stream: impl BufRead,
    stop: impl FnMut() -> bool,
    on_event: impl FnMut(T),
) -> Result<LiveEnd, Error> {
    follow_decoded(stream, stop, |event| decoded(&event.data), on_event)
}

/// Reads a stream of server-sent events, each made a `T` by `decode` (none: skipped) and
/// handed to `on_event`, until `stop` says so or the stream ends.
fn follow_decoded<T>(
    stream: impl BufRead,
    mut stop: impl FnMut() -> bool,
    mut decode: impl FnMut(&SseEvent) -> Option<T>,
    mut on_event: impl FnMut(T),
) -> Result<LiveEnd, Error> {
    for item in SseReader::new(stream) {
        let item = item.map_err(|error| {
            if sse::is_malformed(&error) {
                Error::Protocol(error)
            } else {
                TransportError::from(error).into()
            }
        })?;
        if stop() {
            return Ok(LiveEnd::Stopped);
        }
        let SseItem::Event(event) = item else {
            continue;
        };
        if let Some(decoded) = decode(&event) {
            on_event(decoded);
        }
    }
    Ok(LiveEnd::Closed)
}

/// `data` read as a `T`; none (logged) when it doesn't read.
fn decoded<T: DeserializeOwned>(data: &str) -> Option<T> {
    serde_json::from_str(data)
        .inspect_err(|error| tracing::warn!(%error, "skipped a live event this client can't read"))
        .ok()
}

/// A room stream's event, by its name: none for a name this client doesn't know, or data that
/// doesn't read.
fn room_event(event: &SseEvent) -> Option<RoomEvent> {
    match event.event.as_deref() {
        None | Some("message") => decoded(&event.data).map(|l| RoomEvent::Live(Box::new(l))),
        Some(APPROVALS_EVENT) => decoded(&event.data).map(RoomEvent::Approvals),
        Some(ROOM_CONTEXT_EVENT) => decoded(&event.data).map(RoomEvent::RoomContext),
        Some(ROOMS_EVENT) => decoded(&event.data).map(RoomEvent::Rooms),
        Some(SNAPSHOT_EVENT) => {
            decoded(&event.data).map(|s| RoomEvent::Stream(RoomStreamEvent::Snapshot(Box::new(s))))
        }
        Some(DELTA_EVENT) => {
            decoded(&event.data).map(|d| RoomEvent::Stream(RoomStreamEvent::Delta(d)))
        }
        Some(THINK_EVENT) => {
            decoded(&event.data).map(|t| RoomEvent::Stream(RoomStreamEvent::Think(t)))
        }
        Some(STEP_EVENT) => {
            decoded(&event.data).map(|s| RoomEvent::Stream(RoomStreamEvent::Step(s)))
        }
        Some(PLAN_EVENT) => {
            decoded(&event.data).map(|p| RoomEvent::Stream(RoomStreamEvent::Plan(p)))
        }
        Some(SUBAGENT_EVENT) => {
            decoded(&event.data).map(|s| RoomEvent::Stream(RoomStreamEvent::Subagent(s)))
        }
        Some(TYPING_EVENT) => {
            decoded(&event.data).map(|t| RoomEvent::Stream(RoomStreamEvent::Typing(t)))
        }
        Some(MESSAGE_EVENT) => {
            decoded(&event.data).map(|m| RoomEvent::Stream(RoomStreamEvent::Message(Box::new(m))))
        }
        Some(TURN_END_EVENT) => {
            decoded(&event.data).map(|e| RoomEvent::Stream(RoomStreamEvent::TurnEnd(e)))
        }
        Some(QUEUE_EVENT) => {
            decoded(&event.data).map(|q| RoomEvent::Stream(RoomStreamEvent::Queue(q)))
        }
        Some(other) => {
            tracing::debug!(
                event = other,
                "skipped a live event of a name this client doesn't know"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, ErrorKind, Read};

    use opensecond_api::live::Live;

    use super::*;

    const STREAM: &str =
        "data: {\"text\":\"\",\"doing\":\"Reading\"}\n\n: ping\n\ndata: not json\n\ndata: null\n\n";

    #[test]
    fn hands_on_every_event_until_the_stream_ends() {
        let mut events = Vec::new();
        let end = follow(STREAM.as_bytes(), || false, |e| events.push(e)).unwrap();
        assert_eq!(end, LiveEnd::Closed);
        let working = LiveEvent::Working(Live {
            text: String::new(),
            doing: Some("Reading".to_owned()),
            steps: Vec::new(),
            ..Live::default()
        });
        assert_eq!(
            events,
            [working, LiveEvent::Idle],
            "the unreadable one is skipped"
        );
    }

    #[test]
    fn stops_when_asked() {
        let mut items = 0;
        let mut events = Vec::new();
        let stop = || {
            items += 1;
            items > 2
        };
        let end = follow(STREAM.as_bytes(), stop, |e| events.push(e)).unwrap();
        assert_eq!(end, LiveEnd::Stopped);
        assert_eq!(events.len(), 1, "the ping counted as the second item");
    }

    #[test]
    fn a_rooms_named_events_are_told_apart() {
        let stream = "event: approvals\ndata: {\"id\":7,\"state\":\"pending\",\"pending\":2}\n\n\
                      event: newer\ndata: {\"text\":\"\",\"doing\":null}\n\n\
                      event: message\ndata: null\n\n";
        let mut events = Vec::new();
        follow_room(stream.as_bytes(), || false, |e| events.push(e)).unwrap();
        let changed = ApprovalsEvent {
            id: opensecond_api::ids::ApprovalId::new(7),
            state: opensecond_api::approvals::ApprovalState::Pending,
            pending: 2,
        };
        assert_eq!(
            events,
            [
                RoomEvent::Approvals(changed),
                RoomEvent::Live(Box::new(LiveEvent::Idle))
            ],
            "a name this client doesn't know is skipped"
        );
        let mut lines = Vec::new();
        follow(stream.as_bytes(), || false, |e| lines.push(e)).unwrap();
        assert_eq!(
            lines,
            [LiveEvent::Idle],
            "the lines alone, never an approval"
        );
    }

    #[test]
    fn a_stream_that_isnt_an_event_stream_is_a_protocol_error() {
        let error = follow(&b"data: \xff\n\n"[..], || false, |_| {}).unwrap_err();
        assert!(matches!(error, Error::Protocol(_)), "{error}");
        assert!(!error.is_transient());
    }

    #[test]
    fn invalid_data_from_the_stream_underneath_is_a_network_error() {
        struct Garbled;
        impl Read for Garbled {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(ErrorKind::InvalidData, "a bad record"))
            }
        }
        let error = follow(io::BufReader::new(Garbled), || false, |_| {}).unwrap_err();
        assert!(matches!(error, Error::Network(_)), "{error}");
    }

    #[test]
    fn a_broken_stream_is_a_network_error() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(ErrorKind::ConnectionReset, "reset"))
            }
        }
        let error = follow(io::BufReader::new(Broken), || false, |_| {}).unwrap_err();
        assert!(matches!(error, Error::Network(_)), "{error}");
    }

    #[test]
    fn v2_stream_events_decode_by_event_name() {
        let stream = "\
event: snapshot\ndata: {\"seq\":1,\"live\":{\"text\":\"\",\"doing\":\"Thinking…\",\"turn\":3}}\n\n\
event: delta\ndata: {\"turn\":3,\"seq\":2,\"start\":true,\"text\":\"Hello\"}\n\n\
event: think\ndata: {\"turn\":3,\"seq\":3,\"start\":true,\"text\":\"Plan\",\"heading\":\"Plan\"}\n\n\
event: step\ndata: {\"turn\":3,\"seq\":4,\"doing\":\"Reading\",\"steps\":[]}\n\n\
event: plan\ndata: {\"turn\":3,\"seq\":5,\"source\":\"acp_steps\",\"items\":[{\"id\":\"1\",\"title\":\"Read\",\"status\":\"done\"}]}\n\n\
event: subagent\ndata: {\"turn\":3,\"seq\":6,\"subagents\":[{\"id\":\"c-1\",\"role\":\"Researcher\",\"status\":\"running\"}]}\n\n\
event: typing\ndata: {\"turn\":3,\"seq\":6,\"agentId\":\"main\",\"agentName\":\"Lead\",\"state\":\"composing\",\"hint\":\"Checking calendar\",\"startedAt\":\"2026-11-30T22:00:00Z\",\"plan\":{\"done\":1,\"total\":3}}\n\n\
event: chat_message\ndata: {\"turn\":3,\"message\":{\"id\":9,\"mine\":false,\"text\":\"Hello\",\"time\":\"now\",\"at\":\"2026-11-30T22:00:00Z\",\"files\":[]}}\n\n\
event: turn_end\ndata: {\"turn\":3,\"seq\":7,\"reason\":\"replied\",\"messageId\":9}\n\n";
        let mut events = Vec::new();
        follow_room(stream.as_bytes(), || false, |e| events.push(e)).unwrap();
        assert_eq!(events.len(), 9);
        assert!(
            matches!(&events[0], RoomEvent::Stream(RoomStreamEvent::Snapshot(s)) if s.seq == 1)
        );
        assert!(
            matches!(&events[1], RoomEvent::Stream(RoomStreamEvent::Delta(d)) if d.start && d.text == "Hello")
        );
        assert!(
            matches!(&events[2], RoomEvent::Stream(RoomStreamEvent::Think(t)) if t.heading.as_deref() == Some("Plan"))
        );
        assert!(
            matches!(&events[3], RoomEvent::Stream(RoomStreamEvent::Step(s)) if s.doing.as_deref() == Some("Reading"))
        );
        assert!(
            matches!(&events[4], RoomEvent::Stream(RoomStreamEvent::Plan(p)) if p.items.len() == 1 && p.items[0].title == "Read")
        );
        assert!(
            matches!(&events[5], RoomEvent::Stream(RoomStreamEvent::Subagent(s)) if s.subagents.len() == 1 && s.subagents[0].role == "Researcher")
        );
        assert!(
            matches!(&events[6], RoomEvent::Stream(RoomStreamEvent::Typing(t)) if t.agent_id == "main" && t.hint.as_deref() == Some("Checking calendar"))
        );
        assert!(
            matches!(&events[7], RoomEvent::Stream(RoomStreamEvent::Message(m)) if m.message.id.get() == 9)
        );
        assert!(
            matches!(&events[8], RoomEvent::Stream(RoomStreamEvent::TurnEnd(e)) if e.message_id.map(opensecond_api::ids::MessageId::get) == Some(9))
        );
    }

    #[test]
    fn room_context_sse_events_decode_update_and_reset() {
        let stream = "\
event: room_context\ndata: {\"room\":2,\"context\":{\"usedTokens\":12000,\"maxTokens\":200000,\"percent\":6,\"estimated\":false,\"updatedAt\":\"2026-12-03T12:00:00.000Z\"}}\n\n\
event: room_context\ndata: {\"room\":2,\"context\":null}\n\n";
        let mut events = Vec::new();
        follow_room(stream.as_bytes(), || false, |e| events.push(e)).unwrap();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            &events[0],
            RoomEvent::RoomContext(RoomContextEvent { room, context: Some(ctx) })
                if *room == opensecond_api::ids::RoomId::new(2) && ctx.used_tokens == 12_000 && ctx.percent == 6
        ));
        assert!(matches!(
            &events[1],
            RoomEvent::RoomContext(RoomContextEvent { room, context: None })
                if *room == opensecond_api::ids::RoomId::new(2)
        ));

        let mut live_only = Vec::new();
        follow(stream.as_bytes(), || false, |e| live_only.push(e)).unwrap();
        assert_eq!(live_only, []);
    }

    #[test]
    fn rooms_sse_events_decode_room_list_changes() {
        let stream = "\
event: rooms\ndata: {\"room\":4,\"kind\":\"created\",\"name\":\"Design\",\"project\":2,\"archived\":false,\"at\":\"2026-12-05T01:00:00.000Z\"}\n\n\
event: rooms\ndata: {\"room\":4,\"kind\":\"archived\",\"name\":\"Design\",\"archived\":true,\"at\":\"2026-12-05T02:00:00.000Z\"}\n\n";
        let mut events = Vec::new();
        follow_room(stream.as_bytes(), || false, |e| events.push(e)).unwrap();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            &events[0],
            RoomEvent::Rooms(RoomsEvent { room, kind, name, project: Some(pid), archived: false, .. })
                if *room == opensecond_api::ids::RoomId::new(4)
                    && *kind == opensecond_api::rooms::RoomsChangeKind::Created
                    && name == "Design"
                    && *pid == opensecond_api::ids::ProjectId::new(2)
        ));
        assert!(matches!(
            &events[1],
            RoomEvent::Rooms(RoomsEvent { room, kind, name, project: None, archived: true, .. })
                if *room == opensecond_api::ids::RoomId::new(4)
                    && *kind == opensecond_api::rooms::RoomsChangeKind::Archived
                    && name == "Design"
        ));

        let mut live_only = Vec::new();
        follow(stream.as_bytes(), || false, |e| live_only.push(e)).unwrap();
        assert_eq!(live_only, []);
    }
}
