# Semantic editor — specification

What the editor is and how it behaves. Features and keys for users are in
[README.md](README.md); how it is built, and why, in [NOTES.md](NOTES.md); what is
next in [TODO.md](TODO.md). Bugs are GitHub issues.

## Goal

A native GNOME editor for math-heavy notes and papers in the spirit of TeXmacs and
LyX: a tree-based document, typeset by Typst and edited directly on the typeset page,
with a structural caret inside formulas. It should be able to edit everything a Typst
paper contains.

**Principle: stay close to Typst in what a document means; diverge freely in how it
is typed and shown.**

- Every structure the editor has maps to plain Typst and back without loss. What it
  cannot represent stays raw Typst (code blocks, raw blocks, calls with source
  arguments), never dropped or approximated. `.typ` import and export are one to one.
- Typst does all layout and all drawing of content. The editor never imitates a
  function's look: a call it does not know is rendered by Typst like any other.
- No formatting of the editor's own invention: formatting is a Typst call or rule.
- Conveniences (slots, outlines, hidden code, greedy line breaking while typing,
  marks for `&` and line breaks) exist only in the editor, never in the export.

## Constraints

- Rust (stable, 2024 edition), gtk4-rs and libadwaita, GNOME on Linux only, shipped
  as a Flatpak only. License GPL-3.0-or-later.
- Typst crates pinned to one exact version; all Typst calls in `typst-bridge`.
- `model` depends on neither GTK nor Typst. The tree is the source of truth; Typst
  source is always derived from it.
- The GTK main thread never waits for a compile.
- No new keyboard shortcuts for new features: menus and sidebars instead (the user's
  choice). Existing keys stay. Exception (the user's): find and replace takes the
  usual text-editor keys.

## Architecture

```
app ──► editor-widget ──► typst-bridge ──► model
```

- `model`: the tree, caret paths, ops with inverses, undo, the editing commands,
  remarks. Typst knowledge it needs (symbols, what a function takes) comes in as
  plain function pointers.
- `typst-bridge`: serializer (tree → Typst, with a span map), importer (Typst → tree,
  by the parser, no compile), compile worker and caches, layout (frame → node boxes),
  counters, project files.
- `editor-widget`: the `SemEditor` widget: drawing, caret stops, input, hit testing,
  compile scheduling.
- `app`: windows, menus, sidebars (outline, versions, remarks, chat), files, history,
  dialogs.

## Document model

A typed tree; every node has a `NodeId`. Block ids are saved, so remarks can point
at blocks; inner ids are regenerated on load.

- **Blocks**: paragraph, heading, display formula, environment / block call
  (`#name(args)[title][body]`, body of blocks), list item (bullet, numbered, term;
  lists are consecutive items, nesting is items in items, as in Typst), figure
  caption, picture (`image` with options), diagram (CeTZ source), bibliography,
  title block, raw Typst (code blocks are raw blocks of only
  `let`/`set`/`show`/`import`). Any labelable block has a label.
- **Inlines** (alternating with text as in a paragraph): formula, call
  (`#name(args)[body]`; bold and italic are `strong` and `emph`), inline code
  (`` `…` ``), code piece (`#h(1em)`), reference or citation (`@label`).
- **Math**: identifiers, numbers, symbols, fractions, scripts, primes, text, `&`,
  line breaks, groups, calls (`name(args)` with named options kept as source),
  code atoms, inline diagrams, slots. A space before a node is kept where Typst
  shows it (next to a bar, text or a box).
- All changes go through invertible ops; undo is a stack of inverses.
- Caret: `CursorPath { block, path, offset }`, never a source offset.

## Rendering

- Each top-level block compiles as its own small document at the page width, on one
  worker thread; renders are cached by source, width and scale (diagrams and raw
  blocks also on disk). Only changed blocks recompile.
- The page shrinks with the window (down to a minimum width); the paper fills the
  view edge to edge until the window is wider than the page, then it is centred.
- Around each block: the editor's preamble, the header and the code blocks before it,
  then what makes it render as in the whole document:
  - **Counters** (headings, equations, footnotes, figure kinds, the header's own) are
    chained: a counter-sensitive block starts from the previous one's end state and
    reports its own. So are the states theorem packages count in (ctheorems 1.1.3
    and 2.0.0; a fixed list).
  - **References** get an invisible stand-in target with the right counter, so the
    header's supplements and numbering apply; unresolvable ones show a red `@label`.
  - **Citations**: earlier citations hidden before the block, the bibliography hidden
    after it, so numbering and style are the document's.
  - **Restated blocks** (`#restate(<lem:x>)`) get a hidden copy of what they name;
    a ctheorems `#thm-restate(…)` gets one of every earlier block marked
    `restate: true` or `defer: true` (not `thm-display`, nor `final: true`).
- Environments and block calls compile as one unit, so they look exactly as exported.
- The space between two blocks is Typst's: measured once per header from samples
  (paragraph, heading levels, formula, item, each environment used), so the
  header's `set block(…)` and heading rules apply.
- A code piece or call that fails shows its source on red instead, editable in place;
  the rest of its block renders. A block that fails as a whole shows instead as an
  error box: its error message in the code font on light red. Like a picture, the
  caret is before or after it, and a click, Enter or Ctrl+Enter opens its Typst in
  the source dialog; the edited Typst is read back into blocks.
- The block being typed in breaks its lines greedily until the caret leaves it.

## Editing

Input follows Typst: what you type is what you would write in Typst, turned into
structure as soon as it is unambiguous.

- **Text**: `*`/`_` start and end bold/italic (not right after a letter or digit);
  `` ` `` inline code; `~`, `--`, `---`; `\` + space or Shift+Enter a line break;
  `\` before a special char types it literally. Spaces Typst would collapse are
  never stored: a space typed before a space steps over it, and if more follows,
  the word typed next keeps a space after it (`a| b`, space, `x` → `a x| b`).
- **Calls and code**: `#name[` or `#name ` makes a call when the function takes
  content (from the header's `#let`s, imports or Typst's library); as a whole
  paragraph, a block call or environment (`#lemma(` with a title). `#code ` that is
  not such a call (`#h(1em)`, `#sym.dagger`, a name defined nowhere) becomes a code
  piece, shown as what it draws and opened as source when the caret is in it.
  `#name` being typed shows in the code font. Undo right after a conversion leaves
  the text.
- **Math**: `$` inline, `$$` display, `$` at a formula's start toggles the two.
  Letters form identifiers; a finished word becomes a Typst symbol, call or
  operator, else code (as in Typst: a typo fails and shows on red, the header's
  names work). Text is only typed with `"`, and edited in place like code. `/`, `^`,
  `_` take the previous operand; `(` groups (a visible bracket, also in an empty script or fraction part); `,` moves between arguments; `'`
  primes; `"` text; `&` and `\` + space for aligned lines. Tab visits empty slots.
  From the second letter of a name, a list offers Typst's symbols (with their
  variants), functions and operators starting with it, those the document uses most
  first; ↑/↓ choose, Enter, Tab or a click take one (a function as its call), typing
  on ignores it. A function name typed over a selection makes the selection its first
  argument (select `x`, type `sqrt(`: `sqrt(x)`); any other word replaces it.
  Matrices (`mat`): `,` goes to the next cell of the row or adds one at its end,
  `;` or Enter add a row below, ↑/↓ move between rows keeping the column,
  Backspace in an empty cell that starts a row joins it to the row above.
  `attach(base, …)` with corner scripts (`tl`, `bl`, `tr`, `br`) is a call: the
  base, and the scripts `t`, `b`, `tl`, `bl`, `tr`, `br` edited in place; while the
  caret is in it, the empty ones show as slots to type into, and they are not written
  (with `t`/`b` only it is `base^…_…`).
  Options of math calls are edited in a tab above the call. Code in a formula
  (`#sym.brace.l`) is walked through by ←/→ and edited in place, its source showing
  while the caret is in it; Esc leaves it. Typst's spaces (`thin`, `med`, `thick`,
  `quad`, `wide`) are stepped over like symbols; the bottom bar names the one before
  the caret.
- **Structure**: ←/→ walk all positions, entering and leaving structures;
  environments have positions just before and after them; footnote text is reached
  after its paragraph, where it is shown. Backspace on a structure selects it first,
  then deletes; at the start of a body it marks the call, then unwraps it. Esc leaves
  the innermost structure.
- **Lists**: `- `, `+ `, `/ ` start items; Enter, Backspace, Tab, Shift+Tab as in word
  processors.
- **Labels and references**: labels are pills beside the page, entered only by
  clicking; a label renamed there takes its references along when the caret leaves
  it. `@` starts a reference with completion of labels and bibliography keys.
  By number: a kind, a space, the number (`@Eq. 15`, `@Lem 3`, `@Sec 2.1`; any start
  of the kind's name, and `Thm`). No list: once the number names one block by its
  current number, that block shows below the caret as in the paper, after a pause;
  Enter, Tab or a space takes it. A block
  without a label gets one then (`eq-ID`, `sec-ID`, `lemma-ID`, a suffix if taken).
  Ctrl+click follows it, Alt+← goes back. Jumps land a third down the view.
- **Selection**: Shift+moves, Shift+click, drag; normalized to whole pieces. Across
  blocks it stays within the innermost environment both ends are in (inside a
  proof, over a display formula, only those blocks of the proof) and stops where the
  caret stops in a paragraph or heading at an end (an inline formula there whole);
  the blocks between, and an end's block nested deeper, are whole. Deleting it joins
  what is left of the first and last paragraph. Copy writes Typst as the export does; paste reads Typst.
  A whole inline formula (`$…$`) pasted into a formula goes in without its dollars.

## Files

- **`.sem`**: a zip holding `document.json` (header, blocks), `remarks.json`,
  `main.typ` (the export, not read back), the project's files (pictures, `refs.bib`),
  `scratch/` (kept, never versioned or exported) and a git repository under `.git/`.
- **History**: every save that changes something is a commit; versions can be named
  (tags), opened read-only and restored.
- **Export**: a Typst project folder (`main.typ` and its files) or a PDF.
- **Import**: `.typ` files open as untitled documents (one way): the leading
  definitions become the header, the rest is mapped to the tree, what is left stays
  raw; local files it names are copied in.

## App

- Left sidebar: Outline (headings rendered by Typst) and Versions.
- Right sidebar: Remarks (anchored to blocks or ranges, a range also across blocks
  such as a display formula; following edits; kept out of the Typst; a card each on
  old-paper yellow, its text and quotation as large as the paper (they follow its
  zoom), on top a read-only quotation cut from the paper's render (a
  range's lines with one line above and below, the range shaded as in the paper;
  a block's remark the whole block),
  its text typed right in the card with the paper's editor (formulas, markup, the
  paper's own functions, `@label` references to the paper's sections, equations
  and environments, offered while typing and shown with the paper's numbers, Ctrl+click goes there; kept
  as Typst), a click in the text edits it, no author, date or replies; an empty one
  goes when left; Move to Selection puts it on the paper's selection, where Add
  Remark would put a new one, to correct a wrong range) and Chat with Claude (through the user's own Claude Code, `claude -p`, signed in separately: its config is in `~/.config/semantic-editor/claude`;
  answers typeset by Typst once complete ("Claude is writing…" until then; it may search the web and read pages, e.g. a cited arXiv paper or a BibTeX entry, the status line saying so: "Reading arxiv.org…", its sources as links), the account's usage limits bottom right once a question is answered ("5 h 2% · week 32%", when they reset in its tooltip), as large as the paper (they follow its zoom); the
  question is written in the same editor as the paper (Typst, math, `@label`
  completion), at the same size, Enter asks and Shift+Enter starts a new
  paragraph, and is shown typeset once asked; a part of an answer or question that does not compile shows its error and its Typst under it; `@label` in an answer shows as a reference in the paper
  does, with its number, and a click goes there; a part without a label is linked
  by its block's id, and a click goes to that block (as the
  outline goes to a heading); not saved; Ask Claude on a selection makes it what
  the next question is about, shown above the input box as a remark's quotation
  is, with a button to drop it; it goes with the question once asked, which keeps
  the picture; selecting elsewhere does not change it).
- **Selection pop-up**: once a selection (mouse or keyboard) has stayed the same for
  half a second, two icon buttons show above its first visible line: Add Remark and
  Ask Claude. This is their only way in (no menu entries, no shortcut). The pop-up
  never takes the focus, so copy, cut, paste and typing go on in the paper; any
  change of the selection, a scroll or leaving the paper hides it.
- **Places for Claude**: the paper goes to Claude as Typst (not `document.json`:
  that is about 4.5 times longer, its formulas are node trees and its points are
  character offsets Claude cannot count), with each block's saved id in a comment
  before it, `/* block 17 */`, nested blocks (an environment's body) included. A
  place is a block id, and for a range also a phrase copied exactly from that
  block, found only there; the app turns the phrase into the range.
  - A link to a place: `#link("block:17")[the second lemma]`.
  - A remark from Claude: `#remark(block: 17, at: "for every compact")[…]` in an
    answer (`at` left out: the whole block) is a proposal: the answer shows in
    its place the remark's text, a link to its place and an Add button. Add
    makes it an ordinary remark in the Remarks tab (no author, editable, deleted
    as any other); the button then becomes a link to the card. Nothing is added
    without Add. A place not found shows no button and says so.
  - A change from Claude: `#change(block: 17)[the block's new Typst]` in an
    answer is a proposal to replace that whole block (one block or several).
    The answer shows in its place a card with the new version typeset, the
    current one below it (folded), Go There and Apply. Apply replaces the
    block in one ordinary, undoable edit: the first new block keeps the old
    one's id, and its label if the new one has none; a remark on a range
    inside it falls back to the whole block. Apply then becomes "Applied".
    Nothing changes without Apply. A block not in the paper shows no Apply
    and says so. `#change(block: 17, to: 19)[…]` replaces consecutive blocks
    (one list, in order) as one change, e.g. wrapping them into a definition;
    remarks on the later ones move to the first.
  - Before an answer is shown, its text, remarks and changes (blocks or header)
    are compiled as they render ("Checking the answer…"); if some fail, Claude
    gets their errors and gives the whole answer again ("Fixing what does not
    compile…"), at most twice, then the last answer is shown as it is (errors
    under the cards). Only the answer shown stays in the conversation.
    Stop shows the answer as it is.
  - Where an answer's time went (model, prompt size and tokens, cache, time to
    the first text and to the end) is in the status line's tooltip, and logged
    for measuring (`chat-timings.jsonl` in the app's cache folder).
  - The header is marked for Claude (`/* header */ … /* end of header */`); a
    change of it, `#change(header: true)[the whole new header]`, shows as a card
    with the lines it removes (struck out) and adds, and Apply (undoable). The
    rest of that answer is shown with the proposed header in force. Claude is
    told to put definitions and imports there, and to prefer ctheorems 2.0.0
    for theorem-like environments the paper does not define its own way.
  - The project's text files follow the paper, each in `<file path="…">`; the
    bibliography is `refs.bib`; pictures are only named. Claude rewrites a whole
    file, or makes one, with `#file("refs.bib", ```` … ````)`: a card like the
    header's with Apply (undoable); `refs.bib` sets the bibliography block (a
    new one at the end if there is none). A new file is kept only if the paper
    reads it.
  - A replacement from Claude, for one edit repeated in many places (a wrongly
    imported `hat`, a renamed notation): Claude writes only the rule, the app
    finds the places, so the answer stays short however many there are.
    `#replace(about: "hat(…) instead of ^(…)", (`\^ ({1})`, `hat({1})`))`:
    a description and one or more pairs (find, replace by) as raw text, several
    pairs for the variants of one edit.
    - Matching is on the paper as Claude reads it (each block's Typst, nested
      blocks, titles and captions included; not across blocks, not in the
      header or code blocks). Spaces in the find text match any spaces or
      none. A hole `{1}`, `{2}`, … matches a nonempty piece with balanced
      brackets (`()`, `[]`, `{}`) that does not cross a `$`, the shortest that
      lets the rest match; the same hole in the replacement puts that piece
      back. Places do not overlap; each is replaced once (a replacement is not
      searched again).
    - Claude is told to look for the variants (spacing, nesting, the edit inside
      a title or a sub- or superscript) and give a pair for each, so that the
      rule finds every place, not only the obvious ones, and to say in its
      answer what the rule does not cover.
    - The answer shows one card: the description, each pair (find → replace
      by) with how many places it finds, and the total: "17 places in 13 blocks".
      A pair that finds nothing says so. Show Places shades every place in the
      paper (as a remark's range) and adds Previous and Next to the card,
      which go from place to place; Hide Places stops it. Apply All replaces
      them all in one ordinary, undoable edit, each block as a `#change` would
      (ids, labels and remarks kept); Apply then becomes "Applied: 17 places".
      A block whose new Typst does not import keeps its old text, and the card
      says which.
    - The places are found again when shown and at Apply (the paper may have
      changed since the answer); the counts follow.
- **Find and replace**, as in text editors: Ctrl+F opens a search bar at the top
  of the paper's pane (between the header bar and the paper) with the find box
  focused; Ctrl+H opens it with the replace box too (a toggle in the bar shows or
  hides it). A selection within one block
  when it opens becomes the find text.
  - Both boxes are the paper's editor with one paragraph each, as a remark card's
    text is: text, formulas (`$` as in the paper), the paper's functions, typeset.
  - Matching is on the paper's Typst, as for Claude's replacements (each block, its
    title or caption, not across blocks, not the header or code), case-sensitive;
    the exact spacing does not matter: a space in the find text matches any spaces
    and line breaks or none, and spaces inside the paper's formulas are skipped
    (`a+b` finds `a + b`). A formula alone in the find box matches inside formulas,
    also as part of a larger one (`$x^2$` finds it in `$a + x^2$`), never in
    text; text matches text and formulas as written. No holes: `{1}` is literal.
  - While typing, every place is shaded in the paper (as a remark's range) and the
    first one at or after the caret is selected and scrolled to; the focus stays
    in the box. The bar says "3 of 17" or "No places".
  - Enter or ↓ goes to the next place, Shift+Enter or ↑ to the previous one,
    around at the ends; Ctrl+G and Shift+Ctrl+G do too, also from the paper.
  - Replace replaces the selected place by the replace box's Typst (a formula
    alone in both boxes: inside the formula) and selects the next (with no place
    selected it only selects the next); Enter in the replace box is Replace; Replace All
    replaces them all in one undo step and says how many. Blocks whose new Typst
    does not import keep their old text, and the bar says how many.
  - Escape or × closes the bar: the shading ends, the last place stays selected
    and the focus goes back to the paper.
- Problems: Next Problem visits blocks that fail, broken references and duplicate
  labels.
- Dialogs edit the header, code, diagrams, the bibliography and the title fields,
  with a live preview; Typst source is highlighted (markup, or code alone in
  diagrams and code in formulas). Insert Title and Insert Bibliography open the
  document's one title or bibliography if it has one.

## Known limits

- Anything that needs the whole document at once (outline content, last page,
  forward `query`) is approximate in the editor; the export is a normal compile.
- A header template that produces content shows it in every block.
- Code in a formula is boxed in the editor so the caret finds it; a box loses limits
  and `lr` scaling, so such operators may look different from the export.
- A restated block with a footnote shows the footnote twice in the editor.
- Labels made in code (`label("…")`) are not seen; references to them are reported.
