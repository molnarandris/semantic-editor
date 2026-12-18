//! The space between blocks: measured from Typst per header (on another
//! thread, `gio::spawn_blocking`: a tenth of a second), shared by all editors.

use typst_bridge::BridgeWorld;
use typst_bridge::spacing::{SpaceKind, Spacing};

use super::*;

/// What a measurement depends on: the header and the environments used.
type Key = (String, Vec<String>);

thread_local! {
    /// Measurements by key; `None` while one is running.
    static SPACINGS: RefCell<HashMap<Key, Option<Rc<Spacing>>>> = RefCell::default();
}

/// The spacing for `header` and the environments `envs`, if measured; else
/// starts measuring it, and every editor refreshes its gaps when done.
fn spacing_for(header: &str, envs: Vec<String>, files: &model::Files) -> Option<Rc<Spacing>> {
    let key = (header.to_string(), envs);
    if let Some(known) = SPACINGS.with_borrow(|s| s.get(&key).cloned()) {
        return known;
    }
    SPACINGS.with_borrow_mut(|s| s.insert(key.clone(), None));
    let files = files.clone();
    let (header, envs) = key.clone();
    let measured = gtk::gio::spawn_blocking(move || {
        let mut kinds = vec![
            SpaceKind::Paragraph,
            SpaceKind::Heading(1),
            SpaceKind::Heading(2),
            SpaceKind::Heading(3),
            SpaceKind::Math,
            SpaceKind::Item,
            SpaceKind::Other,
        ];
        kinds.extend(envs.into_iter().map(SpaceKind::Env));
        let mut world = BridgeWorld::new();
        world.set_files(files);
        Spacing::measure(&mut world, &header, &kinds)
    });
    glib::spawn_future_local(async move {
        let Ok(spacing) = measured.await else {
            return;
        };
        SPACINGS.with_borrow_mut(|s| s.insert(key, Some(Rc::new(spacing))));
        let editors: Vec<_> =
            EDITORS.with_borrow(|e| e.values().filter_map(|w| w.upgrade()).collect());
        for editor in editors {
            editor.imp().refresh_gaps();
        }
    });
    None
}

impl SemEditor {
    /// Set the space below each block from the measured spacing (kept as
    /// it is while a measurement runs).
    pub(super) fn refresh_gaps(&self) {
        let ed = self.editor.borrow();
        let doc = ed.doc();
        let kinds: Vec<SpaceKind> = doc.blocks.iter().map(SpaceKind::of).collect();
        let mut envs: Vec<String> = kinds
            .iter()
            .filter_map(|k| match k {
                SpaceKind::Env(name) => Some(name.clone()),
                _ => None,
            })
            .collect();
        envs.sort();
        envs.dedup();
        let Some(spacing) = spacing_for(&doc.header, envs, &doc.files) else {
            return;
        };
        let mut views = self.views.borrow_mut();
        if views.len() != kinds.len() {
            return;
        }
        let mut changed = false;
        for (i, view) in views.iter_mut().enumerate() {
            let gap = kinds
                .get(i + 1)
                .map_or(0.0, |next| spacing.gap(&kinds[i], next));
            changed |= view.gap != gap;
            view.gap = gap;
        }
        drop((ed, views));
        if changed {
            self.obj().queue_resize();
            self.obj().queue_draw();
        }
    }
}
