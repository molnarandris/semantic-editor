//! The variants pop-up: Tab on a symbol with variants (`⋅ × ∗ ⋆ ∘ ⊗`)
//! shows them under it, the current one raised. A click puts one in; more
//! Tabs step through them, the pop-up following. It never takes the focus;
//! a move elsewhere, other typing, a scroll or leaving the editor hides it.

use super::*;

impl SemEditor {
    /// After a command or a move: Tab on a symbol (see `var_tabbed`) shows
    /// the pop-up; a symbol changed in place (more Tabs, a click) updates
    /// the one shown; anything else hides it.
    pub(super) fn update_variant_popup(&self) {
        let (key, variants) = {
            let ed = self.editor.borrow();
            let variants = ed.variants().filter(|_| !ed.read_only());
            (variants.as_ref().map(|_| ed.caret().clone()), variants)
        };
        let Some((group, index)) = variants else {
            self.hide_variant_popup();
            *self.var_key.borrow_mut() = None;
            return;
        };
        if self.var_tabbed.take() {
            *self.var_key.borrow_mut() = key;
            self.show_variant_popup();
            return;
        }
        let shown = self.var_popup.get().is_some_and(|(p, _)| p.is_visible());
        if shown && *self.var_key.borrow() == key {
            self.fill_variant_popup(&group, index);
            return;
        }
        self.drop_variant_popup();
    }

    pub(super) fn hide_variant_popup(&self) {
        if let Some((popup, _)) = self.var_popup.get() {
            popup.popdown();
        }
    }

    /// Hide it until the caret next moves (a scroll: it would point at
    /// the wrong place).
    pub(super) fn drop_variant_popup(&self) {
        self.hide_variant_popup();
        *self.var_key.borrow_mut() = None;
    }

    /// Show the pop-up under the caret, if the editor has the focus.
    fn show_variant_popup(&self) {
        if !self.obj().has_focus() {
            return;
        }
        let Some((group, index)) = self.editor.borrow().variants() else {
            return;
        };
        let Some(rect) = self.caret_rect() else {
            return;
        };
        self.fill_variant_popup(&group, index);
        let (popup, _) = self.variant_popup();
        popup.set_pointing_to(Some(&gdk::Rectangle::new(
            rect.x() as i32,
            rect.y() as i32,
            rect.width().ceil() as i32,
            rect.height().ceil() as i32,
        )));
        popup.popup();
    }

    /// The pop-up and its row of buttons, made the first time.
    fn variant_popup(&self) -> &(gtk::Popover, gtk::Box) {
        self.var_popup.get_or_init(|| {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
            let popup = gtk::Popover::builder()
                .child(&row)
                .autohide(false)
                .can_focus(false)
                .position(gtk::PositionType::Bottom)
                .build();
            popup.set_parent(&*self.obj());
            (popup, row)
        })
    }

    /// A button per variant, the current one raised.
    fn fill_variant_popup(&self, group: &[&str], index: usize) {
        let (_, row) = self.variant_popup();
        while let Some(child) = row.first_child() {
            row.remove(&child);
        }
        for (i, sym) in group.iter().enumerate() {
            let label = gtk::Label::new(None);
            label.set_markup(&format!(
                "<span size=\"x-large\">{}</span>",
                glib::markup_escape_text(sym)
            ));
            let button = gtk::Button::builder()
                .child(&label)
                .can_focus(false)
                .focus_on_click(false)
                .build();
            if i != index {
                button.add_css_class("flat");
            }
            let weak = self.obj().downgrade();
            button.connect_clicked(move |_| {
                if let Some(obj) = weak.upgrade() {
                    let imp = obj.imp();
                    let changed = imp.editor.borrow_mut().set_variant(i);
                    if changed {
                        imp.after_command(false);
                    }
                }
            });
            row.append(&button);
        }
    }
}
