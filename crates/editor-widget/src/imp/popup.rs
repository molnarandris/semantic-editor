//! The completion list in a pop-up below the caret: each label (or name)
//! with what it is, the chosen one selected. A real pop-up, so that it is
//! not cut to the widget (a remark's card is only as tall as its text).
//! It never takes the focus: the keys stay with the editor. A reference by
//! number (`@Eq. 15`) gets no list: once the number names one block, the
//! pop-up shows that block as in the paper, after a pause, so a quick pick
//! is not distracted by it.

use super::*;

/// Rows shown at a time; the chosen one is kept among them.
const SHOWN_ROWS: usize = 8;

/// How long a block stays chosen before its preview shows.
const PREVIEW_PAUSE: Duration = Duration::from_millis(700);

impl SemEditor {
    /// Make the pop-up (once, at construction).
    pub(super) fn setup_popup(&self) {
        let obj = self.obj();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .activate_on_single_click(true)
            .build();
        let weak = obj.downgrade();
        list.connect_row_activated(move |_, row| {
            if let Some(obj) = weak.upgrade() {
                obj.imp().choose_completion(&row.widget_name());
            }
        });
        let preview = gtk::Picture::builder()
            .visible(false)
            .content_fit(gtk::ContentFit::Fill)
            .margin_top(6)
            .build();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&list);
        column.append(&preview);
        let popup = gtk::Popover::builder()
            .child(&column)
            .autohide(false)
            .has_arrow(false)
            .can_focus(false)
            .position(gtk::PositionType::Bottom)
            .halign(gtk::Align::Start)
            .build();
        popup.set_parent(&*obj);
        let _ = self.popup.set((popup, list, preview));
    }

    /// Show the completions for what is typed at the caret, or hide the
    /// pop-up if there are none (or the editor is not focused).
    pub(super) fn update_completions(&self) {
        let Some((popup, list, _)) = self.popup.get() else {
            return;
        };
        let completions = self.completions();
        let caret = self
            .caret_rect()
            .filter(|_| self.obj().has_focus() && !completions.is_empty());
        let Some(caret) = caret else {
            self.preview_later(None);
            popup.popdown();
            return;
        };
        popup.set_pointing_to(Some(&gdk::Rectangle::new(
            caret.x() as i32,
            caret.y() as i32,
            caret.width().ceil() as i32,
            caret.height().ceil() as i32,
        )));
        // By number: no list, only the block's preview after the pause.
        if let Some(block) = completions
            .first()
            .filter(|c| jobs::number_label_block(&c.key).is_some())
        {
            list.set_visible(false);
            let shown = *self.preview_key.borrow() == Some(block.key.clone());
            self.preview_later(Some(block.key.clone()));
            if !shown {
                popup.popdown();
            }
            return;
        }
        list.set_visible(true);
        self.preview_later(None);
        list.remove_all();
        let chosen = self.completion.get().min(completions.len() - 1);
        let shown = completions.len().min(SHOWN_ROWS);
        let first = chosen.saturating_sub(shown - 1);
        let labels = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        for completion in completions.iter().skip(first).take(shown) {
            let name = gtk::Label::builder()
                .label(&completion.shown)
                .xalign(0.0)
                .build();
            labels.add_widget(&name);
            let what = gtk::Label::builder()
                .label(&completion.desc)
                .xalign(0.0)
                .css_classes(["dim-label"])
                .build();
            let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 18);
            row_box.append(&name);
            row_box.append(&what);
            let row = gtk::ListBoxRow::builder()
                .child(&row_box)
                .name(&completion.key)
                .can_focus(false)
                .build();
            list.append(&row);
        }
        list.select_row(list.row_at_index((chosen - first) as i32).as_ref());
        popup.popup();
    }

    /// Preview the completion with `key` (a block by number) after
    /// [`PREVIEW_PAUSE`], unless it is already previewed or waiting; `None`:
    /// no preview.
    fn preview_later(&self, key: Option<String>) {
        if *self.preview_key.borrow() == key {
            return;
        }
        if let Some(id) = self.preview_timer.take() {
            id.remove();
        }
        if let Some((_, _, preview)) = self.popup.get() {
            preview.set_visible(false);
        }
        *self.preview_key.borrow_mut() = key.clone();
        if key.is_none() {
            return;
        }
        let weak = self.obj().downgrade();
        let id = glib::timeout_add_local_once(PREVIEW_PAUSE, move || {
            if let Some(obj) = weak.upgrade() {
                let imp = obj.imp();
                imp.preview_timer.take();
                imp.show_preview();
            }
        });
        *self.preview_timer.borrow_mut() = Some(id);
    }

    /// Show the block the preview is for, at the paper's size.
    fn show_preview(&self) {
        let Some((popup, _, preview)) = self.popup.get() else {
            return;
        };
        let block = self
            .preview_key
            .borrow()
            .as_deref()
            .and_then(jobs::number_label_block);
        let Some((texture, _)) = block.and_then(|id| self.block_preview(id)) else {
            return;
        };
        let scale = self.obj().scale_factor().max(1);
        preview.set_size_request(texture.width() / scale, texture.height() / scale);
        preview.set_paintable(Some(&texture));
        preview.set_visible(true);
        popup.popup();
    }
}
