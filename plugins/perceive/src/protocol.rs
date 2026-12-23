//! Pure, zero-I/O wire protocol helpers for local `llama.cpp` (`llama-server`) chat-completions
//! payloads, supporting native `perceive-1.7b` `v2` JSON Schema requests while preserving `v1`
//! GBNF grammar fallback.

use std::borrow::Cow;

use opensecond_perceive::LiftRequest;
use serde::Serialize;
use serde_json::{Value, json};

/// Default completion token cap for local perception requests.
pub const DEFAULT_MAX_TOKENS: u32 = 256;

/// Upper bound enforced on `max_tokens` for `v2` structured perception requests.
pub const V2_MAX_TOKENS_CAP: u32 = 256;

/// Default number of alternative token logprobs requested per generated token.
pub const DEFAULT_TOP_LOGPROBS: u32 = 5;

/// Trained repetition penalty used by `perceive-1.7b` `v2`.
pub const V2_REPEAT_PENALTY: f64 = 1.0;

/// Strict JSON Schema name passed in `response_format.json_schema.name` for `v2`.
pub const V2_SCHEMA_NAME: &str = "perception_v2";

/// User prompt preamble expected by `perceive-1.7b` `v2` before the 6-field JSON envelope.
pub const V2_USER_PROMPT_PREFIX: &str = "Analyze the incoming_message in this conversation envelope and return the dual-track JSON.\n\n";

/// Canonical `v2` wire strings for `track_b.social_tone`.
pub const V2_SOCIAL_TONE_VARIANTS: &[&str] = &[
    "neutral",
    "professional",
    "warm",
    "urgent",
    "sarcastic",
    "playful",
    "joking",
    "frustrated",
    "uncertain",
];

/// Canonical `v2` wire strings for `track_a.dialogue_act`.
pub const V2_DIALOGUE_ACT_VARIANTS: &[&str] = &[
    "Inform",
    "Commit",
    "Propose",
    "Confirm",
    "Reject",
    "Cancel",
    "Ask",
    "Speculate",
    "Backchannel",
    "Joke",
];

/// Canonical `v2` wire strings for `track_a.modality`.
pub const V2_MODALITY_VARIANTS: &[&str] = &[
    "Asserted",
    "Proposed",
    "Uncertain",
    "Hypothetical",
    "NonLiteral",
];

/// Canonical `v2` wire strings for `track_a.polarity`.
pub const V2_POLARITY_VARIANTS: &[&str] = &["Affirmative", "Negative", "Neutral"];

/// Canonical `v2` wire strings for `track_a.claims[].polarity`.
pub const V2_CLAIM_POLARITY_VARIANTS: &[&str] = &["Affirmative", "Negative"];

/// Plain-English system prompt for `perceive-1.7b` `v2` (Track B before Track A).
pub const V2_SYSTEM_PROMPT: &str = r#"You are a bilingual (English, Arabic MSA/Levantine, and Arabic-English code-switched) conversational perception engine.
Analyze the incoming message inside its conversation envelope and output ONLY a single valid JSON object matching this exact top-level structure:
{
  "track_b": {
    "social_tone": "<one of: neutral, professional, warm, urgent, sarcastic, playful, joking, frustrated, uncertain>",
    "summary_notes": "<concise English note capturing social nuance, emotion, banter, or context>"
  },
  "track_a": {
    "dialogue_act": "<one of: Inform, Commit, Propose, Confirm, Reject, Cancel, Ask, Speculate, Backchannel, Joke>",
    "modality": "<one of: Asserted, Proposed, Uncertain, Hypothetical, NonLiteral>",
    "polarity": "<one of: Affirmative, Negative, Neutral>",
    "should_mutate_belief": <true or false>,
    "claims": [
      {
        "entity": "<resolved canonical entity or person name, never an unresolved pronoun>",
        "attribute": "<short snake_case or descriptive attribute name>",
        "value": "<concise normalized value>",
        "polarity": "<Affirmative or Negative>",
        "evidence_quote": "<EXACT verbatim substring copied from incoming_message or confirmed open_proposal>"
      }
    ]
  }
}

Strict rules:
1. Open Proposals vs Ambient Backchannels:
   - Use dialogue_act="Confirm", modality="Asserted", polarity="Affirmative", should_mutate_belief=true ONLY when the incoming message accepts or confirms an explicit active item in open_proposals. Extract the confirmed fact as a claim and copy evidence_quote verbatim from the incoming message or the confirmed proposal text.
   - If open_proposals is empty and the message is a short ambient reaction or acknowledgment in English or Arabic (e.g., "sounds good", "nice", "tamam", "helu wallah", polite thanks/acknowledgments), classify as dialogue_act="Backchannel", modality="Asserted", polarity="Neutral", should_mutate_belief=false, claims=[].

2. Sarcasm, Jokes, & Playful Banter (Zero False-Belief Poisoning):
   - When the message is sarcastic, hyperbolic, or joking (e.g., exaggerated timelines, absurd fixes, teasing), capture the tone in track_b.social_tone ("sarcastic", "playful", or "joking") and track_b.summary_notes.
   - On track_a, set dialogue_act="Joke", modality="NonLiteral", polarity="Neutral", should_mutate_belief=false, and claims=[]. NEVER turn jokes or sarcasm into hard belief claims.

3. Negations, Cancellations, Hedges, & Conditionals:
   - Definite rejections or cancellations in English or Arabic (e.g., "no way", "we cancelled the shipment", "cancel the booking", "did NOT approve") DO mutate belief: use dialogue_act="Cancel" or "Reject" or "Inform", modality="Asserted", polarity="Negative", should_mutate_belief=true, and emit a claim with polarity="Negative" (plus any replacement Affirmative claim if explicitly stated).
   - Double-negation litotes in Arabic or English (e.g., phrasing meaning "not wrong that we changed..." or "not a bad call") are positive assertions: modality="Asserted", polarity="Affirmative", should_mutate_belief=true.
   - Conditional statements, speculations, and hedges in English or Arabic (e.g., "if we switch...", "maybe in January", "if the supplier is delayed...", "not sure", "wouldn't count on") do NOT mutate hard state: use dialogue_act="Speculate" (or "Ask" for open questions), modality="Hypothetical" or "Uncertain", should_mutate_belief=false, and claims=[].

4. Deixis & Pronoun Resolution:
   - Resolve "I", "we", "he", "she", "it", "they", and Arabic pronouns/prefixes/suffixes (such as attached object pronouns, first-person future prefixes, or verbal suffixes referring to a prior person or item) using sender_name, reply_to, recent_turns, and timestamp. Never emit bare pronouns ("I", "he", "it", "they") as entity.

5. Multi-Claim & Operational Updates:
   - Split messages with 2+ distinct assertions, commitments, or deadlines into separate atomic claims.
   - Do not emit factual claims for unanswered questions inside a mixed message.
   - evidence_quote MUST be an exact verbatim substring from incoming_message (or the confirmed open_proposal text) in its original language/script without translation or paraphrasing."#;

/// Wire request format selected for local `llama-server` inference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PerceiveWireProtocol {
    /// Legacy `v1` protocol sending `LiftRequest` prompts and raw `grammar` (GBNF).
    V1Gbnf,
    /// Native `v2` protocol sending the `v2` prompt, 6-field envelope, and strict JSON Schema.
    V2JsonSchema,
}

impl PerceiveWireProtocol {
    /// Selects [`Self::V2JsonSchema`] for `v2` model versions and [`Self::V1Gbnf`] otherwise.
    #[must_use]
    pub fn for_model_version(model_version: &str) -> Self {
        let normalized = model_version.trim().to_ascii_lowercase();
        if matches!(normalized.as_str(), "v2" | "2")
            || normalized.starts_with("v2.")
            || normalized.starts_with("v2-")
            || normalized.starts_with("2.")
            || normalized.starts_with("2-")
        {
            Self::V2JsonSchema
        } else {
            Self::V1Gbnf
        }
    }

    /// Returns `true` when this protocol targets the `v2` JSON Schema contract.
    #[must_use]
    pub const fn is_v2(self) -> bool {
        matches!(self, Self::V2JsonSchema)
    }
}

/// Bounds `max_tokens` for `v2` requests to [`V2_MAX_TOKENS_CAP`], defaulting `0` to the cap.
#[must_use]
pub const fn bound_v2_max_tokens(requested: u32) -> u32 {
    if requested == 0 || requested > V2_MAX_TOKENS_CAP {
        V2_MAX_TOKENS_CAP
    } else {
        requested
    }
}

#[derive(Serialize)]
struct StringSchema {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct BoolSchema {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct EnumStringSchema {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "enum")]
    variants: &'static [&'static str],
}

#[derive(Serialize)]
struct TrackBProperties {
    social_tone: EnumStringSchema,
    summary_notes: StringSchema,
}

#[derive(Serialize)]
struct TrackBSchema {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "additionalProperties")]
    additional_properties: bool,
    required: &'static [&'static str],
    properties: TrackBProperties,
}

#[derive(Serialize)]
struct ClaimProperties {
    entity: StringSchema,
    attribute: StringSchema,
    value: StringSchema,
    polarity: EnumStringSchema,
    evidence_quote: StringSchema,
}

#[derive(Serialize)]
struct ClaimItemSchema {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "additionalProperties")]
    additional_properties: bool,
    required: &'static [&'static str],
    properties: ClaimProperties,
}

#[derive(Serialize)]
struct ClaimsArraySchema {
    #[serde(rename = "type")]
    kind: &'static str,
    items: ClaimItemSchema,
}

#[derive(Serialize)]
struct TrackAProperties {
    dialogue_act: EnumStringSchema,
    modality: EnumStringSchema,
    polarity: EnumStringSchema,
    should_mutate_belief: BoolSchema,
    claims: ClaimsArraySchema,
}

#[derive(Serialize)]
struct TrackASchema {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "additionalProperties")]
    additional_properties: bool,
    required: &'static [&'static str],
    properties: TrackAProperties,
}

#[derive(Serialize)]
struct PerceptionV2RootProperties {
    track_b: TrackBSchema,
    track_a: TrackASchema,
}

#[derive(Serialize)]
struct PerceptionV2Schema {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "additionalProperties")]
    additional_properties: bool,
    required: &'static [&'static str],
    properties: PerceptionV2RootProperties,
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'static str,
    content: Cow<'a, str>,
}

#[derive(Serialize)]
struct V2JsonSchemaSpec {
    name: &'static str,
    strict: bool,
    schema: PerceptionV2Schema,
}

#[derive(Serialize)]
struct V2ResponseFormat {
    #[serde(rename = "type")]
    kind: &'static str,
    json_schema: V2JsonSchemaSpec,
}

#[derive(Serialize)]
struct V2ChatCompletionPayload<'a> {
    model: &'a str,
    messages: [ChatMessage<'a>; 2],
    temperature: f64,
    repeat_penalty: f64,
    cache_prompt: bool,
    max_tokens: u32,
    logprobs: bool,
    top_logprobs: u32,
    stream: bool,
    response_format: V2ResponseFormat,
}

#[derive(Serialize)]
struct V1ChatCompletionPayload<'a> {
    model: &'a str,
    messages: [ChatMessage<'a>; 2],
    temperature: f64,
    max_tokens: u32,
    cache_prompt: bool,
    grammar: &'a str,
    logprobs: bool,
    top_logprobs: u32,
    stream: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
enum LocalChatCompletionPayload<'a> {
    V2(Box<V2ChatCompletionPayload<'a>>),
    V1(V1ChatCompletionPayload<'a>),
}

const fn perception_v2_schema() -> PerceptionV2Schema {
    PerceptionV2Schema {
        kind: "object",
        additional_properties: false,
        required: &["track_b", "track_a"],
        properties: PerceptionV2RootProperties {
            track_b: TrackBSchema {
                kind: "object",
                additional_properties: false,
                required: &["social_tone", "summary_notes"],
                properties: TrackBProperties {
                    social_tone: EnumStringSchema {
                        kind: "string",
                        variants: V2_SOCIAL_TONE_VARIANTS,
                    },
                    summary_notes: StringSchema { kind: "string" },
                },
            },
            track_a: TrackASchema {
                kind: "object",
                additional_properties: false,
                required: &[
                    "dialogue_act",
                    "modality",
                    "polarity",
                    "should_mutate_belief",
                    "claims",
                ],
                properties: TrackAProperties {
                    dialogue_act: EnumStringSchema {
                        kind: "string",
                        variants: V2_DIALOGUE_ACT_VARIANTS,
                    },
                    modality: EnumStringSchema {
                        kind: "string",
                        variants: V2_MODALITY_VARIANTS,
                    },
                    polarity: EnumStringSchema {
                        kind: "string",
                        variants: V2_POLARITY_VARIANTS,
                    },
                    should_mutate_belief: BoolSchema { kind: "boolean" },
                    claims: ClaimsArraySchema {
                        kind: "array",
                        items: ClaimItemSchema {
                            kind: "object",
                            additional_properties: false,
                            required: &[
                                "entity",
                                "attribute",
                                "value",
                                "polarity",
                                "evidence_quote",
                            ],
                            properties: ClaimProperties {
                                entity: StringSchema { kind: "string" },
                                attribute: StringSchema { kind: "string" },
                                value: StringSchema { kind: "string" },
                                polarity: EnumStringSchema {
                                    kind: "string",
                                    variants: V2_CLAIM_POLARITY_VARIANTS,
                                },
                                evidence_quote: StringSchema { kind: "string" },
                            },
                        },
                    },
                },
            },
        },
    }
}

/// Builds the strict `perception_v2` JSON Schema expected by `llama-server` `response_format`.
///
/// Note: because `serde_json::Value` uses a `BTreeMap` without `preserve_order`, callers sending
/// requests to `llama-server` should use [`build_local_chat_completion_json`] or
/// [`build_local_chat_completion_json_with_prompt`] so JSON Schema property declaration order
/// (`track_b` before `track_a`, `dialogue_act` before `claims`) is preserved on the wire.
#[must_use]
pub fn v2_perception_json_schema() -> Value {
    serde_json::to_value(perception_v2_schema()).unwrap_or(Value::Null)
}

/// Ordered 6-field `v2` envelope matching declaration order during JSON serialization.
#[derive(Serialize)]
struct V2UserEnvelope<'a> {
    timestamp: &'a Value,
    sender: Value,
    reply_to: &'a Value,
    open_proposals: Value,
    recent_turns: Value,
    incoming_message: &'a Value,
}

fn is_json_falsy(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(flag) => !*flag,
        Value::Number(num) => num.as_f64() == Some(0.0),
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(entries) => entries.is_empty(),
    }
}

/// Rewrites a `LiftRequest::user_prompt` into the exact 6-field `v2` envelope format.
///
/// Inputs without a JSON object or without an `incoming_message` field are returned verbatim.
#[must_use]
pub fn rewrite_v2_user_content(raw_content: &str) -> String {
    let Some(idx) = raw_content.find('{') else {
        return raw_content.to_owned();
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw_content[idx..]) else {
        return raw_content.to_owned();
    };
    if !map.contains_key("incoming_message") {
        return raw_content.to_owned();
    }

    let sender = map
        .get("sender")
        .filter(|val| !is_json_falsy(val))
        .cloned()
        .unwrap_or_else(|| json!({ "id": "unknown", "name": "Speaker" }));
    let open_proposals = map
        .get("open_proposals")
        .filter(|val| !is_json_falsy(val))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let recent_turns = map
        .get("recent_turns")
        .filter(|val| !is_json_falsy(val))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));

    let v2_env = V2UserEnvelope {
        timestamp: map.get("timestamp").unwrap_or(&Value::Null),
        sender,
        reply_to: map.get("reply_to").unwrap_or(&Value::Null),
        open_proposals,
        recent_turns,
        incoming_message: map.get("incoming_message").unwrap_or(&Value::Null),
    };

    match serde_json::to_string_pretty(&v2_env) {
        Ok(pretty) => format!("{V2_USER_PROMPT_PREFIX}{pretty}"),
        Err(_) => raw_content.to_owned(),
    }
}

fn build_typed_payload<'a>(
    protocol: PerceiveWireProtocol,
    model_id: &'a str,
    request: &'a LiftRequest,
    max_tokens: u32,
    top_logprobs: u32,
    system_prompt_override: Option<&'a str>,
) -> LocalChatCompletionPayload<'a> {
    let resolved_top_logprobs = if top_logprobs == 0 {
        DEFAULT_TOP_LOGPROBS
    } else {
        top_logprobs
    };

    match protocol {
        PerceiveWireProtocol::V2JsonSchema => {
            let system_prompt = system_prompt_override.unwrap_or(V2_SYSTEM_PROMPT);
            let user_content = rewrite_v2_user_content(&request.user_prompt);
            LocalChatCompletionPayload::V2(Box::new(V2ChatCompletionPayload {
                model: model_id,
                messages: [
                    ChatMessage {
                        role: "system",
                        content: Cow::Borrowed(system_prompt),
                    },
                    ChatMessage {
                        role: "user",
                        content: Cow::Owned(user_content),
                    },
                ],
                temperature: 0.0,
                repeat_penalty: V2_REPEAT_PENALTY,
                cache_prompt: true,
                max_tokens: bound_v2_max_tokens(max_tokens),
                logprobs: true,
                top_logprobs: resolved_top_logprobs,
                stream: false,
                response_format: V2ResponseFormat {
                    kind: "json_schema",
                    json_schema: V2JsonSchemaSpec {
                        name: V2_SCHEMA_NAME,
                        strict: true,
                        schema: perception_v2_schema(),
                    },
                },
            }))
        }
        PerceiveWireProtocol::V1Gbnf => {
            let resolved_max_tokens = if max_tokens == 0 {
                DEFAULT_MAX_TOKENS
            } else {
                max_tokens
            };
            LocalChatCompletionPayload::V1(V1ChatCompletionPayload {
                model: model_id,
                messages: [
                    ChatMessage {
                        role: "system",
                        content: Cow::Borrowed(&request.system_prompt),
                    },
                    ChatMessage {
                        role: "user",
                        content: Cow::Borrowed(&request.user_prompt),
                    },
                ],
                temperature: 0.0,
                max_tokens: resolved_max_tokens,
                cache_prompt: true,
                grammar: &request.gbnf_grammar,
                logprobs: true,
                top_logprobs: resolved_top_logprobs,
                stream: false,
            })
        }
    }
}

/// Serializes a local `llama-server` `/v1/chat/completions` payload while preserving exact JSON
/// Schema property declaration order on the wire.
///
/// # Errors
///
/// Returns a [`serde_json::Error`] if payload serialization fails.
pub fn build_local_chat_completion_json(
    protocol: PerceiveWireProtocol,
    model_id: &str,
    request: &LiftRequest,
    max_tokens: u32,
    top_logprobs: u32,
) -> Result<String, serde_json::Error> {
    build_local_chat_completion_json_with_prompt(
        protocol,
        model_id,
        request,
        max_tokens,
        top_logprobs,
        None,
    )
}

/// Serializes a local `llama-server` `/v1/chat/completions` payload with an optional `v2` system
/// prompt override while preserving exact JSON Schema property declaration order on the wire.
///
/// # Errors
///
/// Returns a [`serde_json::Error`] if payload serialization fails.
pub fn build_local_chat_completion_json_with_prompt(
    protocol: PerceiveWireProtocol,
    model_id: &str,
    request: &LiftRequest,
    max_tokens: u32,
    top_logprobs: u32,
    system_prompt_override: Option<&str>,
) -> Result<String, serde_json::Error> {
    let payload = build_typed_payload(
        protocol,
        model_id,
        request,
        max_tokens,
        top_logprobs,
        system_prompt_override,
    );
    serde_json::to_string(&payload)
}

/// Builds a local `llama-server` `/v1/chat/completions` payload for `protocol`.
#[must_use]
pub fn build_local_chat_completion_payload(
    protocol: PerceiveWireProtocol,
    model_id: &str,
    request: &LiftRequest,
    max_tokens: u32,
    top_logprobs: u32,
) -> Value {
    build_local_chat_completion_payload_with_prompt(
        protocol,
        model_id,
        request,
        max_tokens,
        top_logprobs,
        None,
    )
}

/// Builds a local `llama-server` `/v1/chat/completions` payload with an optional `v2` system
/// prompt override.
#[must_use]
pub fn build_local_chat_completion_payload_with_prompt(
    protocol: PerceiveWireProtocol,
    model_id: &str,
    request: &LiftRequest,
    max_tokens: u32,
    top_logprobs: u32,
    system_prompt_override: Option<&str>,
) -> Value {
    let payload = build_typed_payload(
        protocol,
        model_id,
        request,
        max_tokens,
        top_logprobs,
        system_prompt_override,
    );
    serde_json::to_value(payload).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use opensecond_perceive::{
        ClaimPolarity, DialogueAct, EpistemicModality, OpenProposal, PerceptionEngine,
        PerceptionEnvelope, Polarity, RecentTurn, ReplyContext, ScopeId, SenderIdentity,
        SocialTone, Timestamp, parse_candidate_lift,
    };

    use super::*;

    fn sample_request() -> LiftRequest {
        let ts = Timestamp::from_ymd_hms(2026, 12, 23, 14, 0, 0);
        let sender = SenderIdentity::new("u-1", "Tariq");
        let recipient = SenderIdentity::new("u-2", "Maya");
        let env = PerceptionEnvelope::new(
            "e-1",
            ScopeId::new("room:1"),
            "direct_message",
            sender,
            ts,
            "Confirmed for 3pm, see https://example.com/ops or ping ops@example.com",
        )
        .with_recipient(recipient)
        .with_reply_to(ReplyContext::new("t-0", "Maya", "Move sync to 3pm?"))
        .with_open_proposal(OpenProposal::new("p-1", "Maya", "Move sync to 3pm?"))
        .with_recent_turn(RecentTurn::new(
            "t-0",
            SenderIdentity::new("u-2", "Maya"),
            ts.plus_mins(-5),
            "Move sync to 3pm?",
        ));
        let engine = PerceptionEngine::new("room:1");
        engine.prepare(&env, &[]).unwrap()
    }

    #[test]
    fn protocol_detection_selects_v2_and_preserves_v1_fallback() {
        for version in ["v2", "V2", " v2 ", "2", "v2.1", "v2-q4", "2.0", "2-rc1"] {
            let protocol = PerceiveWireProtocol::for_model_version(version);
            assert_eq!(protocol, PerceiveWireProtocol::V2JsonSchema, "{version}");
            assert!(protocol.is_v2());
        }
        for version in ["v1", "gbnf-v1", "v0", "", "v20"] {
            let protocol = PerceiveWireProtocol::for_model_version(version);
            assert_eq!(protocol, PerceiveWireProtocol::V1Gbnf, "{version}");
            assert!(!protocol.is_v2());
        }
    }

    #[test]
    fn v2_system_prompt_is_ascii_english_without_arabic_script() {
        assert!(V2_SYSTEM_PROMPT.is_ascii());
        for required in [
            "\"track_b\"",
            "\"track_a\"",
            "1. Open Proposals vs Ambient Backchannels:",
            "2. Sarcasm, Jokes, & Playful Banter",
            "3. Negations, Cancellations, Hedges, & Conditionals:",
            "4. Deixis & Pronoun Resolution:",
            "5. Multi-Claim & Operational Updates:",
        ] {
            assert!(
                V2_SYSTEM_PROMPT.contains(required),
                "missing prompt section: {required}"
            );
        }
    }

    #[test]
    fn golden_v2_payload_matches_strict_schema_and_tuning_invariants() {
        let req = sample_request();
        for requested_max in [768_u32, 0_u32] {
            let body = build_local_chat_completion_payload(
                PerceiveWireProtocol::V2JsonSchema,
                "perceive-1.7b",
                &req,
                requested_max,
                0,
            );
            assert_eq!(body["model"], "perceive-1.7b");
            assert_eq!(body["temperature"], 0.0);
            assert_eq!(body["repeat_penalty"], 1.0);
            assert_eq!(body["cache_prompt"], true);
            assert_eq!(body["max_tokens"], 256);
            assert_eq!(body["logprobs"], true);
            assert_eq!(body["top_logprobs"], 5);
            assert_eq!(body["stream"], false);
            assert!(body.get("grammar").is_none());

            let rf = &body["response_format"];
            assert_eq!(rf["type"], "json_schema");
            let js = &rf["json_schema"];
            assert_eq!(js["name"], "perception_v2");
            assert_eq!(js["strict"], true);

            let schema = &js["schema"];
            assert_eq!(schema, &v2_perception_json_schema());
            assert_eq!(schema["additionalProperties"], false);
            assert_eq!(
                schema["properties"]["track_b"]["additionalProperties"],
                false
            );
            assert_eq!(
                schema["properties"]["track_a"]["additionalProperties"],
                false
            );
            let claim_schema = &schema["properties"]["track_a"]["properties"]["claims"]["items"];
            assert_eq!(claim_schema["additionalProperties"], false);
            assert!(claim_schema["properties"].get("temporal_expr").is_none());
            assert_eq!(
                schema["properties"]["track_b"]["properties"]["social_tone"]["enum"],
                json!(V2_SOCIAL_TONE_VARIANTS)
            );
            assert_eq!(
                schema["properties"]["track_a"]["properties"]["dialogue_act"]["enum"],
                json!(V2_DIALOGUE_ACT_VARIANTS)
            );
            assert_eq!(
                schema["properties"]["track_a"]["properties"]["modality"]["enum"],
                json!(V2_MODALITY_VARIANTS)
            );
            assert_eq!(
                schema["properties"]["track_a"]["properties"]["polarity"]["enum"],
                json!(V2_POLARITY_VARIANTS)
            );
            assert_eq!(
                claim_schema["properties"]["polarity"]["enum"],
                json!(V2_CLAIM_POLARITY_VARIANTS)
            );

            assert_eq!(body["messages"][0]["role"], "system");
            assert_eq!(body["messages"][0]["content"], V2_SYSTEM_PROMPT);
            assert_eq!(body["messages"][1]["role"], "user");

            let user_content = body["messages"][1]["content"].as_str().unwrap();
            let json_text = user_content.strip_prefix(V2_USER_PROMPT_PREFIX).unwrap();
            let p_timestamp = json_text.find("\"timestamp\"").unwrap();
            let p_sender = json_text.find("\"sender\"").unwrap();
            let p_reply_to = json_text.find("\"reply_to\"").unwrap();
            let p_open = json_text.find("\"open_proposals\"").unwrap();
            let p_recent = json_text.find("\"recent_turns\"").unwrap();
            let p_incoming = json_text.find("\"incoming_message\"").unwrap();
            assert!(p_timestamp < p_sender);
            assert!(p_sender < p_reply_to);
            assert!(p_reply_to < p_open);
            assert!(p_open < p_recent);
            assert!(p_recent < p_incoming);

            let parsed: Value = serde_json::from_str(json_text).unwrap();
            let obj = parsed.as_object().unwrap();
            assert_eq!(obj.len(), 6);
            for dropped in [
                "channel",
                "recipient",
                "deictic_bindings",
                "extracted_anchors",
            ] {
                assert!(!obj.contains_key(dropped), "unexpected field {dropped}");
            }
            assert_eq!(obj["sender"]["name"], "Tariq");
            assert_eq!(obj["reply_to"]["turn_id"], "t-0");
            assert_eq!(obj["open_proposals"].as_array().unwrap().len(), 1);
            assert_eq!(obj["recent_turns"].as_array().unwrap().len(), 1);
        }

        let overridden = build_local_chat_completion_payload_with_prompt(
            PerceiveWireProtocol::V2JsonSchema,
            "perceive-1.7b",
            &req,
            128,
            3,
            Some("custom system prompt"),
        );
        assert_eq!(overridden["messages"][0]["content"], "custom system prompt");
        assert_eq!(overridden["max_tokens"], 128);
        assert_eq!(overridden["top_logprobs"], 3);
    }

    #[test]
    fn v2_wire_json_preserves_schema_property_order() {
        let req = sample_request();
        // llama-server compiles JSON Schema properties in wire order.
        let wire = build_local_chat_completion_json(
            PerceiveWireProtocol::V2JsonSchema,
            "perceive-1.7b",
            &req,
            768,
            0,
        )
        .unwrap();
        let rf_slice = &wire[wire.find("\"response_format\"").unwrap()..];
        let root_props = &rf_slice[rf_slice.find("\"properties\":{").unwrap()..];
        let first_track = root_props.find("\"track_b\":{").unwrap();
        let second_track = root_props.find("\"track_a\":{").unwrap();
        assert!(first_track < second_track);

        let social_props = &root_props[first_track..second_track];
        assert!(
            social_props.find("\"social_tone\":{").unwrap()
                < social_props.find("\"summary_notes\":{").unwrap()
        );

        let gate_slice = &root_props[second_track..];
        let gate_props = &gate_slice[gate_slice.find("\"properties\":{").unwrap()..];
        let p_act = gate_props.find("\"dialogue_act\":{").unwrap();
        let p_mod = gate_props.find("\"modality\":{").unwrap();
        let p_pol = gate_props.find("\"polarity\":{").unwrap();
        let p_mut = gate_props.find("\"should_mutate_belief\":{").unwrap();
        let p_claims = gate_props.find("\"claims\":{").unwrap();
        assert!(p_act < p_mod && p_mod < p_pol && p_pol < p_mut && p_mut < p_claims);

        let claims_slice = &gate_props[p_claims..];
        let claim_props = &claims_slice[claims_slice.find("\"properties\":{").unwrap()..];
        let c_entity = claim_props.find("\"entity\":{").unwrap();
        let c_attr = claim_props.find("\"attribute\":{").unwrap();
        let c_val = claim_props.find("\"value\":{").unwrap();
        let c_pol = claim_props.find("\"polarity\":{").unwrap();
        let c_quote = claim_props.find("\"evidence_quote\":{").unwrap();
        assert!(c_entity < c_attr && c_attr < c_val && c_val < c_pol && c_pol < c_quote);
    }

    #[test]
    fn golden_v1_payload_preserves_legacy_gbnf_grammar() {
        let req = sample_request();
        let body = build_local_chat_completion_payload(
            PerceiveWireProtocol::V1Gbnf,
            "perceive-1.7b",
            &req,
            0,
            0,
        );
        assert_eq!(body["model"], "perceive-1.7b");
        assert_eq!(body["messages"][0]["content"], req.system_prompt);
        assert_eq!(body["messages"][1]["content"], req.user_prompt);
        assert_eq!(body["grammar"], req.gbnf_grammar);
        assert_eq!(body["max_tokens"], 256);
        assert_eq!(body["top_logprobs"], 5);
        assert_eq!(body["cache_prompt"], true);
        assert_eq!(body["stream"], false);
        assert!(body.get("response_format").is_none());
        assert!(body.get("repeat_penalty").is_none());
    }

    #[test]
    fn rewrite_v2_user_content_handles_defaults_and_malformed_passthrough() {
        let minimal = r#"prefix {"incoming_message":"hello","sender":null,"open_proposals":null,"recent_turns":""}"#;
        let rewritten = rewrite_v2_user_content(minimal);
        let json_text = rewritten.strip_prefix(V2_USER_PROMPT_PREFIX).unwrap();
        let parsed: Value = serde_json::from_str(json_text).unwrap();
        assert_eq!(parsed["timestamp"], Value::Null);
        assert_eq!(
            parsed["sender"],
            json!({ "id": "unknown", "name": "Speaker" })
        );
        assert_eq!(parsed["reply_to"], Value::Null);
        assert_eq!(parsed["open_proposals"], json!([]));
        assert_eq!(parsed["recent_turns"], json!([]));
        assert_eq!(parsed["incoming_message"], "hello");

        for passthrough in [
            "plain text without json",
            "prefix {not valid json}",
            r#"prefix {"other": 1}"#,
            "prefix [1, 2, 3]",
        ] {
            assert_eq!(rewrite_v2_user_content(passthrough), passthrough);
        }
    }

    #[test]
    fn all_v2_track_b_and_act_variants_deserialize() {
        let expected_tones = [
            SocialTone::Neutral,
            SocialTone::Professional,
            SocialTone::Warm,
            SocialTone::Urgent,
            SocialTone::Sarcastic,
            SocialTone::Playful,
            SocialTone::Joking,
            SocialTone::Frustrated,
            SocialTone::Uncertain,
        ];
        for (raw, expected) in V2_SOCIAL_TONE_VARIANTS.iter().zip(expected_tones) {
            let payload = json!({
                "track_b": { "social_tone": raw, "summary_notes": "note" },
                "track_a": {
                    "dialogue_act": "Inform",
                    "modality": "Asserted",
                    "polarity": "Affirmative",
                    "should_mutate_belief": true,
                    "claims": [],
                }
            });
            let lift = parse_candidate_lift(&payload.to_string()).unwrap();
            assert_eq!(lift.track_b.social_tone, expected, "{raw}");
        }

        let expected_acts = [
            DialogueAct::Inform,
            DialogueAct::Commit,
            DialogueAct::Propose,
            DialogueAct::Confirm,
            DialogueAct::Reject,
            DialogueAct::Cancel,
            DialogueAct::Question,
            DialogueAct::Speculate,
            DialogueAct::Backchannel,
            DialogueAct::Joke,
        ];
        for (raw, expected) in V2_DIALOGUE_ACT_VARIANTS.iter().zip(expected_acts) {
            let payload = json!({
                "track_b": { "social_tone": "neutral", "summary_notes": "note" },
                "track_a": {
                    "dialogue_act": raw,
                    "modality": "Asserted",
                    "polarity": "Neutral",
                    "should_mutate_belief": false,
                    "claims": [],
                }
            });
            let lift = parse_candidate_lift(&payload.to_string()).unwrap();
            assert_eq!(lift.track_a.dialogue_act, expected, "{raw}");
        }
    }

    #[test]
    fn all_v2_modality_and_polarity_variants_deserialize() {
        let expected_modalities = [
            EpistemicModality::Fact,
            EpistemicModality::Plan,
            EpistemicModality::Uncertain,
            EpistemicModality::Hypothetical,
            EpistemicModality::NonLiteral,
        ];
        for (raw, expected) in V2_MODALITY_VARIANTS.iter().zip(expected_modalities) {
            let payload = json!({
                "track_b": { "social_tone": "neutral", "summary_notes": "note" },
                "track_a": {
                    "dialogue_act": "Inform",
                    "modality": raw,
                    "polarity": "Neutral",
                    "should_mutate_belief": false,
                    "claims": [],
                }
            });
            let lift = parse_candidate_lift(&payload.to_string()).unwrap();
            assert_eq!(lift.track_a.modality, expected, "{raw}");
        }

        let expected_polarities = [Polarity::Assert, Polarity::Retract, Polarity::Neutral];
        for (raw, expected) in V2_POLARITY_VARIANTS.iter().zip(expected_polarities) {
            let payload = json!({
                "track_b": { "social_tone": "neutral", "summary_notes": "note" },
                "track_a": {
                    "dialogue_act": "Inform",
                    "modality": "Asserted",
                    "polarity": raw,
                    "should_mutate_belief": false,
                    "claims": [],
                }
            });
            let lift = parse_candidate_lift(&payload.to_string()).unwrap();
            assert_eq!(lift.track_a.polarity, expected, "{raw}");
        }

        let expected_claim_polarities = [ClaimPolarity::Assert, ClaimPolarity::Retract];
        for (raw, expected) in V2_CLAIM_POLARITY_VARIANTS
            .iter()
            .zip(expected_claim_polarities)
        {
            let payload = json!({
                "track_b": { "social_tone": "neutral", "summary_notes": "note" },
                "track_a": {
                    "dialogue_act": "Inform",
                    "modality": "Asserted",
                    "polarity": "Affirmative",
                    "should_mutate_belief": true,
                    "claims": [{
                        "entity": "Atlas",
                        "attribute": "status",
                        "value": "active",
                        "polarity": raw,
                        "evidence_quote": "Atlas is active",
                    }],
                }
            });
            let lift = parse_candidate_lift(&payload.to_string()).unwrap();
            assert_eq!(lift.track_a.claims[0].polarity, expected, "{raw}");
            assert_eq!(lift.track_a.claims[0].temporal_expr, None);
        }
    }
}
