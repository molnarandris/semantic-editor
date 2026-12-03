//! A quotation of the paper, for a remark's card in the sidebar and for a
//! question to Claude about a selection: the lines a range covers with one
//! line above and one below (a whole block's remark, selected blocks: the
//! blocks), cut from the blocks' renders, so it reads as in the paper; the
//! range shaded as a remark's is in the paper.

use super::draw::REMARK_SHADE;
use super::*;

/// A piece of a quotation: top-level block `index`, from `top` to `bottom`
/// (pt, block coordinates).
#[derive(Clone, Copy, PartialEq)]
struct Span {
    index: usize,
    top: f64,
    bottom: f64,
}

/// What a quotation shows.
enum Quoted {
    /// A range from one caret position to another.
    Range(CursorPath, CursorPath),
    /// Top-level blocks, first to last, whole.
    Blocks(usize, usize),
    /// One block at any depth (its lines, inside an environment), at most
    /// [`PREVIEW_MAX_PT`] of it: a reference's target.
    Block(NodeId),
}

/// The most of a block a reference's preview shows, pt.
const PREVIEW_MAX_PT: f64 = 120.0;

/// Space kept around the lines cut out, pt.
const QUOTE_PAD_PT: f64 = 2.0;

impl SemEditor {
    /// What remark `id`'s quotation shows.
    fn remark_quoted(&self, id: u64) -> Option<Quoted> {
        let ed = self.editor.borrow();
        let doc = ed.doc();
        let remark = doc.remarks.iter().find(|r| r.id == id)?;
        Some(match doc.remark_range(remark) {
            Some((first, last)) => Quoted::Range(first, last),
            None => {
                let block = doc.top_index(remark.anchor.block())?;
                Quoted::Blocks(block, block)
            }
        })
    }

    /// What the selection's quotation shows.
    fn selection_quoted(&self) -> Option<Quoted> {
        let ed = self.editor.borrow();
        if let model::SelRange::Blocks { parent, start, end } = ed.selection()? {
            let last = end.checked_sub(1)?;
            if parent.is_none() {
                return Some(Quoted::Blocks(start, last));
            }
            // Blocks inside a proof: from the first one's start to the
            // last one's end.
            let doc = ed.doc();
            let blocks = doc.siblings(parent)?;
            let first = doc.start_of(blocks.get(start)?);
            return Some(Quoted::Range(first, doc.end_of(blocks.get(last)?)));
        }
        let (first, last) = ed.selection_bounds()?;
        Some(Quoted::Range(first, last))
    }

    /// What a quotation shows: its pieces, top to bottom.
    fn quote_spans(&self, quoted: &Quoted) -> Option<Vec<Span>> {
        let whole = |index: usize| {
            let views = self.views.borrow();
            let view = views.get(index)?;
            Some(Span {
                index,
                top: 0.0,
                bottom: view.height_pt(),
            })
        };
        let (first, last) = match quoted {
            Quoted::Range(first, last) => (first, last),
            &Quoted::Blocks(i, j) => return (i..=j).map(whole).collect(),
            &Quoted::Block(id) => return Some(vec![self.block_span(id)?]),
        };
        let (i, j) = {
            let ed = self.editor.borrow();
            let doc = ed.doc();
            (doc.top_index(first.block)?, doc.top_index(last.block)?)
        };
        let (top, _) = self.context_lines(i, first)?;
        let (_, bottom) = self.context_lines(j, last)?;
        let mut spans: Vec<Span> = (i..=j).filter_map(whole).collect();
        if let Some(s) = spans.first_mut() {
            s.top = top;
        }
        if let Some(s) = spans.last_mut() {
            s.bottom = bottom;
        }
        Some(spans)
    }

    /// Block `id` as a piece: a top-level block whole, a nested one from
    /// its first line's top to its last line's bottom; cut at
    /// [`PREVIEW_MAX_PT`].
    fn block_span(&self, id: NodeId) -> Option<Span> {
        let (index, nested) = {
            let ed = self.editor.borrow();
            let doc = ed.doc();
            let index = doc.top_index(id)?;
            let nested = doc.blocks[index].id != id;
            (index, nested.then(|| doc.block(id).cloned()).flatten())
        };
        let (top, bottom) = match nested {
            None => (0.0, self.views.borrow().get(index)?.height_pt()),
            Some(block) => {
                let stops = self.block_stops(index);
                let inside = stops.iter().filter(|s| block.contains(s.cursor.block));
                inside.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), s| {
                    (a.min(s.top), b.max(s.bottom))
                })
            }
        };
        (top < bottom).then_some(Span {
            index,
            top,
            bottom: bottom.min(top + PREVIEW_MAX_PT),
        })
    }

    /// The top of the line before the one `at` is on and the bottom of the
    /// line after it, in top-level block `index` (its edges if there is no
    /// such line).
    fn context_lines(&self, index: usize, at: &CursorPath) -> Option<(f64, f64)> {
        let stops = self.block_stops(index);
        let stop = stops.iter().find(|s| s.cursor == *at)?;
        let bands = line_bands(&stops);
        let mid = (stop.top + stop.bottom) / 2.0;
        let k = bands
            .iter()
            .position(|&(t, b)| (t..=b).contains(&mid))
            .unwrap_or(0);
        let height = self.views.borrow().get(index)?.height_pt();
        let top = k.checked_sub(1).map_or(0.0, |k| bands[k].0);
        let bottom = bands.get(k + 1).map_or(height, |b| b.1);
        Some((top, bottom))
    }

    /// The shading of a quoted range: for each piece (by its place in
    /// `spans`), rectangles (x, y, width, height) in pt of its block. None
    /// for whole blocks.
    fn quote_marks(&self, quoted: &Quoted, spans: &[Span]) -> Vec<(usize, [f64; 4])> {
        let Quoted::Range(first, last) = quoted else {
            return vec![];
        };
        let zoom = self.zoom.get();
        let tops = self.block_tops();
        let mut marks = vec![];
        for (k, s) in spans.iter().enumerate() {
            let Some(&top) = tops.get(s.index) else {
                continue;
            };
            let from = (k == 0).then_some(first);
            let to = (k == spans.len() - 1).then_some(last);
            for r in self.block_range_rects(s.index, from, to, 0.0, 0.0) {
                marks.push((
                    k,
                    [
                        r.x() as f64 / zoom,
                        (r.y() as f64 - top) / zoom,
                        r.width() as f64 / zoom,
                        r.height() as f64 / zoom,
                    ],
                ));
            }
        }
        marks
    }

    /// What remark `id`'s quotation depends on (its pieces, their renders
    /// and its shading), to redo it only when this changes.
    pub(crate) fn remark_quote_key(&self, id: u64) -> Option<Vec<u64>> {
        let quoted = self.remark_quoted(id)?;
        let spans = self.quote_spans(&quoted)?;
        let mut key: Vec<u64> = self
            .quote_marks(&quoted, &spans)
            .iter()
            .flat_map(|(k, r)| [*k as u64].into_iter().chain(r.map(|v| (v * 100.0) as u64)))
            .collect();
        let views = self.views.borrow();
        for s in spans {
            let view = views.get(s.index)?;
            key.extend([
                view.id.0,
                view.shown,
                (s.top * 100.0) as u64,
                (s.bottom * 100.0) as u64,
            ]);
        }
        Some(key)
    }

    /// Remark `id`'s quotation (see `quote`).
    pub(crate) fn remark_quote(&self, id: u64) -> Option<(gdk::Texture, f64)> {
        self.quote(&self.remark_quoted(id)?)
    }

    /// A picture of block `id` (see `quote`), for a reference's preview.
    pub(crate) fn block_preview(&self, id: NodeId) -> Option<(gdk::Texture, f64)> {
        self.quote(&Quoted::Block(id))
    }

    /// The selection's quotation (see `quote`).
    pub(crate) fn selection_quote(&self) -> Option<(gdk::Texture, f64)> {
        self.quote(&self.selection_quoted()?)
    }

    /// A quotation: its pieces cut from the renders and stacked (the
    /// blocks' spacing between them), and its device pixels per pt. `None`
    /// before the blocks are rendered.
    fn quote(&self, quoted: &Quoted) -> Option<(gdk::Texture, f64)> {
        let spans = self.quote_spans(quoted)?;
        let marks = self.quote_marks(quoted, &spans);
        let views = self.views.borrow();
        let pad = typst_bridge::BLOCK_PAD_PT;
        let mut pieces = vec![];
        let mut ppp = 0.0_f64;
        for s in &spans {
            let view = views.get(s.index)?;
            let texture = view.texture.as_ref()?;
            ppp = ppp.max(view.texture_ppp);
            let px = |pt: f64| (pt * view.texture_ppp).round() as i64;
            let (w, h) = (texture.width() as i64, texture.height() as i64);
            let x0 = px(pad).clamp(0, w);
            let x1 = (w - px(pad)).clamp(x0, w);
            let y0 = px(s.top - QUOTE_PAD_PT + pad).clamp(0, h);
            let y1 = px(s.bottom + QUOTE_PAD_PT + pad).clamp(y0, h);
            pieces.push((texture.clone(), x0, x1, y0, y1));
        }
        let gap = (BLOCK_SPACING_PT * ppp).round() as i64;
        let width = pieces.iter().map(|p| p.2 - p.1).max()?;
        let height: i64 =
            pieces.iter().map(|p| p.4 - p.3).sum::<i64>() + gap * (pieces.len() as i64 - 1);
        if width <= 0 || height <= 0 {
            return None;
        }
        let stride = width as usize * 4;
        let mut out = vec![0u8; stride * height as usize];
        let mut row = 0usize;
        let mut starts = vec![];
        for (k, (texture, x0, x1, y0, y1)) in pieces.iter().enumerate() {
            if k > 0 {
                row += gap as usize;
            }
            starts.push(row);
            let mut downloader = gdk::TextureDownloader::new(texture);
            downloader.set_format(gdk::MemoryFormat::R8g8b8a8Premultiplied);
            let (bytes, src_stride) = downloader.download_bytes();
            for y in *y0..*y1 {
                let src = y as usize * src_stride + *x0 as usize * 4;
                let len = (*x1 - *x0) as usize * 4;
                let dst = row * stride;
                out[dst..dst + len].copy_from_slice(&bytes[src..src + len]);
                row += 1;
            }
        }
        // The remarked range shaded as in the paper, under the text. A
        // piece's row 0 is `QUOTE_PAD_PT` above its span's top; its column
        // 0 is the text column's left edge.
        for (k, [x, y, w, h]) in marks {
            let (span, start) = (&spans[k], starts[k] as f64);
            let at = |pt: f64| (pt * ppp).round() as i64;
            let left = at(x).clamp(0, width);
            let right = at(x + w).clamp(left, width);
            let to_row = |pt: f64| start as i64 + at(pt - span.top + QUOTE_PAD_PT);
            let piece_end = start as i64 + (pieces[k].4 - pieces[k].3);
            let top = to_row(y).clamp(start as i64, piece_end);
            let bottom = to_row(y + h).clamp(top, piece_end);
            for r in top..bottom {
                let line = &mut out[r as usize * stride..][..stride];
                for px in line[left as usize * 4..right as usize * 4]
                    .as_chunks_mut::<4>()
                    .0
                {
                    shade_under(px);
                }
            }
        }
        let texture = gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &glib::Bytes::from_owned(out),
            stride,
        );
        Some((texture.upcast(), ppp))
    }
}

/// Put the remark shading under premultiplied RGBA pixel `px`: what the
/// paper shows where its shading is drawn before the text.
fn shade_under(px: &mut [u8; 4]) {
    let s = REMARK_SHADE;
    let shade = [
        s.red() * s.alpha(),
        s.green() * s.alpha(),
        s.blue() * s.alpha(),
        s.alpha(),
    ];
    let clear = 1.0 - px[3] as f32 / 255.0;
    for (c, sh) in px.iter_mut().zip(shade) {
        *c = (*c as f32 + sh * 255.0 * clear).round().min(255.0) as u8;
    }
}

/// The lines of a block as vertical bands (top, bottom), top to bottom:
/// the stops' lines, overlapping ones merged (a fraction's rows are one
/// line of text).
fn line_bands(stops: &[Stop]) -> Vec<(f64, f64)> {
    let mut bands: Vec<(f64, f64)> = caret::lines(stops)
        .iter()
        .map(|line| {
            let top = line
                .iter()
                .map(|&i| stops[i].top)
                .fold(f64::INFINITY, f64::min);
            let bottom = line
                .iter()
                .map(|&i| stops[i].bottom)
                .fold(f64::NEG_INFINITY, f64::max);
            (top, bottom)
        })
        .collect();
    bands.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = vec![];
    for (top, bottom) in bands {
        match merged.last_mut() {
            Some(last) if top < last.1 - 0.5 => last.1 = last.1.max(bottom),
            _ => merged.push((top, bottom)),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(top: f64, bottom: f64, line: f64) -> Stop {
        Stop {
            cursor: CursorPath {
                block: NodeId(1),
                path: vec![],
                offset: 0,
            },
            x: 0.0,
            top,
            bottom,
            line,
            depth: 0,
            edge: false,
            label: false,
            tab: false,
        }
    }

    /// Lines are bands top to bottom; a fraction's rows, overlapping the
    /// text line around them, are one band with it.
    #[test]
    fn lines_as_bands() {
        let stops = [
            stop(20.0, 32.0, 30.0),
            stop(0.0, 12.0, 10.0),
            stop(36.0, 44.0, 42.0),
            stop(40.0, 52.0, 50.0),
        ];
        assert_eq!(
            line_bands(&stops),
            [(0.0, 12.0), (20.0, 32.0), (36.0, 52.0)]
        );
    }

    /// The shading shows on the clear background, not over opaque ink.
    #[test]
    fn shading_goes_under_the_text() {
        let mut clear = [0, 0, 0, 0];
        shade_under(&mut clear);
        assert_eq!(clear, [89, 73, 13, 89]);
        let mut ink = [20, 20, 20, 255];
        shade_under(&mut ink);
        assert_eq!(ink, [20, 20, 20, 255]);
    }
}
