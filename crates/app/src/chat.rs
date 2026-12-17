//! Chat with Claude about the paper, through the user's logged-in Claude
//! Code (`claude -p`, no API key). Every question runs the command once,
//! with the paper's Typst, the conversation so far and the question on
//! stdin; nothing is kept on Claude Code's side. Claude's only tools are
//! web search and reading web pages.
//! The conversation is not saved (the user wants it throw-away).

use serde::{Deserialize, Serialize};

use crate::replace::Pair;

/// Who wrote a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Author {
    User,
    Claude,
}

/// What a question is about: the selection as Typst and where it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    /// Where the selection is, e.g. `in section "Results", in this
    /// theorem: …` (see [`place`]).
    pub place: String,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub author: Author,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<Quote>,
    /// A PDF attached to a question (a marked-up print of the paper): its
    /// copy in [`attachments_dir`], which Claude reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<String>,
}

/// Where attached files are copied for Claude to read: the app's cache,
/// the same path inside the Flatpak and on the host, where Claude runs.
pub fn attachments_dir() -> std::path::PathBuf {
    gtk::glib::user_cache_dir()
        .join("semantic-editor")
        .join("attachments")
}

/// A conversation as `chat.json` in the `.sem` file; `None` if empty.
pub fn to_json(messages: &[Message]) -> Option<String> {
    if messages.is_empty() {
        return None;
    }
    let mut out = serde_json::to_string_pretty(messages).expect("messages always serialize");
    out.push('\n');
    Some(out)
}

/// A conversation read from `chat.json`.
pub fn from_json(text: &str) -> Result<Vec<Message>, String> {
    serde_json::from_str(text).map_err(|e| format!("not a valid conversation: {e}"))
}

/// Replaces Claude Code's own system prompt.
pub const SYSTEM_PROMPT: &str = "You are discussing a mathematical paper with \
its author, a mathematician. The paper is written in Typst and open in the \
author's editor. Read it with the read_paper tool before answering about it: \
it gives the paper's source between <paper> and </paper>, each block \
(paragraph, heading, formula, theorem, list item, …) after a comment with its \
id, /* block 17 */, and the project's text files; read_block reads one block \
again by its id. Be \
brief: answer in a few sentences unless asked for more, with no preamble, no \
restating of the question and no summary at the end. Format your answers as \
Typst markup, not Markdown: *bold*, _emphasis_, lists with - or +. Write all mathematics in Typst math syntax, never LaTeX: \
inline as $x^2$, display math as $ sum_(i=1)^n a_i $ with spaces inside the \
dollars. Your answer is compiled with the paper's definitions, so its own \
functions and notation work: write Typst meant for the paper (a proposed \
change, an example, a #lemma[...]) directly as markup, so that it is typeset; \
never put it in a code block or backticks. Refer to a part of the paper that \
has a label (written <name> after it in the source) with @name, e.g. @main-thm: \
it is shown exactly as a reference in the paper is (e.g. Theorem 2, with the \
paper's number) and links there, so do not write a word such as Theorem before \
it. A numbered part without a label (a section, a theorem, a proposition, a \
numbered equation) is referred to the same way by its block's id: \
@sem-number-17 is shown as the paper's reference to block 17 (e.g. \
Proposition 3.2), so never call such a part \"the proposition\"; use these \
only in your text and remarks, never in a proposal for the paper (give the \
block a label there). Any other part (a paragraph, a proof, an item): name it \
and link the name to its block, #link(\"block:17\")[the second paragraph]; \
the author clicks it to go there. \
The project's text files follow the paper, each between <file \
path=\"…\"> and </file>. To propose something to the author, use the \
tools: propose_remark (a note beside the paper, e.g. a mistake or a missing \
step), propose_change (blocks replaced), propose_insert (new blocks added \
after a block, e.g. a new lemma after a proof, which stays as it is), propose_header (the paper's header, \
between /* header */ and /* end of header */), propose_file (refs.bib, the \
bibliography, or another text file) and propose_replace (one edit in many \
places, instead of a change per block). The paper's saved versions: \
list_versions, read_version, diff_versions (what changed between two, or \
since one) and propose_restore (blocks put back as they were in a version; \
a block keeps its id across versions). Each proposal is checked, must compile with \
the paper, and shows in your answer where you call it, as a card the author \
applies or not; if a tool says something is wrong, fix that and call it \
again. Do not also write the proposal in your text. check_typst tells \
whether some Typst compiles with the paper. Definitions and imports go in the \
header, never in a block. For theorem-like environments (definition, lemma, \
…) the paper does not have yet, prefer the ctheorems package, version \
2.0.0 (#import \"@preview/ctheorems:2.0.0\": *, then #import thm-themes.ams: \
* for theorem, lemma, definition, proof and the like, #import thm-state: \
thm-restate if restating, and #show: thm-rules) unless the paper already \
defines such environments its own way; then follow that. Write an \
environment with its body on lines of its own, #definition[ newline … \
newline ], as the paper does. Propose a change \
only when asked to or when it is clearly wanted; the author decides whether \
to apply it. Never write <labels> or /* block */ comments of your own. You \
cannot change the paper or any file yourself. You can search the web and read \
web pages: use them to look up a cited work (on arXiv, a journal's page) or \
a BibTeX entry when the question needs it, and say in a few words what you \
read; never guess what a paper you have not read says. Give your sources as \
Typst links, #link(\"https://arxiv.org/abs/1706.03762\")[arXiv:1706.03762], \
never as Markdown.";

/// A part of an answer: Typst, or a remark or change Claude proposes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    Remark {
        block: u64,
        /// The phrase it is about, `None` for the whole block.
        at: Option<String>,
        /// Its text, Typst.
        text: String,
    },
    /// Replace blocks `block` to `to` (just `block` if `None`) by `text`
    /// (Typst, `/* block N */` comments left out).
    Change {
        block: u64,
        to: Option<u64>,
        text: String,
    },
    /// Add `text` (Typst blocks) right after block `after`, which stays.
    Insert {
        after: u64,
        text: String,
    },
    /// Replace the header by `text`.
    Header {
        text: String,
    },
    /// Replace project file `path` (`refs.bib`: the bibliography) by
    /// `text`, or make it.
    File {
        path: String,
        text: String,
    },
    /// One edit in many places: what it does and its pairs (find, replace
    /// by), see [`crate::replace`].
    Replace {
        about: String,
        pairs: Vec<Pair>,
    },
    /// The rules agreed with Claude (see [`Rules`]): the whole new text of
    /// those for all papers (`all`) or for this paper.
    Rules {
        all: bool,
        text: String,
    },
}

/// An answer cut at its `#remark(block: N, at: "…")[…]`,
/// `#change(block: N)[…]`, `#replace(about: "…", …)`,
/// `#file("path", ```…```)` and `#rules("paper" or "all", ```…```)` calls.
/// A call that cannot be read stays in the
/// text.
pub fn parts(answer: &str) -> Vec<Part> {
    const CALLS: [&str; 5] = ["#remark(", "#change(", "#replace(", "#file(", "#rules("];
    let mut out = vec![];
    let mut rest = answer;
    while let Some((i, name)) = CALLS.iter().filter_map(|c| Some((rest.find(c)?, *c))).min() {
        let after = i + name.len();
        let call = match name {
            "#remark(" => remark_call(&rest[after..]),
            "#change(" => change_call(&rest[after..]),
            "#file(" => file_call(&rest[after..]),
            "#rules(" => rules_call(&rest[after..]),
            _ => replace_call(&rest[after..]),
        };
        let Some((part, len)) = call else {
            // Not readable: keep it as text and look further.
            push_text(&mut out, &rest[..after]);
            rest = &rest[after..];
            continue;
        };
        push_text(&mut out, &rest[..i]);
        out.push(part);
        rest = &rest[after + len..];
    }
    push_text(&mut out, rest);
    out
}

/// Add `text` to the last text part, or as a new one.
fn push_text(out: &mut Vec<Part>, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(Part::Text(t)) => t.push_str(text),
        _ => out.push(Part::Text(text.to_string())),
    }
}

/// The markup of a proposal made with a tool, as Claude would write it in
/// an answer (and as [`parts`] reads it back).
pub fn markup(part: &Part) -> String {
    match part {
        Part::Text(text) => text.clone(),
        Part::Remark { block, at, text } => match at {
            Some(at) => format!(
                "#remark(block: {block}, at: {})[{text}]",
                string_literal(at)
            ),
            None => format!("#remark(block: {block})[{text}]"),
        },
        Part::Change { block, to, text } => match to {
            Some(to) => format!("#change(block: {block}, to: {to})[{text}]"),
            None => format!("#change(block: {block})[{text}]"),
        },
        Part::Insert { after, text } => format!("#change(after: {after})[{text}]"),
        Part::Header { text } => format!("#change(header: true)[{}]", text.trim_end()),
        Part::Replace { about, pairs } => {
            let pairs: Vec<String> = pairs
                .iter()
                .map(|p| format!("({}, {})", raw_literal(&p.find), raw_literal(&p.by)))
                .collect();
            format!(
                "#replace(about: {}, {})",
                string_literal(about),
                pairs.join(", ")
            )
        }
        Part::File { path, text } => {
            let fence = fence_for(text, 4);
            format!("#file({}, {fence}\n{text}{fence})", string_literal(path))
        }
        Part::Rules { all, text } => {
            let fence = fence_for(text, 4);
            let scope = if *all { "all" } else { "paper" };
            format!("#rules(\"{scope}\", {fence}\n{text}{fence})")
        }
    }
}

/// A string literal as [`string`] reads it.
fn string_literal(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Backticks longer than any run in `text`, at least `min`.
fn fence_for(text: &str, min: usize) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(min.max(longest + 1))
}

/// Raw text as [`raw`] reads it: `x`, or ``` x ``` if it has backticks.
fn raw_literal(text: &str) -> String {
    if text.is_empty() || text.contains('`') {
        let fence = fence_for(text, 3);
        format!("{fence} {text} {fence}")
    } else {
        format!("`{text}`")
    }
}

/// A `#remark(` call, from just after the `(`: the part and the length
/// read.
fn remark_call(s: &str) -> Option<(Part, usize)> {
    let (args, text, len) = call(s)?;
    let (mut block, mut at) = (None, None);
    for (name, value) in args {
        match name {
            "block" => block = Some(value.parse::<u64>().ok()?),
            "at" => {
                let inner = value.strip_prefix('"')?.strip_suffix('"')?;
                at = Some(inner.replace("\\\"", "\"").replace("\\\\", "\\"));
            }
            _ => return None,
        }
    }
    let block = block?;
    Some((Part::Remark { block, at, text }, len))
}

/// A `#change(` call, from just after the `(`: the part and the length
/// read.
fn change_call(s: &str) -> Option<(Part, usize)> {
    let (args, text, len) = call(s)?;
    let id = |v: &str| v.parse::<u64>().ok();
    let part = match args[..] {
        [("header", "true")] => Part::Header {
            text: format!("{text}\n"),
        },
        [("block", block)] => Part::Change {
            block: id(block)?,
            to: None,
            text: without_block_comments(&text),
        },
        [("after", after)] => Part::Insert {
            after: id(after)?,
            text: without_block_comments(&text),
        },
        [("block", block), ("to", to)] => Part::Change {
            block: id(block)?,
            to: Some(id(to)?),
            text: without_block_comments(&text),
        },
        _ => return None,
    };
    Some((part, len))
}

/// A `#replace(` call, from just after the `(`: `about: "…"` and one or
/// more pairs of raw text, (`find`, `replace by`). The part and the length
/// read.
fn replace_call(s: &str) -> Option<(Part, usize)> {
    let mut i = 0;
    let (mut about, mut pairs) = (None, vec![]);
    let skip = |i: &mut usize| *i += s[*i..].len() - s[*i..].trim_start().len();
    loop {
        skip(&mut i);
        let rest = &s[i..];
        if let Some(after) = rest.strip_prefix(')') {
            if pairs.is_empty() {
                return None;
            }
            let about = about?;
            return Some((Part::Replace { about, pairs }, s.len() - after.len()));
        } else if let Some(after) = rest.strip_prefix("about:") {
            i = s.len() - after.len();
            skip(&mut i);
            let (text, len) = string(&s[i..])?;
            about = Some(text);
            i += len;
        } else {
            // A pair.
            let after = rest.strip_prefix('(')?;
            i = s.len() - after.len();
            skip(&mut i);
            let (find, len) = raw(&s[i..])?;
            i += len;
            skip(&mut i);
            i += s[i..].starts_with(',').then_some(1)?;
            skip(&mut i);
            let (by, len) = raw(&s[i..])?;
            i += len;
            skip(&mut i);
            i += s[i..].starts_with(')').then_some(1)?;
            pairs.push(Pair { find, by });
        }
        skip(&mut i);
        if s[i..].starts_with(',') {
            i += 1;
        }
    }
}

/// A `#file(` call, from just after the `(`: its path (a string) and the
/// file's whole text (raw, ```…```, a language tag on the first line
/// dropped). The part and the length read.
fn file_call(s: &str) -> Option<(Part, usize)> {
    let skip = |i: usize| i + s[i..].len() - s[i..].trim_start().len();
    let mut i = skip(0);
    let (path, len) = string(&s[i..])?;
    i = skip(i + len);
    i = skip(i + s[i..].starts_with(',').then_some(1)?);
    if !s[i..].starts_with("```") {
        return None;
    }
    let (raw, len) = raw(&s[i..])?;
    i = skip(i + len);
    i += s[i..].starts_with(')').then_some(1)?;
    // ```bib newline …: the tag is the first line, one word.
    let text = match raw.split_once('\n') {
        Some((tag, rest)) if tag.chars().all(|c| c.is_ascii_alphanumeric()) => rest,
        _ => &raw,
    };
    let mut text = text.to_string();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Some((Part::File { path, text }, i))
}

/// A `#rules(` call, from just after the `(`: `"paper"` or `"all"` and the
/// rules' whole text, written as a `#file(` call is. The part and the
/// length read.
fn rules_call(s: &str) -> Option<(Part, usize)> {
    let (Part::File { path, text }, len) = file_call(s)? else {
        return None;
    };
    let all = match path.as_str() {
        "paper" => false,
        "all" => true,
        _ => return None,
    };
    Some((Part::Rules { all, text }, len))
}

/// A string literal at the start of `s`: its text and length.
fn string(s: &str) -> Option<(String, usize)> {
    let body = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, i + 2)),
            '\\' => out.push(chars.next()?.1),
            c => out.push(c),
        }
    }
    None
}

/// Raw text at the start of `s` (`x`, or ```x``` with one space around
/// it dropped): its text and length.
fn raw(s: &str) -> Option<(String, usize)> {
    let ticks = s.len() - s.trim_start_matches('`').len();
    match ticks {
        0 => None,
        2 => Some((String::new(), 2)),
        1 => {
            let end = s[1..].find('`')?;
            Some((s[1..1 + end].to_string(), end + 2))
        }
        _ => {
            let fence = &s[..ticks];
            let end = s[ticks..].find(fence)?;
            let text = &s[ticks..ticks + end];
            let text = text.strip_prefix(' ').unwrap_or(text);
            let text = text.strip_suffix(' ').unwrap_or(text);
            Some((text.to_string(), 2 * ticks + end))
        }
    }
}

/// How a line of a new text compares to the old one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diff {
    Same,
    Added,
    Removed,
}

/// The lines of `old` and `new` in order, each kept, added or removed (the
/// longest common subsequence kept; removed lines before added ones).
pub fn line_diff<'a>(old: &'a str, new: &'a str) -> Vec<(Diff, &'a str)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    // lcs[i][j]: the longest common subsequence of a[i..] and b[j..].
    let mut lcs = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = match a[i] == b[j] {
                true => lcs[i + 1][j + 1] + 1,
                false => lcs[i + 1][j].max(lcs[i][j + 1]),
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, vec![]);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push((Diff::Same, a[i]));
            (i, j) = (i + 1, j + 1);
        } else if i < a.len() && (j == b.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push((Diff::Removed, a[i]));
            i += 1;
        } else {
            out.push((Diff::Added, b[j]));
            j += 1;
        }
    }
    out
}

/// A call's named arguments (name, value as written), its trimmed body
/// and the length read.
type Call<'a> = (Vec<(&'a str, &'a str)>, String, usize);

/// A call read from just after its `(`.
fn call(s: &str) -> Option<Call<'_>> {
    let close = matching(s, '(', ')')?;
    let args = split_args(&s[..close])
        .into_iter()
        .map(|arg| {
            let (name, value) = arg.split_once(':')?;
            Some((name.trim(), value.trim()))
        })
        .collect::<Option<Vec<_>>>()?;
    let block = &s[close + 1..];
    let end = typst_bridge::content_block_end(block)?;
    let len = close + 1 + end + 1;
    Some((args, block[1..end].trim().to_string(), len))
}

/// `text` without the `/* block 17 */` comments (and their line breaks)
/// copied from the paper.
fn without_block_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("/* block ") {
        let tail = &rest[i + "/* block ".len()..];
        let digits = tail.len() - tail.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let Some(after) = tail[digits..].strip_prefix(" */").filter(|_| digits > 0) else {
            out.push_str(&rest[..i + 1]);
            rest = &rest[i + 1..];
            continue;
        };
        out.push_str(&rest[..i]);
        rest = after.strip_prefix('\n').unwrap_or(after);
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// The index of the `close` that ends what starts just after an `open`
/// (nested pairs, strings and backslash escapes skipped).
fn matching(s: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    let mut in_string = false;
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '"' if open == '(' => in_string = !in_string,
            _ if in_string => {}
            c if c == open => depth += 1,
            c if c == close && depth == 0 => return Some(i),
            c if c == close => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Arguments split at commas outside strings.
fn split_args(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let (mut start, mut in_string, mut escaped) = (0, false, false);
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => in_string = !in_string,
            ',' if !in_string => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out.into_iter().filter(|a| !a.trim().is_empty()).collect()
}

/// Where a quoted selection is: the section heading before its block (if
/// any) and the whole top-level block's Typst, which Claude can find in
/// the paper.
pub fn place(heading: Option<&str>, block_label: &str, block_source: &str) -> String {
    let section = heading
        .map(|h| format!("in section \"{h}\", "))
        .unwrap_or_default();
    format!("{section}in this {block_label}:\n{block_source}")
}

/// What Claude reads of the project: the paper and its other files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Project {
    /// The paper's Typst, with block ids.
    pub paper: String,
    /// The text files (`refs.bib`: the bibliography): path and text.
    pub files: Vec<(String, String)>,
    /// The other files (pictures), by path.
    pub others: Vec<String>,
}

impl Project {
    /// What Claude reads of document `doc`.
    pub fn of(doc: &model::Document) -> Self {
        let (files, others) = crate::file::chat_files(doc);
        Self {
            paper: typst_bridge::serialize_document_with_ids(doc),
            files,
            others,
        }
    }
}

/// What goes to `claude` on stdin: the earlier messages and the question
/// (the paper Claude reads with its tools).
pub fn prompt(earlier: &[Message], question: &Message) -> String {
    let mut out = String::new();
    if !earlier.is_empty() {
        out.push_str("Our conversation so far:\n\n");
        for m in earlier {
            push_message(&mut out, m);
        }
        out.push_str("My new question:\n\n");
    }
    push_message(&mut out, question);
    out
}

/// The paper (in `<paper>`) and the project's files, as Claude reads them.
pub fn project_text(project: &Project) -> String {
    let mut out = format!("<paper>\n{}\n</paper>\n\n", project.paper);
    for (path, text) in &project.files {
        out.push_str(&format!("<file path=\"{path}\">\n{text}</file>\n\n"));
    }
    if !project.others.is_empty() {
        let others = project.others.join(", ");
        out.push_str(&format!(
            "Other files of the project (not text): {others}\n\n"
        ));
    }
    out
}

fn push_message(out: &mut String, m: &Message) {
    let who = match m.author {
        Author::User => "Me",
        Author::Claude => "You",
    };
    out.push_str(&format!("<message from=\"{who}\">\n"));
    if let Some(path) = &m.attachment {
        out.push_str(&format!(
            "Attached: a PDF, {path} (read it with the Read tool, at most 20 pages at a \
             time). If it is the paper marked up by hand, read every mark and propose \
             each correction with the tools; list the marks you cannot read.\n\n"
        ));
    }
    if let Some(q) = &m.quote {
        out.push_str(&format!(
            "About this selection ({}):\n<selection>\n{}\n</selection>\n\n",
            q.place, q.source
        ));
    }
    out.push_str(&m.text);
    out.push_str("\n</message>\n\n");
}

/// Rules the author and Claude agreed on (notation, style, how to answer),
/// sent with every question: for all papers (a file in the app's config
/// folder, [`load_all_rules`]) and for this paper (`claude-rules.md` in its
/// `.sem` file). Plain text, written as the author likes. Clearing the
/// conversation keeps them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    pub all: String,
    pub paper: String,
}

/// The file of the rules for all papers.
fn all_rules_file() -> std::path::PathBuf {
    gtk::glib::user_config_dir()
        .join("semantic-editor")
        .join("claude-rules.md")
}

/// The rules for all papers (none if there is no file yet).
pub fn load_all_rules() -> String {
    std::fs::read_to_string(all_rules_file()).unwrap_or_default()
}

pub fn save_all_rules(text: &str) -> Result<(), String> {
    let file = all_rules_file();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(file, text).map_err(|e| e.to_string())
}

/// Claude's instructions: [`SYSTEM_PROMPT`] and the rules.
pub fn system_prompt(rules: &Rules) -> String {
    let mut out = format!(
        "{SYSTEM_PROMPT}\n\nThe author and you agree on rules for your work \
         (notation, style, how to answer). They are kept, for all papers and for \
         this paper, and come with every question:\n\n"
    );
    for (name, text) in [("all papers", &rules.all), ("this paper", &rules.paper)] {
        let text = match text.trim() {
            "" => "(none yet)",
            text => text,
        };
        out.push_str(&format!("<rules for=\"{name}\">\n{text}\n</rules>\n\n"));
    }
    out.push_str(
        "Follow them in every answer; where they differ, this paper's rules \
         come first. When the author and you agree on a rule, or the author \
         asks you to remember one, propose it with propose_rules: the whole new \
         text of this paper's rules (for this paper only: its notation, its \
         names, how to write it) or of the rules for all papers (how to answer, \
         style in general), the agreed rule added in a short line of its own \
         and the rest kept. It shows as a card the author applies or not. \
         Propose a rule only when one was agreed, not from a single request.",
    );
    out
}

/// The chat's Claude Code config folder, under the host's home. Sign in with
/// `CLAUDE_CONFIG_DIR=~/.config/semantic-editor/claude claude`, then `/login`.
pub const CONFIG_DIR: &str = ".config/semantic-editor/claude";

/// Which Claude account the chat uses: the one signed in in the app's
/// config folder ([`CONFIG_DIR`]) or the user's Claude Code one (`~/.claude`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Account {
    App,
    ClaudeCode,
}

impl Account {
    /// The name in the menu's action target and the saved file.
    pub fn name(self) -> &'static str {
        match self {
            Account::App => "app",
            Account::ClaudeCode => "claude-code",
        }
    }

    pub fn from_name(name: &str) -> Self {
        match name.trim() {
            "claude-code" => Account::ClaudeCode,
            _ => Account::App,
        }
    }

    fn file() -> std::path::PathBuf {
        gtk::glib::user_config_dir()
            .join("semantic-editor")
            .join("claude-account")
    }

    /// The account chosen last (the app's own before any choice).
    pub fn saved() -> Self {
        std::fs::read_to_string(Self::file()).map_or(Account::App, |s| Self::from_name(&s))
    }

    pub fn save(self) {
        let file = Self::file();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, self.name());
    }
}

/// The command line. In the Flatpak, `claude` runs on the host through
/// `flatpak-spawn` (a login shell finds it in `~/.local/bin`), in `/tmp`
/// so no project's `CLAUDE.md` is read. With [`Account::App`] it has its
/// own config folder ([`CONFIG_DIR`]), so it can be signed in to another
/// account than the user's Claude Code.
///
/// Its tools: the web, and the paper of window `window` through the app's
/// MCP helper (`semantic-editor-mcp --window N`, run in the Flatpak by
/// `flatpak run`), allowed up front since `-p` cannot ask. Its
/// instructions carry the `rules` ([`system_prompt`]).
pub fn command(in_flatpak: bool, window: u64, account: Account, rules: &Rules) -> Vec<String> {
    let system_prompt = system_prompt(rules);
    let helper = match in_flatpak {
        true => serde_json::json!({
            "command": "flatpak",
            "args": ["run", "--command=semantic-editor-mcp", crate::app_id::APP_ID,
                "--window", window.to_string()],
        }),
        false => serde_json::json!({
            "command": std::env::current_exe()
                .map(|exe| exe.with_file_name("semantic-editor-mcp"))
                .unwrap_or_default(),
            "args": ["--window", window.to_string()],
        }),
    };
    let mcp = serde_json::json!({ "mcpServers": { "paper": helper } }).to_string();
    let mut allowed = vec!["WebSearch".to_string(), "WebFetch".into()];
    allowed.extend(crate::window::tools::allowed("paper"));
    // Files attached to a question, and nothing else on the disk.
    let attachments = attachments_dir().to_string_lossy().into_owned();
    allowed.push(format!("Read(/{attachments}/**)"));
    let allowed = allowed.join(",");
    let claude = [
        "claude",
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        // The web (cited papers, BibTeX entries) and Read, allowed only
        // for the attachments.
        "--tools",
        "WebSearch,WebFetch,Read",
        "--add-dir",
        attachments.as_str(),
        "--allowedTools",
        allowed.as_str(),
        "--mcp-config",
        mcp.as_str(),
        "--strict-mcp-config",
        "--no-session-persistence",
        "--setting-sources",
        "",
        "--system-prompt",
        system_prompt.as_str(),
    ];
    let mut argv: Vec<String> = vec![];
    if in_flatpak {
        argv.extend(["flatpak-spawn", "--host", "--directory=/tmp"].map(String::from));
    }
    let script = match account {
        Account::App => format!("CLAUDE_CONFIG_DIR=\"$HOME/{CONFIG_DIR}\" exec \"$0\" \"$@\""),
        Account::ClaudeCode => "unset CLAUDE_CONFIG_DIR; exec \"$0\" \"$@\"".into(),
    };
    argv.extend(["bash".into(), "-lc".into(), script]);
    argv.extend(claude.map(String::from));
    argv
}

/// What one line of `claude`'s stream JSON says.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// More of the answer.
    Text(String),
    /// The answer is complete, and what it took.
    Done(Stats),
    /// The model answering (from Claude Code's start).
    Model(String),
    /// It failed, with Claude Code's message ("Not logged in · …").
    Failed(String),
    /// How much of the account's usage limits is used.
    Usage(Vec<Limit>),
    /// Claude uses a tool (a web search, a page read), said for the status
    /// line: "Searching the web for “…”…". The text so far was written
    /// before it, not part of the answer, unless the tool proposes a
    /// change or remark (`proposal`): that goes in the answer there.
    Tool { status: String, proposal: bool },
    /// Anything else (start, status).
    Other,
}

/// What an answer took, from Claude Code's result: its time in ms (all,
/// and waiting for the API) and tokens (new input, input read from and
/// written to the cache, output and the thinking in it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub duration_ms: u64,
    pub api_ms: u64,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub thinking: u64,
}

impl Stats {
    fn of(result: &serde_json::Value) -> Self {
        let n = |v: &serde_json::Value| v.as_u64().unwrap_or_default();
        let usage = &result["usage"];
        Self {
            duration_ms: n(&result["duration_ms"]),
            api_ms: n(&result["duration_api_ms"]),
            input: n(&usage["input_tokens"]),
            cache_read: n(&usage["cache_read_input_tokens"]),
            cache_write: n(&usage["cache_creation_input_tokens"]),
            output: n(&usage["output_tokens"]),
            thinking: n(&usage["output_tokens_details"]["thinking_tokens"]),
        }
    }
}

/// Where the time of one run of `claude` went, measured by the app (ms
/// since it was started) and reported by Claude Code (`stats`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timing {
    pub model: String,
    /// Size of what went on stdin.
    pub prompt_bytes: usize,
    /// The first line Claude Code wrote, the first text of the answer
    /// (after the last tool), the end.
    pub first_event_ms: u64,
    pub first_text_ms: u64,
    pub done_ms: u64,
    /// A run sending an answer back to be fixed (the how-manieth).
    pub fix: u32,
    pub stats: Stats,
}

impl Timing {
    /// For the status line's tooltip.
    pub fn summary(&self) -> String {
        let s = |ms: u64| format!("{:.1} s", ms as f64 / 1000.0);
        let k = |n: u64| match n {
            0..1000 => n.to_string(),
            _ => format!("{:.1}k", n as f64 / 1000.0),
        };
        let st = &self.stats;
        let tokens_in = st.input + st.cache_read + st.cache_write;
        let fix = match self.fix {
            0 => String::new(),
            n => format!(" (fix {n})"),
        };
        format!(
            "{}{fix}: prompt {} kB, {} tokens in ({} from the cache)\n\
             Claude Code started its answer after {}, first text after {}, done after {}\n\
             Claude Code's own time {} (waiting for the model {})\n\
             {} tokens out, {} of them thinking",
            self.model,
            self.prompt_bytes / 1000,
            k(tokens_in),
            k(st.cache_read),
            s(self.first_event_ms),
            s(self.first_text_ms),
            s(self.done_ms),
            s(st.duration_ms),
            s(st.api_ms),
            k(st.output),
            k(st.thinking),
        )
    }

    /// One line of the timings log (JSON).
    pub fn log_line(&self) -> String {
        let st = &self.stats;
        serde_json::json!({
            "model": self.model,
            "fix": self.fix,
            "prompt_bytes": self.prompt_bytes,
            "first_event_ms": self.first_event_ms,
            "first_text_ms": self.first_text_ms,
            "done_ms": self.done_ms,
            "claude_ms": st.duration_ms,
            "api_ms": st.api_ms,
            "input": st.input,
            "cache_read": st.cache_read,
            "cache_write": st.cache_write,
            "output": st.output,
            "thinking": st.thinking,
        })
        .to_string()
    }
}

/// One usage limit of the account: a window ("five_hour", "seven_day"),
/// the part of it used (0 to 1), and when it resets (Unix seconds).
#[derive(Debug, PartialEq, Clone)]
pub struct Limit {
    pub window: String,
    pub used: f64,
    pub resets_at: i64,
}

impl Limit {
    /// Its name as the chat shows it.
    pub fn name(&self) -> String {
        match self.window.as_str() {
            "five_hour" => "5 h".into(),
            "seven_day" => "week".into(),
            w => w.replace('_', " "),
        }
    }
}

/// The limits as the chat shows them: "5 h 2% · week 32%".
pub fn usage_text(limits: &[Limit]) -> String {
    limits
        .iter()
        .map(|l| format!("{} {:.0}%", l.name(), l.used * 100.0))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// How many times an answer whose changes do not compile is sent back to
/// Claude to be fixed before it is shown as it is.
pub const MAX_FIXES: u32 = 2;

/// The parts of an answer to check, each named as Claude wrote it
/// (`#change(block: 17)`, the text by its first words) with the Typst to
/// compile: the text and remarks as shown; a block change's blocks; a
/// header change, a line of text under the new header.
pub fn proposals(parts: &[Part]) -> Vec<(String, String)> {
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Text(text) if text.trim().is_empty() => None,
            Part::Text(text) => Some((format!("your text {}", opening(text)), text.clone())),
            Part::Remark { block, text, .. } => {
                Some((format!("#remark(block: {block})"), text.clone()))
            }
            Part::Change {
                block,
                to: None,
                text,
            } => Some((format!("#change(block: {block})"), text.clone())),
            Part::Change {
                block,
                to: Some(to),
                text,
            } => Some((format!("#change(block: {block}, to: {to})"), text.clone())),
            Part::Insert { after, text } => {
                Some((format!("#change(after: {after})"), text.clone()))
            }
            Part::Header { .. } => Some(("#change(header: true)".into(), "Text.".into())),
            _ => None,
        })
        .collect()
}

/// The first words of `text`, quoted, so Claude can tell which text failed.
fn opening(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().take(8).collect();
    let more = text.split_whitespace().count() > words.len();
    format!("“{}{}”", words.join(" "), if more { " …" } else { "" })
}

/// The question that sends an answer back: its parts that do not compile,
/// with their errors.
pub fn fix_request(failures: &[(String, Vec<String>)]) -> String {
    let mut out =
        String::from("Some parts of your answer do not compile with the paper's header:\n\n");
    for (head, errors) in failures {
        out.push_str(&format!("{head}: {}\n", errors.join("; ")));
    }
    out.push_str(
        "\nGive your whole answer again, with these fixed, and nothing \
         about this check.",
    );
    out
}

/// What the status line says while Claude uses tool `name` with `input`.
fn tool_status(name: &str, input: &serde_json::Value) -> String {
    match name {
        "WebSearch" => match input["query"].as_str() {
            Some(q) => format!("Searching the web for “{q}”…"),
            None => "Searching the web…".into(),
        },
        "WebFetch" => {
            let url = input["url"].as_str().unwrap_or_default();
            let rest = url.split_once("://").map_or(url, |(_, r)| r);
            let host = rest.split('/').next().unwrap_or_default();
            let host = host.strip_prefix("www.").unwrap_or(host);
            match host.is_empty() {
                true => "Reading a web page…".into(),
                false => format!("Reading {host}…"),
            }
        }
        "mcp__paper__read_paper" => "Reading the paper…".into(),
        "mcp__paper__read_selection" => "Reading the selection…".into(),
        "mcp__paper__read_block" => match input["block"].as_u64() {
            Some(block) => format!("Reading block {block}…"),
            None => "Reading a block…".into(),
        },
        "mcp__paper__check_typst" => "Checking that it compiles…".into(),
        "mcp__paper__list_versions" => "Reading the versions…".into(),
        "mcp__paper__read_version" => "Reading an old version…".into(),
        "mcp__paper__diff_versions" => "Comparing versions…".into(),
        "mcp__paper__propose_remark" => "Writing a remark…".into(),
        "mcp__paper__propose_file" => "Writing a file…".into(),
        n if n.starts_with("mcp__paper__propose_") => "Writing a change…".into(),
        _ => format!("Using {name}…"),
    }
}

pub fn parse_line(line: &str) -> Event {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return Event::Other;
    };
    match v["type"].as_str() {
        Some("stream_event") => {
            let delta = &v["event"]["delta"];
            match (v["event"]["type"].as_str(), delta["type"].as_str()) {
                (Some("content_block_delta"), Some("text_delta")) => {
                    Event::Text(delta["text"].as_str().unwrap_or_default().to_string())
                }
                _ => Event::Other,
            }
        }
        Some("result") if v["is_error"].as_bool() == Some(true) => Event::Failed(
            v["result"]
                .as_str()
                .unwrap_or("Claude Code failed")
                .to_string(),
        ),
        Some("result") => Event::Done(Stats::of(&v)),
        Some("system") if v["subtype"].as_str() == Some("init") => match v["model"].as_str() {
            Some(model) => Event::Model(model.to_string()),
            None => Event::Other,
        },
        // A whole message of Claude's: one that calls a tool comes before
        // the answer.
        Some("assistant") => {
            let content = v["message"]["content"].as_array();
            let tool = content
                .into_iter()
                .flatten()
                .find(|c| c["type"].as_str() == Some("tool_use"));
            match tool {
                Some(t) => {
                    let name = t["name"].as_str().unwrap_or_default();
                    Event::Tool {
                        status: tool_status(name, &t["input"]),
                        proposal: name.starts_with("mcp__paper__propose_"),
                    }
                }
                None => Event::Other,
            }
        }
        Some("rate_limit_event") => {
            let windows = v["rate_limit_info"]["unifiedWindows"].as_object();
            let mut limits: Vec<Limit> = windows
                .into_iter()
                .flatten()
                .filter_map(|(window, w)| {
                    Some(Limit {
                        window: window.clone(),
                        used: w["utilization"].as_f64()?,
                        resets_at: w["resetsAt"].as_i64().unwrap_or_default(),
                    })
                })
                .collect();
            // The shorter window first.
            limits.sort_by_key(|l| l.resets_at);
            match limits.is_empty() {
                true => Event::Other,
                false => Event::Usage(limits),
            }
        }
        _ => Event::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str, quote: Option<Quote>) -> Message {
        Message {
            author: Author::User,
            text: text.into(),
            quote,
            attachment: None,
        }
    }

    #[test]
    fn usage_limits() {
        let line = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","unifiedWindows":{"seven_day":{"utilization":0.32,"resetsAt":1796371200,"status":"allowed"},"five_hour":{"utilization":0.02,"resetsAt":1796130600,"status":"allowed"}}}}"#;
        let Event::Usage(limits) = parse_line(line) else {
            panic!("no usage");
        };
        assert_eq!(limits[0].window, "five_hour");
        assert_eq!(limits[0].resets_at, 1796130600);
        assert_eq!(usage_text(&limits), "5 h 2% · week 32%");
        let none = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}"#;
        assert_eq!(parse_line(none), Event::Other);
    }

    #[test]
    fn stream_lines() {
        let text = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"x^2"}}}"#;
        assert_eq!(parse_line(text), Event::Text("x^2".into()));
        let start = r#"{"type":"stream_event","event":{"type":"message_start"}}"#;
        assert_eq!(parse_line(start), Event::Other);
        let done = r#"{"type":"result","subtype":"success","is_error":false,"result":"x^2"}"#;
        assert_eq!(parse_line(done), Event::Done(Stats::default()));
        let done = r#"{"type":"result","is_error":false,"duration_ms":6742,"duration_api_ms":6559,
            "usage":{"input_tokens":4,"cache_creation_input_tokens":2878,"cache_read_input_tokens":2010,
            "output_tokens":162,"output_tokens_details":{"thinking_tokens":20}}}"#;
        let Event::Done(stats) = parse_line(done) else {
            panic!("not done");
        };
        assert_eq!((stats.duration_ms, stats.api_ms), (6742, 6559));
        assert_eq!(
            (
                stats.input,
                stats.cache_read,
                stats.cache_write,
                stats.output,
                stats.thinking
            ),
            (4, 2010, 2878, 162, 20)
        );
        let init = r#"{"type":"system","subtype":"init","model":"claude-opus-5-5"}"#;
        assert_eq!(parse_line(init), Event::Model("claude-opus-5-5".into()));
        let failed = r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}"#;
        assert_eq!(
            parse_line(failed),
            Event::Failed("Not logged in · Please run /login".into())
        );
        assert_eq!(parse_line("bash: claude: command not found"), Event::Other);
        assert_eq!(
            parse_line(r#"{"type":"system","subtype":"init"}"#),
            Event::Other
        );
    }

    #[test]
    fn prompt_holds_conversation_and_selection() {
        let quote = Quote {
            place: place(Some("Results"), "theorem", "#theorem[$a = b$]"),
            source: "$a = b$".into(),
        };
        let first = prompt(&[], &user("Why?", Some(quote.clone())));
        assert!(!first.contains("<paper>"), "read with the tools");
        assert!(first.starts_with("<message from=\"Me\">"));
        assert!(!first.contains("conversation so far"));
        assert!(first.contains("in section \"Results\", in this theorem:\n#theorem[$a = b$]"));
        assert!(first.contains("<selection>\n$a = b$\n</selection>"));
        let answer = Message {
            author: Author::Claude,
            text: "Because.".into(),
            quote: None,
            attachment: None,
        };
        let earlier = [user("Why?", Some(quote)), answer];
        let second = prompt(&earlier, &user("Sure?", None));
        let (before, after) = second.split_once("My new question").unwrap();
        assert!(before.contains("<message from=\"You\">\nBecause.\n</message>"));
        assert!(after.contains("<message from=\"Me\">\nSure?\n</message>"));
        assert!(!after.contains("<selection>"));
    }

    #[test]
    fn command_runs_on_the_host_in_the_flatpak() {
        let host = command(true, 3, Account::App, &Rules::default());
        assert_eq!(host[..3], ["flatpak-spawn", "--host", "--directory=/tmp"]);
        // The paper through the app's helper, for this window.
        let mcp = host.iter().position(|a| a == "--mcp-config").unwrap();
        let config: serde_json::Value = serde_json::from_str(&host[mcp + 1]).unwrap();
        let helper = &config["mcpServers"]["paper"];
        assert_eq!(helper["command"], "flatpak");
        let args: Vec<&str> = helper["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a.as_str())
            .collect();
        assert_eq!(args[..2], ["run", "--command=semantic-editor-mcp"]);
        assert_eq!(args[3..], ["--window", "3"]);
        let local = command(false, 3, Account::App, &Rules::default());
        assert_eq!(local[..2], ["bash", "-lc"]);
        assert!(
            local[2].starts_with("CLAUDE_CONFIG_DIR=\"$HOME/.config/semantic-editor/claude\" exec")
        );
        let other = command(false, 3, Account::ClaudeCode, &Rules::default());
        assert!(other[2].starts_with("unset CLAUDE_CONFIG_DIR; exec"));
        assert_eq!(local[3], "claude");
        let tools = local.iter().position(|a| a == "--tools").unwrap();
        assert_eq!(local[tools + 1], "WebSearch,WebFetch,Read");
        let allowed = local.iter().position(|a| a == "--allowedTools").unwrap();
        assert!(local[allowed + 1].starts_with("WebSearch,WebFetch,mcp__paper__read_paper,"));
        // Read: only the attachments (an absolute path: `//…`).
        let dir = attachments_dir().to_string_lossy().into_owned();
        assert!(local[allowed + 1].ends_with(&format!(",Read(/{dir}/**)")));
        assert!(dir.starts_with('/'));
    }

    /// Both rules go into Claude's instructions with every question.
    #[test]
    fn rules_are_in_the_instructions() {
        let rules = Rules {
            all: "Answer in English.\n".into(),
            paper: "Write B^L for the left boundary.".into(),
        };
        let argv = command(false, 3, Account::App, &rules);
        let at = argv.iter().position(|a| a == "--system-prompt").unwrap();
        let prompt = &argv[at + 1];
        assert!(prompt.starts_with(SYSTEM_PROMPT));
        assert!(prompt.contains("<rules for=\"all papers\">\nAnswer in English.\n</rules>"));
        assert!(
            prompt
                .contains("<rules for=\"this paper\">\nWrite B^L for the left boundary.\n</rules>")
        );
        let none = system_prompt(&Rules::default());
        assert!(none.contains("<rules for=\"this paper\">\n(none yet)\n</rules>"));
    }

    /// A conversation is saved as `chat.json` and reads back the same; an
    /// empty one is not saved.
    #[test]
    fn conversations_are_saved() {
        let messages = vec![
            user(
                "Why?",
                Some(Quote {
                    place: "in this lemma".into(),
                    source: "$x$".into(),
                }),
            ),
            Message {
                author: Author::Claude,
                text: "Because.".into(),
                quote: None,
                attachment: None,
            },
        ];
        let json = to_json(&messages).unwrap();
        assert!(json.contains("\"author\": \"claude\""));
        assert_eq!(from_json(&json).unwrap(), messages);
        assert_eq!(to_json(&[]), None);
        assert!(from_json("{").is_err());
    }

    /// Proposals made with tools are written into the answer as markup that
    /// reads back as the same parts, whatever their text holds.
    #[test]
    fn proposal_markup_reads_back() {
        let pair = |find: &str, by: &str| Pair {
            find: find.into(),
            by: by.into(),
        };
        let all = [
            Part::Remark {
                block: 3,
                at: Some("say \"x\" \\ y".into()),
                text: "Why $(0, 1]$?".into(),
            },
            Part::Remark {
                block: 4,
                at: None,
                text: "Hm.".into(),
            },
            Part::Change {
                block: 5,
                to: Some(7),
                text: "#lemma[$f(x)$ with `code`.]".into(),
            },
            Part::Insert {
                after: 6,
                text: "#lemma[New.]".into(),
            },
            Part::Header {
                text: "#let f = 1\n".into(),
            },
            Part::Replace {
                about: "hat".into(),
                pairs: vec![pair("\\^ ({1})", "hat({1})"), pair("a`b", "``")],
            },
            Part::File {
                path: "refs.bib".into(),
                text: "@misc{a, note = {```}}\n".into(),
            },
            Part::Rules {
                all: false,
                text: "Write B^L, not B_L.\nNo `code` in answers.\n".into(),
            },
            Part::Rules {
                all: true,
                text: "Answer briefly.\n".into(),
            },
        ];
        for part in all {
            let text = format!("Before.\n{}\nAfter.", markup(&part));
            let parts = parts(&text);
            assert_eq!(parts.get(1), Some(&part), "{text}");
        }
    }

    /// An answer's text, remarks and changes are checked, named as Claude
    /// wrote them, and the failing ones go back with their errors.
    #[test]
    fn proposals_to_check() {
        let parts = parts(
            "Like this:\n#change(block: 3)[New $x$.]\n#change(block: 4, to: 6)[Two.]\n\
             #change(header: true)[#let f = 1]\n#remark(block: 2)[Hm.]",
        );
        let found = proposals(&parts);
        let heads: Vec<&str> = found.iter().map(|(h, _)| h.as_str()).collect();
        assert_eq!(
            heads,
            [
                "your text “Like this:”",
                "#change(block: 3)",
                "#change(block: 4, to: 6)",
                "#change(header: true)",
                "#remark(block: 2)"
            ]
        );
        assert_eq!(found[1].1, "New $x$.");
        assert_eq!(
            opening("One two three four five six seven eight nine"),
            "“One two three four five six seven eight …”"
        );
        let request = fix_request(&[(
            "#change(block: 3)".into(),
            vec!["unknown variable: f".into()],
        )]);
        assert!(
            request.contains("#change(block: 3): unknown variable: f"),
            "{request}"
        );
    }

    /// A run's timings, as the status line's tooltip shows them.
    #[test]
    fn timing_summary() {
        let timing = Timing {
            model: "claude-opus-5-5".into(),
            prompt_bytes: 182_400,
            first_event_ms: 900,
            first_text_ms: 12_300,
            done_ms: 25_100,
            fix: 1,
            stats: Stats {
                duration_ms: 24_500,
                api_ms: 23_900,
                input: 10,
                cache_read: 40_000,
                cache_write: 5_000,
                output: 1_200,
                thinking: 800,
            },
        };
        let summary = timing.summary();
        assert!(
            summary.starts_with(
                "claude-opus-5-5 (fix 1): prompt 182 kB, 45.0k tokens in (40.0k from the cache)"
            ),
            "{summary}"
        );
        assert!(
            summary.contains("first text after 12.3 s, done after 25.1 s"),
            "{summary}"
        );
        assert!(
            summary.ends_with("1.2k tokens out, 800 of them thinking"),
            "{summary}"
        );
        assert!(timing.log_line().contains("\"api_ms\":23900"));
    }

    /// A message calling a tool says what it does for the status line.
    #[test]
    fn tool_use_status() {
        let line = |name: &str, input: &str| {
            format!(
                "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\
                 \"text\":\"Let me look.\"}},{{\"type\":\"tool_use\",\"name\":\"{name}\",\
                 \"input\":{input}}}]}}}}"
            )
        };
        assert_eq!(
            parse_line(&line("WebSearch", "{\"query\":\"MPO compression\"}")),
            Event::Tool {
                status: "Searching the web for “MPO compression”…".into(),
                proposal: false,
            }
        );
        assert_eq!(
            parse_line(&line(
                "WebFetch",
                "{\"url\":\"https://www.arxiv.org/abs/1234\"}"
            )),
            Event::Tool {
                status: "Reading arxiv.org…".into(),
                proposal: false,
            }
        );
        let answer = "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Hi\"}]}}";
        assert_eq!(parse_line(answer), Event::Other);
    }

    /// An answer's link to a place, as the chat shows it (imported), is a
    /// link from its words to `block:` and the block's id.
    #[test]
    fn answer_link_to_place() {
        let doc = typst_bridge::import_typ(r#"See #link("block:17")[the lemma]."#);
        fn ids(v: &[model::InlineNode], out: &mut Vec<model::NodeId>) {
            for inline in v {
                out.push(inline.id);
                if let Some(body) = inline.body() {
                    ids(body, out);
                }
            }
        }
        let mut all = vec![];
        ids(doc.blocks[0].kind.text_inlines().unwrap(), &mut all);
        let urls: Vec<_> = all.iter().filter_map(|&id| doc.link_url(id)).collect();
        assert!(urls.iter().any(|u| u == "block:17"), "{urls:?}");
    }

    /// Remark calls are cut out of an answer with their block, phrase and
    /// text (brackets nested, a `]` in the phrase); one not readable stays
    /// text.
    #[test]
    fn answer_parts() {
        let answer = "Two points.\n#remark(block: 17, at: \"for [every] \\\"x\\\"\")[Is $f[x]$ *defined*?]\n\
            #remark(block:3)[Whole.]\nEnd. #remark(at: 2)[no]";
        assert_eq!(
            parts(answer),
            [
                Part::Text("Two points.\n".into()),
                Part::Remark {
                    block: 17,
                    at: Some("for [every] \"x\"".into()),
                    text: "Is $f[x]$ *defined*?".into(),
                },
                Part::Text("\n".into()),
                Part::Remark {
                    block: 3,
                    at: None,
                    text: "Whole.".into(),
                },
                Part::Text("\nEnd. #remark(at: 2)[no]".into()),
            ]
        );
        assert_eq!(parts("No remarks."), [Part::Text("No remarks.".into())]);
    }

    /// A change ends where Typst ends its body: a bracket of an interval in
    /// math does not end it (it did, and the rest of the change and the
    /// text after it showed as broken math).
    #[test]
    fn answer_change_with_interval() {
        let answer = "#change(block: 2)[On $(0, 1]$ and $[0, 1)$.] Then $x$.";
        assert_eq!(
            parts(answer),
            [
                Part::Change {
                    block: 2,
                    to: None,
                    text: "On $(0, 1]$ and $[0, 1)$.".into(),
                },
                Part::Text(" Then $x$.".into()),
            ]
        );
    }

    /// A file call is cut out with its path and whole text (a language tag
    /// dropped); one without raw text stays text.
    #[test]
    fn answer_files() {
        let answer = "New:\n#file(\"refs.bib\", ````bib\n@misc{a,\n  title = {A},\n}\n````)\nDone. \
            #file(\"x.bib\")";
        assert_eq!(
            parts(answer),
            [
                Part::Text("New:\n".into()),
                Part::File {
                    path: "refs.bib".into(),
                    text: "@misc{a,\n  title = {A},\n}\n".into(),
                },
                Part::Text("\nDone. #file(\"x.bib\")".into()),
            ]
        );
    }

    /// Change calls are cut out with their block and new Typst, block
    /// comments copied from the paper left out; with other arguments one
    /// stays text.
    #[test]
    fn answer_changes() {
        let answer = "Better:\n#change(block: 4)[\n#lemma[\n/* block 5 */\nLet $x[1]$.\n]\n]\n\
            #remark(block: 4)[Old.] #change(block: 4, at: \"x\")[no]";
        assert_eq!(
            parts(answer),
            [
                Part::Text("Better:\n".into()),
                Part::Change {
                    block: 4,
                    to: None,
                    text: "#lemma[\nLet $x[1]$.\n]".into(),
                },
                Part::Text("\n".into()),
                Part::Remark {
                    block: 4,
                    at: None,
                    text: "Old.".into(),
                },
                Part::Text(" #change(block: 4, at: \"x\")[no]".into()),
            ]
        );
        assert_eq!(
            without_block_comments("a /* block x */ b"),
            "a /* block x */ b"
        );
        let answer =
            "#change(header: true)[\n#import \"x\": *\n]\n#change(block: 5, to: 7)[#definition[T]]";
        assert_eq!(
            parts(answer),
            [
                Part::Header {
                    text: "#import \"x\": *\n".into(),
                },
                Part::Text("\n".into()),
                Part::Change {
                    block: 5,
                    to: Some(7),
                    text: "#definition[T]".into(),
                },
            ]
        );
    }

    /// A replacement call is cut out with its description and pairs of raw
    /// text (brackets and commas inside them); without pairs it stays text.
    #[test]
    fn answer_replacements() {
        let answer = "Fix:\n#replace(about: \"hat(…) for \\\"^\\\"\", (`\\^ ({1})`, `hat({1})`),\n  (``` a`b ```, `c, (d`))\nDone. #replace(about: \"x\")";
        assert_eq!(
            parts(answer),
            [
                Part::Text("Fix:\n".into()),
                Part::Replace {
                    about: "hat(…) for \"^\"".into(),
                    pairs: vec![
                        Pair {
                            find: "\\^ ({1})".into(),
                            by: "hat({1})".into(),
                        },
                        Pair {
                            find: "a`b".into(),
                            by: "c, (d".into(),
                        },
                    ],
                },
                Part::Text("\nDone. #replace(about: \"x\")".into()),
            ]
        );
    }

    /// A header's lines compared: kept, removed and added, in order.
    #[test]
    fn header_lines_compared() {
        use Diff::*;
        assert_eq!(
            line_diff("a\nb\nc\n", "a\nx\nc\nd\n"),
            [
                (Same, "a"),
                (Removed, "b"),
                (Added, "x"),
                (Same, "c"),
                (Added, "d")
            ]
        );
        assert_eq!(line_diff("", "a"), [(Added, "a")]);
    }
}
