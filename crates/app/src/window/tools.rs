//! The tools Claude reaches over MCP (see `crate::mcp`): what they are, and
//! what they do on a window's paper.

use serde_json::{Value, json};

use super::*;

/// The tools as MCP lists them: name, description, input schema.
pub fn list() -> Value {
    let none = json!({ "type": "object", "properties": {} });
    json!([
        {
            "name": "read_paper",
            "description": "The paper open in the Semantic Editor, as Typst, with each \
                block's id in a comment before it (`/* block 17 */`, nested blocks too), \
                the header marked, and the project's text files (refs.bib: the \
                bibliography).",
            "inputSchema": none,
        },
        {
            "name": "read_selection",
            "description": "What the user has selected in the paper, as Typst, with the \
                block it is in and the section; or where the caret is if nothing is \
                selected.",
            "inputSchema": none,
        },
        {
            "name": "read_block",
            "description": "One block of the paper as Typst, by its id (from read_paper's \
                `/* block N */` comments).",
            "inputSchema": {
                "type": "object",
                "properties": { "block": { "type": "integer", "description": "The block's id." } },
                "required": ["block"],
            },
        },
    ])
}

/// Run tool `name` on the paper of window `window` (its chat's Claude), or
/// with 0 of the window used last (else the newest): its text, or what
/// went wrong.
pub fn call(
    app: &adw::Application,
    window: u64,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    let active = app.active_window();
    let found = WINDOWS.with(|windows| {
        let windows = windows.borrow();
        if window != 0 {
            return windows.iter().find(|w| w.id == window).cloned();
        }
        let used = active.and_then(|a| {
            windows
                .iter()
                .find(|w| w.window.upcast_ref::<gtk::Window>() == &a)
                .cloned()
        });
        used.or_else(|| windows.last().cloned())
    });
    let found = found.ok_or(match window {
        0 => "No paper is open in the editor.",
        _ => "That window of the editor has been closed.",
    })?;
    found.tool(name, args)
}

/// The tools' names as Claude Code allows them for server `server`
/// (`mcp__paper__read_paper`, …).
pub fn allowed(server: &str) -> Vec<String> {
    list()
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["name"].as_str())
        .map(|name| format!("mcp__{server}__{name}"))
        .collect()
}

impl Window {
    fn tool(&self, name: &str, args: &Value) -> Result<String, String> {
        match name {
            "read_paper" => Ok(format!(
                "Paper: {}\n\n{}",
                self.title.title(),
                crate::chat::project_text(&self.project())
            )),
            "read_selection" => Ok(self.selection_text()),
            "read_block" => {
                let id = args["block"]
                    .as_u64()
                    .ok_or("read_block needs `block`, a block id.")?;
                self.apply_block_edit();
                let doc = self.editor.document();
                let block = doc
                    .block(model::NodeId(id))
                    .ok_or(format!("There is no block {id} in the paper."))?;
                Ok(typst_bridge::serialize_block(block).0)
            }
            _ => Err(format!("There is no tool named {name}.")),
        }
    }

    /// The selection with its place, or where the caret is.
    fn selection_text(&self) -> String {
        let block = self.editor.caret().block.0;
        match self.selection_quote() {
            Some(q) => format!(
                "Selected in block {block}, {}\n<selection>\n{}\n</selection>",
                q.place, q.source
            ),
            None => format!("Nothing is selected. The caret is in block {block}."),
        }
    }
}
