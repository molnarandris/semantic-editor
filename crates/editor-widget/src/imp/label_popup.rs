//! The label pop-up: the pointer resting on what Typst numbers a block with
//! (an equation's "(3)", a theorem's "Lemma 3.", a heading's "2.1") shows
//! the block's label in a field. Enter sets it (references follow, see
//! `Editor::set_label`), Escape leaves it as it was; empty removes it.
//! It hides when the pointer leaves the number and the pop-up, unless the
//! field is being typed in.

use super::*;

/// How long the pointer rests on a number before the pop-up shows, and
/// how long after leaving it hides.
const SHOW_DELAY: Duration = Duration::from_millis(350);
const HIDE_DELAY: Duration = Duration::from_millis(300);

impl SemEditor {
    /// The labelable block whose number is at widget point `(x, y)`, and
    /// the number's rect in widget coordinates.
    pub(super) fn number_at(&self, x: f64, y: f64) -> Option<(NodeId, gdk::Rectangle)> {
        let ed = self.editor.borrow();
        if ed.read_only() {
            return None;
        }
        let zoom = self.zoom.get();
        let scroll = self.scroll();
        let tops = self.block_tops();
        let index = tops.iter().rposition(|&t| t <= y + scroll)?;
        let top = tops[index];
        let x0 = self.page_x(self.obj().width() as f64);
        let (bx, by) = ((x - x0) / zoom, (y + scroll - top) / zoom);
        let views = self.views.borrow();
        let view = views.get(index).filter(|v| v.broken.is_none())?;
        let layout = view.layout.as_ref()?;
        let doc = ed.doc();
        let top_block = doc.blocks.get(index)?;
        let slack = 1.0;
        layout.generated.iter().find_map(|(node, r)| {
            let inside = bx >= r.x - slack
                && bx <= r.x + r.w + slack
                && by >= r.y - slack
                && by <= r.y + r.h + slack;
            if !inside {
                return None;
            }
            let block = match node {
                // An element's number: its block's label, or the
                // environment's around it.
                Some(node) => {
                    let block = doc.block(*node)?;
                    if block.kind.labelable() {
                        block.id
                    } else {
                        doc.env_around(doc.place(block.id)?.parent?)?
                    }
                }
                // A package's text: a theorem's head, on its first line.
                None if top_block.kind.labelable() && r.y < HEAD_PT && r.x < HEAD_PT => {
                    top_block.id
                }
                None => return None,
            };
            let rect = gdk::Rectangle::new(
                (x0 + r.x * zoom).floor() as i32,
                (top + r.y * zoom - scroll).floor() as i32,
                (r.w * zoom).ceil() as i32,
                (r.h * zoom).ceil() as i32,
            );
            Some((block, rect))
        })
    }

    /// The pointer moved to `(x, y)` (none: it left the editor).
    pub(super) fn label_hover(&self, at: Option<(f64, f64)>) {
        let hit = at.and_then(|(x, y)| self.number_at(x, y));
        let shown = self.label_popup.get().is_some_and(|(p, _)| p.is_visible());
        if shown {
            match hit {
                Some((block, _)) if Some(block) == self.label_block.get() => {
                    self.cancel_label_timer()
                }
                _ => self.schedule_label_hide(),
            }
            return;
        }
        let Some((block, rect)) = hit else {
            self.cancel_label_timer();
            self.label_pending.set(None);
            return;
        };
        if self.label_pending.replace(Some(block)) == Some(block) {
            return; // Already on its way.
        }
        let weak = self.obj().downgrade();
        self.set_label_timer(SHOW_DELAY, move || {
            if let Some(obj) = weak.upgrade() {
                obj.imp().show_label_popup(block, rect);
            }
        });
    }

    fn show_label_popup(&self, block: NodeId, rect: gdk::Rectangle) {
        self.label_pending.set(None);
        let Some(label) = self
            .editor
            .borrow()
            .doc()
            .block(block)
            .map(|b| b.label.clone())
        else {
            return;
        };
        let (popup, entry) = self.label_popup();
        self.label_block.set(Some(block));
        entry.set_text(&label);
        entry.remove_css_class("error");
        popup.set_pointing_to(Some(&rect));
        popup.popup();
    }

    /// Hide it soon, unless its field is being typed in.
    fn schedule_label_hide(&self) {
        if self.label_editing() {
            return;
        }
        let weak = self.obj().downgrade();
        self.set_label_timer(HIDE_DELAY, move || {
            if let Some(obj) = weak.upgrade() {
                obj.imp().hide_label_popup();
            }
        });
    }

    pub(super) fn hide_label_popup(&self) {
        self.cancel_label_timer();
        self.label_pending.set(None);
        if let Some((popup, _)) = self.label_popup.get() {
            popup.popdown();
        }
    }

    /// On a scroll: the pop-up would point at the wrong place.
    pub(super) fn drop_label_popup(&self) {
        if !self.label_editing() {
            self.hide_label_popup();
        }
    }

    fn label_editing(&self) -> bool {
        self.label_popup
            .get()
            .is_some_and(|(p, e)| p.is_visible() && e.has_focus())
    }

    fn set_label_timer(&self, delay: Duration, f: impl FnOnce() + 'static) {
        self.cancel_label_timer();
        let weak = self.obj().downgrade();
        let id = glib::timeout_add_local_once(delay, move || {
            if let Some(obj) = weak.upgrade() {
                obj.imp().label_timer.take();
            }
            f();
        });
        *self.label_timer.borrow_mut() = Some(id);
    }

    fn cancel_label_timer(&self) {
        if let Some(id) = self.label_timer.take() {
            id.remove();
        }
    }

    /// Enter in the field: set the label, back to the text.
    fn commit_label(&self) {
        let (Some(block), Some((popup, entry))) = (self.label_block.get(), self.label_popup.get())
        else {
            return;
        };
        let text = entry.text();
        let current = self
            .editor
            .borrow()
            .doc()
            .block(block)
            .map(|b| b.label.clone());
        if current.as_deref() != Some(text.as_str()) {
            if !self.editor.borrow_mut().set_label(block, &text) {
                entry.add_css_class("error");
                return;
            }
            self.after_command(false);
        }
        popup.popdown();
        self.obj().grab_focus();
    }

    /// The pop-up and its field, made the first time.
    fn label_popup(&self) -> &(gtk::Popover, gtk::Entry) {
        self.label_popup.get_or_init(|| {
            let entry = gtk::Entry::builder()
                .placeholder_text("Add a label")
                .width_chars(16)
                .build();
            let popup = gtk::Popover::builder()
                .child(&entry)
                .autohide(false)
                .position(gtk::PositionType::Bottom)
                .build();
            popup.set_parent(&*self.obj());
            let weak = self.obj().downgrade();
            entry.connect_activate(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().commit_label();
                }
            });
            entry.connect_changed(|e| e.remove_css_class("error"));
            // Escape: as it was.
            let keys = gtk::EventControllerKey::new();
            let weak = self.obj().downgrade();
            keys.connect_key_pressed(move |_, key, _, _| {
                if key != gdk::Key::Escape {
                    return glib::Propagation::Proceed;
                }
                if let Some(obj) = weak.upgrade() {
                    obj.imp().hide_label_popup();
                    obj.grab_focus();
                }
                glib::Propagation::Stop
            });
            entry.add_controller(keys);
            // The pointer on the pop-up keeps it; leaving it hides it.
            let motion = gtk::EventControllerMotion::new();
            let weak = self.obj().downgrade();
            motion.connect_enter(move |_, _, _| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().cancel_label_timer();
                }
            });
            let weak = self.obj().downgrade();
            motion.connect_leave(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().schedule_label_hide();
                }
            });
            popup.add_controller(motion);
            // The field losing the focus (a click elsewhere): hide it.
            let focus = gtk::EventControllerFocus::new();
            let weak = self.obj().downgrade();
            focus.connect_leave(move |_| {
                if let Some(obj) = weak.upgrade() {
                    let weak = obj.downgrade();
                    obj.imp().set_label_timer(HIDE_DELAY, move || {
                        if let Some(obj) = weak.upgrade() {
                            obj.imp().hide_label_popup();
                        }
                    });
                }
            });
            entry.add_controller(focus);
            (popup, entry)
        })
    }
}

/// A package's or the header's text counts as a block's head (a theorem's
/// "Lemma 3.") when it starts this close to the block's top left corner, in
/// pt: on its first line, at its start (ctheorems' inset is 1.2em).
const HEAD_PT: f64 = 20.0;
