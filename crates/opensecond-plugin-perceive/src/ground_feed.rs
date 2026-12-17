//! In-process hand-off of each observed turn's grounding packets (`FanOutPackets::ground`:
//! the mentions, their stable keys and the accepted claims) to subscribed grounding plugins
//! (`BeliefsPlugin`, `MemoryPlugin`) wired by the host as an SDK [`GroundingSource`].
//!
//! `after_turn` pushes a [`crate::focus_feed::GroundFeedEntry`] for every observed turn (`packet:
//! Some(...)` when Perceive accepted its local reading with mentions, or `packet: None` when
//! abstained, escalated, failed, or unmentioned) so subscribed consumers wake immediately
//! without stalling on timeouts.

use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_core::{MessageId, RoomId};
use opensecond_plugin_sdk::{
    GroundingClaim, GroundingKey, GroundingMention, GroundingPacket, GroundingPolarity,
    GroundingSource, Speaker,
};

use crate::backend::BackendKind;
use crate::service::PerceiveService;

/// The SDK packet for one decision's ground hand-off; none when it mentions nothing.
pub(crate) fn packet_from_decision(
    room: RoomId,
    message_id: MessageId,
    speaker: Speaker,
    observed_at: jiff::Timestamp,
    decision: &opensecond_perceive::PerceptionDecision,
) -> Option<GroundingPacket> {
    if !matches!(
        decision.cascade_action,
        opensecond_perceive::CascadeAction::AcceptLocal
    ) {
        return None;
    }
    let ground = &decision.fan_out.ground;
    if ground.mentions.is_empty() {
        return None;
    }
    let mentions = ground
        .mentions
        .iter()
        .map(|m| GroundingMention {
            id: m.mention_id.clone(),
            surface: m.surface.clone(),
            keys: m
                .external_keys
                .iter()
                .map(|k| GroundingKey {
                    kind: k.kind.clone(),
                    value: k.value.clone(),
                    exclusive: k.exclusive,
                })
                .collect(),
        })
        .collect();
    let claims = ground
        .raw_claims
        .iter()
        .filter_map(|c| {
            let polarity = match c.polarity.trim() {
                "assert" => GroundingPolarity::Assert,
                "retract" => GroundingPolarity::Retract,
                _ => return None,
            };
            Some(GroundingClaim {
                id: c.claim_id.as_str().to_owned(),
                subject_mention_id: c.subject_mention_id.clone(),
                predicate: c.raw_predicate.clone(),
                value: c.value.clone(),
                polarity,
                when: c.temporal_expr.clone().filter(|t| !t.trim().is_empty()),
                confidence: c.confidence.clamp(0.0, 1.0),
                evidence: c.evidence_quote.clone(),
            })
        })
        .collect();
    Some(GroundingPacket {
        room,
        message_id,
        speaker,
        observed_at,
        mentions,
        claims,
    })
}

/// Read handle on Perceive's per-turn grounding packets, handed to a grounding plugin by the
/// host.
#[derive(Clone, Debug)]
pub struct PerceiveGroundFeed {
    service: PerceiveService,
}

impl PerceiveGroundFeed {
    pub(crate) const fn new(service: PerceiveService) -> Self {
        Self { service }
    }
}

impl GroundingSource for PerceiveGroundFeed {
    fn is_ready(&self) -> bool {
        let (observe, kind, calibrated) = self.service.focus_readiness();
        observe && kind != BackendKind::Disabled && calibrated
    }

    fn wait_budget(&self) -> Duration {
        self.service.inference_timeout() + Duration::from_millis(500)
    }

    fn wait_for(
        &self,
        message_id: MessageId,
        timeout: Duration,
    ) -> BoxFuture<'_, Option<GroundingPacket>> {
        Box::pin(async move {
            let entry = self
                .service
                .ground_feed_state()
                .observe(message_id, timeout)
                .await?;
            if entry.packet.is_some() {
                self.service.record_grounding_packet_delivered();
            }
            entry.packet
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::focus_feed::{GroundFeedEntry, MessageFeed};

    fn packet(id: i64) -> GroundFeedEntry {
        GroundFeedEntry {
            message_id: MessageId::new(id),
            packet: Some(GroundingPacket {
                room: RoomId::new(1),
                message_id: MessageId::new(id),
                speaker: Speaker::Person,
                observed_at: jiff::Timestamp::UNIX_EPOCH,
                mentions: Vec::new(),
                claims: Vec::new(),
            }),
        }
    }

    #[test]
    fn an_accepted_reading_becomes_a_packet_and_a_backchannel_does_not() {
        use opensecond_perceive::{
            DeterministicStubModel, OpenProposal, PerceptionEngine, PerceptionEnvelope,
            SenderIdentity, Timestamp,
        };
        let mut engine = PerceptionEngine::new("room:1");
        let t0 = Timestamp::from_ymd_hms(2026, 12, 6, 9, 0, 0);
        let tariq = SenderIdentity::new("author:owner", "Owner");
        let confirm = PerceptionEnvelope::new(
            "t-1",
            "room:1",
            "room_chat",
            tariq.clone(),
            t0,
            "sounds good",
        )
        .with_open_proposal(OpenProposal::new("p-meet", "Maya", "Meet at 6?"));
        let decision = engine
            .perceive_with(&confirm, &[], &DeterministicStubModel::new(), None)
            .expect("perceive");
        let at = jiff::Timestamp::from_second(1_765_011_600).expect("time");
        let packet = packet_from_decision(
            RoomId::new(1),
            MessageId::new(9),
            Speaker::Person,
            at,
            &decision,
        )
        .expect("an accepted reading with claims is handed on");
        assert_eq!(packet.message_id, MessageId::new(9));
        assert_eq!(packet.speaker, Speaker::Person);
        assert_eq!(packet.claims.len(), 1);
        assert_eq!(packet.claims[0].polarity, GroundingPolarity::Assert);
        assert!(
            packet
                .mentions
                .iter()
                .any(|m| m.id == packet.claims[0].subject_mention_id),
            "the claim's subject is among the mentions"
        );

        let chatter =
            PerceptionEnvelope::new("t-2", "room:1", "room_chat", tariq, t0, "sounds good");
        let decision = engine
            .perceive_with(&chatter, &[], &DeterministicStubModel::new(), None)
            .expect("perceive");
        let packet = packet_from_decision(
            RoomId::new(1),
            MessageId::new(10),
            Speaker::Person,
            at,
            &decision,
        );
        assert!(
            packet.is_none_or(|p| p.claims.is_empty()),
            "a backchannel asserts nothing"
        );
    }

    #[tokio::test]
    async fn a_packet_is_taken_once_by_its_message() {
        let feed: MessageFeed<GroundFeedEntry> = MessageFeed::default();
        feed.push(packet(3));
        feed.push(packet(4));
        let got = feed
            .wait_for(MessageId::new(3), Duration::from_millis(10))
            .await;
        assert_eq!(got.map(|p| p.message_id), Some(MessageId::new(3)));
        let again = feed
            .wait_for(MessageId::new(3), Duration::from_millis(10))
            .await;
        assert!(again.is_none());
    }

    #[tokio::test]
    async fn observe_delivers_same_packet_to_multiple_consumers() {
        let feed: MessageFeed<GroundFeedEntry> = MessageFeed::default();
        feed.push(packet(7));
        let first = feed
            .observe(MessageId::new(7), Duration::from_millis(10))
            .await;
        let second = feed
            .observe(MessageId::new(7), Duration::from_millis(10))
            .await;
        assert_eq!(
            first.and_then(|e| e.packet).map(|p| p.message_id),
            Some(MessageId::new(7))
        );
        assert_eq!(
            second.and_then(|e| e.packet).map(|p| p.message_id),
            Some(MessageId::new(7))
        );
    }

    #[tokio::test]
    async fn empty_entry_wakes_consumers_immediately_without_timeout() {
        let feed = std::sync::Arc::new(MessageFeed::<GroundFeedEntry>::default());
        let pusher = std::sync::Arc::clone(&feed);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(15)).await;
            pusher.push(GroundFeedEntry {
                message_id: MessageId::new(11),
                packet: None,
            });
        });
        let started = std::time::Instant::now();
        let entry = feed
            .observe(MessageId::new(11), Duration::from_secs(2))
            .await
            .expect("sentinel entry wakes waiter");
        assert!(entry.packet.is_none());
        assert!(started.elapsed() < Duration::from_millis(500));
    }
}
