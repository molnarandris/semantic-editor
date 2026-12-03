//! The app's side of MCP: the tools served on the session bus, where the
//! helper `semantic-editor-mcp` (which Claude Code starts and talks MCP
//! with) passes calls on. The tools themselves are in `window/tools.rs`;
//! the helper only forwards, so it never changes when tools do.

use gtk::gio;
use gtk::prelude::*;

use crate::app_id::{TOOLS_INTERFACE, tools_path};

const INTERFACE_XML: &str = r#"
<node>
  <interface name="io.github.molnarandris.SemanticEditor.Tools">
    <method name="ListTools">
      <arg type="s" name="tools" direction="out"/>
    </method>
    <method name="CallTool">
      <arg type="s" name="name" direction="in"/>
      <arg type="s" name="arguments" direction="in"/>
      <arg type="t" name="window" direction="in"/>
      <arg type="s" name="text" direction="out"/>
      <arg type="b" name="is_error" direction="out"/>
    </method>
  </interface>
</node>
"#;

/// Serve the tools on the app's bus connection (once it is registered:
/// call at startup).
pub fn serve(app: &adw::Application) {
    let Some(connection) = app.dbus_connection() else {
        return;
    };
    let info = gio::DBusNodeInfo::for_xml(INTERFACE_XML)
        .ok()
        .and_then(|node| node.lookup_interface(TOOLS_INTERFACE));
    let Some(info) = info else {
        eprintln!("mcp: bad interface description");
        return;
    };
    let weak = app.downgrade();
    let registered = connection
        .register_object(&tools_path(), &info)
        .method_call(move |_, _, _, _, method, params, invocation| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let reply = match method {
                "ListTools" => Some((crate::window::tools::list().to_string(),).to_variant()),
                "CallTool" => params
                    .get::<(String, String, u64)>()
                    .map(|(name, args, window)| {
                        let args = serde_json::from_str(&args).unwrap_or_default();
                        match crate::window::tools::call(&app, window, &name, &args) {
                            Ok(text) => (text, false).to_variant(),
                            Err(text) => (text, true).to_variant(),
                        }
                    }),
                _ => None,
            };
            match reply {
                Some(reply) => invocation.return_value(Some(&reply)),
                None => invocation.return_error(
                    gio::DBusError::InvalidArgs,
                    &format!("cannot call {method} like that"),
                ),
            }
        })
        .build();
    if let Err(e) = registered {
        eprintln!("mcp: could not serve the tools: {e}");
    }
}
