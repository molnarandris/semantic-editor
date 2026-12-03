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
- ctheorems 2.0.0 restate: `thm-restate` shows entries of the `thm-stored`
  state, which every theorem adds to; it filters by keys (supplement, name),
  not labels. The block gets a hidden copy of each earlier block whose args say
  `restate: true` or `defer: true` (`jobs::copied_blocks`, the same mechanism
  as label-named restates), each at its own start state, so the copies store
  themselves with their numbers; ctheorems then filters as in the document.
- Counter chain (`counters.rs`, `jobs::stale_blocks_editing`): a sensitive block is
  submitted only once the previous sensitive block's end state is known; a changed
  end state ripples down one compile at a time, an unchanged one stops it. A failed
  block passes its start state on. Forced re-renders clear the views' submitted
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
  view and reset when the block is resubmitted or a render arrives.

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

## Decisions (and why)

- **Per-block compiles with chained state**, not whole-document compiles: typing
  costs one small compile; counters, references and citations are made right by the
  prefix/suffix machinery above.
- **Function shapes by parsing, not compiling** (`calls.rs`): it runs on every
  keystroke. A name bound in a way the parser cannot read (`#let thm = thmbox(…)`, an
  import, `: *`) may take anything; a name defined nowhere is code. In math a
  wildcard import does not hide Typst's own functions: otherwise every callable
  symbol (`hat`, `tilde`, `dot`, `floor`) stayed a symbol after ctheorems' `: *`,
  `hat(Delta)` showing as `^(Δ)` (named imports and `#let`s still count).
- **Widget-drawn decorations** (label pills, reference tint, `&` marks, outlines,
  options tabs) instead of Typst output: no recompile when the caret moves, and
  nothing changes the typeset spacing (a zero-width box at `&` changes the spacing
  around `=`).
- **Completion list in a popover that never takes focus** (`imp/popup.rs`:
  `autohide(false)`, `can_focus(false)`): the editor keeps the keys and the input
  method. Drawn in the widget it was cut to the widget (a remark card is as tall as
  its text).
- **Bibliography** written as `refs.bib` in exports and the project, but embedded in
  the editor's own renders; the block keeps its source for undo.
- **One-way import**: a `.typ` is never written back.
- **No reading of older `.sem` formats** (the user, 2026-11-19: there is one real
  document, its history was dropped): `document.json` needs a header and every
  block's id; a change of format is made with `FORMAT_VERSION`, not with defaults.
- **History in git inside the zip** (libgit2 bundled): one pack, packed refs; author
  is the account's real name with the placeholder email `none`.
- **Chat runs the user's Claude Code** (`claude -p`, stream JSON, no session
  persistence; its only tools WebSearch and WebFetch, allowed up front since `-p`
  cannot ask; a tool call's whole `assistant` message gives the status line, and
  the text before it is dropped, so the answer is the reply after the last tool)
- **Claude's answers are compiled before they are shown** (`check_answer`; its
  text and remarks too, not just the changes):
  `editor_widget::check_typst` builds the jobs a card's editor would
  (`jobs::check_jobs`: every block, counter-sensitive ones from the initial
  counters instead of waiting for the block before, the paper's labels as
  outside labels so `@refs` are not errors) and compiles them with a fresh
  `BridgeWorld` in `gio::spawn_blocking`. Waiting for the cards' own renders was
  the other way, but the editor has no "all rendered" state. A failing answer
  goes back as a hidden question (`chat::fix_request`) with it as Claude's turn;
  `unfixed` keeps it in case the fix never comes.
- **Chat timings** (`chat::Timing`): the app's clock (first line, first text after
  the last tool, end) plus Claude Code's result event (`duration_ms`,
  `duration_api_ms`, usage with cache reads/writes and thinking tokens) and the
  init event's model; one JSON line per run, and per check (`check_ms`), in
  `~/.var/app/<app id>/cache/semantic-editor/chat-timings.jsonl`. Measured
  2026-12-01: Claude Code's own start and a trivial answer take 1–2 s in all. through `flatpak-spawn --host`; `--bare` cannot use the
  subscription. Stateless: the paper and the conversation go on stdin each time.
  It has its own `CLAUDE_CONFIG_DIR` (`~/.config/semantic-editor/claude`), so it
  can be signed in to another account than the user's Claude Code.
- **No backslash commands in math**: names resolve when the word ends, as in Typst.
- **One compile thread for all editors** (`imp/mod.rs`, `WORKER`): the paper, remark
  cards and old versions submit with their owner id (`Worker::submit_as`); results go
  back to the editor registered under it. Block ids of different editors may clash,
  so the queue replaces jobs by owner and block. The render cache is shared (keyed by
  content).
- **Remark quotations** are cut from the blocks' textures (`imp/quote.rs`), not
  rendered again, so the lines are the paper's; a key of the blocks' render
  generations and the cut tells the sidebar when to redo one. Shown at the card
  text's zoom (a paintable scaling the texture's pixels, `remarks.rs` `scaled`),
  shrunk only when wider than the card. Screenshots under
  Broadway fail while the remarks sidebar opens at startup (an AdwBin gets a garbage
  width; not seen on Wayland).
- **Chat answers are read-only fitted editors** (like a remark's text), not
  pictures: references to the paper's labels come with it (`outside_labels`,
  refreshed after renders while there are answers), a plain click follows one
  (read-only editors only; cards need Ctrl), and they re-flow with the width. Their
  header is `full_header` (the header plus the code blocks' definitions) and the
  chat's text rule (`snippet_rule`) in the theme's text colour. The question box
  is an editable fitted editor with the same header (`set_submits`: Enter emits
  `submit`, after the completion list had its chance), refreshed by the window
  after the paper renders (`refresh_quotes`), not on focus (re-setting it there lost
  the first click's caret). `SemEditor::document()` is a `Ref`: copy what is needed
  out before `set_document` on the same editor (holding it panicked, "RefCell already
  borrowed", on typing and then at startup). It
  is not in a scrolled window: a fitted editor's minimum height is its content's,
  so it would not scroll; it grows instead.
- **Chat places are block ids**: Claude reads `serialize_document_with_ids`, the
  Readable Typst with `/* block N */` on the line before every block (nested too;
  never compiled, so the comment may break list layout). Not `document.json`: 4.5×
  longer, formulas as node trees, and char offsets Claude cannot count. Links are
  `#link("block:N")[…]` (an earlier phrase search, `paper:<phrase>`, is gone);
  `link_url` accepts `block:`, a read-only editor emits `follow-place` with the id
  on a plain click, `go_to_block` finds nested blocks.
- **Claude's remark proposals** are cut out of the answer text before import
  (`chat::parts`, not by compiling: `remark` is not a function the answer could
  compile). The arguments are read by a small bracket/string matcher; the body
  `[…]` ends where Typst's parser ends it (`typst_bridge::content_block_end`), as
  a bracket counter ended `$(0, 1]$` early and the rest showed as broken math.
  Each shows as a `remark-card` with
  its own read-only editor in the card's dark text colour. The place is a block id
  plus a phrase; `Document::phrase_anchor` reads the block's text one caret
  position at a time (whitespace runs as one space, any non-text position a
  break), so the phrase must be plain text: Claude is told so. The first match
  wins. Add looks the place up again (the paper may have changed since).
- **Header and block-range changes from Claude**: wrapping a passage (paragraph,
  formula, paragraph) into a definition is one edit of several sibling blocks;
  with single-block changes only, Claude split it into one change and empty ones
  (deletions, shown as nothing). `#change(block:, to:)` replaces the range by one
  `Replace` op. The header card shows an LCS line diff (headers are short). Typst
  0.15.1 compiles ctheorems 1.1.3 (references too); 1.1.2 fails (`state` has no
  `display`), so the prompt names the version. Environments import as blocks
  only with the body on lines of their own (`#definition[` newline …), so the
  prompt asks for that.
- **A failed piece is retried when the definitions change**: a call or code piece
  that fails is shown as its source until it changes; it is also tried again when
  the header or any code block changes (`jobs::definitions`, taken when the block
  was submitted, so an edit during the compile is not missed). Before, moving
  `theorem` into the header (ctheorems) left `#theorem` shown as failed code.
- **A fitted editor's minimum height is its content height**: a `ScrolledWindow`
  around a plain `gtk::Box` sizes it by its children's minimum (measured under
  Broadway: pictures with min 0, natural 100 px got 17 px each). With min 0, chat
  answers were squeezed once the conversation scrolled, and with overflow visible
  their text showed behind the next card.
- **Selection pop-up** (the user's choice: above the selection, Foliate-like, for
  any selection after a 500 ms pause, replacing the Add Remark/Ask Claude menu
  entries and Ctrl+Alt+M). A focusless `gtk::Popover` like the completion list, its
  buttons `can_focus(false)`, `focus_on_click(false)` and plain action names, so
  the editor keeps the keys. `update_selection_popup` runs at the end of both
  `after_command` and `after_move` (Shift+arrows take the cheap path) and on every
  scroll; it restarts the wait only when (anchor, caret) changed, so re-renders do
  not make it flicker. Read-only editors (chat answers, quotes) set no actions and
  get no pop-up.
- **Claude's changes replace a whole block** (the user's choice over phrase-level
  edits: reliable matching, math never cut in half). `#change(block: N)[…]` is cut
  out like a remark; `/* block N */` comments Claude copied are dropped (they would
  import as raw blocks). Apply parses with `parse_blocks` (as paste does) and
  `Editor::replace_block`: one `Replace` op, fresh ids by `adopt`, the first block
  keeps the old id (remarks stay attached) and the old label if it has none (in
  the tree only headings, formulas and environments carry labels). A range remark
  inside falls back to the block, and undo does not restore the range: remarks are
  outside undo, as for any edit.
- **Claude's replacements (`#replace`) are matched in the app** (`replace.rs`), so
  an answer stays short however many places there are. Each top-level block is
  serialized as Claude reads it (`Style::Readable`); a block's own text is its
  span-map range with its nested blocks' ranges overwritten by `\u{1}` bytes (same
  length, so offsets stay valid; nothing matches them and a hole stops at them),
  so no place crosses blocks while titles and captions are in their block. A hole
  is matched by backtracking, shortest first. The blocks replaced are the
  outermost with places (a caption's figure, as a caption does not parse alone):
  their text in the parent's serialization with all places inside replaced.
  Apply finds the places again, skips blocks whose new text has syntax errors
  (`typst_bridge::parses`) and calls `Editor::replace_each`: one
  `replace_blocks` per block, the later ones `Last::Chained` into the first's
  undo step.
  Show Places turns each place into a remark-style `Anchor::Range` of points: a
  caret position's byte offset comes from the span map (a text's char offsets;
  in a formula the start of the node after it as a range's start, the end of the
  node before it as an end, since spaces between nodes belong to neither), and a
  place runs from the first position at or after its start to the last at or
  before its end. The widget shades them with the open remarks (`set_places`);
  points survive edits elsewhere, and every Previous/Next finds the places again.
- **The find bar reuses Claude's replacement matcher** (`replace::Rules`): no holes,
  and spaces inside the paper's formulas may be skipped (a char is in a formula
  between unescaped `$`s, `math_flags`), never at a place's start. A formula alone
  in the find box is searched without its `$`s, places only inside formulas. The
  find box is a fitted `SemEditor` with the paper's full header and `snippet_rule`
  on white; its Typst is compared on every `caret-moved` and searched when it
  changed. Typing selects the first place at or after the caret when the bar
  opened; Next/Previous compare with the caret in document order (`doc_order`), so
  after an edit in the paper they go on from there. Not seen under Broadway: a
  screenshot with the bar open fails there ("nothing rendered"), like the remarks
  sidebar's fitted editors.
  Replace finds the place selected as the one whose end is the caret, rebuilds
  just its block with `places_at(…, Some(range))` (places compared by their
  range) and applies it with `apply_changes`, shared with Claude's Apply All.
  The next place is then the same index, one more if the replacement is itself
  a place (else replacing `x` by `x'` would stay on it).
- **A caret move skips the search for blocks to compile** (`after_move`, `Moved`
  in `input.rs`): that search builds every block's source (~10 ms on the sample in
  a debug build, more in a long paper), and a held arrow key's auto-repeat outran
  it, so GTK drew only on key up. A move needs it only if it edited (finishing a
  word, dropping an empty call: the model's `edits` count, kept by `History`),
  opened or closed a code atom, or left the block being typed in (normal line
  breaks again). Like GtkTextView, there is no key-repeat detection (GTK 4 has no
  repeat flag); every move is simply cheap.
- **No widget-tree changes inside a focus handler**: removing the widget that is
  losing the focus (an empty remark card deleted on leave) makes GTK loop for ever
  on `gtk_widget_get_parent` criticals (frozen window). Defer with
  `idle_add_local_once`. A hung app shows it in `journalctl --user`; `eu-stack -p`
  plus `eu-addr2line` on `build-dir/files/lib/debug` names the frames.
- **References from a remark to the paper**: a card's editor is a document of its
  own, so the paper hands it its labels (`outside_labels`: unique, reported, with
  stand-in element and number) and the card's jobs add the same `ref_stub` stand-ins
  as for the paper's own blocks (`Sources.outside`). Refreshed with the quotations,
  only while there are cards.
- **Matrix rows**: `MathKind::Call.rows` holds where each `;` row starts. Typst ends
  embedded code at a direct `;` and swallows it (`#sem-slot();`), so the serializer
  puts a space before `;` after a cell that may end in code (an empty cell too).
- **Many places, per frame**: a search's places (hundreds for one letter) are
  drawn on every frame, so turning them into caret positions must not be per
  place: `Document::anchor_ranges` resolves each block's positions once
  (`anchor_range` per place took 230 ms on a 120-block paper, now 17 ms), and
  `replace::byte_of` looks rows up in the block, not with `Document::find_row`
  (whole paper, per caret position: 700 ms per keystroke). Measured with a
  throwaway timing test on the real paper, release build.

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
