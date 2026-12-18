//! Compile scheduling: block jobs, the preview, outline entries and
//! snippets, and what to do with their results.

use super::*;

impl SemEditor {
    /// Which top-level block is being typed in: the caret's, once it has
    /// changed while the caret was in it, until the caret leaves it. (Not
    /// on merely entering it, so reading with the caret reflows nothing.)
    pub(super) fn track_editing(&self, ed: &Editor) {
        let doc = ed.doc();
        let top = doc.top_index(ed.caret().block).map(|i| &doc.blocks[i]);
        let mut last = self.caret_block.borrow_mut();
        let edited = matches!((top, last.as_ref()), (Some(b), Some(l)) if b.id == l.id && b != l);
        let editing = match top {
            Some(b) if edited || self.editing.get() == Some(b.id) => Some(b.id),
            _ => None,
        };
        self.editing.set(editing);
        *last = top.cloned();
    }

    /// Submit compile jobs for blocks whose source changed, or for all
    /// blocks if `force` (render settings changed).
    pub(super) fn submit_blocks(&self, force: bool) {
        if self.page_width_pt.get() <= 0.0 {
            return; // Not allocated yet; size_allocate will submit.
        }
        let ed = self.editor.borrow();
        self.track_editing(&ed);
        let mut views = self.views.borrow_mut();
        if force {
            // Forget what was submitted: every block is stale, also those
            // that wait for the counter chain and are submitted later.
            for view in views.iter_mut() {
                view.snippet.clear();
            }
        }
        let definitions: Arc<str> = jobs::definitions(ed.doc()).into();
        // Pieces edited since they failed are tried again, and all of them
        // when the definitions changed (the header defines what they call).
        let (failed, failed_blocks): (Vec<NodeId>, Vec<NodeId>) = {
            let mut failed = self.failed.borrow_mut();
            failed.retain(|&id, f| {
                *f.definitions == *definitions
                    && jobs::failing_source(ed.doc(), id).as_ref() == Some(&f.source)
            });
            failed.iter().map(|(&id, f)| (id, f.block)).unzip()
        };
        // The code piece and the `attach` calls the caret is in.
        let mut open = ed.open_calls();
        open.extend(ed.open_code());
        // Blocks prepared again: those edits changed (see
        // `jobs::refresh_prepared`).
        let caret_block = (!open.is_empty())
            .then(|| ed.doc().top_index(ed.caret().block))
            .flatten();
        let sources = jobs::Sources {
            open: &open,
            failed: &failed,
            outside: &[],
        };
        jobs::refresh_prepared(
            &ed,
            views.iter_mut().map(|v| &mut v.prepared),
            |index, id| caret_block == Some(index) || failed_blocks.contains(&id),
            &sources,
        );
        let jobs = {
            let submitted: Vec<_> = views
                .iter()
                .map(|v| jobs::Submitted {
                    around: &v.around,
                    snippet: &v.snippet,
                    map: &v.map,
                    end: v.end.as_ref(),
                    guess: v.guess.as_ref(),
                    start: v.start.as_ref(),
                    targets: &v.targets,
                })
                .collect();
            // Unlabelled numbered blocks report their numbers too (for
            // references by number).
            let prepared: Vec<&jobs::Prepared> = views
                .iter()
                .filter_map(|v| v.prepared.as_ref().map(|(_, _, p)| p))
                .collect();
            jobs::stale_blocks_prepared(
                &ed.doc().blocks,
                &prepared,
                &ed.doc().header,
                &ed.doc().files,
                self.show_code.get(),
                &submitted,
                self.editing.get(),
                &self.outside.borrow(),
            )
        };
        for job in jobs {
            let (block, view) = (&ed.doc().blocks[job.index], &mut views[job.index]);
            let generation = self.generation.get() + 1;
            self.generation.set(generation);
            view.around = job.around.clone();
            view.snippet = job.snippet.clone();
            view.map = job.map.clone();
            view.start = job.start;
            if let Some(end) = view.end.take() {
                view.guess = Some(end);
            }
            view.submitted = generation;
            view.definitions = definitions.clone();
            // The block changed; its stops follow the new tree right away
            // (against the old layout until the new one arrives).
            view.stops = OnceCell::new();
            self.submit(CompileJob {
                block: block.id,
                generation,
                around: job.around,
                snippet: job.snippet,
                map: job.map,
                width_pt: self.page_width_pt.get(),
                pixel_per_pt: self.pixel_per_pt.get(),
                persist: job.persist,
                transient: false,
            });
        }
        drop((ed, views));
        self.refresh_gaps();
        self.submit_preview();
    }

    /// The labels references elsewhere may point to (from a remark's text),
    /// in document order, with their numbers as last rendered.
    pub(crate) fn outside_labels(&self) -> Vec<jobs::Outside> {
        let ed = self.editor.borrow();
        let views = self.views.borrow();
        let submitted: Vec<_> = views
            .iter()
            .map(|v| jobs::Submitted {
                around: &v.around,
                snippet: &v.snippet,
                map: &v.map,
                end: v.end.as_ref(),
                guess: v.guess.as_ref(),
                start: v.start.as_ref(),
                targets: &v.targets,
            })
            .collect();
        let kinds: HashMap<&str, String> = ed
            .doc()
            .labels()
            .into_iter()
            .map(|(label, block)| (label, label_kind(&block.kind).to_string()))
            .collect();
        let kind = |label: &str| match jobs::number_label_block(label) {
            Some(id) => ed.doc().block(id).map(|b| label_kind(&b.kind).to_string()),
            None => kinds.get(label).cloned(),
        };
        // Unlabelled numbered blocks too, by their hidden labels: Claude
        // refers to them so in an answer.
        let fresh;
        let prepared: Vec<&jobs::Prepared> = match views.iter().all(|v| v.prepared.is_some()) {
            true => views
                .iter()
                .filter_map(|v| v.prepared.as_ref().map(|(_, _, p)| p))
                .collect(),
            false => {
                fresh = jobs::prepare_all(&ed.doc().blocks, true, &jobs::Sources::default());
                fresh.iter().collect()
            }
        };
        jobs::resolvable(&prepared, &submitted)
            .into_iter()
            .map(|(label, element, target)| jobs::Outside {
                kind: kind(&label).unwrap_or_default(),
                label,
                element,
                target,
            })
            .collect()
    }

    /// Let references point to `outside` labels (the paper's, in a
    /// remark's text); those to them render again when they change.
    pub(crate) fn set_outside(&self, outside: Vec<jobs::Outside>) {
        if *self.outside.borrow() == outside {
            return;
        }
        // `@Eq. 55` typed here refers to the paper's equation 55.
        let numbers = outside
            .iter()
            .filter(|o| !o.target.value.is_empty())
            .map(|o| (o.label.clone(), o.kind.clone(), o.target.number()))
            .collect();
        self.editor.borrow_mut().set_outside_numbers(numbers);
        *self.outside.borrow_mut() = outside;
        self.submit_blocks(false);
    }

    /// Render `target` for a preview at `pixel_per_pt` (device pixels per
    /// point), kept up to date with its source; `None` stops it.
    pub(crate) fn set_preview(&self, target: Option<(PreviewTarget, f64)>) {
        {
            let mut preview = self.preview.borrow_mut();
            match target {
                None => *preview = Preview::default(),
                Some((target, ppp)) => {
                    if preview.target != Some(target) {
                        *preview = Preview::default();
                        preview.target = Some(target);
                    }
                    preview.pixel_per_pt = ppp.clamp(0.25, MAX_PREVIEW_PPP);
                }
            }
        }
        self.submit_preview();
    }

    pub(crate) fn preview_texture(&self) -> Option<(gdk::Texture, f64)> {
        self.preview.borrow().texture.clone()
    }

    pub(crate) fn preview_error(&self) -> Option<String> {
        self.preview.borrow().error.clone()
    }

    /// Submit the preview job if its source, size or scale changed. A block
    /// is previewed as it was last submitted for the page; the header with
    /// a specimen of text.
    fn submit_preview(&self) {
        let width = self.page_width_pt.get();
        let mut preview = self.preview.borrow_mut();
        let Some(target) = preview.target else { return };
        let (around, snippet, map) = match target {
            PreviewTarget::Block(id) => {
                let ed = self.editor.borrow();
                let doc = ed.doc();
                let Some(top) = doc.top_block(id) else {
                    return;
                };
                let views = self.views.borrow();
                let Some(view) = views.iter().find(|v| v.id == top) else {
                    return;
                };
                if top == id {
                    (view.around.clone(), view.snippet.clone(), view.map.clone())
                } else {
                    // A block nested in an environment or list item, or a
                    // diagram in a formula: only it, with the definitions
                    // in force where it is.
                    let snippet = match doc.block(id) {
                        Some(block) => serialize_block(block).0,
                        None => match doc.find_node(id) {
                            Some((row, k)) => serialize_math_node(&row.nodes[k]),
                            None => return,
                        },
                    };
                    let around = Around {
                        header: view.around.header.clone(),
                        files: view.around.files.clone(),
                        ..Around::default()
                    };
                    (around, snippet, SpanMap::default())
                }
            }
            PreviewTarget::Header => {
                let around = Around {
                    header: self.editor.borrow().doc().header.as_str().into(),
                    ..Around::default()
                };
                (around, HEADER_SPECIMEN.to_string(), SpanMap::default())
            }
        };
        if width <= 0.0 || snippet.is_empty() {
            return;
        }
        let key = (around.clone(), snippet.clone(), width, preview.pixel_per_pt);
        if preview.submitted.as_ref() == Some(&key) {
            return;
        }
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        preview.generation = generation;
        preview.submitted = Some(key);
        self.submit(CompileJob {
            block: PREVIEW_ID,
            generation,
            around,
            snippet,
            map,
            width_pt: width,
            pixel_per_pt: preview.pixel_per_pt,
            persist: false,
            transient: true,
        });
    }

    /// Render heading `id` as an outline entry: its last job (header,
    /// counters before it, its snippet) with `outline_entry_rule`, in the
    /// widget's text colour.
    fn submit_outline_entry(&self, id: NodeId) {
        let (around, snippet) = {
            let views = self.views.borrow();
            let Some(view) = views.iter().find(|v| v.id == id) else {
                return;
            };
            (view.around.clone(), view.snippet.clone())
        };
        let c = self.obj().color();
        let hex = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let color = format!(
            "rgb(\"#{:02x}{:02x}{:02x}\")",
            hex(c.red()),
            hex(c.green()),
            hex(c.blue())
        );
        let mut around = around;
        around.prefix.push_str(&outline_entry_rule(&color));
        let ppp = OUTLINE_PX_PER_PT * self.obj().scale_factor() as f64;
        let key = (around.clone(), snippet.clone(), ppp);
        let generation = {
            let mut outline = self.outline.borrow_mut();
            let entry = outline.entry(id).or_default();
            if entry.submitted.as_ref() == Some(&key) {
                return;
            }
            let generation = self.generation.get() + 1;
            self.generation.set(generation);
            entry.generation = generation;
            entry.submitted = Some(key);
            generation
        };
        self.submit(CompileJob {
            block: NodeId(id.0 | OUTLINE_BIT),
            generation,
            around,
            snippet,
            map: SpanMap::default(),
            width_pt: OUTLINE_WIDTH_PT,
            pixel_per_pt: ppp,
            persist: false,
            transient: false,
        });
    }

    fn on_outline_result(&self, result: CompileResult) {
        let id = NodeId(result.block.0 & !OUTLINE_BIT);
        {
            let mut outline = self.outline.borrow_mut();
            let Some(entry) = outline.get_mut(&id) else {
                return;
            };
            let Ok(rendered) = result.outcome else {
                return; // The last good render stays.
            };
            if result.generation != entry.generation {
                return;
            }
            // The page's content box (entries align, all lines the same
            // height), widened to the ink, to the ink's right end.
            let raster = rendered.raster;
            let pad = (BLOCK_PAD_PT * rendered.pixel_per_pt) as u32;
            let Some((x, y, w, h)) = raster.ink_bounds() else {
                return;
            };
            let (left, top) = (pad.min(x), pad.min(y));
            let bottom = (raster.height.saturating_sub(pad)).max(y + h);
            let cropped = raster.crop((left, top, x + w - left, bottom - top));
            let scale = rendered.pixel_per_pt / OUTLINE_PX_PER_PT;
            entry.texture = Some((texture(Arc::new(cropped)), scale));
        }
        self.obj().emit_by_name::<()>("outline-rendered", &[&id.0]);
    }

    /// The error box of a block that failed as a whole arrived.
    fn on_broken_result(&self, result: CompileResult) {
        let id = NodeId(result.block.0 & !BROKEN_BIT);
        let anchor = self.scroll_anchor();
        {
            let mut views = self.views.borrow_mut();
            let Some(view) = views.iter_mut().find(|v| v.id == id) else {
                return;
            };
            let Ok(rendered) = result.outcome else {
                return;
            };
            if view.broken != Some(result.generation) {
                return; // Rendered since, or failed again.
            }
            view.texture = Some(texture(rendered.raster));
            view.texture_ppp = rendered.pixel_per_pt;
            view.layout = Some(rendered.layout);
            view.stops = OnceCell::new();
            view.parts.get_mut().clear();
        }
        self.keep_in_place(anchor);
        let obj = self.obj();
        obj.queue_resize();
        obj.queue_draw();
    }

    /// The outline entry of heading `id` (see `submit_outline_entry`) and
    /// its device pixels per logical pixel, once rendered.
    pub(crate) fn outline_entry(&self, id: NodeId) -> Option<(gdk::Texture, f64)> {
        self.outline.borrow().get(&id)?.texture.clone()
    }

    /// The header snippets are rendered with: the paper's, with the code
    /// blocks' definitions. From the document, not the blocks' renders: a
    /// saved chat is shown right after opening, before any block is
    /// submitted (its answers then lacked `lemma` and the like).
    pub(crate) fn snippet_header(&self) -> Arc<str> {
        jobs::full_header(self.editor.borrow().doc()).into()
    }

    /// Render Typst `markup` (not part of the document) `width_pt` wide,
    /// with the definitions of the whole document in force, in colour `c`
    /// at 11pt; `done` gets the texture cropped to the ink, or the errors.
    pub(crate) fn render_snippet(
        &self,
        markup: &str,
        width_pt: f64,
        c: gdk::RGBA,
        done: SnippetDone,
    ) {
        let header = self.snippet_header();
        let files = self.editor.borrow().doc().files.clone();
        let hex = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let color = format!(
            "rgb(\"#{:02x}{:02x}{:02x}\")",
            hex(c.red()),
            hex(c.green()),
            hex(c.blue())
        );
        let prefix = snippet_rule(&color);
        let n = self.next_snippet.get() + 1;
        self.next_snippet.set(n);
        let id = n | SNIPPET_BIT;
        self.snippets.borrow_mut().insert(id, done);
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.submit(CompileJob {
            block: NodeId(id),
            generation,
            around: Around {
                header,
                prefix,
                files,
                ..Around::default()
            },
            snippet: markup.to_string(),
            map: SpanMap::default(),
            width_pt,
            pixel_per_pt: SNIPPET_PX_PER_PT * self.obj().scale_factor() as f64,
            persist: false,
            transient: true,
        });
    }

    fn on_snippet_result(&self, result: CompileResult) {
        let Some(done) = self.snippets.borrow_mut().remove(&result.block.0) else {
            return;
        };
        done(
            result
                .outcome
                .map_err(|e| e.join("\n"))
                .and_then(|rendered| {
                    let raster = rendered.raster;
                    let bounds = raster.ink_bounds().ok_or("nothing to show")?;
                    let scale = rendered.pixel_per_pt / SNIPPET_PX_PER_PT;
                    Ok((texture(Arc::new(raster.crop(bounds))), scale))
                }),
        );
    }

    fn on_preview_result(&self, result: CompileResult) {
        {
            let mut preview = self.preview.borrow_mut();
            if preview.target.is_none() || result.generation < preview.shown {
                return;
            }
            preview.shown = result.generation;
            let rendered = match result.outcome {
                Ok(rendered) => rendered,
                Err(errors) => {
                    preview.error = Some(errors.join("\n"));
                    drop(preview);
                    self.obj().emit_by_name::<()>("preview-rendered", &[]);
                    return;
                }
            };
            preview.error = None;
            let raster = match rendered.raster.ink_bounds() {
                Some(bounds) => Arc::new(rendered.raster.crop(bounds)),
                None => rendered.raster,
            };
            preview.texture = Some((texture(raster), rendered.pixel_per_pt));
        }
        self.obj().emit_by_name::<()>("preview-rendered", &[]);
    }

    pub(super) fn on_result(&self, result: CompileResult) {
        if result.block == PREVIEW_ID {
            self.on_preview_result(result);
            return;
        }
        if result.block.0 & SNIPPET_BIT != 0 {
            self.on_snippet_result(result);
            return;
        }
        if result.block.0 & OUTLINE_BIT != 0 {
            self.on_outline_result(result);
            return;
        }
        if result.block.0 & BROKEN_BIT != 0 {
            self.on_broken_result(result);
            return;
        }
        let heading = matches!(
            self.editor
                .borrow()
                .doc()
                .block(result.block)
                .map(|b| &b.kind),
            Some(Block::Heading { .. })
        );
        let anchor = self.scroll_anchor();
        // `fresh`: a picture of the block's latest text (not of a job
        // overtaken by an edit, not a failure).
        let (chained, retargeted, fresh) = {
            let mut views = self.views.borrow_mut();
            let Some(view) = views.iter_mut().find(|v| v.id == result.block) else {
                return;
            };
            if result.generation < view.shown {
                return; // Older than what is on screen.
            }
            view.shown = result.generation;
            view.stops = OnceCell::new();
            view.parts.get_mut().clear();
            let latest = result.generation == view.submitted;
            let mut retargeted = false;
            let mut blamed = false;
            let fresh = latest && result.outcome.is_ok();
            let end = match result.outcome {
                Ok(rendered) => {
                    view.texture = Some(texture(rendered.raster));
                    view.texture_ppp = rendered.pixel_per_pt;
                    view.layout = Some(rendered.layout);
                    view.error = None;
                    view.broken = None;
                    // New label targets: references to them render again.
                    if latest && view.targets != rendered.targets {
                        view.targets = rendered.targets;
                        retargeted = true;
                    }
                    rendered.end_state
                }
                Err(errors) => {
                    if latest {
                        blamed = self.blame(view, &errors, &result.error_at);
                    }
                    let message = errors.join("\n");
                    // Nothing in it to show as source: the block as a whole
                    // shows as its error.
                    if latest && !blamed {
                        let generation = self.generation.get() + 1;
                        self.generation.set(generation);
                        // The old picture stays until the error box comes
                        // (`on_broken_result`): the block does not collapse
                        // to a line, moving everything below it.
                        view.broken = Some(generation);
                        self.submit(CompileJob {
                            block: NodeId(view.id.0 | BROKEN_BIT),
                            generation,
                            around: Around::default(),
                            snippet: jobs::error_box(&message),
                            map: SpanMap::default(),
                            width_pt: self.page_width_pt.get(),
                            pixel_per_pt: self.pixel_per_pt.get(),
                            persist: false,
                            transient: false,
                        });
                    }
                    view.error = Some(message);
                    None
                }
            };
            // The counters this block ends with; a failed block passes its
            // start on unchanged.
            let current = latest && view.start.is_some();
            if current {
                view.end = end.or_else(|| view.start.clone());
                view.guess.clone_from(&view.end);
            }
            (current || retargeted || blamed, retargeted, fresh)
        };
        self.keep_in_place(anchor);
        if retargeted {
            // For references by number (`@Eq. 26`).
            let numbers = self.block_numbers(&self.editor.borrow());
            self.editor.borrow_mut().set_block_numbers(numbers);
        }
        if heading {
            self.submit_outline_entry(result.block);
        }
        if chained {
            // The next counter-sensitive block can go now; a block with a
            // failed piece goes again, the piece showing its source. Once
            // for all results that came in together: the search builds
            // every block's source (7 ms a result in a 446-block paper).
            self.submit_after_results();
        }
        let obj = self.obj();
        obj.queue_resize();
        obj.queue_draw();
        obj.emit_by_name::<()>("block-rendered", &[]);
        let caret_view = {
            let ed = self.editor.borrow();
            let doc = ed.doc();
            doc.top_index(ed.caret().block).map(|i| doc.blocks[i].id)
        };
        if caret_view == Some(result.block) {
            // The caret was revealed at its guessed place when it moved;
            // the picture of the block's latest text corrects that, and
            // ends the request (older pictures leave it). A failed block
            // has no caret positions to show (they are all at its top): no
            // scrolling to them.
            let broken = self.broken_caret_block().is_some();
            if (fresh || broken) && self.reveal.take() && !broken {
                self.reveal_caret();
            }
            self.update_im_location();
            self.update_completions();
        }
    }

    fn submit_after_results(&self) {
        if self.submit_due.replace(true) {
            return;
        }
        let obj = self.obj().downgrade();
        glib::idle_add_local_once(move || {
            if let Some(obj) = obj.upgrade() {
                obj.imp().submit_due.set(false);
                obj.imp().submit_blocks(false);
            }
        });
    }

    /// Blame the failed compile of `view` (`errors`, each `at` a place in
    /// its snippet) on the code pieces and calls there; true if one was
    /// newly blamed (then the block shows it as source).
    fn blame(&self, view: &BlockView, errors: &[String], at: &[Option<usize>]) -> bool {
        let ed = self.editor.borrow();
        let mut failed = self.failed.borrow_mut();
        let mut blamed = false;
        for (message, at) in errors.iter().zip(at) {
            let Some(id) = at.and_then(|at| view.map.innermost(at)) else {
                continue;
            };
            let Some(source) = jobs::failing_source(ed.doc(), id) else {
                continue;
            };
            if failed.get(&id).is_none_or(|f| f.source != source) {
                blamed = true;
            }
            failed.insert(
                id,
                Failed {
                    block: view.id,
                    source,
                    definitions: view.definitions.clone(),
                    message: message.clone(),
                },
            );
        }
        blamed
    }
}

/// Wraps a shared raster so GLib can borrow its pixels without a copy.
struct RasterBytes(Arc<Raster>);

impl AsRef<[u8]> for RasterBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0.data
    }
}

fn texture(raster: Arc<Raster>) -> gdk::Texture {
    let (w, h) = (raster.width as i32, raster.height as i32);
    let stride = raster.width as usize * 4;
    let bytes = glib::Bytes::from_owned(RasterBytes(raster));
    gdk::MemoryTexture::new(
        w,
        h,
        gdk::MemoryFormat::R8g8b8a8Premultiplied,
        &bytes,
        stride,
    )
    .upcast()
}

/// What a block with a label is, as a reference completion says it:
/// "section", "equation", an environment's name.
pub(super) fn label_kind(kind: &Block) -> &str {
    match kind {
        Block::Heading { .. } => "section",
        Block::DisplayMath(_) => "equation",
        Block::Env { name, .. } => name.as_str(),
        _ => "",
    }
}
