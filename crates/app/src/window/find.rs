//! The find bar at the top of the paper's pane, as in text editors: Ctrl+F
//! opens it, the find box is the paper's editor (one paragraph, typeset),
//! and its Typst is matched in the paper with [`crate::replace`]'s find
//! rules. Every place is shaded; typing selects the first place at or after
//! where the caret was when the search started; Enter, Shift+Enter, the
//! arrows and Ctrl+G, Shift+Ctrl+G go from place to place. Ctrl+H (or the
//! bar's Replace toggle) shows the replace box, typeset too: Replace
//! replaces the place selected and selects the next, Replace All all of
//! them in one undo step. Escape or × closes it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use editor_widget::SemEditor;
use gtk::glib;
use model::{Anchor, CursorPath, Document, Fragment};

use super::Window;
use crate::replace::{self, Pair};

/// Logical pixels per point of the find box.
const FIND_ZOOM: f64 = 1.25;

pub(super) struct FindBar {
    pub widget: gtk::Revealer,
    pub find: SemEditor,
    replace: SemEditor,
    /// Shows the replace row.
    toggle: gtk::ToggleButton,
    count: gtk::Label,
    /// What Replace and Replace All did.
    note: gtk::Label,
    /// Where the caret was when the search started: typing finds from there.
    origin: RefCell<Option<CursorPath>>,
    /// The find box's Typst last searched for.
    last: RefCell<String>,
}

impl FindBar {
    pub fn new() -> Self {
        load_css();
        let (find, frame) = typeset_box();
        let (replace, replace_frame) = typeset_box();
        let count = gtk::Label::builder()
            .css_classes(["caption", "dim-label", "numeric"])
            .width_chars(9)
            .build();
        let button = |icon: &str, tip: &str, action: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .action_name(action)
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build()
        };
        let row = gtk::Box::builder().spacing(6).build();
        row.append(&frame);
        row.append(&count);
        row.append(&button(
            "go-up-symbolic",
            "Previous Place (Shift+Enter)",
            "win.find-previous",
        ));
        row.append(&button(
            "go-down-symbolic",
            "Next Place (Enter)",
            "win.find-next",
        ));
        let toggle = gtk::ToggleButton::builder()
            .icon_name("edit-find-replace-symbolic")
            .tooltip_text("Replace (Ctrl+H)")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        row.append(&toggle);
        row.append(&button(
            "window-close-symbolic",
            "Close (Escape)",
            "win.find-close",
        ));
        let text_button = |label: &str, tip: &str, action: &str| {
            gtk::Button::builder()
                .label(label)
                .tooltip_text(tip)
                .action_name(action)
                .valign(gtk::Align::Center)
                .build()
        };
        let note = gtk::Label::builder()
            .css_classes(["caption", "dim-label"])
            .xalign(0.0)
            .wrap(true)
            .build();
        let replace_row = gtk::Box::builder().spacing(6).build();
        replace_row.append(&replace_frame);
        replace_row.append(&text_button(
            "Replace",
            "Replace the Place Selected (Enter)",
            "win.replace-one",
        ));
        replace_row.append(&text_button(
            "Replace All",
            "Replace Every Place",
            "win.replace-all",
        ));
        let rows = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(12)
            .margin_end(6)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        rows.append(&row);
        rows.append(&replace_row);
        rows.append(&note);
        toggle
            .bind_property("active", &replace_row, "visible")
            .sync_create()
            .build();
        note.set_visible(false);
        let clamp = adw::Clamp::builder().maximum_size(760).child(&rows).build();
        let bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["find-bar"])
            .build();
        bar.append(&clamp);
        bar.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let widget = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .child(&bar)
            .build();
        FindBar {
            widget,
            find,
            replace,
            toggle,
            count,
            note,
            origin: RefCell::default(),
            last: RefCell::default(),
        }
    }
}

impl Window {
    /// Enter, Shift+Enter and Escape in the find box; a change of its text
    /// searches again.
    pub(super) fn connect_find(self: &Rc<Self>) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            use gtk::gdk::Key;
            let Some(this) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match key {
                Key::Return | Key::KP_Enter | Key::ISO_Enter => {
                    let back = state.contains(gtk::gdk::ModifierType::SHIFT_MASK);
                    this.find_step(if back { -1 } else { 1 });
                }
                Key::Escape => this.close_find(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.find_bar.find.add_controller(keys);
        // In the replace box Enter replaces.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            use gtk::gdk::Key;
            let Some(this) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match key {
                Key::Return | Key::KP_Enter | Key::ISO_Enter => this.replace_one(),
                Key::Escape => this.close_find(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.find_bar.replace.add_controller(keys);
        let weak = Rc::downgrade(self);
        self.find_bar.find.connect_caret_moved(move |_| {
            if let Some(this) = weak.upgrade() {
                this.find_changed();
            }
        });
    }

    /// Open the find bar (Ctrl+F; with the replace box for Ctrl+H): a
    /// selection within one block becomes the find text; the search starts
    /// from the caret.
    pub(super) fn open_find(self: &Rc<Self>, replace: bool) {
        let bar = &self.find_bar;
        bar.toggle.set_active(replace);
        bar.note.set_visible(false);
        *bar.origin.borrow_mut() = Some(self.editor.caret());
        let selected = match self.editor.selection_fragment() {
            Some(Fragment::Math(nodes)) => Some(format!(
                "${}$",
                typst_bridge::fragment_source(&Fragment::Math(nodes))
            )),
            Some(f @ Fragment::Inlines(_)) => Some(typst_bridge::fragment_source(&f)),
            _ => None,
        };
        let header = format!(
            "{}\n{}",
            self.editor.full_header(),
            typst_bridge::snippet_rule("black")
        );
        let text = selected.unwrap_or_else(|| find_source(&bar.find.document()));
        if selected_changes(&bar.find.document(), &text, &header) {
            bar.find.set_document(box_document(&text, header.clone()));
        }
        if bar.replace.document().header != header {
            let text = find_source(&bar.replace.document());
            bar.replace.set_document(box_document(&text, header));
        }
        bar.find.set_outside_labels(self.editor.outside_labels());
        bar.replace.set_outside_labels(self.editor.outside_labels());
        bar.widget.set_reveal_child(true);
        bar.find.grab_focus();
        bar.last.replace(String::new());
        self.find_changed();
    }

    /// Close the find bar: the shading ends, the place selected stays.
    pub(super) fn close_find(&self) {
        self.find_bar.widget.set_reveal_child(false);
        self.editor.set_places(vec![]);
        self.editor.grab_focus();
    }

    /// The find box changed: find from where the search started.
    fn find_changed(&self) {
        let bar = &self.find_bar;
        let text = find_source(&bar.find.document());
        if *bar.last.borrow() == text {
            return;
        }
        bar.last.replace(text);
        bar.note.set_visible(false);
        let ranges = self.find_places();
        let origin = bar.origin.borrow().clone();
        let at = {
            let doc = self.editor.document();
            let from = origin.and_then(|c| doc.doc_order(&c));
            let starts: Vec<_> = all_ends(&doc, &ranges).into_iter().map(|e| e.0).collect();
            starts
                .iter()
                .position(|s| s.is_some() && *s >= from)
                .or((!ranges.is_empty()).then_some(0))
        };
        self.select_place(&ranges, at);
    }

    /// Go to the next place after the caret (`delta` 1) or the one before
    /// it (-1), around at the ends (Enter, the arrows, Ctrl+G).
    pub(super) fn find_step(self: &Rc<Self>, delta: isize) {
        let bar = &self.find_bar;
        if find_source(&bar.find.document()).trim().is_empty() {
            self.open_find(false);
            return;
        }
        bar.widget.set_reveal_child(true);
        let ranges = self.find_places();
        let at = {
            let doc = self.editor.document();
            let caret = doc.doc_order(&self.editor.caret());
            let spans = all_ends(&doc, &ranges);
            match delta > 0 {
                true => spans
                    .iter()
                    .position(|s| s.0.is_some() && s.0 >= caret)
                    .or((!ranges.is_empty()).then_some(0)),
                false => spans
                    .iter()
                    .rposition(|s| s.1.is_some() && s.1 < caret)
                    .or(ranges.len().checked_sub(1)),
            }
        };
        self.select_place(&ranges, at);
    }

    /// The places of the find box's text, shaded in the paper.
    fn find_places(&self) -> Vec<Anchor> {
        self.apply_block_edit();
        let text = find_source(&self.find_bar.find.document());
        let ranges = match replace::query(&text) {
            Some((find, rules)) => {
                let pairs = [Pair {
                    find,
                    by: String::new(),
                }];
                replace::places(&self.editor.document(), &pairs, rules).ranges
            }
            None => vec![],
        };
        self.editor.set_places(ranges.clone());
        ranges
    }

    /// What to find and replace by: the boxes' Typst (a formula alone in
    /// both: the insides).
    fn find_and_replace(&self) -> Option<([Pair; 1], replace::Rules)> {
        let bar = &self.find_bar;
        let (find, rules) = replace::query(&find_source(&bar.find.document()))?;
        let by = find_source(&bar.replace.document());
        let by = match replace::query(&by) {
            Some((inner, r)) if r.in_math && rules.in_math => inner,
            _ => by.trim().to_string(),
        };
        Some(([Pair { find, by }], rules))
    }

    /// Replace the place selected and select the next one (Replace, Enter
    /// in the replace box); with none selected, select the next.
    pub(super) fn replace_one(self: &Rc<Self>) {
        let Some((pairs, rules)) = self.find_and_replace() else {
            return;
        };
        let ranges = self.find_places();
        let current = {
            let doc = self.editor.document();
            let caret = doc.doc_order(&self.editor.caret());
            all_ends(&doc, &ranges)
                .iter()
                .position(|e| caret.is_some() && e.1 == caret)
        };
        let Some(i) = current else {
            self.find_step(1);
            return;
        };
        let doc = self.editor.document();
        let places = replace::places_at(&doc, &pairs, rules, Some(ranges[i]));
        drop(doc);
        let done = self.apply_changes(places.changes);
        if !done.kept.is_empty() {
            self.say("Not replaced: its new Typst has errors.");
        }
        // The next place is now the i-th, unless the replacement is a place
        // itself.
        let whole = replace::Rules {
            in_math: false,
            ..rules
        };
        let again = !replace::find_in(&pairs[0].by, &pairs, whole).is_empty();
        let ranges = self.find_places();
        let next = (!ranges.is_empty()).then(|| (i + usize::from(again)) % ranges.len());
        self.select_place(&ranges, next);
    }

    /// Replace every place in one undo step (Replace All).
    pub(super) fn replace_all(&self) {
        let Some((pairs, rules)) = self.find_and_replace() else {
            return;
        };
        self.apply_block_edit();
        let doc = self.editor.document();
        let places = replace::places(&doc, &pairs, rules);
        drop(doc);
        let done = self.apply_changes(places.changes);
        let mut text = match done.places {
            0 => "Nothing replaced.".to_string(),
            1 => "Replaced 1 place.".to_string(),
            n => format!("Replaced {n} places."),
        };
        match done.kept.len() {
            0 => {}
            1 => text.push_str(" 1 block kept as it was: its new Typst has errors."),
            n => text.push_str(&format!(
                " {n} blocks kept as they were: their new Typst has errors."
            )),
        }
        self.say(&text);
        let ranges = self.find_places();
        self.find_bar.count.set_label(&match ranges.len() {
            0 => "No places".to_string(),
            n => format!("{n} left"),
        });
    }

    /// Say what Replace or Replace All did, under the boxes.
    fn say(&self, text: &str) {
        self.find_bar.note.set_label(text);
        self.find_bar.note.set_visible(true);
    }

    /// Select place `at` of `ranges` and say which it is.
    fn select_place(&self, ranges: &[Anchor], at: Option<usize>) {
        let count = &self.find_bar.count;
        match at {
            Some(i) => {
                self.editor.select_anchor(ranges[i]);
                count.set_label(&format!("{} of {}", i + 1, ranges.len()));
            }
            None if find_source(&self.find_bar.find.document())
                .trim()
                .is_empty() =>
            {
                count.set_label("")
            }
            None => count.set_label("No places"),
        }
    }
}

/// A find or replace box: the paper's editor, one paragraph, on white.
fn typeset_box() -> (SemEditor, gtk::Box) {
    let editor = SemEditor::new();
    editor.set_fit_content(true);
    editor.set_zoom(FIND_ZOOM);
    editor.set_hexpand(true);
    let frame = gtk::Box::builder()
        .css_classes(["find-box"])
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    frame.append(&editor);
    (editor, frame)
}

/// A box's document: `text`'s first block (an empty paragraph if none),
/// typeset with `header`.
fn box_document(text: &str, header: String) -> Document {
    let mut doc = typst_bridge::import_typ(text);
    doc.blocks.truncate(1);
    if doc.blocks.is_empty() {
        let p = doc.paragraph(vec![]);
        doc.blocks.push(p);
    }
    doc.header = header;
    doc
}

/// Where a place starts and ends in document order.
type Ends = (Option<(usize, usize)>, Option<(usize, usize)>);

/// [`Ends`] of each place, as `Document::doc_order` gives them, each
/// block's positions listed once (not twice per place: slow with many).
fn all_ends(doc: &Document, places: &[Anchor]) -> Vec<Ends> {
    let mut orders: HashMap<usize, HashMap<CursorPath, usize>> = HashMap::new();
    let mut order = |c: &CursorPath| {
        let top = doc.top_index(c.block)?;
        let at = orders.entry(top).or_insert_with(|| {
            let mut at = HashMap::new();
            for (i, p) in doc.positions(&doc.blocks[top]).into_iter().enumerate() {
                at.entry(p).or_insert(i);
            }
            at
        });
        Some((top, *at.get(c)?))
    };
    doc.anchor_ranges(places)
        .into_iter()
        .map(|range| match range {
            Some((start, end)) => (order(&start), order(&end)),
            None => (None, None),
        })
        .collect()
}

/// The find box's Typst.
fn find_source(doc: &Document) -> String {
    typst_bridge::fragment_source(&Fragment::Blocks(doc.blocks.clone()))
}

/// Whether the find box must be set anew: other text, or the paper's
/// definitions changed.
fn selected_changes(doc: &Document, text: &str, header: &str) -> bool {
    doc.header != header || find_source(doc) != text
}

fn load_css() {
    thread_local!(static LOADED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if LOADED.replace(true) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let css = gtk::CssProvider::new();
    css.load_from_string(
        ".find-bar { background: var(--view-bg-color); }
         .find-box { background: white; color: black; border-radius: 6px;
                     padding: 4px 8px; min-height: 28px;
                     border: 1px solid alpha(currentColor, 0.15); }
         .find-box:focus-within { outline: 2px solid alpha(var(--accent-color), 0.5);
                                  outline-offset: -1px; }",
    );
    gtk::style_context_add_provider_for_display(
        &display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
