# Semantic Editor: rules for Claude

A GTK 4 / libadwaita editor for Typst papers (Rust workspace: `model`, `typst-bridge`,
`editor-widget`, `app`). Read `NOTES.md` (how it is built and why) for the part you
change before changing it; `TODO.md` is what is left; `README.md` the features.

## Building
- Flatpak only, in the GNOME SDK: `build-aux/sdk cargo test|clippy|fmt`. Never install
  host -devel packages.
- "Build and install" = `build-aux/install` (incremental release build + Devel Flatpak).
- Clean up after builds: probes, stale build dirs; `target/sdk` over ~15 GB → trim it.
- Smoke test UI changes headless (Broadway, see `NOTES.md` Tools) on the SDK build;
  never launch the installed app (it opens a window in the user's running instance).
- The user co-edits in GNOME Builder: re-read files before editing them.

## Changing code
- One change at a time: tests + clippy, commit, install, say briefly what to try, then
  wait for the go-ahead. Unrelated fixes go in separate commits.
- Keep it simple: measure before fixing; a complicated fix means the wrong problem.
- Probes: commit the real change first; remove probes by undoing their lines, never
  `git checkout -- file`.
- No new keyboard shortcuts; put a control where its feature lives, not in the main menu.
- `.sem` format: no compatibility code; bump `FORMAT_VERSION` and convert the user's
  document, only after asking.
- Never change the user's own files (`.sem` in `~/Obsidian Vault /`) unasked; work on
  copies, back up first.
- Push to GitHub (public, `origin`) only when asked.

## Docs
- After a change: README for features, `NOTES.md` for lasting how/why (one-line reason),
  `TODO.md` only what is left. No logs, no "awaiting test" entries.

## Talking to the user
- Short answers, one question at a time; real technical names, no metaphors.
- A "why" question: explain the cause, propose a fix, stop; the user decides.
- Architecture choices: plain explanation and implications, no pushing.
