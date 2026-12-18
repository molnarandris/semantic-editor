# Notes for developers

How the editor is built and why: decisions, pitfalls and facts about Typst that were
measured, not guessed. What the editor does is in [README.md](README.md); history is in
git (the commit messages say what changed and why).

## Versions and build

- Typst **0.15.1** (`typst`, `typst-layout`, `typst-render`, `typst-pdf`, `typst-kit`),
  gtk4-rs 0.11 (`v4_18`), libadwaita 0.9 (`v1_8`), sourceview5 0.11, CeTZ 0.5.3
  (`cetz_version!`). GNOME Platform/SDK 51 with `rust-stable//26.08`.
- App ID `io.github.molnarandris.SemanticEditor` (`.Devel` for dev builds), baked in
  from `APP_ID` at compile time. Manifest:
  `build-aux/io.github.molnarandris.SemanticEditor.Devel.json`.
- Flatpak only, no distribution `-devel` packages. CLI work runs inside the SDK:
  `build-aux/sdk cargo test|clippy|run` (target dir `target/sdk`). Install with
  `build-aux/install`: it builds the release binary incrementally in `target/sdk`,
  and the manifest only copies that binary and the data files in. (Building inside
  flatpak-builder started from an empty folder every time: several minutes.)
- GNOME Builder's play button ignores `build-commands` and runs its own `cargo build`
  in a sandbox where `~/.cargo` is an empty tmpfs, hence `CARGO_HOME=target/cargo-home`
  in the manifest env. Cargo needs every crate of `Cargo.lock` cached or it goes to
  the network; after dependency changes run once online:
  `build-aux/sdk sh -c 'CARGO_HOME=target/cargo-home cargo fetch'`.
- Flathub would need `cargo-sources.json` (`flatpak-cargo-generator`); the build uses
  the network for now. The app has network access for Typst packages.
- Tests that compile CeTZ download the package on their first run.
- `build-aux/sdk` passes the Wayland socket so tests can initialise GTK (the
  highlighting test); no window opens.
- Highlighting: `data/languages/typst.lang` is Typesetter's (GPL-3.0-or-later,
  copied unchanged, only `def:` styles, so any scheme works); `typst-code.lang` is
  ours, its `code` context alone, for diagrams. Both are installed in
  `/app/share/gtksourceview-5/language-specs`, which the default language manager
  searches; `build-aux/sdk cargo run` has no highlighting (nothing installed there).

## Fonts and preamble

- Only the fonts embedded in `typst-kit` (New Computer Modern + Math, Libertinus,
  DejaVu Sans Mono): deterministic, no fontconfig. `today()` returns `None`.
- The editor's preamble (fonts, `sem-slot`, `sem-code`) comes before the header, so a
  header can override the font. New documents get `#set heading(numbering: "1.1")`.

## Rendering pipeline

- `block_document` wraps a block: preamble, header + code blocks before it, the
  editor's `#set page(width, height: auto, margin: 8pt, …)` (after the header, so the
  header's paper and page decorations do not apply), prefix, snippet, suffix.
  `BLOCK_PAD_PT` keeps descenders and big operators inside the raster; layout
  coordinates are relative to the content box.
- The worker caches `RawLayout` (geometry by snippet byte offsets, no node ids);
  `resolve(&SpanMap)` maps it to nodes per job, so blocks with identical source
  share a render. A block is stale when its snippet *or its span map* changed (same
  text with new ids would leave a layout pointing at dead ids).
- `LAYOUT_VERSION` is in the cache key: bump it when layout extraction changes.
- Results reach the GTK main loop via `glib::SendWeakRef` + `MainContext::invoke`.
- Chained values are Typst source (`repr`), so states can ride along with
  counters. ctheorems numbers in a `state` (1.1.3 `thm`, 2.0.0 `thm-counters`),
  not a counter: without it every lemma was "1". The states are a fixed list
  (`THEOREM_STATES`, the user's choice over scanning package sources), each with
  the package's initial value: states of one key share updates but not the
  initial value, so `state("thm").get()` hands ctheorems' update `none`.
  2.0.0's `thm-stored` (restate) holds content and functions, not passable.
- ctheorems 2.0.0 numbers a reference from its state and the heading counter
  at the target, not from the figure counter: a stand-in after the citing block
  showed the next number in that block's section. Label reports carry both as
  they are at the target (`LabelTarget::before`; the state is updated inside
  the figure, so at its location it is the value before the step) and the
  stand-in sets them first.
- Numbers of unlabelled headings, equations and environments (for references
  by number): the rendered copy gives each a hidden `<sem-number-ID>` label
  (`jobs::with_number_labels`), so the same label report covers them. Never
  saved or exported; the block's real label is made only when it is referenced.
- The number a reference by number is typed with is the number a reference
  shows (`LabelTarget::shown`, "4.3"), not the counter's value ("3"): ctheorems
  numbers within sections from its own state, each version its own way. The label
  report adds, after the block, a page per label holding `ref(label)`, and its text
  is read (only the first page is drawn).
- ctheorems 2.0.0 restate: `thm-restate` shows entries of the `thm-stored`
  state, which every theorem adds to; it filters by keys (supplement, name),
  not labels. The block gets a hidden copy of each earlier block whose args say
  `restate: true` or `defer: true` (`jobs::copied_blocks`, the same mechanism
  as label-named restates), each at its own start state, so the copies store
  themselves with their numbers; ctheorems then filters as in the document.
- Counter chain (`counters.rs`, `jobs::stale_blocks_editing`): a sensitive block is
  submitted once the previous sensitive block's end state is known, or guessed: its
  last known end (an older render's, or saved from the last session in the app's
  cache, `counters/<sha256 of the file URI>.json`, written on save, close and opening
  another paper). A changed end state ripples down one compile at a time, an
  unchanged one stops it. A failed block passes its start state on. Saved label
  targets seed the reference stand-ins the same way. FT (446 blocks, 2026-12-07):
  first open 573 compiles / 7.4 s, with saved counters 446 / 2.4 s (4 threads). Every block's render is kept on disk too (`persist`, but not the block being typed in), named by everything it depends on, so it cannot go stale; the cache is capped at 300 MB, least recently used removed. FT reopens in 0.6 s (426 of 446 from disk); its renders are 66 MB. They are written (PNG encoding) on their own thread: on the compile threads they made the first open 9.1 s instead of 7.4; now ~8 s. Forced re-renders clear the views' submitted
  snippets rather than passing a flag.
- Failed pieces: errors come back with their place (`compile_located`, the error's
  span then its trace); the innermost node there is blamed if it is a code piece or
  call (`jobs::failing_source`) and the block is submitted again with it shown as
  source. A failed piece stays so while its source is unchanged.
- Broken blocks (nothing newly blamed, the whole block fails): the view drops its
  render and gets an error box, compiled as its own job (`BROKEN_BIT`, `jobs::error_box`)
  with no header, since the header may be what fails. Its caret stops (`broken_stops`)
  put every position of the block before the box and the last after it, so the model
  needs no notion of it; ←/→, Enter and edits on it are handled in the widget
  (`run_on_broken`). Its source dialog edits the readable serialization and applies it
  with `parse_blocks` + `replace_blocks` (first block keeps the id), only when it
  parses; the dialog does not reload its text from the model then (the round trip
  writes it differently).
- Preview, outline-entry and snippet (chat answer) jobs share the worker with
  reserved job ids (`PREVIEW_ID`, `OUTLINE_BIT`, `SNIPPET_BIT`) and are `transient`
  (not cached).

## Pitfall: sharp rendering

Learned the hard way (blurry text that Typesetter did not have):

- Draw rasters with `snapshot.append_texture`, never `append_scaled_texture`: GTK's
  scaled-texture node resamples even at exactly 1:1 (GL and Vulkan alike).
- Render at zoom × device scale and draw the texture at its own size in device
  pixels, at a whole-device-pixel position. Any mismatch resamples.
- Not causes (measured): the font, anti-aliasing settings, debug vs release,
  transparent block pages.
- Debug by dumping the raster as PNG and comparing with a magnified screenshot; render
  offscreen with `Gsk.*Renderer.realize_for_display` + `render_texture` (PyGObject in
  the SDK) to see what GTK does. When matching Typesetter is an option, do that.

## Spans and the caret

- Glyph spans were fine enough for math; no marker boxes were needed in general.
- `sem-slot` and `sem-code` are `box.with(…)`, so each frame carries its call site's
  span (a closure would give them the preamble's).
- Generated text (an equation number, a heading number) has the element's span with
  a delta counting its own chars; a delta only counts for spans of leaf syntax nodes
  (`layout.rs`, `span_info`), else numbers leak onto the formula's first node.
- What a function from the header draws carries the header's spans. Calls of such
  functions are written `class("normal", #sem-code()name(args)#sem-code())` in the
  editor so the empty boxes carry the call's span on both sides.
- An empty paragraph, heading, title or call body shows a transparent `x` in the
  editor, so the caret has a glyph and a line. A zero-width space does not work
  (Typst drops it when shaping).
- Caret stops (`caret.rs`) are pure geometry, testable without GTK; cached per block
  view and reset when the block is resubmitted or a render arrives. They are made per
  part (an environment's or item's title, then each block in it; `caret::part_ids`),
  kept by the part's block revision until a new layout: typing in a lemma recomputes
  one paragraph's stops, and the caret alone needs only its own part.
- `BlockLayout` indexes boxes and glyphs by node and glyphs by line once per render
  (`indexed`): searching them per node made a large lemma's stops quadratic.
- `raw_layout` finds spans in a table from one walk of the source (`source_nodes`),
  and `resolve` finds nodes by table (`SpanMap::lookup`): per-span and per-glyph
  searches were over half of a long lemma's compile time.

## Typst facts (measured)

- Block spacing (`spacing.rs`): the gap between kinds a and b is the height of the two
  samples typeset together minus their heights alone; with the default header, 13.2 pt
  between paragraphs, 19.8 above a level-1 heading (15.8 level 2+), 8.3 below one,
  7.15 between items of a tight list (no blank line before an item, as the document
  is written). A block's height is Typst's frame height (one line: cap height to
  baseline, 7.5 pt), not padded: the old 13 pt minimum spread one-line blocks apart.
  Measuring the samples (~50 compiles) takes about 0.12 s, on a thread of its own.

- Math spacing: a written space shows only next to a "spaced" item (fence `|`, text,
  box), not at a group's edge, after a line break, or where an operator brings its
  own spacing. So `|x|` ≠ `bar.v x bar.v`, `"Rep" (A)` ≠ `"Rep"(A)`, and a space next
  to code (a box) in a formula shows.
- Code after `#` in a formula does not see the math module: `#dif` fails,
  `#math.dif` works (`symbols::math_only`); the header's names are seen.
- `f'` attaches a prime, `f '` does not; after a fraction a prime would attach to the
  denominator.
- `a*b*c` and `snake_case` are plain text; `a@b.c` is a reference; `word#footnote[…]`
  is a call.
- A `;` right after an expression in markup ends it and vanishes; `#x;` is needed
  before `.`, `(`, `[` or text that would continue the expression.
- A string in a formula keeps every space; markup (`#[…]`, which the editor uses
  to map each char of a formula's text) collapses runs and drops them at its ends.
  So the editor writes the first space after a word as markup and every other one
  as `#" ";`: same layout, but split glyph runs anti-alias a pixel differently.
- `liminf` contains a U+2009 thin space in Typst's text.
- A blank line between a paragraph and its list adds space; a block call on lines of
  its own ends the paragraph above it.
- An escaped bracket in math (`\{`) does not pair and stretch; the tree's brackets
  do, so imports keep it as `#sym.brace.l`.
- Any closing bracket (Unicode class Closing: `⟩ ⌉ ⌋`…) closes the innermost open
  one, whatever its kind: `(|i ⟩)^T` puts the `T` on the `)`, and in the editor's
  `attach((|i ⟩), t: T)` the call ends early and `, t: T` shows as text. The tree
  pairs only `( [ {`, so a `⟨ ⟩`-like bracket that would pair with anything but
  its own kind is written by name (`chevron.r`, which does not pair);
  `stray_brackets` in the serializer. Matching ones (`⟨a, b⟩`) stay Unicode.
- A math `*` in a call's argument (`attach((x), t: *)`, how scripts on brackets
  and calls are written) is drawn as `∗` without its span, so it gets no box (caret
  and inline frame stop before it). The editor writes `∗`: same glyph, span kept.
- In a block page of auto height, footnotes go under the paragraph after a separator.
- Footnotes inside `hide`, `place` or a clipped box are still printed, whatever the
  show rules (why a restated block with a footnote shows it twice).
- `par(justify: true)` breaks lines optimally, which may move every line at each
  keystroke; `linebreaks: "simple"` leaves the lines above an edit alone.
- `chevron.r` exists in 0.15; `angle.r` is gone.
- Embedded code in math ends at a direct `;` and swallows it (`#sem-slot();`), so the
  serializer puts a space before a matrix row's `;` after a cell that may end in code.

## Decisions (and why)

- **The paper has a fixed width** (460 pt, scrolled sideways in a narrow window), as in
  the PDF: the user's choice (2026-12-07) over lines that rewrap with the window. A
  rewrap compiled every block again: on a sidebar sliding open at load it was 253 of
  826 compiles for a 446-block paper. Zoom still renders again (new resolution).
- **Renders keep the view in place** (`scroll_anchor`/`keep_in_place`): when a render
  changes heights, the scroll moves so that the caret's block (or the block at the
  window's top, if the caret is out of view) stays where it was on screen. Only the
  user's own moves scroll to the caret. Before this, blocks that shrank above the caret
  put the caret "above the window", and the caret was scrolled to the top. A block that
  fails as a whole keeps its old picture until its error box comes; it used to collapse
  to one line first.
- **The caret in a picture older than its text** (`caret::find`): while a block
  renders, its layout lacks what was just made (a new paragraph, a subscript). The
  caret then sits after the nearest earlier position in reading order that the
  layout has: on its line or one further, never in another paragraph. The old guess
  took any stop with the same path, in an environment (rendered as one picture) the
  last paragraph's start: the view scrolled down to it, then back up to the real line,
  leaving it at the window's top. The caret is revealed at once at this guess, and
  again only by the render of the block's latest text (`fresh` in `on_result`), not
  by older ones still arriving; the user scrolling drops that (`scrolling` marks the
  view's own scrolls). Measured, not guessed: logged scrolls, 2026-12-17.

- **Per-block compiles with chained state**, not whole-document compiles: typing
  costs one small compile; the prefix/suffix machinery above makes counters,
  references and citations right.
- **Function shapes by parsing, not compiling** (`calls.rs`): it runs on every
  keystroke. In math a wildcard import does not hide Typst's own functions (else
  `hat(Delta)` showed as `^(Δ)` after ctheorems' `: *`).
- **Widget-drawn decorations** (reference tint, `&` marks, outlines,
  options tabs) instead of Typst output: no recompile on caret moves, and the typeset
  spacing never changes.
- **Names in formulas** (`MathKind::Name`, format version 2): a longer name Typst does
  not know (`Irr`, `Id`, defined in the header as `math.op`) is written `#Irr`, so
  Typst takes the header's definition (a plain identifier is written as quoted text).
  Unlike a code atom it never unfolds to its source: the caret steps over it, a
  double click opens the source dialog, a missing definition fails on red. A separate
  kind, not decided by the text: a code atom edited down to a bare name (`sym` on the
  way from `sym.dagger`) must stay open while the caret is in it.
- **Labels in a pop-up on the number** (user's choice, 2026-12-07; the pills beside
  the page went): the render keeps the text Typst makes (`BlockLayout::generated`:
  glyphs whose span is an element's, not source text, or another file's or the
  header's), merged into runs. A run with an element is that block's number; one
  without (a theorem's head from ctheorems or the header) counts at the block's top
  left. The field sets the label through `Editor::set_label` (references follow, one
  undo step); it is the one pop-up that takes the focus, as it is typed in.
- **Code pieces in text are atoms** (`Inline::Code`, `#h(2em)`; user's choice
  2026-12-10): unfolded they took the room of their source, `#h` none drawn. No caret
  positions inside, like a reference; Backspace marks then deletes it. With the caret
  right beside one (`Editor::code_beside`), a pop-up above the caret shows the source,
  set with Enter (`Editor::set_code`, one undo step). It keeps the editor's focus when
  it shows, so typing goes on; only a click in its field takes it.
- **Pop-ups that never take focus** (completion list, selection pop-up: focusless
  `gtk::Popover`, buttons `can_focus(false)`): the editor keeps the keys and the input
  method; drawn in the widget they were cut to its size.
- **One compile worker for all editors** (`WORKER`): paper, remark cards, chat and
  old versions submit with an owner id; block ids of different editors may clash, so
  jobs are replaced by owner and block. Up to 4 threads (cores − 1), each with its own
  world, take jobs from one queue and share the render cache; results come back out
  of order and carry their generation. The widget searches for blocks to compile once
  per burst of results (idle), not per result: per result it was 7 ms × 446 blocks.
- **A caret move is cheap** (`after_move`): it skips the search for blocks to compile
  unless it edited, so a held arrow key is drawn while held (GTK 4 has no key-repeat
  flag).
- **Draw from per-block caches** (`Document::anchor_ranges`): hundreds of search
  places are drawn every frame; resolving positions per place cost 230 ms a frame.
- **A failed piece is retried when the header or a code block changes**, else a
  definition moved into the header left its calls shown as failed code.
- **A fitted editor's minimum height is its content height**: a `ScrolledWindow`
  sizes a `gtk::Box` by its children's minimum, and with min 0 chat answers were
  squeezed and overlapped.
- **Bibliography** written as `refs.bib` in exports and the project, embedded in the
  editor's own renders.
- **One-way import**: a `.typ` is never written back.
- **No reading of older `.sem` formats** (the user: there is one real document): a
  format change bumps `FORMAT_VERSION` and converts that document, no defaults.
- **History in git inside the zip** (libgit2 bundled); author is the account's real
  name with the placeholder email `none`. The `.git` folder is zipped as it is (stored,
  not compressed again); every 8th save packs its objects into one pack first (5 MB
  `document.json` per commit: 27 MB loose vs 0.4 MB packed for FT's 66 commits; the
  pack takes seconds). A save runs on another thread (commit, pack, zip), one at a time;
  the old pack and loose objects are deleted on the main thread after, and the
  repository opened again.
- **No backslash commands in math**: names resolve when the word ends, as in Typst.
- **Chat runs the user's Claude Code** (`claude -p` through `flatpak-spawn --host`,
  stream JSON, stateless: the conversation (saved in the `.sem` as `chat.json`, outside
  the versions; a change of it is unsaved) on stdin each time, the paper read with the
  MCP tools of its own window (`--mcp-config`, helper with `--window N`); `--bare` cannot
  use the subscription). Two accounts, chosen in the chat's top bar (saved in the app's
  config as `claude-account`): its own `CLAUDE_CONFIG_DIR`
  (`~/.config/semantic-editor/claude`) or Claude Code's default (`~/.claude`). Tools: only WebSearch and WebFetch, allowed up front
  since `-p` cannot ask. Timings go to `chat-timings.jsonl` in the app's cache; Claude
  Code's own start is 1–2 s (2026-12-01).
- **Rules agreed with Claude go into its instructions** (`chat::system_prompt`), every
  question: for all papers `claude-rules.md` in the app's config, for the paper
  `claude-rules.md` in the `.sem` (outside the versions, as `chat.json`; a change of it
  is unsaved), kept when the conversation is cleared. Not a project file: those the
  paper does not read are dropped. The chat is stateless and reads no `CLAUDE.md`
  (`--setting-sources ""`, run in `/tmp`), so before this nothing agreed outlived a
  conversation. Claude proposes rules with `propose_rules`: the whole new text, shown
  as the header's and files' card is (lines it changes, Apply), so a rule can also be
  changed or dropped and nothing is kept unseen. Claude Code in a terminal has no
  rules in its instructions; its proposal would show every rule struck out.
- **Claude reads Readable Typst with `/* block N */` comments**, not `document.json`
  (4.5× longer, formulas as node trees, char offsets Claude cannot count). Places are
  block ids, plus a plain-text phrase for a range.
- **Claude's proposals are cut out of the answer, not compiled** (`chat::parts`); a
  body ends where Typst's parser ends it (`content_block_end`). Answers are compiled
  before they are shown and failing ones go back to Claude (`check_answer`).
- **Claude changes whole blocks** (the user's choice over phrase edits: reliable
  matching, math never cut in half); consecutive blocks as one change, so wrapping a
  passage into a definition is one edit. The first new block keeps the old id
  (remarks stay) and label.
- **Repeated edits are matched in the app** (`replace.rs`), so an answer stays short
  however many places; the find bar uses the same matcher without holes.
- **MCP over D-Bus** (the user's choice over HTTP: no open port, no token, found by
  name): the app serves `ListTools`/`CallTool` on its own bus name (`mcp.rs`, tools in
  `window/tools.rs`, on the window used last); `semantic-editor-mcp` is a dumb
  stdio↔D-Bus pipe that Claude Code starts with `flatpak run --command=…`, allowed by
  the sandbox since it is the app's own name. Tools change only in the app.
  Proposal tools check (blocks exist, phrase found, compiles, off the main thread; the
  D-Bus call answers when done) and then put the same `#change(…)[…]` markup into the
  answer being written (`ChatPane::propose`), so cards, history and the final check
  are unchanged; outside an answer it shows as one "From Claude Code".
- **Claude reaches the version history through the app's tools** (`list_versions`,
  `read_version`, `diff_versions`, `propose_restore`), not git on the zip: the window's
  document (unsaved edits included) is the truth and only the app writes the file.
  Block ids last across versions, so a diff names blocks (each line marked
  `[block N]`, git2's line diff without context) and a restore is an ordinary change
  card with the old blocks' text.
- **Claude cites unlabelled numbered blocks by the hidden number labels**
  (`@sem-number-N`): the chat's labels (`outside_labels`) include them, completions
  leave them out, proposals for the paper may not use them, and `check_typst` says
  when one names no numbered block (missing refs are otherwise only red).
- **Remark quotations are cut from the blocks' textures** (`imp/quote.rs`), so the
  lines are the paper's.
- **No widget-tree changes inside a focus handler**: removing the widget losing focus
  makes GTK loop forever (frozen window); defer with `idle_add_local_once`. A hung app:
  `journalctl --user`, `eu-stack -p` + `eu-addr2line` on `build-dir/files/lib/debug`.
- **Edits drive what is prepared again**: `History` gives every block an edit
  changed (and the blocks around it) the edit's number (`Editor::revision`); a block's
  serialized Typst, labels and references (`jobs::Prepared`) are made again only when
  that number or its list place changed, or it holds an open or failed piece.
  Serializing all ~400 blocks per keystroke was a quarter of the typing time in FT.
  The `Around` compare still runs over every block, so a renamed label or shifted
  numbers reach the others.
- **`SemEditor::document()` is a `Ref`**: copy out what is needed before
  `set_document` on the same editor (holding it panicked at startup).

## Tools

- `crates/typst-bridge/src/bin/bench.rs`: cold and warm compile times.
- `crates/typst-bridge/examples/import_report.rs`: imports a `.typ`, lists raw blocks;
  `--compare` renders original and round trip and names differing pages (output in
  `target/import-check/`; the user's paper is never committed).
- Screenshots without a window on screen (GTK Broadway inside the SDK, private bus):

  ```sh
  build-aux/sdk dbus-run-session -- sh -c 'gtk4-broadwayd :9 & B=$!; sleep 1;
    GDK_BACKEND=broadway BROADWAY_DISPLAY=:9 SEM_SAMPLE=1 SEM_SCREENSHOT_DELAY=10000 \
    SEM_SCREENSHOT=docs/screenshots/editor.png target/sdk/debug/semantic-editor; kill $B'
  ```

  Use a display number not used before. `SEM_SAMPLE=1` opens the sample document.
- The sample document (`app/src/sample.rs`) shows every feature, partly typed key by
  key through `Editor`; `sample_has_every_feature` checks its export.

## Testing

- Every change: `build-aux/sdk cargo test --workspace`, `cargo clippy --all-targets`
  clean, `cargo fmt`.
- Serializer: golden strings, every typing state compiles, edit and readable styles
  render the same pixels. Import: import then export renders the same pages.
- Model: op/inverse round trips, a keystroke fuzz test (`model/tests/random.rs`).
- Widget-only behaviour (drawing, dialogs) has no tests; it is checked by hand.
