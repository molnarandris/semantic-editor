//! Geometry of a compiled block, mapped back to model nodes.
//!
//! Every glyph and shape in the frame tree carries a [`Span`]; we resolve it to
//! a byte offset in the block document, and the block's [`SpanMap`] turns
//! that into node ids. A node's box is the union of all marks inside its
//! source range, so structures get boxes from their descendants.

use std::collections::HashMap;
use std::ops::Range;

use model::NodeId;
use serde::{Deserialize, Serialize};
use typst::layout::{Abs, Frame, FrameItem, Point, Transform};
use typst::syntax::{LinkedNode, Span, SpanKind};
use typst::{World, WorldExt};
use typst_layout::Page;

use crate::compile::BLOCK_PAD_PT;
use crate::counters::{CounterState, LabelTarget};
use crate::serialize::SpanMap;
use crate::world::BridgeWorld;

/// An axis-aligned rectangle in points, relative to the block's top left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect {
            x,
            y,
            w: self.right().max(other.right()) - x,
            h: self.bottom().max(other.bottom()) - y,
        }
    }

    fn from_corners(a: Point, b: Point) -> Rect {
        let (x0, x1) = (a.x.to_pt().min(b.x.to_pt()), a.x.to_pt().max(b.x.to_pt()));
        let (y0, y1) = (a.y.to_pt().min(b.y.to_pt()), a.y.to_pt().max(b.y.to_pt()));
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }
}

/// One glyph cluster of a text inline: chars `chars` of node `node`.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphBox {
    pub node: NodeId,
    pub chars: Range<usize>,
    pub rect: Rect,
    /// Baseline y of the glyph's line.
    pub baseline: f64,
}

/// Geometry of one rendered block, in points, relative to the top left of the
/// block content. The raster extends [`BLOCK_PAD_PT`] beyond it on each side.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockLayout {
    pub width: f64,
    pub height: f64,
    /// Baseline of the first line.
    pub baseline: f64,
    /// Box of every node that produced visible output, parents first.
    pub boxes: Vec<(NodeId, Rect)>,
    /// Glyph clusters of text inlines, in visual order per line.
    pub glyphs: Vec<GlyphBox>,
    /// Text Typst made, not the source's (an equation's or heading's
    /// number, a theorem's "Lemma 3."), merged into runs: the node of the
    /// element it was made for, or none (a package's text).
    pub generated: Vec<(Option<NodeId>, Rect)>,
    /// Where each node's (first) box is in `boxes`.
    box_index: HashMap<NodeId, usize>,
    /// Each node's glyphs: indices into `glyphs`, in order.
    glyph_index: HashMap<NodeId, Vec<usize>>,
    /// The glyphs' lines: top, bottom and the indices of the glyphs on a
    /// baseline.
    bands: Vec<(f64, f64, Vec<usize>)>,
}

impl BlockLayout {
    /// A layout with its indexes (built once, so lookups do not scan).
    fn indexed(
        width: f64,
        height: f64,
        baseline: f64,
        boxes: Vec<(NodeId, Rect)>,
        glyphs: Vec<GlyphBox>,
        generated: Vec<(Option<NodeId>, Rect)>,
    ) -> Self {
        let mut box_index = HashMap::new();
        for (i, (id, _)) in boxes.iter().enumerate() {
            box_index.entry(*id).or_insert(i);
        }
        let mut glyph_index: HashMap<NodeId, Vec<usize>> = HashMap::new();
        let mut bands: Vec<(f64, f64, Vec<usize>)> = vec![];
        let mut by_baseline: HashMap<u64, usize> = HashMap::new();
        for (i, g) in glyphs.iter().enumerate() {
            glyph_index.entry(g.node).or_default().push(i);
            let band = *by_baseline.entry(g.baseline.to_bits()).or_insert_with(|| {
                bands.push((g.rect.y, g.rect.bottom(), vec![]));
                bands.len() - 1
            });
            let (top, bottom, members) = &mut bands[band];
            *top = top.min(g.rect.y);
            *bottom = bottom.max(g.rect.bottom());
            members.push(i);
        }
        Self {
            width,
            height,
            baseline,
            boxes,
            glyphs,
            generated,
            box_index,
            glyph_index,
            bands,
        }
    }

    pub fn box_of(&self, id: NodeId) -> Option<Rect> {
        self.box_index.get(&id).map(|&i| self.boxes[i].1)
    }

    /// The glyphs of node `id`, in order.
    pub fn glyphs_of(&self, id: NodeId) -> impl Iterator<Item = &GlyphBox> {
        self.glyph_index
            .get(&id)
            .into_iter()
            .flatten()
            .map(|&i| &self.glyphs[i])
    }

    /// The baseline of the text line box `r` sits on: of the glyphs across
    /// its middle, the one horizontally nearest it (the first if several
    /// are as near); without one the box's bottom, without any text the
    /// first baseline.
    pub fn line_near(&self, r: Rect) -> f64 {
        let cy = r.y + r.h / 2.0;
        let mut across: Vec<usize> = self
            .bands
            .iter()
            .filter(|(top, bottom, _)| *top <= cy && cy <= *bottom)
            .flat_map(|(_, _, members)| members.iter().copied())
            .filter(|&i| {
                let g = &self.glyphs[i].rect;
                g.y <= cy && cy <= g.bottom()
            })
            .collect();
        across.sort_unstable();
        let distance = |g: &GlyphBox| {
            (g.rect.x - r.x)
                .abs()
                .min((g.rect.right() - r.right()).abs())
        };
        across
            .iter()
            .map(|&i| &self.glyphs[i])
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .map_or(
                if self.glyphs.is_empty() {
                    self.baseline
                } else {
                    r.bottom()
                },
                |g| g.baseline,
            )
    }

    /// The smallest node box containing the point.
    pub fn hit(&self, x: f64, y: f64) -> Option<NodeId> {
        self.boxes
            .iter()
            .rev()
            .filter(|(_, r)| r.contains(x, y))
            .min_by(|(_, a), (_, b)| (a.w * a.h).total_cmp(&(b.w * b.h)))
            .map(|(n, _)| *n)
    }
}

/// A visible item and the source byte it came from.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Mark {
    offset: usize,
    rect: Rect,
}

struct Walker<'a> {
    world: &'a BridgeWorld,
    /// Source range of a span, and whether it is a leaf (source text).
    ranges: HashMap<Span, Option<(Range<usize>, bool)>>,
    /// Every node of the compiled source by its span, with its range and
    /// whether it is a leaf: made in one walk the first time it is needed
    /// (finding each span from the root was quadratic in a long block).
    nodes: Option<HashMap<Span, (Range<usize>, bool)>>,
    marks: Vec<Mark>,
    /// Text glyphs: (source offset, cluster char count, rect, baseline).
    text: Vec<(usize, usize, Rect, f64)>,
    /// Glyphs of text Typst made: its element's source offset (none for
    /// another file's text) and rect.
    generated: Vec<(Option<usize>, Rect)>,
}

impl Walker<'_> {
    fn range(&mut self, span: Span) -> Option<Range<usize>> {
        self.span_info(span).map(|(range, _)| range)
    }

    fn span_info(&mut self, span: Span) -> Option<(Range<usize>, bool)> {
        let world = self.world;
        self.ranges
            .entry(span)
            .or_insert_with(|| {
                // Only the block's own source: a span in a package's file
                // (ctheorems' "Proof.") has offsets in that file.
                if span.id() != Some(world.main()) {
                    return None;
                }
                if let SpanKind::Number { .. } = span.get() {
                    let nodes = self.nodes.get_or_insert_with(|| source_nodes(world));
                    return nodes.get(&span).cloned();
                }
                let range = world.range(span)?;
                let leaf = world
                    .source(span.id()?)
                    .ok()
                    .and_then(|s| s.find(span).map(|n| n.children().len() == 0))
                    .unwrap_or(false);
                Some((range, leaf))
            })
            .clone()
    }

    fn frame(&mut self, frame: &Frame, ts: Transform) {
        for (pos, item) in frame.items() {
            match item {
                FrameItem::Group(group) => {
                    let ts = ts
                        .pre_concat(Transform::translate(pos.x, pos.y))
                        .pre_concat(group.transform);
                    self.frame(&group.frame, ts);
                }
                FrameItem::Text(text) => {
                    let metrics = text.font.metrics();
                    // Vertical extent relative to the baseline (y down): the
                    // font's line metrics, grown to the ink so stretched
                    // delimiters and big operators get their real height.
                    let mut top = -metrics.ascender.at(text.size).to_pt();
                    let mut bottom = -metrics.descender.at(text.size).to_pt();
                    let ink = text.bbox();
                    let (y0, y1) = (ink.min.y.to_pt(), ink.max.y.to_pt());
                    if y0.is_finite() && y1.is_finite() {
                        top = top.min(y0.min(y1));
                        bottom = bottom.max(y0.max(y1));
                    }
                    let (top, bottom) = (Abs::pt(top), Abs::pt(bottom));
                    let mut x = pos.x;
                    for glyph in &text.glyphs {
                        let advance = glyph.x_advance.at(text.size);
                        let left = x + glyph.x_offset.at(text.size);
                        let a = Point::new(left, pos.y + top).transform(ts);
                        let b = Point::new(left + advance, pos.y + bottom).transform(ts);
                        let rect = Rect::from_corners(a, b);
                        x += advance;
                        let (span, delta) = glyph.span;
                        let Some((range, leaf)) = self.span_info(span) else {
                            self.generated.push((None, rect));
                            continue;
                        };
                        if !leaf {
                            self.generated.push((Some(range.start), rect));
                        }
                        // The delta counts chars into source text. Text
                        // Typst generates (an equation's or heading's
                        // number) has the element's span with a delta
                        // counting its own chars, which would run into the
                        // nodes after the element's start: it stays there.
                        let offset = range.start + if leaf { delta as usize } else { 0 };
                        let chars = text.text[glyph.range()].chars().count();
                        let baseline = pos.transform(ts).y.to_pt();
                        self.marks.push(Mark { offset, rect });
                        self.text.push((offset, chars, rect, baseline));
                    }
                }
                FrameItem::Shape(shape, span) => {
                    let Some(range) = self.range(*span) else {
                        continue;
                    };
                    let bbox = shape.geometry.bbox(shape.stroke.as_ref());
                    let a = (*pos + bbox.min).transform(ts);
                    // Keep hairlines (fraction bars) hit-testable.
                    let max = Point::new(bbox.max.x, bbox.max.y.max(bbox.min.y + Abs::pt(0.5)));
                    let b = (*pos + max).transform(ts);
                    self.marks.push(Mark {
                        offset: range.start,
                        rect: Rect::from_corners(a, b),
                    });
                }
                FrameItem::Image(_, size, span) => {
                    let Some(range) = self.range(*span) else {
                        continue;
                    };
                    let a = pos.transform(ts);
                    let b = Point::new(pos.x + size.x, pos.y + size.y).transform(ts);
                    self.marks.push(Mark {
                        offset: range.start,
                        rect: Rect::from_corners(a, b),
                    });
                }
                FrameItem::Link(..) | FrameItem::Tag(_) => {}
            }
        }
    }
}

/// Largest gap between glyphs of one run of generated text ("Lemma 3."), in
/// pt: a space.
const RUN_GAP_PT: f64 = 4.0;

/// Geometry of a compiled block before mapping to nodes: marks are keyed by
/// byte offset in the snippet. Independent of node ids, so it can be cached
/// by source text and resolved against any block's span map.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RawLayout {
    width: f64,
    height: f64,
    baseline: f64,
    marks: Vec<Mark>,
    /// Text glyphs: (snippet offset, cluster char count, rect, baseline).
    text: Vec<(usize, usize, Rect, f64)>,
    /// Counter values the block reported at its end (not geometry, but
    /// cached with it).
    #[serde(default)]
    pub(crate) end_state: Option<CounterState>,
    /// What the labels the block defines point to (see `label_report`).
    #[serde(default)]
    pub(crate) targets: Vec<LabelTarget>,
    /// Glyphs of text Typst made: (snippet offset of its element, none for
    /// a package's text; rect).
    #[serde(default)]
    generated: Vec<(Option<usize>, Rect)>,
}

/// Every node of `world`'s main source by its span: its range and whether
/// it is a leaf.
fn source_nodes(world: &BridgeWorld) -> HashMap<Span, (Range<usize>, bool)> {
    fn add(node: &LinkedNode, out: &mut HashMap<Span, (Range<usize>, bool)>) {
        out.insert(node.span(), (node.range(), node.children().len() == 0));
        for child in node.children() {
            add(&child, out);
        }
    }
    let mut out = HashMap::new();
    if let Ok(source) = world.source(world.main()) {
        add(&LinkedNode::new(source.root()), &mut out);
    }
    out
}

/// Extract the raw geometry of a compiled block page. `snippet_offset` is the
/// byte offset of the snippet in the compiled source.
pub fn raw_layout(world: &BridgeWorld, page: &Page, snippet_offset: usize) -> RawLayout {
    let frame = &page.frame;
    let mut walker = Walker {
        world,
        ranges: HashMap::new(),
        nodes: None,
        marks: vec![],
        text: vec![],
        generated: vec![],
    };
    // Content coordinates: the page margin is the top-left origin.
    let pad = Abs::pt(BLOCK_PAD_PT);
    walker.frame(frame, Transform::translate(-pad, -pad));
    let local = |offset: usize| offset.checked_sub(snippet_offset);
    let header_text: Vec<(Option<usize>, Rect)> = walker
        .text
        .iter()
        .filter(|(o, ..)| local(*o).is_none())
        .map(|&(_, _, r, _)| (None, r))
        .collect();
    RawLayout {
        width: frame.width().to_pt() - 2.0 * BLOCK_PAD_PT,
        height: frame.height().to_pt() - 2.0 * BLOCK_PAD_PT,
        baseline: frame.baseline().to_pt() - BLOCK_PAD_PT,
        marks: walker
            .marks
            .into_iter()
            .filter_map(|m| {
                Some(Mark {
                    offset: local(m.offset)?,
                    rect: m.rect,
                })
            })
            .collect(),
        text: walker
            .text
            .into_iter()
            .filter_map(|(o, n, r, b)| Some((local(o)?, n, r, b)))
            .collect(),
        end_state: None,
        targets: vec![],
        // What the header made (a theorem's head defined there, even as
        // its source text) is no element's of the block, as a package's.
        generated: walker
            .generated
            .into_iter()
            .map(|(o, r)| (o.and_then(local), r))
            .chain(header_text)
            .collect(),
    }
}

impl RawLayout {
    /// Map the geometry to nodes through the block's span map.
    pub fn resolve(&self, map: &SpanMap) -> BlockLayout {
        // Marks by offset, to find a node's by its range; joined in their
        // own order (a union in another order can differ in the last bit).
        let mut by_offset: Vec<(usize, usize)> = self
            .marks
            .iter()
            .enumerate()
            .map(|(i, m)| (m.offset, i))
            .collect();
        by_offset.sort_unstable();
        let mut boxes = vec![];
        for (id, range) in map.entries() {
            let from = by_offset.partition_point(|&(o, _)| o < range.start);
            let to = by_offset.partition_point(|&(o, _)| o < range.end);
            let mut inside: Vec<usize> = by_offset[from..to].iter().map(|&(_, i)| i).collect();
            inside.sort_unstable();
            let rect = inside
                .iter()
                .map(|&i| self.marks[i].rect)
                .reduce(|a, b| a.union(&b));
            if let Some(rect) = rect {
                boxes.push((*id, rect));
            }
        }
        let lookup = map.lookup();
        let mut glyphs = vec![];
        for &(offset, count, rect, baseline) in &self.text {
            let Some(node) = lookup.innermost(offset) else {
                continue;
            };
            let Some(start) = lookup.text_char_at(node, offset) else {
                continue;
            };
            glyphs.push(GlyphBox {
                node,
                chars: start..start + count,
                rect,
                baseline,
            });
        }
        // Neighbouring glyphs of one element on a line make one run.
        let mut generated: Vec<(Option<NodeId>, Rect)> = vec![];
        for &(offset, rect) in &self.generated {
            let node = offset.and_then(|o| lookup.innermost(o));
            match generated.last_mut() {
                Some((n, run))
                    if *n == node
                        && (run.y - rect.y).abs() < 2.0
                        && rect.x - (run.x + run.w) < RUN_GAP_PT =>
                {
                    *run = run.union(&rect)
                }
                _ => generated.push((node, rect)),
            }
        }
        BlockLayout::indexed(
            self.width,
            self.height,
            self.baseline,
            boxes,
            glyphs,
            generated,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile_located;
    use crate::{Around, block_document, compile, serialize_block};
    use model::{Document, MathKind};

    fn layout_of(block: &model::BlockNode) -> BlockLayout {
        let mut world = BridgeWorld::new();
        let (snippet, map) = serialize_block(block);
        let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
        let doc = compile(&mut world, &src).unwrap();
        raw_layout(&world, &doc.pages()[0], offset).resolve(&map)
    }

    /// `resolve`'s tables find what scanning every mark and entry finds.
    #[test]
    fn resolve_matches_scanning() {
        let mut d = Document::empty();
        let mut inlines = vec![];
        for k in 0..6 {
            inlines.push(d.text(&format!("Words {k}, and ")));
            let (a, b) = (d.ident("a"), d.num("2"));
            let frac = d.frac(vec![a], vec![b]);
            let x = d.ident("x");
            let sup = d.scripts(vec![x], Some(vec![frac]), None);
            inlines.push(d.math(vec![sup]));
        }
        let block = d.paragraph(inlines);
        let (snippet, map) = serialize_block(&block);
        let mut world = BridgeWorld::new();
        let (src, offset) = block_document(&Around::default(), &snippet, 200.0);
        let doc = compile(&mut world, &src).unwrap();
        let raw = raw_layout(&world, &doc.pages()[0], offset);
        let layout = raw.resolve(&map);
        let scanned: Vec<(NodeId, Rect)> = map
            .entries()
            .iter()
            .filter_map(|(id, range)| {
                let rect = raw
                    .marks
                    .iter()
                    .filter(|m| range.contains(&m.offset))
                    .map(|m| m.rect)
                    .reduce(|a, b| a.union(&b))?;
                Some((*id, rect))
            })
            .collect();
        assert!(scanned.len() > 20);
        assert_eq!(layout.boxes, scanned);
        let lookup = map.lookup();
        for at in 0..snippet.len() + 2 {
            let node = map.innermost(at);
            assert_eq!(lookup.innermost(at), node, "{at}");
            if let Some(node) = node {
                assert_eq!(lookup.text_char_at(node, at), map.text_char_at(node, at));
            }
        }
        assert!(layout.glyphs.len() > 20);
    }

    /// The source's nodes indexed in one walk give each span the range
    /// and leaf flag that finding it from the root gives.
    #[test]
    fn source_nodes_match_finding() {
        let mut d = Document::empty();
        let text = d.text("Some words and ");
        let (x, two) = (d.ident("x"), d.num("2"));
        let sup = d.scripts(vec![x], Some(vec![two]), None);
        let math = d.math(vec![sup]);
        let block = d.paragraph(vec![text, math]);
        let (snippet, _) = serialize_block(&block);
        let around = Around {
            header: crate::DEFAULT_HEADER.into(),
            ..Around::default()
        };
        let mut world = BridgeWorld::new();
        let (src, _) = block_document(&around, &snippet, 300.0);
        compile(&mut world, &src).unwrap();
        let nodes = source_nodes(&world);
        let source = world.source(world.main()).unwrap();
        assert!(nodes.len() > 50, "{} nodes", nodes.len());
        for (&span, info) in &nodes {
            let leaf = source.find(span).unwrap().children().len() == 0;
            assert_eq!(Some(info.clone()), world.range(span).map(|r| (r, leaf)));
        }
    }

    /// The number of a numbered heading has no node: no glyph boxes, so the
    /// caret skips it; the text starts after it.
    #[test]
    fn heading_numbers_are_not_text() {
        let mut d = Document::empty();
        let text = d.text("Intro");
        let tid = text.id;
        let block = d.heading(1, vec![text]);
        let (snippet, map) = serialize_block(&block);
        let around = Around {
            header: crate::DEFAULT_HEADER.into(),
            prefix: "#counter(heading).update((4,))\n".into(),
            ..Around::default()
        };
        let mut world = BridgeWorld::new();
        let (src, offset) = block_document(&around, &snippet, 300.0);
        let doc = compile(&mut world, &src).unwrap();
        let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
        assert_eq!(l.glyphs.len(), 5, "{:?}", l.glyphs);
        assert!(l.glyphs.iter().all(|g| g.node == tid));
        // "5 " comes first.
        assert!(l.glyphs[0].rect.x > 5.0, "{:?}", l.glyphs[0].rect);
        assert_eq!(l.glyphs[0].chars, 0..1);
    }

    /// The numbers Typst makes are kept as runs of generated text, each
    /// with the block it numbers: "5" before a heading, "(1)" right of a
    /// formula.
    #[test]
    fn numbers_are_generated_text() {
        let around = |header: &str| Around {
            header: header.into(),
            prefix: "#counter(heading).update((4,))\n".into(),
            ..Around::default()
        };
        let render = |block: &model::BlockNode, around: &Around| {
            let (snippet, map) = serialize_block(block);
            let mut world = BridgeWorld::new();
            let (src, offset) = block_document(around, &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap();
            raw_layout(&world, &doc.pages()[0], offset).resolve(&map)
        };
        let mut d = Document::empty();
        let text = d.text("Intro");
        let heading = d.heading(1, vec![text]);
        let l = render(&heading, &around(crate::DEFAULT_HEADER));
        assert_eq!(l.generated.len(), 1, "{:?}", l.generated);
        let (node, rect) = l.generated[0];
        assert_eq!(node, Some(heading.id));
        assert!(rect.x < l.glyphs[0].rect.x, "before the text");

        let x = d.ident("x");
        let display = d.display(vec![x]);
        let numbered = "#set math.equation(numbering: \"(1)\")\n";
        let l = render(&display, &around(numbered));
        assert_eq!(
            l.generated.len(),
            1,
            "\"(1)\" is one run: {:?}",
            l.generated
        );
        let (node, rect) = l.generated[0];
        assert_eq!(node, Some(display.id));
        assert!(rect.x > 250.0, "at the right: {rect:?}");
        assert!(render(&display, &around("")).generated.is_empty());

        // A theorem's head made by the header: no element's, at the start.
        let header = "#let lemma(body) = block[*Lemma 1.* #body]";
        let lemma = d.env("lemma", vec![]);
        let l = render(&lemma, &around(header));
        assert!(
            l.generated.iter().any(|(n, r)| n.is_none() && r.x < 1.0),
            "{:?}",
            l.generated
        );
    }

    /// What another file draws (a package's text, ctheorems' "Proof.") is
    /// no node's: its spans' offsets are in that file, and would otherwise
    /// land on whatever node the block has at those offsets.
    #[test]
    fn other_files_draw_no_nodes() {
        // "Proof." at an offset in `lib.typ` that the paragraph's long text
        // also covers in the block's source.
        let lib = format!("// {}\n#let lab = [Proof.]", "x".repeat(800));
        let mut files = model::Files::default();
        files.insert("lib.typ", lib.into_bytes());
        let mut d = Document::empty();
        let (code, text) = (d.code_inline("lab"), d.text(&"a ".repeat(400)));
        let tid = text.id;
        let block = d.paragraph(vec![code, text]);
        let (snippet, map) = serialize_block(&block);
        let around = Around {
            header: "#import \"lib.typ\": lab".into(),
            ..Around::default()
        };
        let mut world = BridgeWorld::new();
        world.set_files(files);
        let (src, offset) = block_document(&around, &snippet, 300.0);
        let doc = compile(&mut world, &src).unwrap();
        let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
        let count: usize = l
            .glyphs
            .iter()
            .filter(|g| g.node == tid)
            .map(|g| g.chars.len())
            .sum();
        assert!(
            count <= 800,
            "the text's chars, not \"Proof.\" too: {count}"
        );
    }

    /// A function of the header called in a formula: what its body draws
    /// (here the name and the parentheses) carries the header's spans, yet
    /// the call's box covers it, so the caret after the call is after it.
    #[test]
    fn calls_of_header_functions_cover_their_drawing() {
        for display in [false, true] {
            let mut d = Document::empty();
            let x = d.ident("x");
            let xid = x.id;
            let arg = d.row(vec![x]);
            let call = d.call("im", vec![arg]);
            let cid = call.id;
            let block = match display {
                true => d.display(vec![call]),
                false => {
                    let m = d.math(vec![call]);
                    d.paragraph(vec![m])
                }
            };
            let (snippet, map) = serialize_block(&block);
            let around = Around {
                header: "#let im(x) = $upright(\"im\")(#x)$\n".into(),
                ..Around::default()
            };
            let mut world = BridgeWorld::new();
            let (src, offset) = block_document(&around, &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap();
            let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
            let (c, x) = (l.box_of(cid).unwrap(), l.box_of(xid).unwrap());
            assert!(c.x < x.x - 5.0, "the name is in the call: {c:?} {x:?}");
            assert!(c.right() > x.right() + 2.0, "so is `)`: {c:?} {x:?}");
        }
        // The box keeps the formula's style: a fraction in the argument of
        // a display formula's call is as tall as one outside it.
        let height = |wrapped: bool| {
            let mut d = Document::empty();
            let (a, b) = (d.ident("a"), d.ident("b"));
            let frac = d.frac(vec![a], vec![b]);
            let fid = frac.id;
            let node = match wrapped {
                true => {
                    let arg = d.row(vec![frac]);
                    d.call("g", vec![arg])
                }
                false => frac,
            };
            let block = d.display(vec![node]);
            let (snippet, map) = serialize_block(&block);
            let around = Around {
                header: "#let g(x) = x\n".into(),
                ..Around::default()
            };
            let mut world = BridgeWorld::new();
            let (src, offset) = block_document(&around, &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap();
            let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
            l.box_of(fid).unwrap().h
        };
        assert!((height(true) - height(false)).abs() < 0.01);
        // And no space around it that the export does not have: `a ket(psi)
        // b` as wide in the editor as exported.
        let gap = |style: crate::Style| {
            let mut d = Document::empty();
            let (a, psi, b) = (d.ident("a"), d.ident("psi"), d.ident("b"));
            let (aid, bid) = (a.id, b.id);
            let arg = d.row(vec![psi]);
            let ket = d.call("ket", vec![arg]);
            let m = d.math(vec![a, ket, b]);
            let block = d.paragraph(vec![m]);
            let (snippet, map) = crate::serialize_block_styled(&block, style);
            let around = Around {
                header: "#let ket(x) = $lr(|#x chevron.r)$\n".into(),
                ..Around::default()
            };
            let mut world = BridgeWorld::new();
            let (src, offset) = block_document(&around, &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap();
            let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
            l.box_of(bid).unwrap().x - l.box_of(aid).unwrap().right()
        };
        let (edit, export) = (gap(crate::Style::Edit), gap(crate::Style::Readable));
        assert!((edit - export).abs() < 0.01, "{edit} vs {export}");
    }

    /// A code piece in text: exported as `#code` (a `;` before text that
    /// would continue it); in the editor closed, what it draws in its box;
    /// open, its source with every char in place.
    #[test]
    fn code_pieces_in_text() {
        let mut d = Document::empty();
        let (a, code, b) = (d.text("a "), d.code_inline("sym.dagger"), d.text("b"));
        let (code_id, b_id) = (code.id, b.id);
        let p = d.paragraph(vec![a, code, b]);
        let readable = crate::serialize_block_styled(&p, crate::Style::Readable).0;
        assert_eq!(readable, "a #sym.dagger;b");
        let layout = |open: Option<model::NodeId>| {
            let (snippet, map) = crate::serialize_block_open(&p, None, open.as_slice(), &[]);
            let mut world = BridgeWorld::new();
            let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap_or_else(|e| panic!("{e:?}\n{src}"));
            raw_layout(&world, &doc.pages()[0], offset).resolve(&map)
        };
        let closed = layout(None);
        let r = closed.box_of(code_id).expect("a box for the piece");
        assert!(r.w > 2.0 && r.w < 10.0, "a dagger wide: {r:?}");
        // (The markers' stroke reaches 0.25pt beyond the piece.)
        assert!(closed.box_of(b_id).unwrap().x >= r.right() - 0.3);
        let open = layout(Some(code_id));
        let mut chars: Vec<usize> = open
            .glyphs
            .iter()
            .filter(|g| g.node == code_id)
            .flat_map(|g| g.chars.clone())
            .collect();
        chars.sort();
        chars.dedup();
        assert_eq!(
            chars,
            (0..10).collect::<Vec<_>>(),
            "every char of sym.dagger"
        );
        assert!(
            open.box_of(code_id).unwrap().w > 4.0 * r.w,
            "the source is wider"
        );
    }

    /// A code piece and a call that fail: each error is placed on its
    /// piece (one at a time, as the widget does); shown as failed, the
    /// block compiles, every char of the piece's source in place and the
    /// call's body still text.
    #[test]
    fn failed_pieces_show_their_source() {
        let mut d = Document::empty();
        let (a, code, b) = (d.text("a "), d.code_inline("nosuch(1)"), d.text(" b "));
        let x = d.text("x");
        let (code_id, x_id) = (code.id, x.id);
        let call = model::InlineNode {
            id: d.fresh_id(),
            kind: model::Inline::Call {
                name: "nocall".into(),
                args: "y: \"2\"".into(),
                body: vec![x],
            },
        };
        let call_id = call.id;
        let p = d.paragraph(vec![a, code, b, call]);
        let mut failed = vec![];
        let layout = loop {
            let (snippet, map) = crate::serialize_block_open(&p, None, &[], &failed);
            let mut world = BridgeWorld::new();
            let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
            match compile_located(&mut world, &src) {
                Ok(doc) => break raw_layout(&world, &doc.pages()[0], offset).resolve(&map),
                Err(errors) => {
                    let blamed: Vec<_> = errors
                        .iter()
                        .filter_map(|e| e.at.iter().find(|&&at| at >= offset))
                        .filter_map(|at| map.innermost(at - offset))
                        .filter(|id| !failed.contains(id))
                        .collect();
                    assert!(!blamed.is_empty(), "{errors:?}\n{src}");
                    failed.extend(blamed);
                }
            }
        };
        failed.sort();
        assert_eq!(failed, [code_id, call_id]);
        let mut chars: Vec<usize> = layout
            .glyphs
            .iter()
            .filter(|g| g.node == code_id)
            .flat_map(|g| g.chars.clone())
            .collect();
        chars.sort();
        chars.dedup();
        assert_eq!(chars, (0..9).collect::<Vec<_>>(), "every char of nosuch(1)");
        assert!(layout.glyphs.iter().any(|g| g.node == x_id), "the body");

        // A block call: blamed, then its body renders.
        let x = d.text("x");
        let x_id = x.id;
        let body = d.paragraph(vec![x]);
        let env = d.env("nosuch", vec![body]);
        let (snippet, map) = crate::serialize_block(&env);
        let mut world = BridgeWorld::new();
        let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
        let errors = compile_located(&mut world, &src).unwrap_err();
        let at = errors[0].at.iter().find(|&&at| at >= offset).unwrap();
        assert_eq!(map.innermost(at - offset), Some(env.id));
        let (snippet, map) = crate::serialize_block_open(&env, None, &[], &[env.id]);
        let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
        let doc = compile(&mut world, &src).unwrap_or_else(|e| panic!("{e:?}\n{src}"));
        let layout = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
        assert!(layout.glyphs.iter().any(|g| g.node == x_id), "the body");

        // Code in a formula: blamed, then the rest of the formula renders.
        let (x, plus, code, y) = (d.ident("x"), d.sym("+"), d.code("nosuch(1)"), d.ident("y"));
        let (code_id, y_id) = (code.id, y.id);
        let formula = d.display(vec![x, plus, code, y]);
        let (snippet, map) = crate::serialize_block(&formula);
        let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
        let errors = compile_located(&mut world, &src).unwrap_err();
        let at = errors[0].at.iter().find(|&&at| at >= offset).unwrap();
        assert_eq!(map.innermost(at - offset), Some(code_id));
        let (snippet, map) = crate::serialize_block_open(&formula, None, &[], &[code_id]);
        let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
        let doc = compile(&mut world, &src).unwrap_or_else(|e| panic!("{e:?}\n{src}"));
        let layout = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
        assert!(layout.box_of(code_id).is_some(), "the source has a box");
        let (c, after) = (
            layout.box_of(code_id).unwrap(),
            layout.box_of(y_id).unwrap(),
        );
        assert!(after.x >= c.right() - 0.3, "after it: {c:?} {after:?}");
    }

    #[test]
    fn math_nodes_get_nested_boxes() {
        let mut d = Document::empty();
        let a = d.ident("a");
        let b = d.ident("b");
        let (aid, bid) = (a.id, b.id);
        let f = d.frac(vec![a], vec![b]);
        let fid = f.id;
        let MathKind::Frac { num, den } = &f.kind else {
            unreachable!()
        };
        let (nid, did) = (num.id, den.id);
        let block = d.display(vec![f]);
        let l = layout_of(&block);

        let (fa, fb, ff) = (
            l.box_of(aid).unwrap(),
            l.box_of(bid).unwrap(),
            l.box_of(fid).unwrap(),
        );
        assert!(
            fa.bottom() <= fb.y + 1.0,
            "numerator above denominator: {fa:?} {fb:?}"
        );
        assert!(ff.contains(fa.x + fa.w / 2.0, fa.y + fa.h / 2.0));
        assert!(ff.contains(fb.x + fb.w / 2.0, fb.y + fb.h / 2.0));
        assert_eq!(l.box_of(nid), Some(fa));
        assert_eq!(l.box_of(did), Some(fb));
        assert_eq!(l.hit(fb.x + fb.w / 2.0, fb.y + fb.h / 2.0), Some(bid));
        // Display math is centred on the 300pt page.
        assert!(ff.x > 100.0 && ff.right() < 200.0);
    }

    #[test]
    fn empty_slots_have_geometry() {
        let mut d = Document::empty();
        let f = d.frac(vec![], vec![]);
        let MathKind::Frac { num, den } = &f.kind else {
            unreachable!()
        };
        let (nid, did) = (num.id, den.id);
        let block = d.display(vec![f]);
        let l = layout_of(&block);
        let (n, dn) = (
            l.box_of(nid).expect("numerator slot box"),
            l.box_of(did).expect("denominator slot box"),
        );
        assert!(n.w > 2.0 && n.h > 2.0, "{n:?}");
        assert!(n.bottom() <= dn.y + 1.0);
    }

    /// A matrix's cells, empty ones too, have boxes in their places (an
    /// empty cell ending a row keeps the row's end).
    #[test]
    fn matrix_cells_have_boxes() {
        let mut d = Document::empty();
        let cells: Vec<_> = ["a", "", "c", ""]
            .iter()
            .map(|s| {
                let nodes = if s.is_empty() {
                    vec![]
                } else {
                    vec![d.ident(s)]
                };
                d.row(nodes)
            })
            .collect();
        let ids: Vec<_> = cells.iter().map(|c| c.id).collect();
        let mut m = d.call("mat", cells);
        if let MathKind::Call { rows, .. } = &mut m.kind {
            *rows = vec![2];
        }
        let block = d.display(vec![m]);
        let l = layout_of(&block);
        let b: Vec<_> = ids
            .iter()
            .map(|id| l.box_of(*id).expect("cell box"))
            .collect();
        assert!(b[0].right() <= b[1].x && b[2].right() <= b[3].x, "{b:?}");
        assert!(b[0].bottom() <= b[2].y && b[1].bottom() <= b[3].y, "{b:?}");
    }

    /// Paired brackets grow with their content, as in plain Typst.
    #[test]
    fn brackets_scale_around_fractions() {
        let height_of_open = |tall: bool, open: &str, close: &str| {
            let mut d = Document::empty();
            let inner = if tall {
                let (a, b) = (d.ident("a"), d.ident("b"));
                d.frac(vec![a], vec![b])
            } else {
                d.ident("a")
            };
            let (o, c) = (d.sym(open), d.sym(close));
            let oid = o.id;
            let block = d.display(vec![o, inner, c]);
            layout_of(&block).box_of(oid).expect("bracket box").h
        };
        for (open, close) in [("(", ")"), ("[", "]"), ("{", "}"), ("[", ")")] {
            let (small, big) = (
                height_of_open(false, open, close),
                height_of_open(true, open, close),
            );
            assert!(big > 1.4 * small, "{open}{close}: {small} → {big}");
        }
    }

    /// Operator names (`log`, `lim`) come from Typst's library; their glyphs
    /// must still map back to the node.
    #[test]
    fn operators_have_boxes() {
        for name in ["log", "lim", "sin", "max", "liminf"] {
            let mut d = Document::empty();
            let (x, op) = (d.ident("x"), d.ident(name));
            let (xid, oid) = (x.id, op.id);
            let block = d.display(vec![x, op]);
            let l = layout_of(&block);
            let (bx, bo) = (l.box_of(xid).unwrap(), l.box_of(oid).expect(name));
            assert!(bo.x > bx.right() - 0.1 && bo.w > 5.0, "{name}: {bo:?}");
        }
    }

    #[test]
    fn text_glyphs_map_to_chars() {
        let mut d = Document::empty();
        let t = d.text("a*b c");
        let tid = t.id;
        let block = d.paragraph(vec![t]);
        let l = layout_of(&block);
        let chars: Vec<_> = l
            .glyphs
            .iter()
            .filter(|g| g.node == tid)
            .map(|g| g.chars.clone())
            .collect();
        assert_eq!(chars, vec![0..1, 1..2, 2..3, 3..4, 4..5]);
        let xs: Vec<_> = l.glyphs.iter().map(|g| g.rect.x).collect();
        assert!(xs.windows(2).all(|w| w[0] < w[1]), "{xs:?}");
        assert!(l.height > 5.0 && l.baseline > 0.0);
    }
}
