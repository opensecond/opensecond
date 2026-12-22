//! Registers all 25 browser (`browser_*`, `chrome_pair`) and Mac (`mac_*`) MCP tools in both
//! `Room` and `Worker` scopes.

use opensecond_plugin_sdk::{PluginError, PluginToolRegistrar};

use crate::HandsPluginState;

mod browser;
mod mac;

/// Registers all 18 browser tools and 7 Mac tools with `ToolScope::Room` and `ToolScope::Worker`.
pub(crate) fn register(
    registrar: &mut PluginToolRegistrar<'_>,
    state: &HandsPluginState,
) -> Result<(), PluginError> {
    browser::register(registrar, state)?;
    mac::register(registrar, state)?;
    Ok(())
}
