//! `SemEditor`: a custom GTK widget that shows a [`Document`] as a stack of
//! Typst-rendered block textures, draws the caret on top and turns input
//! into editing commands of the model. Compiles run on a background thread;
//! the widget never blocks.

mod caret;
mod imp;
mod jobs;

pub use imp::DEFAULT_ZOOM;
pub use jobs::{Outside, number_label_block};

/// What each block of a paper ended with (counters, the targets of its
/// labels), by block id: saved between sessions, so opening the paper
/// compiles every block at once instead of each waiting for the one before.
/// Only a head start: a wrong value is put right as the renders arrive.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct SavedCounters {
    blocks: std::collections::HashMap<u64, SavedBlock>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedBlock {
    end: Option<typst_bridge::CounterState>,
    targets: Vec<typst_bridge::LabelTarget>,
}

/// The compile errors of Typst `text` (blocks, as Claude proposes them)
/// with `header` in force and references to the paper's labels `outside`
/// working, as an answer card renders it; empty if it compiles. Slow (it
/// compiles every block): run it off the main thread.
pub fn check_typst(text: &str, header: &str, outside: &[Outside]) -> Vec<String> {
    let doc = typst_bridge::import_typ(text);
    // A hidden number label (Claude's way to refer to an unlabelled block)
    // that is not one: shown red, not an error, so said here.
    let mut errors: Vec<String> = jobs::refs_of(&doc.blocks)
        .into_iter()
        .filter(|l| jobs::number_label_block(l).is_some())
        .filter(|l| !outside.iter().any(|o| o.label == *l))
        .map(|l| {
            format!("@{l}: no numbered block (theorem, section, numbered equation…) has that id")
        })
        .collect();
    let sources = jobs::Sources {
        outside,
        ..jobs::Sources::default()
    };
    let mut world = typst_bridge::BridgeWorld::new();
    for job in jobs::check_jobs(&doc.blocks, header, sources) {
        let (src, _) = typst_bridge::block_document(&job.around, &job.snippet, CHECK_WIDTH_PT);
        if let Err(e) = typst_bridge::compile(&mut world, &src) {
            errors.extend(e);
        }
    }
    errors.dedup();
    errors
}

/// Width the blocks of [`check_typst`] are laid out at.
const CHECK_WIDTH_PT: f64 = 400.0;

/// What the source editor's preview shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewTarget {
    /// A raw Typst or diagram block, as on the page.
    Block(NodeId),
    /// A specimen of text styled by the document header.
    Header,
}

use std::cell::Ref;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use model::{Crumb, CursorPath, Document, NewBlock, NodeId};

glib::wrapper! {
    pub struct SemEditor(ObjectSubclass<imp::SemEditor>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl Default for SemEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl SemEditor {
    pub fn new() -> Self {
        glib::Object::new()
    }

    /// Refuse (or allow again) every change of the document, as for an old
    /// version shown; moving, selecting and copying still work.
    pub fn set_read_only(&self, read_only: bool) {
        self.imp().editor.borrow_mut().set_read_only(read_only);
    }

    /// As tall as its content, without paper or margins, the text column as
    /// wide as the widget: a small editor inside another widget (a remark's
    /// card). Ink above the first line or below the last (a superscript)
    /// draws outside the widget, into what is around it: it does not
    /// scroll, so nothing needs cutting off.
    pub fn set_fit_content(&self, fit: bool) {
        self.imp().fit.set(fit);
        self.set_overflow(match fit {
            true => gtk::Overflow::Visible,
            false => gtk::Overflow::Hidden,
        });
        self.queue_resize();
    }

    /// Replace the document and re-render every block.
    pub fn set_document(&self, doc: Document) {
        self.imp().set_document(doc);
    }

    /// Counters for the next [`Self::set_document`] (from
    /// [`Self::saved_counters`] of the same paper, last session).
    pub fn set_saved_counters(&self, saved: SavedCounters) {
        *self.imp().saved.borrow_mut() = saved;
    }

    /// What the blocks ended with as rendered so far, to save.
    pub fn saved_counters(&self) -> SavedCounters {
        self.imp().saved_counters()
    }

    pub fn document(&self) -> Ref<'_, Document> {
        Ref::map(self.imp().editor.borrow(), |e| e.doc())
    }

    /// Logical pixels per point (1.0 = 100 %).
    pub fn zoom(&self) -> f64 {
        self.imp().zoom()
    }

    pub fn set_zoom(&self, zoom: f64) {
        self.imp().set_zoom(zoom);
    }

    /// Zoom in (positive) or out by `steps` steps of 10 %.
    pub fn zoom_by(&self, steps: f64) {
        self.imp().zoom_by(steps);
    }

    pub fn caret(&self) -> CursorPath {
        self.imp().editor.borrow().caret().clone()
    }

    /// The innermost structure (or formula) around the caret, if in math.
    pub fn current_node(&self) -> Option<NodeId> {
        self.imp().editor.borrow().context_ids().last().copied()
    }

    /// Breadcrumb of the caret, e.g. paragraph › math › fraction › numerator.
    pub fn breadcrumb(&self) -> Vec<Crumb> {
        let ed = self.imp().editor.borrow();
        ed.doc().breadcrumb(ed.caret())
    }

    /// A key hint for the caret's context.
    pub fn hint(&self) -> String {
        self.imp().editor.borrow().hint()
    }

    /// Move the caret to the next block (or with `forward` false, the
    /// previous one) that has a problem, wrapping around: a failed compile,
    /// a reference to a missing label, a label defined twice. Returns the
    /// problem's place (from 1), their number and its message; `None` if
    /// there are none.
    pub fn go_to_problem(&self, forward: bool) -> Option<(usize, usize, String)> {
        let imp = self.imp();
        let problems = imp.problems();
        let index_of = |id: NodeId| {
            let ed = imp.editor.borrow();
            let doc = ed.doc();
            let top = doc.top_block(id).unwrap_or(id);
            doc.blocks.iter().position(|b| b.id == top)
        };
        let here = index_of(self.caret().block).unwrap_or(0);
        let at: Vec<usize> = problems
            .iter()
            .map(|(id, _)| index_of(*id).unwrap_or(0))
            .collect();
        let pick = if forward {
            at.iter().position(|&i| i > here).or(Some(0))
        } else {
            at.iter()
                .rposition(|&i| i < here)
                .or(at.len().checked_sub(1))
        };
        let k = pick.filter(|&k| k < problems.len())?;
        imp.go_to_block(problems[k].0);
        Some((k + 1, problems.len(), problems[k].1.clone()))
    }

    /// Put the caret at the start of block `id` (top-level or nested) and
    /// show it. `false` if there is no such block.
    pub fn go_to_block(&self, id: NodeId) -> bool {
        self.imp().go_to_block(id)
    }

    /// Heading `id` rendered by Typst as an outline entry (number and
    /// title), with its device pixels per logical pixel; `None` until its
    /// first render. See `connect_outline_rendered`.
    pub fn outline_entry(&self, id: NodeId) -> Option<(gtk::gdk::Texture, f64)> {
        self.imp().outline_entry(id)
    }

    /// Add a remark about the selection, or the top-level block the caret
    /// is in (see [`model::Editor::add_remark`]): its id, `None` if
    /// read-only.
    pub fn add_remark(&self, text: &str) -> Option<u64> {
        let added = self.imp().editor.borrow_mut().add_remark(text);
        if added.is_some() {
            self.imp().after_command(false);
        }
        added
    }

    /// Add a remark at `anchor` (one from Claude): its id, `None` if
    /// read-only.
    pub fn add_remark_at(&self, anchor: model::Anchor, text: &str) -> Option<u64> {
        let added = self.imp().editor.borrow_mut().add_remark_at(anchor, text);
        if added.is_some() {
            self.imp().after_command(false);
        }
        added
    }

    /// What the selection covers (text, part of a formula or blocks).
    pub fn selection_fragment(&self) -> Option<model::Fragment> {
        self.imp().editor.borrow().selection_fragment()
    }

    /// The selection as Typst, as Copy puts it on the clipboard.
    pub fn selection_source(&self) -> Option<String> {
        let fragment = self.imp().editor.borrow().selection_fragment()?;
        Some(typst_bridge::fragment_source(&fragment))
    }

    /// The header with every definition of the document in force: the
    /// header, then the code blocks' definitions (for Typst written
    /// outside the paper with its notation: a chat answer).
    pub fn full_header(&self) -> String {
        self.imp().snippet_header().to_string()
    }

    /// The open remarks the caret is in (see `Editor::remarks_at_caret`).
    pub fn remarks_at_caret(&self) -> Vec<u64> {
        self.imp().editor.borrow().remarks_at_caret()
    }

    /// Select remark `id`'s text (or go to its block) and show it.
    pub fn select_remark(&self, id: u64) {
        self.imp().select_remark(id);
    }

    /// Select a range of the paper (or go to a block) and show it.
    pub fn select_anchor(&self, anchor: model::Anchor) {
        self.imp().select_anchor(anchor);
    }

    /// Shade these ranges as remarks' are (a replacement's places); empty
    /// to stop.
    pub fn set_places(&self, places: Vec<model::Anchor>) {
        let imp = self.imp();
        if *imp.places.borrow() != places {
            *imp.places.borrow_mut() = places;
            self.queue_draw();
        }
    }

    /// What remark `id`'s quotation depends on, to redo it only when
    /// this changes (see [`Self::remark_quote`]).
    pub fn remark_quote_key(&self, id: u64) -> Option<Vec<u64>> {
        self.imp().remark_quote_key(id)
    }

    /// Remark `id`'s quotation for its card: the lines it covers with one
    /// line above and below, as rendered in the paper (a whole block's
    /// remark: the block), and its device pixels per pt.
    pub fn remark_quote(&self, id: u64) -> Option<(gtk::gdk::Texture, f64)> {
        self.imp().remark_quote(id)
    }

    /// The selection's quotation, as a remark's (see
    /// [`Self::remark_quote`]): `None` without a selection or before its
    /// blocks are rendered.
    pub fn selection_quote(&self) -> Option<(gtk::gdk::Texture, f64)> {
        self.imp().selection_quote()
    }

    /// The labels a remark's text may refer to, with their numbers as last
    /// rendered (see [`Self::set_outside_labels`]).
    pub fn outside_labels(&self) -> Vec<Outside> {
        self.imp().outside_labels()
    }

    /// Let `@label` in this text refer to `labels` of another document
    /// (the paper's, in a remark's text): offered while typing one, shown
    /// with its number there.
    pub fn set_outside_labels(&self, labels: Vec<Outside>) {
        self.imp().set_outside(labels);
    }

    /// Change remark `id`'s text.
    pub fn set_remark_text(&self, id: u64, text: &str) {
        let imp = self.imp();
        if imp.editor.borrow_mut().set_remark_text(id, text) {
            imp.after_command(false);
        }
    }

    /// Move remark `id` to the selection (see `Editor::move_remark`).
    pub fn move_remark(&self, id: u64) {
        let imp = self.imp();
        if imp.editor.borrow_mut().move_remark(id) {
            imp.after_command(false);
        }
    }

    /// Resolve or reopen remark `id`.
    pub fn set_remark_resolved(&self, id: u64, resolved: bool) {
        let imp = self.imp();
        if imp.editor.borrow_mut().set_remark_resolved(id, resolved) {
            imp.after_command(false);
        }
    }

    /// Delete remark `id`.
    pub fn delete_remark(&self, id: u64) {
        let imp = self.imp();
        if imp.editor.borrow_mut().delete_remark(id) {
            imp.after_command(false);
        }
    }

    /// Select the structure a breadcrumb entry stands for.
    pub fn select_crumb(&self, crumb: &Crumb) {
        self.imp().select_crumb(crumb.path_len);
    }

    /// Insert a diagram or raw Typst block after the caret's block.
    pub fn insert_block(&self, kind: NewBlock) {
        let imp = self.imp();
        if imp.editor.borrow_mut().insert_block(kind) {
            imp.after_command(true);
        }
    }

    /// Insert a figure of the picture `bytes` (file name `name`), stored in
    /// the project (with `scratch`: as a scratch file, not versioned); the
    /// caret goes into its caption.
    pub fn insert_picture(&self, name: &str, bytes: Vec<u8>, scratch: bool) {
        let imp = self.imp();
        if imp.editor.borrow_mut().insert_picture(name, bytes, scratch) {
            imp.after_command(true);
        }
    }

    /// Put scratch file `path` under version control (see
    /// `Editor::keep_file`).
    pub fn keep_file(&self, path: &str) {
        let imp = self.imp();
        if imp.editor.borrow_mut().keep_file(path) {
            imp.after_command(false);
        }
    }

    /// Put `bytes` in project file `path`: whether it changed.
    pub fn set_file(&self, path: &str, bytes: Vec<u8>) -> bool {
        let imp = self.imp();
        let changed = imp.editor.borrow_mut().set_file(path, bytes);
        if changed {
            imp.after_command(true);
        }
        changed
    }

    /// Make `source` the bibliography (see `Editor::set_bibliography`):
    /// whether it changed.
    pub fn set_bibliography(&self, source: &str) -> bool {
        let imp = self.imp();
        let changed = imp.editor.borrow_mut().set_bibliography(source);
        if changed {
            imp.after_command(true);
        }
        changed
    }

    /// Remove project file `path` if the document does not use it.
    pub fn delete_file(&self, path: &str) {
        let imp = self.imp();
        if imp.editor.borrow_mut().delete_file(path) {
            imp.after_command(false);
        }
    }

    /// Whether the document uses project file `path`.
    pub fn file_used(&self, path: &str) -> bool {
        self.imp().editor.borrow().file_used(path)
    }

    /// Start an environment: a paragraph with `#` for its name (`lemma`,
    /// then space).
    pub fn start_env(&self) {
        let imp = self.imp();
        if imp.editor.borrow_mut().start_env() {
            imp.after_command(true);
        }
    }

    /// What Ctrl+Enter would open in the source dialog: the caret's
    /// raw/diagram block or the code atom (code in a formula) next to it.
    pub fn source_target(&self) -> Option<NodeId> {
        self.imp().editor.borrow().source_target()
    }

    /// Blocks whose latest render failed: their Typst and the compile
    /// errors (asked again on `block-rendered`).
    pub fn compile_errors(&self) -> Vec<(String, String)> {
        self.imp().compile_errors()
    }

    /// The source of a raw/diagram block or code atom.
    pub fn block_source(&self, block: NodeId) -> Option<String> {
        self.imp()
            .editor
            .borrow()
            .block_source(block)
            .map(Into::into)
    }

    /// The Typst of top-level block `block` (readable style), for editing
    /// a block that fails as a whole.
    pub fn block_typst(&self, block: NodeId) -> Option<String> {
        let ed = self.imp().editor.borrow();
        let node = ed.doc().blocks.iter().find(|b| b.id == block)?;
        Some(typst_bridge::serialize_block_styled(node, typst_bridge::Style::Readable).0)
    }

    /// Replace top-level block `block` by the blocks Typst `source` reads
    /// as (the first keeps its id). False, and nothing changes, if the
    /// source has syntax errors or no content.
    pub fn set_block_typst(&self, block: NodeId, source: &str) -> bool {
        if !typst_bridge::parses(source) || self.block_typst(block).as_deref() == Some(source) {
            return false;
        }
        let blocks = typst_bridge::parse_blocks(source);
        self.imp().replace_blocks(block, block, blocks)
    }

    /// Replace the source of a raw/diagram block and re-render it.
    pub fn set_block_source(&self, block: NodeId, source: &str) {
        let imp = self.imp();
        if imp.editor.borrow_mut().set_block_source(block, source) {
            imp.after_command(true);
        }
    }

    /// Icon buttons shown above a selection once it rests: (icon, tooltip,
    /// action name) each, e.g. `win.add-remark`. They never take the focus.
    pub fn set_selection_actions(&self, actions: &[(&str, &str, &str)]) {
        self.imp().set_selection_actions(actions);
    }

    /// Replace blocks `block` to `last` by `blocks` (a change from Claude,
    /// see [`model::Editor::replace_blocks`]) and show it.
    pub fn replace_blocks(
        &self,
        block: NodeId,
        last: NodeId,
        blocks: Vec<model::BlockNode>,
    ) -> bool {
        self.imp().replace_blocks(block, last, blocks)
    }

    /// Put `blocks` after block `after` in one undo step (an addition from
    /// Claude, see [`model::Editor::insert_blocks_after`]) and show them.
    pub fn insert_blocks_after(&self, after: NodeId, blocks: Vec<model::BlockNode>) -> bool {
        self.imp().insert_blocks_after(after, blocks)
    }

    /// Replace each block by its new blocks in one undo step (a replacement
    /// from Claude, see [`model::Editor::replace_each`]) and show the last:
    /// the blocks replaced.
    pub fn replace_each(&self, changes: Vec<(NodeId, Vec<model::BlockNode>)>) -> Vec<NodeId> {
        self.imp().replace_each(changes)
    }

    /// Keep a render of `target` at `pixel_per_pt` device pixels per point,
    /// cropped to its ink, up to date for a preview (`None` stops it). Read
    /// it with [`Self::preview_texture`] and [`Self::preview_error`] on
    /// `preview-rendered`.
    pub fn set_preview(&self, target: Option<(PreviewTarget, f64)>) {
        self.imp().set_preview(target);
    }

    /// The preview render and its device pixels per point.
    pub fn preview_texture(&self) -> Option<(gtk::gdk::Texture, f64)> {
        self.imp().preview_texture()
    }

    /// The error of the preview's last compile, if it failed.
    pub fn preview_error(&self) -> Option<String> {
        self.imp().preview_error()
    }

    /// Show code blocks (raw Typst that only defines things) as their
    /// source instead of a marker.
    pub fn set_show_code(&self, show: bool) {
        self.imp().set_show_code(show);
    }

    /// The document header.
    pub fn header(&self) -> String {
        self.imp().editor.borrow().doc().header.clone()
    }

    /// Replace the document header (one undo step per run of edits) and
    /// re-render every block.
    pub fn set_header(&self, header: &str) {
        let imp = self.imp();
        if imp.editor.borrow_mut().set_header(header) {
            imp.after_command(false);
        }
    }

    /// The preview render or its error changed.
    pub fn connect_preview_rendered<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("preview-rendered", false, move |args| {
            let obj = args[0].get::<Self>().expect("SemEditor");
            f(&obj);
            None
        })
    }

    /// A heading's outline entry was rendered (param: the heading).
    pub fn connect_outline_rendered<F: Fn(&Self, NodeId) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("outline-rendered", false, move |args| {
            let obj = args[0].get::<Self>().expect("SemEditor");
            f(&obj, NodeId(args[1].get::<u64>().expect("heading id")));
            None
        })
    }

    /// A raw/diagram block should be opened for editing (Ctrl+Enter or double
    /// click on it).
    pub fn connect_edit_source<F: Fn(&Self, NodeId) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("edit-source", false, move |args| {
            let obj = args[0].get::<Self>().expect("SemEditor");
            f(&obj, NodeId(args[1].get::<u64>().expect("block id")));
            None
        })
    }

    /// Ctrl+click on a reference to an outside label (see
    /// [`Self::set_outside_labels`]): `f` gets the label.
    pub fn connect_follow_outside<F: Fn(&Self, &str) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("follow-outside", false, move |args| {
            let obj = args[0].get::<Self>().expect("SemEditor");
            f(&obj, &args[1].get::<String>().expect("label"));
            None
        })
    }

    /// Called with the block id when a link to a block of the paper
    /// (`block:` and its id) is clicked in a read-only text.
    pub fn connect_follow_place<F: Fn(&Self, NodeId) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("follow-place", false, move |args| {
            let obj = args[0].get::<Self>().expect("SemEditor");
            f(&obj, NodeId(args[1].get::<u64>().expect("block id")));
            None
        })
    }

    /// Go to the block labelled `label`, as Ctrl+click on a reference to it
    /// does (Alt+← comes back). `false` if there is none.
    pub fn follow_ref(&self, label: &str) -> bool {
        self.imp().follow_ref(label)
    }

    /// Called after every command (caret, selection or document changed).
    pub fn connect_block_rendered<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("block-rendered", false, move |args| {
            let obj = args[0].get::<Self>().expect("SemEditor");
            f(&obj);
            None
        })
    }

    pub fn connect_caret_moved<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("caret-moved", false, move |args| {
            let obj = args[0].get::<Self>().expect("SemEditor");
            f(&obj);
            None
        })
    }

    /// An input box (the chat's): Enter emits `submit` instead of its
    /// command, which Shift+Enter runs (a new paragraph). Enter still takes
    /// a completion while the list shows.
    pub fn set_submits(&self, submits: bool) {
        self.imp().submits.set(submits);
    }

    pub fn connect_submit<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("submit", false, move |args| {
            let obj = args[0].get::<Self>().expect("SemEditor");
            f(&obj);
            None
        })
    }

    pub fn connect_zoom_changed<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("zoom-changed", false, move |args| {
            let obj = args[0].get::<Self>().expect("SemEditor");
            f(&obj);
            None
        })
    }
}
