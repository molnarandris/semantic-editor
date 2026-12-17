//! The tools Claude reaches over MCP (see `crate::mcp`): what they are, and
//! what they do on a window's paper.

use serde_json::{Value, json};

use super::*;
use crate::chat::{Part, markup};
use crate::replace::{self, Pair};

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
        {
            "name": "check_typst",
            "description": "Whether Typst text (blocks, as in the paper) compiles with \
                the paper's header, its labels working; the errors if not.",
            "inputSchema": schema(&[("typst", "string", "The Typst text.")], &["typst"]),
        },
        {
            "name": "propose_remark",
            "description": "Propose a remark: a note beside the paper (e.g. a mistake \
                or a missing step). It shows in your answer as a card; the author \
                decides whether to add it.",
            "inputSchema": schema(&[
                ("block", "integer", "The block's id."),
                ("at", "string", "A few words of plain text (no formula, no markup) \
                    copied exactly from that block, found only there; leave out for \
                    the whole block."),
                ("text", "string", "The remark, Typst."),
            ], &["block", "text"]),
        },
        {
            "name": "propose_change",
            "description": "Propose a change of the paper: blocks `block` to `to` \
                (just `block` without `to`) replaced by `typst`. They must be in the \
                same list (not one inside an environment and one outside). Write all \
                of the new text (a theorem with its body, the label if it has one); \
                it may become several blocks. One edit is one change, never two, \
                never an empty one. Checked to compile, then shown in your answer \
                as a card; the author decides whether to apply it.",
            "inputSchema": schema(&[
                ("block", "integer", "The first block's id."),
                ("to", "integer", "The last block's id, if several."),
                ("typst", "string", "The new Typst, no /* block */ comments."),
            ], &["block", "typst"]),
        },
        {
            "name": "propose_insert",
            "description": "Propose new blocks (a lemma, a paragraph, a remark in the \
                text) added right after block `after`, in the same list (after a \
                proof: after the proof, not inside it), which stays as it is. \
                Checked to compile, then shown in your answer as a card; the \
                author decides whether to add it.",
            "inputSchema": schema(&[
                ("after", "integer", "The id of the block they go after."),
                ("typst", "string", "The new blocks' Typst, no /* block */ comments."),
            ], &["after", "typst"]),
        },
        {
            "name": "propose_header",
            "description": "Propose a new header (the paper's imports, definitions and \
                rules, between /* header */ and /* end of header */): the whole of \
                it. Propose it before the changes that need it; they are checked \
                with it.",
            "inputSchema": schema(&[("typst", "string", "The whole new header.")], &["typst"]),
        },
        {
            "name": "propose_file",
            "description": "Propose a project text file's new text, or a new file \
                (refs.bib is the bibliography, which @key cites): the whole file. \
                A new file is kept only if the paper reads it (e.g. #import it in \
                the header). Pictures cannot be changed.",
            "inputSchema": schema(&[
                ("path", "string", "The file's path in the project, e.g. refs.bib."),
                ("text", "string", "The whole file."),
            ], &["path", "text"]),
        },
        {
            "name": "propose_rules",
            "description": "Propose the rules agreed with the author, kept for later \
                conversations: the whole new text of this paper's rules or of the rules \
                for all papers (the current ones are in your instructions), with the \
                agreed rule added and the rest kept. It shows as a card with the lines \
                it changes; the author decides whether to apply it.",
            "inputSchema": schema(&[
                ("for", "string", "\"paper\": this paper's rules; \"all\": the rules \
                    for all papers."),
                ("text", "string", "The rules' whole new text, plain, a rule a line."),
            ], &["for", "text"]),
        },
        {
            "name": "propose_replace",
            "description": "Propose one edit in many places (a notation renamed, a \
                call written wrongly throughout) instead of a change per block: \
                pairs of (find, by), one for each variant of the edit. The places \
                are found in each block's Typst as read_paper gives it (not across \
                blocks, not in the header or code). In `find`, spaces match any \
                spaces or none, and a hole {1}, {2}, … matches a piece with balanced \
                brackets not crossing a $, as short as possible; the same hole in \
                `by` puts that piece back, e.g. find `\\^ ({1})`, by `hat({1})`. \
                Before, look through the paper for every variant (spacing, nesting, \
                titles, captions, sub- and superscripts) so that every place is \
                found, and say in a sentence what it does not cover. Answers how \
                many places each pair finds.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "about": { "type": "string", "description": "What it does, a few words." },
                    "pairs": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "find": { "type": "string" },
                                "by": { "type": "string" },
                            },
                            "required": ["find", "by"],
                        },
                    },
                },
                "required": ["about", "pairs"],
            },
        },
        {
            "name": "list_versions",
            "description": "The paper's saved versions, newest first: short id, date \
                and time, message, tags. The paper as open now may have unsaved edits \
                after the newest.",
            "inputSchema": none,
        },
        {
            "name": "read_version",
            "description": "A saved version of the paper, by its id from \
                list_versions, as Typst like read_paper gives it. A block keeps its id \
                across versions: block 17 of an old version is block 17 of the paper \
                now, if it is still there.",
            "inputSchema": schema(&[("version", "string", "The version's id.")], &["version"]),
        },
        {
            "name": "diff_versions",
            "description": "The lines of the paper that differ between version `from` \
                and version `to` (without `to`: the paper as open now, unsaved edits \
                included), each marked with its block, [block 17], or [header]; - \
                lines are `from`'s, + lines `to`'s.",
            "inputSchema": schema(&[
                ("from", "string", "The older version's id."),
                ("to", "string", "The newer version's id; leave out for the paper now."),
            ], &["from"]),
        },
        {
            "name": "propose_restore",
            "description": "Propose putting blocks `block` to `to` (just `block` \
                without `to`) back as they were in version `version`: they are \
                replaced by what lies from `block` to `to` in that version, so \
                blocks added since in between go and blocks deleted since come \
                back. Both must be in the paper now and in that version, in one \
                list. (A block deleted since, to bring back elsewhere: \
                propose_insert with its text from read_version.) Checked to \
                compile, then shown in your answer as a card; the author decides.",
            "inputSchema": schema(&[
                ("version", "string", "The version's id."),
                ("block", "integer", "The first block's id."),
                ("to", "integer", "The last block's id, if several."),
            ], &["version", "block"]),
        },
    ])
}

/// An object schema: (name, type, description) of each property.
fn schema(properties: &[(&str, &str, &str)], required: &[&str]) -> Value {
    let properties: serde_json::Map<String, Value> = properties
        .iter()
        .map(|(name, kind, about)| {
            (
                name.to_string(),
                json!({ "type": kind, "description": about }),
            )
        })
        .collect();
    json!({ "type": "object", "properties": properties, "required": required })
}

/// Run tool `name` on the paper of window `window` (its chat's Claude), or
/// with 0 of the window used last (else the newest): its text, or what
/// went wrong. Proposals are compiled first (off the main thread).
pub async fn call(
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
    found.tool(name, args).await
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

/// Argument `name` of a tool, a string.
fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    args[name]
        .as_str()
        .ok_or(format!("The tool needs `{name}`, a string."))
}

/// Argument `name` of a tool, a block id.
fn block(args: &Value, name: &str) -> Result<u64, String> {
    args[name]
        .as_u64()
        .ok_or(format!("The tool needs `{name}`, a block id."))
}

/// A version as list_versions shows it: short id, local time, message, tags.
fn version_line(v: &crate::history::Version) -> String {
    let time = gtk::glib::DateTime::from_unix_local(v.time)
        .ok()
        .and_then(|t| t.format("%Y-%m-%d %H:%M").ok())
        .map(|t| t.to_string())
        .unwrap_or_default();
    let id = v.id.to_string();
    let mut line = format!("{} {time} {}", &id[..7], v.message);
    if !v.tags.is_empty() {
        line.push_str(&format!(" (tags: {})", v.tags.join(", ")));
    }
    line
}

/// The paper's Typst with block ids (read_paper's) as one line per line of
/// text, each marked with the block it is in (`[block 17] …`, `[header] …`)
/// instead of the id comments: a diff of it says where every line is.
/// Blank lines left out.
fn marked(paper: &str) -> String {
    let mut place = String::new();
    let mut out = String::new();
    for line in paper.lines() {
        let trimmed = line.trim();
        if let Some(id) = trimmed
            .strip_prefix("/* block ")
            .and_then(|r| r.strip_suffix(" */"))
        {
            place = format!("[block {id}] ");
        } else if trimmed == "/* header */" {
            place = "[header] ".into();
        } else if trimmed == "/* end of header */" {
            place.clear();
        } else if !trimmed.is_empty() {
            out.push_str(&place);
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The Typst of blocks `first` to `last` of `doc` (one list, in this
/// order), as a change gives them.
fn old_blocks(doc: &Document, first: u64, last: u64) -> Result<String, String> {
    let place = |id: u64| {
        doc.place(model::NodeId(id))
            .ok_or(format!("There is no block {id} in that version."))
    };
    let (a, b) = (place(first)?, place(last)?);
    if a.parent != b.parent || b.index < a.index {
        return Err(format!(
            "Blocks {first} to {last} are not in one list in this order in that version."
        ));
    }
    let list = doc
        .siblings(a.parent)
        .ok_or("That version's blocks could not be read.")?;
    Ok(list[a.index..=b.index]
        .iter()
        .map(|b| typst_bridge::serialize_block_styled(b, typst_bridge::Style::Readable).0)
        .collect::<Vec<_>>()
        .join("\n\n"))
}

/// What a tool says when a proposal is shown.
const SHOWN: &str = "Shown in your answer as a card; the author decides.";

impl Window {
    async fn tool(&self, name: &str, args: &Value) -> Result<String, String> {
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
            "check_typst" => {
                let errors = self.compile_errors(text(args, "typst")?, None).await;
                Ok(match errors.is_empty() {
                    true => "It compiles.".into(),
                    false => format!("It does not compile: {}", errors.join("; ")),
                })
            }
            "propose_remark" => {
                let id = block(args, "block")?;
                let at = args["at"].as_str().filter(|a| !a.trim().is_empty());
                let remark = text(args, "text")?;
                self.check_place(id, at)?;
                self.propose(
                    remark,
                    None,
                    Part::Remark {
                        block: id,
                        at: at.map(str::to_string),
                        text: remark.to_string(),
                    },
                )
                .await
            }
            "propose_change" => {
                let id = block(args, "block")?;
                let to = args
                    .get("to")
                    .filter(|t| !t.is_null())
                    .map(|_| block(args, "to"))
                    .transpose()?;
                let typst = text(args, "typst")?;
                if typst.trim().is_empty() {
                    return Err("The change is empty: give the new text.".into());
                }
                self.check_range(id, to)?;
                self.propose(
                    typst,
                    None,
                    Part::Change {
                        block: id,
                        to,
                        text: typst.to_string(),
                    },
                )
                .await
            }
            "propose_insert" => {
                let after = block(args, "after")?;
                let typst = text(args, "typst")?;
                if typst.trim().is_empty() {
                    return Err("Nothing to add: give the new text.".into());
                }
                self.check_range(after, None)?;
                let part = Part::Insert {
                    after,
                    text: typst.to_string(),
                };
                self.propose(typst, None, part).await
            }
            "propose_header" => {
                let header = text(args, "typst")?;
                let part = Part::Header {
                    text: format!("{}\n", header.trim_end()),
                };
                self.propose("Text.", Some(header), part).await
            }
            "propose_file" => {
                let path = text(args, "path")?.trim();
                let bad = path.is_empty()
                    || path.starts_with('/')
                    || path.split('/').any(|p| p == ".." || p.is_empty());
                if bad {
                    return Err(format!("`{path}` is not a path in the project."));
                }
                let mut file = text(args, "text")?.to_string();
                if !file.ends_with('\n') {
                    file.push('\n');
                }
                self.chat.propose(&markup(&Part::File {
                    path: path.to_string(),
                    text: file,
                }));
                Ok(SHOWN.into())
            }
            "propose_rules" => {
                let all = match text(args, "for")?.trim() {
                    "paper" => false,
                    "all" => true,
                    other => {
                        return Err(format!("`for` is \"paper\" or \"all\", not `{other}`."));
                    }
                };
                let mut rules = text(args, "text")?.trim_end().to_string();
                rules.push('\n');
                self.chat
                    .propose(&markup(&Part::Rules { all, text: rules }));
                Ok(SHOWN.into())
            }
            "propose_replace" => {
                let about = text(args, "about")?;
                let pairs: Vec<Pair> = args["pairs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|p| Pair {
                        find: p["find"].as_str().unwrap_or_default().to_string(),
                        by: p["by"].as_str().unwrap_or_default().to_string(),
                    })
                    .filter(|p| !p.find.is_empty())
                    .collect();
                if pairs.is_empty() {
                    return Err("The tool needs `pairs`: (find, by), find not empty.".into());
                }
                self.apply_block_edit();
                let counts =
                    replace::places(&self.editor.document(), &pairs, replace::CLAUDE).counts;
                if counts.iter().all(|&n| n == 0) {
                    return Err("No pair finds anything in the paper.".into());
                }
                let found: Vec<String> = pairs
                    .iter()
                    .zip(&counts)
                    .map(|(p, n)| format!("`{}`: {n}", p.find))
                    .collect();
                self.chat.propose(&markup(&Part::Replace {
                    about: about.to_string(),
                    pairs,
                }));
                Ok(format!("Places found: {}. {SHOWN}", found.join(", ")))
            }
            "list_versions" => {
                let versions = self.with_history(|h| h.versions())?;
                if versions.is_empty() {
                    return Ok("The paper has no saved versions yet.".into());
                }
                Ok(versions
                    .iter()
                    .map(version_line)
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "read_version" => {
                let old = self.version_doc(text(args, "version")?)?;
                Ok(crate::chat::project_text(&crate::chat::Project::of(&old)))
            }
            "diff_versions" => {
                let paper =
                    |doc: &Document| marked(&typst_bridge::serialize_document_with_ids(doc));
                let from = paper(&self.version_doc(text(args, "from")?)?);
                let to = match args["to"].as_str().filter(|t| !t.trim().is_empty()) {
                    Some(to) => paper(&self.version_doc(to)?),
                    None => {
                        self.apply_block_edit();
                        paper(&self.editor.document())
                    }
                };
                let diff = crate::history::diff_lines(&from, &to)?;
                Ok(match diff.is_empty() {
                    true => "The paper is the same in both.".into(),
                    false => diff,
                })
            }
            "propose_restore" => {
                let old = self.version_doc(text(args, "version")?)?;
                let id = block(args, "block")?;
                let to = args
                    .get("to")
                    .filter(|t| !t.is_null())
                    .map(|_| block(args, "to"))
                    .transpose()?;
                self.check_range(id, to)?;
                let typst = old_blocks(&old, id, to.unwrap_or(id))?;
                self.propose(
                    &typst,
                    None,
                    Part::Change {
                        block: id,
                        to,
                        text: typst.clone(),
                    },
                )
                .await
            }
            _ => Err(format!("There is no tool named {name}.")),
        }
    }

    /// `f` of the paper's version history.
    fn with_history<T>(
        &self,
        f: impl FnOnce(&crate::history::History) -> Result<T, String>,
    ) -> Result<T, String> {
        match self.history.borrow().as_ref() {
            Some(history) => f(history),
            None => Err("The paper has no version history.".into()),
        }
    }

    /// The document of version `short` (an id from list_versions).
    fn version_doc(&self, short: &str) -> Result<Document, String> {
        self.with_history(|h| h.files_at(h.find(short)?))
            .and_then(crate::file::from_snapshot)
    }

    /// A remark's place: block `id` is in the paper, phrase `at` in it.
    fn check_place(&self, id: u64, at: Option<&str>) -> Result<(), String> {
        self.apply_block_edit();
        let doc = self.editor.document();
        doc.block(model::NodeId(id))
            .ok_or(format!("There is no block {id} in the paper."))?;
        match doc.phrase_anchor(model::NodeId(id), at) {
            Some(_) => Ok(()),
            None => Err(format!(
                "`at` is not in block {id}: copy a few words of plain text from it."
            )),
        }
    }

    /// A change's blocks: `id` (to `to`) are in the paper, in one list, in
    /// this order.
    fn check_range(&self, id: u64, to: Option<u64>) -> Result<(), String> {
        self.apply_block_edit();
        let doc = self.editor.document();
        let place = |id: u64| {
            doc.place(model::NodeId(id))
                .ok_or(format!("There is no block {id} in the paper."))
        };
        let first = place(id)?;
        if let Some(to) = to {
            let last = place(to)?;
            if last.parent != first.parent || last.index < first.index {
                return Err(format!(
                    "Blocks {id} to {to} are not in one list in this order."
                ));
            }
        }
        Ok(())
    }

    /// Show `part` in the chat if `typst` compiles (with `header` as the
    /// paper's, if given), else the errors.
    async fn propose(
        &self,
        typst: &str,
        header: Option<&str>,
        part: Part,
    ) -> Result<String, String> {
        // The hidden number labels are the app's, on screen only.
        let paper = !matches!(part, Part::Remark { .. });
        if paper
            && (typst.contains("sem-number-") || header.is_some_and(|h| h.contains("sem-number-")))
        {
            return Err(
                "@sem-number-N is only for your text and remarks: in the paper, \
                refer by a label (propose one for the block)."
                    .into(),
            );
        }
        let errors = self.compile_errors(typst, header).await;
        if !errors.is_empty() {
            return Err(format!(
                "It does not compile, nothing is shown: {}",
                errors.join("; ")
            ));
        }
        self.chat.propose(&markup(&part));
        Ok(SHOWN.into())
    }

    /// The errors of `typst` with the paper's header (or `header`, or the
    /// one proposed in the answer being written) and labels.
    async fn compile_errors(&self, typst: &str, header: Option<&str>) -> Vec<String> {
        let (header, labels) = self.chat.check_context(header);
        let typst = typst.to_string();
        gio::spawn_blocking(move || editor_widget::check_typst(&typst, &header, &labels))
            .await
            .unwrap_or_else(|_| vec!["the check failed".into()])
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines carry their block (or the header) instead of the id comments;
    /// blank lines go.
    #[test]
    fn lines_marked_with_their_block() {
        let paper = "#set page()\n/* header */\n#let x = 1\n/* end of header */\n\
            /* block 3 */\nOne.\n\n/* block 4 */\n#lemma[\n  /* block 5 */\n  Two.\n]\n";
        assert_eq!(
            marked(paper),
            "#set page()\n[header] #let x = 1\n[block 3] One.\n[block 4] #lemma[\n\
             [block 5]   Two.\n[block 5] ]\n"
        );
    }

    /// The blocks from one id to another of an old version, labels kept;
    /// not across lists, not backwards.
    #[test]
    fn blocks_of_a_version() {
        let doc = typst_bridge::import_typ("One.\n\nTwo $x$. <two>\n\nThree.");
        let ids: Vec<u64> = doc.blocks.iter().map(|b| b.id.0).collect();
        let text = old_blocks(&doc, ids[0], ids[1]).unwrap();
        assert!(
            text.starts_with("One.\n\nTwo $x$.") && !text.contains("Three"),
            "{text}"
        );
        assert!(old_blocks(&doc, ids[2], ids[0]).is_err());
        assert!(old_blocks(&doc, 999_999, ids[0]).is_err());
    }
}
