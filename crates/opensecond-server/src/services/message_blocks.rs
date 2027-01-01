//! Structured interactive cards ([`opensecond_api::chat::MessageBlock`]) attached to assistant chat messages.
//!
//! Core persistence and message-block helpers live in [`opensecond_server_chat::message_blocks`].
//! Domain-specific block hydration (decisions, proposals, issue cards) is performed generically by
//! registered [`opensecond_plugin_sdk::MessageBlockDecorator`] plugins via
//! [`crate::plugins::PluginStateRegistry::decorate_messages`].

pub use opensecond_server_chat::message_blocks::*;
