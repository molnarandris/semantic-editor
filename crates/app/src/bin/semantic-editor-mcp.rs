//! The MCP server Claude Code starts (`flatpak run
//! --command=semantic-editor-mcp io.github.molnarandris.SemanticEditor`):
//! MCP over stdio (one JSON-RPC message per line) on one side, the running
//! app's tools on the session bus on the other (see the app's `mcp.rs`).
//! It only forwards: the tools, their descriptions and what they do are
//! the app's.

use std::io::{BufRead, Write};

use gtk::gio;
use gtk::glib;
use serde_json::{Value, json};

#[path = "../app_id.rs"]
mod app_id;

use app_id::{APP_ID, TOOLS_INTERFACE, tools_path};

/// MCP version answered when the client asks for one this does not know.
const PROTOCOL: &str = "2025-06-18";

fn main() {
    // `--window N`: the tools work on that window's paper (its chat), else
    // on the window used last.
    let args: Vec<String> = std::env::args().collect();
    let window = args
        .iter()
        .position(|a| a == "--window")
        .and_then(|i| args.get(i + 1)?.parse::<u64>().ok())
        .unwrap_or(0);
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            reply(
                &mut stdout,
                json!({ "jsonrpc": "2.0", "id": null,
                "error": { "code": -32700, "message": "parse error" } }),
            );
            continue;
        };
        // Notifications (no id) get no answer.
        let Some(id) = message.get("id").cloned() else {
            continue;
        };
        let method = message["method"].as_str().unwrap_or("");
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": message["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "semantic-editor", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Tools on the paper open in the user's Semantic Editor \
                    (a structural Typst editor).",
            })),
            "ping" => Ok(json!({})),
            "tools/list" => match &bus {
                Ok(bus) => list_tools(bus).map(|tools| json!({ "tools": tools })),
                Err(e) => Err(e.to_string()),
            },
            "tools/call" => {
                let name = message["params"]["name"].as_str().unwrap_or("");
                let args = message["params"]["arguments"].clone();
                let (text, is_error) = match &bus {
                    Ok(bus) => call_tool(bus, window, name, &args),
                    Err(e) => (format!("No session bus: {e}"), true),
                };
                Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
            }
            _ => {
                reply(
                    &mut stdout,
                    json!({ "jsonrpc": "2.0", "id": id,
                    "error": { "code": -32601, "message": format!("no method {method}") } }),
                );
                continue;
            }
        };
        let message = match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(e) => json!({ "jsonrpc": "2.0", "id": id,
                "error": { "code": -32603, "message": e } }),
        };
        reply(&mut stdout, message);
    }
}

fn reply(out: &mut impl Write, message: Value) {
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

/// A method of the app's tools interface; its reply.
fn app_call(
    bus: &gio::DBusConnection,
    method: &str,
    args: Option<&glib::Variant>,
) -> Result<glib::Variant, String> {
    bus.call_sync(
        Some(APP_ID),
        &tools_path(),
        TOOLS_INTERFACE,
        method,
        args,
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        60_000,
        gio::Cancellable::NONE,
    )
    .map_err(|e| {
        if e.matches(gio::DBusError::ServiceUnknown) || e.matches(gio::DBusError::NameHasNoOwner) {
            "The Semantic Editor is not running: open the paper in it first.".to_string()
        } else {
            e.to_string()
        }
    })
}

fn list_tools(bus: &gio::DBusConnection) -> Result<Value, String> {
    let reply = app_call(bus, "ListTools", None)?;
    let (tools,) = reply.get::<(String,)>().ok_or("bad reply")?;
    serde_json::from_str(&tools).map_err(|e| e.to_string())
}

fn call_tool(bus: &gio::DBusConnection, window: u64, name: &str, args: &Value) -> (String, bool) {
    let params = glib::Variant::from((name, args.to_string(), window));
    match app_call(bus, "CallTool", Some(&params)) {
        Ok(reply) => reply
            .get::<(String, bool)>()
            .unwrap_or(("bad reply".into(), true)),
        Err(e) => (e, true),
    }
}
