//! The code pop-up: the caret right beside a code piece in text
//! (`#h(2em)`, `#sym.dagger`, which the caret steps over) shows its source
//! in a field above the caret. Typing goes on in the editor; a click in
//! the field edits the source, Enter sets it, Escape leaves it as it was.
//! The caret moving away, a scroll or leaving the editor hides it.

use super::*;

impl SemEditor {
    /// After a command or a move: show the pop-up for the piece beside
    /// the caret, or hide it.
    pub(super) fn update_code_popup(&self) {
        if self.code_editing() {
            return;
        }
        let beside = {
            let ed = self.editor.borrow();
            ed.code_beside().map(|(id, src)| (id, src.to_owned()))
        };
        let Some((id, src)) = beside.filter(|_| self.obj().has_focus()) else {
            self.hide_code_popup();
            return;
        };
        let Some(rect) = self.caret_rect() else {
            self.hide_code_popup();
            return;
        };
        let (popup, entry) = self.code_popup();
        self.code_node.set(Some(id));
        entry.set_text(&format!("#{src}"));
        entry.remove_css_class("error");
        popup.set_pointing_to(Some(&gdk::Rectangle::new(
            rect.x() as i32,
            rect.y() as i32,
            rect.width().ceil() as i32,
            rect.height().ceil() as i32,
        )));
        if !popup.is_visible() {
            popup.popup();
            // The editor keeps the focus: typing goes on in the text.
            if !self.obj().has_focus() {
                self.obj().grab_focus();
            }
        }
    }

    pub(super) fn hide_code_popup(&self) {
        if let Some((popup, _)) = self.code_popup.get() {
            popup.popdown();
        }
    }

    /// On a scroll, or the editor losing the focus: hide it, unless its
    /// field is being typed in.
    pub(super) fn drop_code_popup(&self) {
        if !self.code_editing() {
            self.hide_code_popup();
        }
    }

    fn code_editing(&self) -> bool {
        self.code_popup
            .get()
            .is_some_and(|(p, e)| p.is_visible() && e.has_focus())
    }

    /// Enter in the field: set the source, back to the text.
    fn commit_code(&self) {
        let (Some(id), Some((_, entry))) = (self.code_node.get(), self.code_popup.get()) else {
            return;
        };
        let text = entry.text();
        if !self.editor.borrow_mut().set_code(id, &text) {
            entry.add_css_class("error");
            return;
        }
        self.obj().grab_focus();
        self.after_command(false);
    }

    /// The pop-up and its field, made the first time.
    fn code_popup(&self) -> &(gtk::Popover, gtk::Entry) {
        self.code_popup.get_or_init(|| {
            let entry = gtk::Entry::builder().width_chars(14).build();
            let popup = gtk::Popover::builder()
                .child(&entry)
                .autohide(false)
                .position(gtk::PositionType::Top)
                .build();
            popup.set_parent(&*self.obj());
            let weak = self.obj().downgrade();
            entry.connect_activate(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().commit_code();
                }
            });
            entry.connect_changed(|e| e.remove_css_class("error"));
            // Escape: as it was, back to the text.
            let keys = gtk::EventControllerKey::new();
            let weak = self.obj().downgrade();
            keys.connect_key_pressed(move |_, key, _, _| {
                if key != gdk::Key::Escape {
                    return glib::Propagation::Proceed;
                }
                if let Some(obj) = weak.upgrade() {
                    obj.grab_focus();
                    obj.imp().update_code_popup();
                }
                glib::Propagation::Stop
            });
            entry.add_controller(keys);
            // The field losing the focus to something else than the
            // editor: hide it.
            let focus = gtk::EventControllerFocus::new();
            let weak = self.obj().downgrade();
            focus.connect_leave(move |_| {
                let weak = weak.clone();
                glib::idle_add_local_once(move || {
                    if let Some(obj) = weak.upgrade()
                        && !obj.has_focus()
                    {
                        obj.imp().drop_code_popup();
                    }
                });
            });
            entry.add_controller(focus);
            (popup, entry)
        })
    }
}
