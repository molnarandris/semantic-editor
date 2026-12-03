//! The application ID, shared by the app and its MCP helper (which finds
//! the app on the session bus by it).

/// Set by the Flatpak manifest (`.Devel` builds); falls back to the release ID.
pub const APP_ID: &str = match option_env!("APP_ID") {
    Some(id) => id,
    None => "io.github.molnarandris.SemanticEditor",
};

/// The D-Bus object and interface through which the MCP helper reaches the
/// app's tools (see `mcp.rs`).
pub fn tools_path() -> String {
    format!("/{}/Tools", APP_ID.replace('.', "/"))
}

pub const TOOLS_INTERFACE: &str = "io.github.molnarandris.SemanticEditor.Tools";
