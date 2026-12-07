# To do

What is left to do. Delete items when done (git keeps the history); no status
entries. Bugs belong in GitHub issues; the ones below are to be moved there.
Items that are Claude's own ideas, not the user's requests, are marked *(idea)*.

## Known limits

- A card's quotation still shrinks in a wide window: it is as wide as the paper's
  text column, empty part included. Re-rendering it at the card's width was
  considered and postponed by the user (needs its own jobs on the shared compile
  thread).

## Next

- **S — Suggestions**: a range and its replacement kept outside the text; Accept
  (an ordinary, undoable edit) and Reject; Claude's chat can leave them.
- **D — Comparing versions**: two versions read-only with insertions and deletions
  marked (blocks matched by id, text by word, formulas whole), a diff PDF;
  differences turned into suggestions.
- Chat speed: timings are logged (status tooltip, `chat-timings.jsonl`); read them
  from real questions, then decide.
- (idea) Claude's block changes: word differences marked (with D).
- (idea) ctheorems 2.0.0 restate: `thm-display` and `final: true` not covered.
- Sidebar buttons look bad (postponed by the user, not important).
- Code pieces shown as source: "Eventually no code piece should be expanded such that it
  takes more place than the rendered object … it requires different decisions for
  different types of code pieces." Done for code of several lines in formulas (stepped
  over, opened by double click); still unfolding: one-line pieces, and code in text
  (a several-line one there could not be opened in the source editor yet).

## Open questions for the user

- A keyboard way into a label (today only the pointer on its number) and an options
  tab (today only a click or ↑).

## Wishlist

- Remark cards between the paragraphs instead of the sidebar (user, maybe later).
- Branches (parallel versions), saving a copy without history.
- Footnote texts listed at the end, the paragraph showing only the number.
- Tables (2D arguments); `lr` around a selection; parts of equations copied in a
  cross-paragraph selection (`$ … $` closed around them); Ctrl+B/I on a selection.
- Editing a call's arguments after typing them; functions from packages.
- Explicit item numbers and wide lists on import; numbered references to raw
  environments (custom figure kinds); files named by an included `.typ` or paths
  built in code.
- Keywords, abstract, a date on the page, affiliations in the title block.
- Citation forms other than `@key`; showing non-breaking spaces; `-?`, `...`.
- Headings inside environments in the outline; remember whether panes are shown.
- Draggable sidebar width (libadwaita split views cannot).

## Known bugs (move to GitHub issues)

- `insert_block` (diagram, raw Typst) from a figure caption probably puts the block
  inside the figure, after the caption.
- A reference still being typed when the file is saved keeps a trailing `.`/`:`.
- Joining two paragraphs (Backspace at the start of the second) detaches a remark on
  the second's text until undo.
- After a theme switch, outline entries re-render only when their heading compiles
  again.
