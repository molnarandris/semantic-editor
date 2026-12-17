# Semantic Editor

**A structural editor for mathematical writing, built on [Typst](https://typst.app).**
You type on the typeset page itself. There is no source pane next to a preview.
Formulas are trees: the caret moves into fractions, scripts and function arguments, as in
[TeXmacs](https://www.texmacs.org) or [LyX](https://www.lyx.org). What you see is
Typst's own output, and the document saves and exports as ordinary Typst.

![The editor with the sample document: outline pane, numbered headings, an equation, a
CeTZ diagram in a figure](docs/screenshots/editor.png)

> **Status:** an early prototype. Expect rough edges, and keep backups of anything
> important.

It is a native GNOME app, written in Rust with GTK 4 and libadwaita. Typst 0.15 is built in.

## Why

Typst source is pleasant to write, but math-heavy text in source form is still hard to
read while you are writing it. WYSIWYG math editors usually have their own typesetting
and their own file formats. This editor tries to give you both:

- **Edit the result.** Every block of the document is compiled by Typst and drawn as it
  will print. The caret lives in that picture.
- **Structure, not characters.** `a/b` makes a fraction with the caret in the
  denominator. `^` and `_` make scripts. ← and → step into and out of structures, and
  Backspace on a structure selects it first, then deletes it.
- **Plain Typst underneath.** Export gives an ordinary Typst project, and existing
  `.typ` files open as editable documents. Whatever the editor does not understand stays
  as raw Typst that you can still edit.
- **Fast.** Only the blocks you change are recompiled, and renders are cached in memory
  and on disk.

## Features

- **Text:** paragraphs, headings, *emphasis* and **strong**, lists, links, footnotes,
  and any Typst call with a content body (`#underline[…]`, your own `#note[…]`).
  `_` or `*` typed over a selection makes it emphasised or bold. Code in text
  (`#h(2em)`, `#sym.dagger`) shows as rendered; the caret steps over it, and a pop-up
  beside it changes its source.
- **Theorems and proofs** from your header's own functions (`#lemma[…]`), or from
  ctheorems, with titles, nesting and numbering.
- **Formulas:** inline and display, numbered, multi-line with `&`. Fractions, scripts,
  roots, accents, `cases`, matrices, `attach`, `lr(…)`, function calls with their
  options. Symbol names complete as you type (`alpha` → α, `->` → →). Tab after a
  symbol steps through its variants, as in TeXmacs (`*`: ⋅ × ∗ ⋆ ∘ ⊗), those the paper
  uses most first; a pop-up shows them once Tab is pressed, to click.
- **Figures** with captions: pictures copied into the project, CeTZ diagrams.
- **Labels and references:** resting the pointer on a number (an equation's "(3)", a
  theorem's "Lemma 3.", a section's "2.1") shows its label, to edit or add. `@` offers the
  labels, or a number: `@Eq. 15`. Ctrl+click follows a reference. Renaming a label
  takes its references along. BibTeX citations.
- **Selection, copy and paste** as Typst source, so text from any `.typ` file can be
  pasted in.
- **Find and replace** (Ctrl+F, Ctrl+H), on the paper and inside formulas.
- **Problems:** a block that does not compile shows a red box that opens its Typst.
  *Next Problem* (F8) visits it, and broken references and duplicate labels.
- **Outline pane** of the headings as Typst draws them.
- **Remarks:** notes on a passage or a block, kept beside the text, not in it. They
  follow the text as you edit it.
- **Chat with Claude** through your own [Claude Code](https://claude.com/claude-code)
  login (no API key). Claude reads the paper and can look things up on the web. It
  can propose remarks, changes to blocks, new blocks, the header or `refs.bib`, and one edit
  repeated across the whole paper. Nothing changes until you press *Apply*, and every
  change can be undone. A PDF can be attached to a question (the paper marked up by
  hand on a tablet): Claude reads the marks and proposes each correction. A button at
  the top of the chat switches between two Claude accounts: Claude Code's own and the app's
  (sign in once with `CLAUDE_CONFIG_DIR=~/.config/semantic-editor/claude claude`).
  *Rules* at the top of the chat holds what you agree with Claude (notation, style, how
  to answer), for this paper (saved in its file) and for all papers; Claude gets them
  with every question, also after the conversation is cleared. When you agree on a rule
  in the chat, Claude proposes it as a card to apply.
- **MCP:** Claude Code reads the paper open in the editor and proposes remarks and
  changes through tools, each compiled before it shows as a card: the app's chat does,
  and so can Claude Code in a terminal (its cards show in the window's chat, "From
  Claude Code"). Add it once with
  `claude mcp add semantic-editor -- flatpak run --command=semantic-editor-mcp io.github.molnarandris.SemanticEditor.Devel`.
- **Files:** a `.sem` file is a zip with the document, the pictures, `refs.bib`, the
  conversation with Claude (kept, not in the versions) and a
  generated `main.typ` that compiles with `typst` as is. Existing `.typ` files open as
  editable documents. Export gives a PDF or a Typst project.
- **Version history:** every save is a version (git inside the `.sem`). Name
  versions, open old ones read-only, restore them. Claude can read the versions too:
  what changed since one, and proposals putting blocks back as they were.

## Keys

| Key | Effect |
| --- | --- |
| `$`, `$$` | inline formula, display formula |
| `/`, `^`, `_` | fraction, superscript, subscript of what is before the caret (or of the selection) |
| ← → | move by one place, entering and leaving structures |
| ↑ ↓ | numerator ↔ denominator, base ↔ scripts, between lines |
| Esc | out of the structure the caret is in |
| Tab, Shift+Tab | after a symbol: its next or previous variant (`*` → ⋅ × ∗ ⋆ ∘ ⊗, `<` → < ⟨ ≺ ⊂ ◁); else the next or previous empty slot; indent or outdent a list item |
| Backspace | after a structure: select it, then delete it |
| Enter, Shift+Enter | new paragraph (or list item, or case), line break |
| Ctrl+Enter or double click | edit a diagram's or raw block's source |
| Ctrl+click, Alt+← | follow a reference, go back |
| F8, Shift+F8 | next or previous problem |
| Ctrl+F, Ctrl+H | find, replace |
| Ctrl+Z, Ctrl+Shift+Z | undo, redo |
| Ctrl+C, Ctrl+X, Ctrl+V | copy, cut, paste (as Typst) |
| Ctrl+S, Ctrl+O, Ctrl+E | save, open, export PDF |

## Known limits

- The editor compiles each block on its own, so things that need the whole document
  (a forward `query`, the last page) are approximate on screen. The export is a normal
  compile.
- A header template that produces content shows it in every block.
- Code inside a formula is boxed, so such operators may lose limits or `lr` scaling on
  screen.
- Labels made in code (`label("…")`) are not seen.

## Planned

- Tables, copying parts of equations, Ctrl+B/I on a selection.
- Comparing versions, branches, saving a copy without history.
- Multi-file Typst projects (`#include`) and more Typst packages.

What is planned in detail is in [`TODO.md`](TODO.md); how the code is built and why in
[`NOTES.md`](NOTES.md). Bugs and requests: GitHub issues.

## Building

The app is built with Flatpak against the GNOME 51 SDK. You need `flatpak`,
`flatpak-builder`, the `org.gnome.Sdk//51` runtime and the
`org.freedesktop.Sdk.Extension.rust-stable` extension (both from Flathub).

```sh
git clone https://github.com/molnarandris/semantic-editor.git
cd semantic-editor

# build, install and run
build-aux/install
flatpak run io.github.molnarandris.SemanticEditor.Devel

# tests and lints, inside the SDK
build-aux/sdk cargo test
build-aux/sdk cargo clippy --all-targets
```

GNOME Builder opens the project with the same manifest. The build needs network access
(Rust crates). CeTZ is downloaded from Typst Universe the first time a diagram is shown.
Try *Open Sample Document* in the menu for a tour of the features.

## How it is made

| Crate | Role |
| --- | --- |
| `model` | the document tree, caret paths, editing operations, undo. No GTK, no Typst |
| `typst-bridge` | Typst source to and from the tree, the compile worker, render caches, mapping layout back to nodes |
| `editor-widget` | the `SemEditor` GTK widget: drawing, caret, keys, mouse |
| `app` | window, outline pane, dialogs, files, export |

Each block compiles as its own small Typst document, with the header, the definitions
before it and the counter values it starts with. The widget draws the result and finds
caret positions from the layout. The document model, not the Typst source, is the source
of truth.

Most of the code was written with [Claude Code](https://claude.com/claude-code), following
the notes in `NOTES.md`.

## License

GPL-3.0-or-later: see [`LICENSE`](LICENSE). You may use, study, share and change the
program. If you distribute it, or a changed version, you must do so under the same
license, with its source.
