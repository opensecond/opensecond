//! Registers all 18 messaging MCP tools across `Room` and `Worker` scopes.

use opensecond_plugin_sdk::{PluginError, PluginToolRegistrar};

use crate::MessagingPluginState;

mod gmail;
mod imap;
mod messages;
mod slack;
mod whatsapp;

/// Registers the 5 read tools in `[Room, Worker]` and the 13 action/setup tools in `[Room]`.
pub(crate) fn register(
    registrar: &mut PluginToolRegistrar<'_>,
    state: &MessagingPluginState,
) -> Result<(), PluginError> {
    messages::register(registrar, state)?;
    slack::register(registrar, state)?;
    gmail::register(registrar, state)?;
    imap::register(registrar, state)?;
    whatsapp::register(registrar, state)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use opensecond_core::RoomId;
    use opensecond_plugin_sdk::PluginToolContext;
    use serde_json::{Value, json};

    use super::*;
    use crate::MESSAGING_MANIFEST;

    fn assert_refs_resolve(tool: &str, root: &Value, value: &Value) {
        match value {
            Value::Object(object) => {
                for (key, inner) in object {
                    if key == "$ref" {
                        let target = inner.as_str().unwrap_or_default();
                        assert!(!target.starts_with("#/components/"), "{tool}: {target}");
                        let name = target
                            .strip_prefix("#/$defs/")
                            .unwrap_or_else(|| panic!("{tool}: {target} is not in $defs"));
                        assert!(
                            root["$defs"][name].is_object(),
                            "{tool}: {target} does not resolve"
                        );
                    } else {
                        assert_refs_resolve(tool, root, inner);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    assert_refs_resolve(tool, root, item);
                }
            }
            _ => {}
        }
    }

    fn ctx() -> PluginToolContext {
        PluginToolContext {
            room: RoomId::MAIN,
            worker: None,
            session: None,
            runner: false,
            hut: None,
            inbound_space: None,
            actor_agent_id: None,
        }
    }

    #[test]
    fn all_18_tools_have_standalone_object_schemas() {
        let state = MessagingPluginState::default();
        let mut registrar = PluginToolRegistrar::new(&MESSAGING_MANIFEST);
        register(&mut registrar, &state).unwrap();
        let tools = registrar.into_tools();
        assert_eq!(tools.len(), 18);
        for entry in &tools {
            let schema = entry.tool.input_schema();
            assert_eq!(schema["type"], "object", "{}", entry.tool.name());
            assert!(schema["properties"].is_object(), "{}", entry.tool.name());
            assert!(
                !entry.tool.description().is_empty(),
                "{}",
                entry.tool.name()
            );
            assert_refs_resolve(entry.tool.name(), &schema, &schema);
        }
    }

    #[tokio::test]
    async fn wa_switch_on_is_refused_and_unbound_imap_reports_not_connected() {
        let state = MessagingPluginState::default();
        let mut registrar = PluginToolRegistrar::new(&MESSAGING_MANIFEST);
        register(&mut registrar, &state).unwrap();
        let tools = registrar.into_tools();

        let wa_switch = tools.iter().find(|t| t.tool.name() == "wa_switch").unwrap();
        let err = wa_switch
            .tool
            .call(&ctx(), json!({ "on": true }))
            .await
            .unwrap_err();
        assert!(matches!(err, PluginError::ToolRefused(_)), "{err:?}");

        let imap_read = tools.iter().find(|t| t.tool.name() == "imap_read").unwrap();
        let out = imap_read.tool.call(&ctx(), json!({})).await.unwrap();
        assert!(out.is_error);

        let messages_chats = tools
            .iter()
            .find(|t| t.tool.name() == "messages_chats")
            .unwrap();
        let err = messages_chats
            .tool
            .call(&ctx(), json!({}))
            .await
            .unwrap_err();
        assert!(matches!(err, PluginError::Internal(_)), "{err:?}");
    }
}
