//! Tool schemas in the plain form some agents' function calling takes: no `$ref` or `$defs`
//! (each reference inlined), no `oneOf`/`anyOf` (a nullable one is its schema, marked
//! `nullable`; another is its string variant, or its first), a single `type`, and none of the
//! keywords those agents refuse. A session asks for it with [`FLAT_HEADER`]; the tools are the
//! same, and the server checks every call's arguments as it always does.

use opensecond_api::mcp::ToolInfo;
use serde_json::{Map, Value};

/// The header (`x-opensecond-schemas: flat`) that asks for flat tool schemas.
pub const FLAT_HEADER: &str = "x-opensecond-schemas";

/// [`FLAT_HEADER`] and its pre-rename spelling accepted inbound.
pub const FLAT_HEADERS: opensecond_api::wire::Renamed = [FLAT_HEADER, "x-emberhut-schemas"];

/// How deep references are followed: a schema that refers to itself stops there.
const DEPTH: usize = 12;

/// Keywords dropped from every schema.
const DROPPED: [&str; 6] = [
    "$schema",
    "additionalProperties",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "title",
    "examples",
];

/// `schema` flattened.
#[must_use]
pub fn flatten(schema: &Value) -> Value {
    let defs = schema
        .get("$defs")
        .or_else(|| schema.get("definitions"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut flat = walk(schema, &defs, 0);
    if let Some(object) = flat.as_object_mut() {
        object.remove("$defs");
        object.remove("definitions");
    }
    flat
}

/// The tool that tells about the tools left out of a flat list.
pub const MORE_TOOLS: &str = "more_tools";

/// The tool that calls one of them.
pub const USE_TOOL: &str = "use_tool";

/// The most characters of names, descriptions and schemas a flat list gives in full: some
/// agents drop tools past a budget of their own, the largest first, without a word.
pub const BUDGET: usize = 40_000;

/// The tools a flat list gives in full first, in this order, while they fit [`BUDGET`]: the
/// Thread-native primitives first, with legacy `task_*` / `session_*` aliases demoted to
/// `more_tools` / `use_tool` for backward compatibility.
const FIRST: [&str; 33] = [
    "thread_open",
    "thread_reply",
    "thread_ask",
    "thread_update",
    "thread_read",
    "thread_list",
    "thread_propose",
    "plan_read",
    "plan_set",
    "plan_step",
    "plan",
    "projects",
    "tell_owner",
    "recall",
    "facts",
    "fact_set",
    "context",
    "wake_me_at",
    "watch",
    "list_watches",
    "stop_watch",
    "rooms",
    "agent_send",
    "room_send",
    "room_create",
    "room_update",
    "room_archive",
    "send_file",
    "machines",
    "calendar",
    "reminders",
    "notes",
    "browser_handoff",
];

/// The `more_tools` meta-tool definition listing deferred tool names.
#[must_use]
pub(crate) fn more_tools_info(names: &[&str]) -> ToolInfo {
    ToolInfo {
        name: MORE_TOOLS.to_owned(),
        description: format!(
            "More tools of this server, not listed here to keep the list short: {}. Call with \
             a name to read that tool's description and arguments, then call it with {USE_TOOL}.",
            names.join(", ")
        ),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "The tool." }
            },
            "required": ["name"]
        }),
    }
}

/// The `use_tool` meta-tool definition for invoking a deferred tool by name.
#[must_use]
pub(crate) fn use_tool_info() -> ToolInfo {
    ToolInfo {
        name: USE_TOOL.to_owned(),
        description: format!("Call one of the tools {MORE_TOOLS} names, with its arguments."),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "The tool." },
                "arguments": { "type": "object", "description": "Its arguments, as its schema says." }
            },
            "required": ["name"]
        }),
    }
}

/// A `tools/list` result made flat: every schema flattened, the tools that fit [`BUDGET`] in
/// full (`FIRST` first, then in the list's order), and the rest named in [`MORE_TOOLS`],
/// whose details it gives, and called through [`USE_TOOL`].
pub fn flatten_list(result: &mut Value) {
    flatten_list_with_deferred(result, &[]);
}

/// Like [`flatten_list`], also folding `deferred` lazy tool names into the single
/// [`MORE_TOOLS`] / [`USE_TOOL`] pair so flat mode never emits duplicate meta-tools.
pub fn flatten_list_with_deferred(result: &mut Value, deferred: &[&str]) {
    let Some(tools) = result.get_mut("tools").and_then(Value::as_array_mut) else {
        return;
    };
    for tool in tools.iter_mut() {
        if let Some(schema) = tool.get_mut("inputSchema") {
            *schema = flatten(schema);
        }
    }
    let name = |tool: &Value| {
        tool.get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let rank = |tool: &Value| {
        let name = name(tool);
        FIRST
            .iter()
            .position(|first| *first == name)
            .unwrap_or(FIRST.len())
    };
    let mut order: Vec<usize> = (0..tools.len()).collect();
    order.sort_by_key(|index| (rank(&tools[*index]), *index));
    let mut used = 0;
    let mut kept = Vec::new();
    let mut left = Vec::new();
    for index in order {
        let size = tools[index].to_string().len();
        if used + size <= BUDGET {
            used += size;
            kept.push(index);
        } else {
            left.push(name(&tools[index]));
        }
    }
    for extra in deferred {
        if !left.iter().any(|existing| existing == extra) {
            left.push((*extra).to_owned());
        }
    }
    if left.is_empty() {
        return;
    }
    kept.sort_unstable();
    let mut listed: Vec<Value> = kept.into_iter().map(|index| tools[index].clone()).collect();
    let left_refs: Vec<&str> = left.iter().map(String::as_str).collect();
    if let Ok(more) = serde_json::to_value(more_tools_info(&left_refs)) {
        listed.push(more);
    }
    if let Ok(use_tool) = serde_json::to_value(use_tool_info()) {
        listed.push(use_tool);
    }
    *tools = listed;
}

fn walk(schema: &Value, defs: &Map<String, Value>, depth: usize) -> Value {
    let Some(object) = schema.as_object() else {
        return schema.clone();
    };
    if depth > DEPTH {
        return Value::Object(Map::from_iter([("type".to_owned(), "object".into())]));
    }
    if let Some(target) = object.get("$ref").and_then(Value::as_str) {
        let name = target.rsplit('/').next().unwrap_or_default();
        let mut inlined = defs.get(name).map_or_else(
            || Value::Object(Map::new()),
            |def| walk(def, defs, depth + 1),
        );
        // The reference's own description wins over the definition's.
        if let (Some(description), Some(out)) = (object.get("description"), inlined.as_object_mut())
        {
            out.insert("description".to_owned(), description.clone());
        }
        return inlined;
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(variants) = object.get(key).and_then(Value::as_array) {
            return choose(object, variants, defs, depth);
        }
    }
    let mut out = Map::new();
    for (key, value) in object {
        if DROPPED.contains(&key.as_str()) || key == "$defs" || key == "definitions" {
            continue;
        }
        match key.as_str() {
            "properties" => {
                let properties = value.as_object().map_or_else(Map::new, |properties| {
                    properties
                        .iter()
                        .map(|(name, property)| (name.clone(), walk(property, defs, depth + 1)))
                        .collect::<Map<_, _>>()
                });
                out.insert(key.clone(), Value::Object(properties));
            }
            "items" => {
                out.insert(key.clone(), walk(value, defs, depth + 1));
            }
            "type" => {
                if let Some(types) = value.as_array() {
                    let real: Vec<&Value> = types.iter().filter(|kind| *kind != "null").collect();
                    if real.len() < types.len() {
                        out.insert("nullable".to_owned(), Value::Bool(true));
                    }
                    let kind = real
                        .iter()
                        .find(|kind| **kind == "string")
                        .or_else(|| real.first())
                        .map_or_else(|| Value::from("string"), |kind| (*kind).clone());
                    out.insert(key.clone(), kind);
                } else {
                    out.insert(key.clone(), value.clone());
                }
            }
            "const" => {
                out.insert("enum".to_owned(), Value::Array(vec![value.clone()]));
            }
            "format" => {
                if matches!(value.as_str(), Some("date-time" | "date")) {
                    out.insert(key.clone(), value.clone());
                }
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(out)
}

/// One schema for a `oneOf`/`anyOf`: without its `null` variant (then `nullable`), the string
/// variant when the others differ in type, else the first; enums of strings are merged.
fn choose(
    object: &Map<String, Value>,
    variants: &[Value],
    defs: &Map<String, Value>,
    depth: usize,
) -> Value {
    let real: Vec<Value> = variants
        .iter()
        .filter(|variant| variant.get("type").and_then(Value::as_str) != Some("null"))
        .map(|variant| walk(variant, defs, depth + 1))
        .collect();
    let nullable = real.len() < variants.len();
    let enums: Option<Vec<Value>> = real
        .iter()
        .map(|variant| variant.get("enum").and_then(Value::as_array).cloned())
        .collect::<Option<Vec<_>>>()
        .map(|lists| lists.into_iter().flatten().collect());
    let mut chosen = match enums {
        Some(values) if real.len() > 1 => {
            let mut merged = Map::new();
            merged.insert("type".to_owned(), "string".into());
            merged.insert("enum".to_owned(), Value::Array(values));
            Value::Object(merged)
        }
        _ => real
            .iter()
            .find(|variant| variant.get("type").and_then(Value::as_str) == Some("string"))
            .or_else(|| real.first())
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new())),
    };
    if let Some(out) = chosen.as_object_mut() {
        if nullable {
            out.insert("nullable".to_owned(), Value::Bool(true));
        }
        if let Some(description) = object.get("description") {
            out.insert("description".to_owned(), description.clone());
        }
        if let Some(default) = object.get("default") {
            out.insert("default".to_owned(), default.clone());
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn references_are_inlined_and_choices_made_plain() {
        let schema = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "$defs": {
                "State": { "type": "string", "enum": ["todo", "done"], "description": "Where." },
                "Task": { "oneOf": [
                    { "type": "integer", "format": "int64", "description": "Its number." },
                    { "type": "string", "description": "Its key." },
                ] },
            },
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "state": { "oneOf": [{ "$ref": "#/$defs/State" }, { "type": "null" }],
                    "description": "Its new state." },
                "task": { "$ref": "#/$defs/Task", "description": "The task." },
                "note": { "type": ["string", "null"] },
                "steps": { "type": "array", "items": { "$ref": "#/$defs/State" } },
                "id": { "type": "integer", "format": "int32", "minimum": 0 },
            },
            "required": ["task"],
        });
        assert_eq!(
            flatten(&schema),
            json!({
                "type": "object",
                "properties": {
                    "state": { "type": "string", "enum": ["todo", "done"], "nullable": true,
                        "description": "Its new state." },
                    "task": { "type": "string", "description": "The task." },
                    "note": { "type": "string", "nullable": true },
                    "steps": { "type": "array", "items": { "type": "string",
                        "enum": ["todo", "done"], "description": "Where." } },
                    "id": { "type": "integer", "minimum": 0 },
                },
                "required": ["task"],
            })
        );
    }

    #[test]
    fn a_long_list_keeps_the_first_tools_and_names_the_rest() {
        let tool = |name: &str| {
            json!({ "name": name, "description": "x".repeat(2_000),
                "inputSchema": { "type": "object" } })
        };
        let mut names: Vec<String> = (0..60).map(|i| format!("other_{i}")).collect();
        names.push("thread_open".to_owned());
        names.push("task_create".to_owned());
        let mut result = json!({ "tools": names.iter().map(|n| tool(n)).collect::<Vec<_>>() });
        flatten_list(&mut result);
        let tools = result["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("tools"));
        let listed: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(
            listed.contains(&"thread_open"),
            "the first tools come first"
        );
        assert!(
            !listed.contains(&"task_create"),
            "legacy task_* alias is demoted past the budget"
        );
        assert!(result.to_string().len() < BUDGET + 2_000);
        let more = tools
            .iter()
            .find(|t| t["name"] == MORE_TOOLS)
            .unwrap_or_else(|| panic!("more"));
        let more_desc = more["description"].as_str().unwrap_or_default();
        assert!(more_desc.contains("other_59"));
        assert!(more_desc.contains("task_create"));
        assert!(listed.contains(&USE_TOOL));
    }

    #[test]
    fn a_short_list_stays_whole() {
        let mut result = json!({ "tools": [{ "name": "a", "description": "A.",
            "inputSchema": { "type": "object" } }] });
        flatten_list(&mut result);
        assert_eq!(result["tools"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn a_schema_that_refers_to_itself_stops() {
        let schema = json!({
            "$defs": { "Node": { "type": "object", "properties": {
                "next": { "$ref": "#/$defs/Node" } } } },
            "$ref": "#/$defs/Node",
        });
        let flat = flatten(&schema);
        assert!(!flat.to_string().contains("$ref"));
    }

    #[test]
    fn deferred_tools_emit_single_meta_pair_under_and_over_budget() {
        let mut under = json!({ "tools": [{ "name": "thread_open", "description": "Open.",
            "inputSchema": { "type": "object" } }] });
        flatten_list_with_deferred(&mut under, &["task_create", "session_send"]);
        let under_tools = under["tools"].as_array().unwrap_or_else(|| panic!("tools"));
        let under_names: Vec<&str> = under_tools
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(under_names, vec!["thread_open", MORE_TOOLS, USE_TOOL]);
        let more_desc = under_tools[1]["description"].as_str().unwrap_or_default();
        assert!(more_desc.contains("task_create"));
        assert!(more_desc.contains("session_send"));

        let big = |name: &str| {
            json!({ "name": name, "description": "y".repeat(2_000),
                "inputSchema": { "type": "object" } })
        };
        let mut items: Vec<Value> = (0..30).map(|i| big(&format!("extra_{i}"))).collect();
        items.push(big("thread_open"));
        let mut over = json!({ "tools": items });
        flatten_list_with_deferred(&mut over, &["task_create", "extra_29"]);
        let over_tools = over["tools"].as_array().unwrap_or_else(|| panic!("tools"));
        let more_count = over_tools
            .iter()
            .filter(|t| t["name"] == MORE_TOOLS)
            .count();
        let use_count = over_tools.iter().filter(|t| t["name"] == USE_TOOL).count();
        assert_eq!((more_count, use_count), (1, 1));
        let over_more = over_tools
            .iter()
            .find(|t| t["name"] == MORE_TOOLS)
            .and_then(|t| t["description"].as_str())
            .unwrap_or_default();
        assert!(over_more.contains("task_create"));
        assert_eq!(over_more.matches("extra_29").count(), 1);
    }
}
