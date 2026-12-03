# To do

Where the work stands. Delete items when done (git keeps the history). Bugs belong
in GitHub issues; the ones below were found before that and are to be moved there.
Items that are Claude's own ideas, not the user's requests, are marked *(idea)*.

## Known limits

- A card's quotation still shrinks in a wide window: it is as wide as the paper's
  text column, empty part included. Re-rendering it at the card's width was
  considered and postponed by the user (needs its own jobs on the shared compile
  thread).

## Next

From the user's list of 2026-11-15, one group at a time:

1. Chat: Claude proposes remarks, the user adds them (spec.md, App, "Places for
   Claude"): done, awaiting the user's test.
2. Chat: Claude proposes changes of whole blocks (`#change(block: N)[…]`), a card
   with Apply (one undoable edit) and the current version folded: done, awaiting
   the user's test. (idea) Next: word differences marked (with D), Apply All.
3. Selection pop-up with Add Remark and Ask Claude icons; menu entries and
   Ctrl+Alt+M removed: done, awaiting the user's test.
5. Chat: Claude changes the header (`#change(header: true)`, line diff card) and
   consecutive blocks as one change (`#change(block:, to:)`); prompt prefers
   ctheorems 1.1.3: done, awaiting the user's test.
4. Chat quote only from Ask Claude, shown as the paper's render (as a remark
   card's quotation): done, awaiting the user's test.
6. Sidebar buttons look bad (postponed by the user, not important).
7. ctheorems lemmas all numbered 1: its numbering state is now chained like
   counters (1.1.3 and 2.0.0): done, tested OK by the user.
8. Chat prompt prefers ctheorems 2.0.0 (ams theme, `thm-restate`): done,
   awaiting the user's test.
9. @-references to ctheorems 2.0.0 theorems showed a wrong number (link
   right): done, tested OK by the user.
10. ctheorems 2.0.0 restate: a `#thm-restate(…)` block shows the earlier
    theorems marked `restate: true` (or proofs `defer: true`) with their
    numbers: done, awaiting the user's test. (idea) Not covered: `thm-display`,
    `final: true` (theorems after the restate).
11. Change the highlighted range of a remark (a prompt gave the wrong one):
    Move to Selection on its card: done, awaiting the user's test.
12. `hat(Delta)` showed as `^(Δ)` (typed and imported) in a document with a
    wildcard import (ctheorems `: *`): done, awaiting the user's test.
13. Claude fixes an edit repeated in many places without a card (and tokens)
    per place: "search and replace … somewhat intelligent, and finding
    non-trivial locations as well". Spec (`#replace`, spec.md Places for
    Claude) OK'd. The card with counts and Apply All: tested OK. Show
    Places with Previous and Next: done, awaiting the user's test.
14. "Add normal find/replace feature as well … as in normal text editors:
    Ctrl+F opens search bar … on the top of the window (middle pane). Match
    formulas as well. The exact spacing should not matter. Also the search
    should also be displayed with the typst renderer." Spec (spec.md App,
    Find and replace) OK'd. The bar with find and Next/Previous, Replace and
    Replace All (Ctrl+H): done, awaiting the user's test. Not seen on screen
    (Broadway cannot capture the fitted boxes).
15. "In my big monitor … It is the chat's text that is too small for me."
    Chat answers are as large as the paper and follow its zoom (were fixed at
    1.25 against the paper's 1.75): done, awaiting the user's test. The right
    sidebar's width cap raised from 520 to 800 px (still 40% of the window),
    so it uses the free space beside the paper: awaiting the user's test.
    "Make the remark cards behave the same": their text and quotations (and
    the chat's quotation) are as large as the paper and follow its zoom (were
    75% of it): done, awaiting the user's test. "Remove the fixed 11pt from
    the chat. Also make … the input the usual typst input, with same text
    size": done (questions shown typeset too), awaiting the user's test.
    Then: "clicking the chat input field does not produce a caret … Trying to
    type there crashes the program": caret fixed (the box no longer re-sets its
    document when focused); the crash (and then a crash at startup) was a
    borrow of the box's document held while setting it: fixed, startup
    checked under Broadway; awaiting the user's test.
16. "The search freezes the UI (and it takes too much time)": the places were
    turned into caret positions per place on every frame (230 ms) and the
    search looked up rows in the whole paper per position (700 ms per key).
    Now 17 ms per frame and about 20 + 40 ms per key at worst (one letter,
    959 places): done, awaiting the user's test.
17. "Why can't claude edit the bibliography? … It should be able to edit
    everything within the zipped folder." Claude now reads the project's text
    files (the bibliography as `refs.bib`) and proposes a whole file with
    `#file("path", ```` … ````)`, a card with Apply; pictures only named:
    done, awaiting the user's test.
18. "When there is a compile error, only a small red dot is displayed. I want
    to know what the actual error message is." Then: "If a full block fails,
    render an 'Error block' … This is like a picture, clicking it opens the
    code editing" (only blocks that fail as a whole; failed pieces as before).
    Done: error box, caret before/after it, click/Enter opens its Typst, read
    back into blocks; awaiting the user's test. Not seen on screen (Broadway
    screenshots only work without a file opened); the box compiles in a test.
19. The chat: "(1) slow, (2) does not seem to understand which edits break the
    paper (3) that it can't look up things from external papers". Plan: (A)
    web search and page reading: done, awaiting the user's test; (B) proposals
    compiled before they are shown, failing ones sent back to Claude to fix:
    done, awaiting the user's test; (C) measure where the time goes, then decide:
    timings logged (tooltip and `chat-timings.jsonl`), waiting for the user's
    questions to read them; Claude Code's own start is only 1–2 s. MCP (and
    HTTP vs D-Bus) left open until the user has weighed it.
20. "When I navigate down in an environment, and step over an equation, I don't
    want to select the whole paragraph below it, only until the caret stops":
    selections across blocks stop at the caret in the paragraphs at the ends;
    done, awaiting the user's test.

Then the planned features:

- **S — Suggestions**: a range and its replacement kept outside the text; Accept
  (an ordinary, undoable edit) and Reject; Claude's chat can leave them.
- **D — Comparing versions**: two versions read-only with insertions and deletions
  marked (blocks matched by id, text by word, formulas whole), a diff PDF;
  differences turned into suggestions.

## Open questions for the user

- A keyboard way into a label pill and an options tab (today only a click or ↑).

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
