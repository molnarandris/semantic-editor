//! Caret geometry: every caret position of a block with its place on the
//! rendered page. Built from the block's [`BlockLayout`]; no GTK here.
//!
//! Text positions come from glyph clusters (a ligature's width is split
//! evenly between its chars). Positions without a glyph (collapsed or
//! trailing spaces) are placed after the previous one. Math rows put a
//! position at the left edge of each node and after the last one, and the
//! middle of an empty slot; positions in a row span the row's height.

use model::{
    Block, BlockNode, CursorPath, Document, Inline, MathKind, MathNode, MathRow, NodeId, Step,
    Target,
};
use std::collections::HashMap;
use std::rc::Rc;
use typst_bridge::{BlockLayout, Rect};

/// Advance used for chars that produced no glyph, in pt (≈ a space at 11 pt).
const SPACE_PT: f64 = 3.7;
/// Width of a footnote's marker (a superscript number), in pt.
const FOOTNOTE_MARK_PT: f64 = 4.5;
/// How far an environment's outline lies outside its box, in pt.
pub(crate) const OUTLINE_PAD_PT: f64 = 3.0;
/// The caret just before/after an environment sits this far outside its box
/// (outside the outline), in pt.
const EDGE_GAP_PT: f64 = OUTLINE_PAD_PT + 1.5;
/// Caret extent for a block without content, in pt.
const EMPTY_TOP_PT: f64 = 0.0;
const EMPTY_BOTTOM_PT: f64 = 11.0;
/// Two stops belong to the same line if their baselines differ less.
const LINE_TOLERANCE_PT: f64 = 2.0;

/// One caret position, in block coordinates (pt).
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub cursor: CursorPath,
    pub x: f64,
    pub top: f64,
    pub bottom: f64,
    /// Baseline of the line, used to group stops into lines.
    pub line: f64,
    /// 0 in text, 1 in a formula's top row, +1 per structure level.
    pub depth: usize,
    /// Just before/after an environment (outside it): Home/End stay inside.
    pub edge: bool,
    /// In the options tab of a math call (above it): line moves, Home/End
    /// and clicks on the page never reach it (see [`tab_hit`]).
    pub tab: bool,
}

/// A math call's options tab, in pt: its inner padding, its font size and
/// the advance of one char (its text is drawn char by char at these
/// places).
pub const PILL_PAD_PT: f64 = 4.0;
pub const PILL_FONT_PT: f64 = 7.5;
pub const PILL_CHAR_PT: f64 = 4.6;

/// All caret positions of a block, in document order.
pub fn stops(block: &BlockNode, layout: Option<&BlockLayout>) -> Vec<Stop> {
    let Some(l) = layout else {
        return vec![empty_stop(block, None)];
    };
    let parts: Vec<Rc<[Stop]>> = (0..part_ids(block).len())
        .map(|k| part_stops(block, k, l).into())
        .collect();
    assemble(block, &parts, l)
}

/// The one stop of a block not rendered yet, or without text (an empty
/// paragraph or heading): at the start of its first leaf.
fn empty_stop(block: &BlockNode, layout: Option<&BlockLayout>) -> Stop {
    let mut block = block;
    while let Some(first) = block.kind.body().and_then(|b| b.first()) {
        block = first;
    }
    let start = match block.kind.own_inlines() {
        Some(_) => vec![Step::Index(0)],
        None => vec![],
    };
    let baseline = layout.map_or(EMPTY_BOTTOM_PT * 0.8, |l| l.baseline.max(1.0));
    // An empty heading still shows its number: typed text goes after it.
    let x = layout
        .and_then(|l| l.box_of(block.id))
        .map_or(0.0, |r| r.right() + SPACE_PT);
    Stop {
        cursor: CursorPath {
            block: block.id,
            path: start,
            offset: 0,
        },
        x,
        top: EMPTY_TOP_PT,
        bottom: EMPTY_BOTTOM_PT,
        line: baseline,
        depth: 0,
        edge: false,
        tab: false,
    }
}

fn stop(
    block: &BlockNode,
    path: Vec<Step>,
    offset: usize,
    x: f64,
    top: f64,
    bottom: f64,
    line: f64,
) -> Stop {
    Stop {
        cursor: CursorPath {
            block: block.id,
            path,
            offset,
        },
        x,
        top,
        bottom,
        line,
        depth: 0,
        edge: false,
        tab: false,
    }
}

fn cursor(block: &BlockNode, path: Vec<Step>, offset: usize) -> CursorPath {
    CursorPath {
        block: block.id,
        path,
        offset,
    }
}

/// Stops of a math row and, recursively, of the rows inside its nodes.
fn row_stops(
    block: &BlockNode,
    path: Vec<Step>,
    row: &MathRow,
    l: &BlockLayout,
    line: f64,
    depth: usize,
    out: &mut Vec<Stop>,
) {
    let Some(rb) = l.box_of(row.id) else {
        return;
    };
    let (top, bottom) = (rb.y, rb.bottom());
    let at = |path: Vec<Step>, offset, x| Stop {
        depth,
        ..stop(block, path, offset, x, top, bottom, line)
    };
    if row.nodes.is_empty() {
        out.push(at(path, 0, rb.x + rb.w / 2.0));
        return;
    }
    // Lines of a multi-line formula (split at `\\`): each stop takes the
    // height of its line, and its baseline is moved down with the line. An
    // empty line is the placeholder written with the break before it.
    let breaks: Vec<&MathNode> = row
        .nodes
        .iter()
        .filter(|n| n.kind == MathKind::Linebreak)
        .collect();
    let lines: Vec<Rect> = row
        .nodes
        .split(|n| n.kind == MathKind::Linebreak)
        .enumerate()
        .map(|(i, nodes)| {
            nodes
                .iter()
                .filter_map(|n| l.box_of(n.id))
                .reduce(|a, b| a.union(&b))
                .or_else(|| i.checked_sub(1).and_then(|b| l.box_of(breaks[b].id)))
                .unwrap_or(rb)
        })
        .collect();
    let at_line = |path: Vec<Step>, offset, x, i: usize| {
        let r = lines[i];
        Stop {
            depth,
            ..stop(
                block,
                path,
                offset,
                x,
                r.y,
                r.bottom(),
                line + r.y - lines[0].y,
            )
        }
    };
    // A formula in text that Typst wrapped onto the next line (no `\\`):
    // each stop takes the height and baseline of its own line, not the
    // whole formula's. A node starting left of the one before it starts a
    // line.
    let mut wrap_of = vec![0; row.nodes.len()];
    let mut wraps: Vec<Rect> = vec![];
    if lines.len() == 1 {
        let mut prev: Option<Rect> = None;
        for (k, node) in row.nodes.iter().enumerate() {
            if let Some(b) = l.box_of(node.id) {
                match (prev, wraps.last_mut()) {
                    (Some(p), Some(w)) if b.x >= p.x - 1.0 => *w = w.union(&b),
                    _ => wraps.push(b),
                }
                prev = Some(b);
            }
            wrap_of[k] = wraps.len().saturating_sub(1);
        }
    }
    let wrapped = wraps.len() > 1;
    let wrap_lines: Vec<f64> = wraps.iter().map(|r| l.line_near(*r)).collect();
    let at_wrap = |path: Vec<Step>, offset, x, g: usize| {
        let r = wraps[g];
        Stop {
            depth,
            ..stop(block, path, offset, x, r.y, r.bottom(), wrap_lines[g])
        }
    };
    // The caret is as tall as the row's atoms on its line, taller only
    // right next to something taller (`sum_(i,j)` with its limits, a
    // fraction): not the whole line's height everywhere.
    let mut line_of = vec![0; row.nodes.len()];
    let mut n = 0;
    for (k, node) in row.nodes.iter().enumerate() {
        line_of[k] = if wrapped { wrap_of[k] } else { n };
        n += usize::from(node.kind == MathKind::Linebreak);
    }
    let group_count = line_of.iter().max().map_or(1, |m| m + 1);
    let mut atoms: Vec<Option<Rect>> = vec![None; group_count];
    for (k, node) in row.nodes.iter().enumerate() {
        if node.children().is_empty()
            && node.kind != MathKind::Linebreak
            && let Some(b) = l.box_of(node.id)
        {
            let g = &mut atoms[line_of[k]];
            *g = Some(g.map_or(b, |a| a.union(&b)));
        }
    }
    let local = |s: &mut Stop, k: usize| {
        let g = line_of[k.min(row.nodes.len() - 1)];
        let near = [k.checked_sub(1), Some(k)]
            .into_iter()
            .flatten()
            .filter(|&j| j < row.nodes.len() && line_of[j] == g)
            .filter(|&j| row.nodes[j].kind != MathKind::Linebreak)
            .filter_map(|j| l.box_of(row.nodes[j].id));
        if let Some(r) = near.chain(atoms[g]).reduce(|a, b| a.union(&b)) {
            s.top = r.y.max(s.top);
            s.bottom = r.bottom().min(s.bottom);
        }
    };
    let mut i = 0;
    let mut right = rb.x;
    for (k, node) in row.nodes.iter().enumerate() {
        let brk = node.kind == MathKind::Linebreak;
        // A break's box is the placeholder of the empty line after it.
        let r = l.box_of(node.id).filter(|_| !brk);
        let x = r.map_or(right, |r| r.x);
        out.push(if lines.len() > 1 {
            at_line(path.clone(), k, x, i)
        } else if wrapped {
            at_wrap(path.clone(), k, x, wrap_of[k])
        } else {
            at(path.clone(), k, x)
        });
        local(out.last_mut().expect("just pushed"), k);
        if brk {
            i += 1;
            let empty = row
                .nodes
                .get(k + 1)
                .is_none_or(|n| n.kind == MathKind::Linebreak);
            right = if empty {
                lines[i].x + lines[i].w / 2.0
            } else {
                lines[i].x
            };
        }
        if let Some(r) = r {
            right = r.right();
        }
        if let Some(source) = node.kind.chars() {
            let mut p = path.clone();
            p.extend([Step::Index(k), Step::Chars]);
            let before = out.last().expect("the stop before the atom");
            let base = before.line;
            // Not rendered yet (just typed): all at the stop before it.
            let at_before = Rect {
                x: before.x,
                y: before.top,
                w: 0.0,
                h: before.bottom - before.top,
            };
            let n = source.chars().count();
            let place = |offset, x, g: Rect, baseline| Stop {
                depth: depth + 1,
                ..stop(block, p.clone(), offset, x, g.y, g.bottom(), baseline)
            };
            out.extend(code_stops(
                node.id,
                n,
                l,
                r.unwrap_or(at_before),
                base,
                place,
            ));
        }
        if let Some(opts) = node.kind.tab() {
            let mut p = path.clone();
            p.extend([Step::Index(k), Step::Opts]);
            let call = r.or_else(|| {
                node.children()
                    .iter()
                    .filter_map(|(_, c)| l.box_of(c.id))
                    .reduce(|a, b| a.union(&b))
            });
            let base = out.last().map_or(line, |s| s.line);
            out.extend(tab_stops(
                block,
                p,
                opts,
                call.unwrap_or(rb),
                base,
                depth + 1,
            ));
        }
        // Inside a node: the baseline of the node's line.
        let child_line = if wrapped {
            wrap_lines[wrap_of[k]]
        } else if lines.len() > 1 {
            line + lines[i].y - lines[0].y
        } else {
            line
        };
        for (step, child) in node.children() {
            let mut p = path.clone();
            p.extend([Step::Index(k), step]);
            row_stops(block, p, child, l, child_line, depth + 1, out);
        }
    }
    out.push(if lines.len() > 1 {
        at_line(path, row.nodes.len(), right, i)
    } else if wrapped {
        at_wrap(path, row.nodes.len(), right, wraps.len() - 1)
    } else {
        at(path, row.nodes.len(), right)
    });
    local(out.last_mut().expect("just pushed"), row.nodes.len());
}

/// The stops in the source of code atom `id` (`len` chars), made by
/// `place(offset, x, height, baseline)`: where its glyphs put each char
/// once it is rendered open, else spread over its box `r` on `line` (the
/// render before it opened).
fn code_stops(
    id: model::NodeId,
    len: usize,
    l: &BlockLayout,
    r: Rect,
    line: f64,
    place: impl Fn(usize, f64, Rect, f64) -> Stop,
) -> Vec<Stop> {
    let mut slots: Vec<Option<Stop>> = vec![None; len + 1];
    for g in l.glyphs_of(id) {
        let n = g.chars.len().max(1);
        for k in 0..=n {
            let x = g.rect.x + g.rect.w * k as f64 / n as f64;
            if let Some(slot) = slots.get_mut(g.chars.start + k) {
                slot.get_or_insert(place(g.chars.start + k, x, g.rect, g.baseline));
            }
        }
    }
    slots
        .into_iter()
        .enumerate()
        .map(|(k, s)| {
            s.unwrap_or_else(|| {
                let x = r.x + r.w * k as f64 / len.max(1) as f64;
                place(k, x, r, line)
            })
        })
        .collect()
}

/// The options tab of a math call: on the top edge of its outline (which
/// lies [`CALL_PAD_PT`] outside the call's box), its text drawn char by
/// char at its positions like a label pill's. Its stops keep the formula's
/// baseline `line`, so they belong to its line.
pub const CALL_PAD_PT: f64 = 2.0;
pub const TAB_HEIGHT_PT: f64 = 9.0;
/// The tab's text baseline above its bottom edge.
pub const TAB_DESCENT_PT: f64 = 2.5;

/// The tab's box for a call whose box is `call`.
pub fn tab_rect(call: Rect, chars: usize) -> Rect {
    let bottom = call.y - CALL_PAD_PT;
    Rect {
        x: call.x - CALL_PAD_PT,
        y: bottom - TAB_HEIGHT_PT,
        w: chars.max(1) as f64 * PILL_CHAR_PT + 2.0 * PILL_PAD_PT,
        h: TAB_HEIGHT_PT,
    }
}

fn tab_stops(
    block: &BlockNode,
    path: Vec<Step>,
    opts: &str,
    call: Rect,
    line: f64,
    depth: usize,
) -> Vec<Stop> {
    let r = tab_rect(call, opts.chars().count());
    (0..=opts.chars().count())
        .map(|k| Stop {
            depth,
            tab: true,
            ..stop(
                block,
                path.clone(),
                k,
                r.x + PILL_PAD_PT + k as f64 * PILL_CHAR_PT,
                r.y + 1.0,
                r.bottom() - 1.0,
                line,
            )
        })
        .collect()
}

/// The stop of the options tab at `(x, y)`, among the tab stops of the
/// call in `block` whose options path is `path` (the tab shown).
pub fn tab_hit<'a>(
    stops: &'a [Stop],
    block: model::NodeId,
    path: &[Step],
    x: f64,
    y: f64,
) -> Option<&'a Stop> {
    let tab: Vec<&Stop> = stops
        .iter()
        .filter(|s| s.tab && s.cursor.block == block && s.cursor.path == path)
        .collect();
    let (first, last) = (tab.first()?, tab.last()?);
    let inside = y >= first.top - 1.0
        && y <= first.bottom + 1.0
        && x >= first.x - PILL_PAD_PT
        && x <= last.x.max(first.x + PILL_CHAR_PT) + PILL_PAD_PT;
    inside.then(|| {
        tab.into_iter()
            .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
    })?
}

/// The stops of `block` in layout `l`: the whole rendered block (`top`), or
/// a block inside an environment, whose stops come from the environment's
/// layout.
fn block_stops(block: &BlockNode, l: &BlockLayout, top: bool) -> Vec<Stop> {
    match &block.kind {
        Block::Paragraph(inlines) | Block::Heading { inlines, .. } | Block::Caption(inlines) => {
            inline_stops(block, inlines, l)
        }
        Block::DisplayMath(row) => {
            // The baseline of its first line: the stops of the lines after
            // a `\` are moved down from it.
            let first = row
                .nodes
                .split(|n| n.kind == MathKind::Linebreak)
                .next()
                .and_then(|nodes| {
                    nodes
                        .iter()
                        .filter_map(|n| l.box_of(n.id))
                        .reduce(|a, b| a.union(&b))
                });
            let line = match (top, first.or_else(|| l.box_of(block.id))) {
                (false, Some(r)) => l.line_near(r),
                _ => l.baseline,
            };
            let mut v = vec![];
            row_stops(block, vec![], row, l, line, 1, &mut v);
            v
        }
        Block::RawTypst(text)
        | Block::Diagram(text)
        | Block::Bibliography(text)
        | Block::Title(text) => {
            let n = text.chars().count();
            let r = match (top, l.box_of(block.id)) {
                (true, _) => Rect {
                    x: 0.0,
                    y: 0.0,
                    w: l.width,
                    h: l.height,
                },
                (false, Some(r)) => r,
                (false, None) => return vec![],
            };
            let line = if top { l.baseline } else { r.bottom() };
            vec![
                stop(block, vec![], 0, r.x, r.y, r.bottom(), line),
                stop(block, vec![], n, r.right(), r.y, r.bottom(), line),
            ]
        }
        // A picture: its box (or the page), its options tab on top.
        Block::Image { path, opts } => {
            let r = match (l.box_of(block.id), top) {
                (Some(r), _) => r,
                (None, true) => Rect {
                    x: 0.0,
                    y: 0.0,
                    w: l.width,
                    h: l.height,
                },
                (None, false) => return vec![],
            };
            let n = path.chars().count();
            let mut out = vec![
                stop(block, vec![], 0, r.x, r.y, r.bottom(), r.bottom()),
                stop(block, vec![], n, r.right(), r.y, r.bottom(), r.bottom()),
            ];
            out.extend(tab_stops(block, vec![Step::Opts], opts, r, r.bottom(), 1));
            out
        }
        Block::Item { term, body, .. } => {
            let mut out = inline_stops(block, term, l);
            out.extend(body.iter().flat_map(|b| block_stops(b, l, false)));
            out
        }
        Block::Env { title, body, .. } => {
            let mut inner = inline_stops(block, title, l);
            inner.extend(body.iter().flat_map(|b| block_stops(b, l, false)));
            let r = match (top, l.box_of(block.id)) {
                (true, _) => Rect {
                    x: 0.0,
                    y: 0.0,
                    w: l.width,
                    h: l.height,
                },
                (false, Some(r)) => r,
                (false, None) => return inner,
            };
            with_edges(block, r, inner)
        }
    }
}

/// Environment `block`'s stops `inner` with the stops just before and
/// after it, outside its outline (box `r`): on its first and last line.
fn with_edges(block: &BlockNode, r: Rect, inner: Vec<Stop>) -> Vec<Stop> {
    let (Some(first), Some(last)) = (inner.first(), inner.last()) else {
        return inner;
    };
    let edge = |offset, x, s: &Stop| Stop {
        edge: true,
        ..stop(block, vec![], offset, x, s.top, s.bottom, s.line)
    };
    let before = edge(0, r.x - EDGE_GAP_PT, first);
    let after = edge(1, r.right() + EDGE_GAP_PT, last);
    let mut out = vec![before];
    out.extend(inner);
    out.push(after);
    out
}

/// The parts of a top-level block's stops, each computed on its own (so
/// only the part an edit changed is computed again): an environment's or
/// item's title or term, then each block of its body; any other block is
/// one part. Each part by the id of the block it follows (its revision
/// says when it changed): the title's or term's by the container's.
pub fn part_ids(block: &BlockNode) -> Vec<NodeId> {
    let body = match &block.kind {
        Block::Env { body, .. } | Block::Item { body, .. } => body,
        _ => return vec![block.id],
    };
    std::iter::once(block.id)
        .chain(body.iter().map(|b| b.id))
        .collect()
}

/// Part `k` of top-level block `block`'s stops (see [`part_ids`]).
pub fn part_stops(block: &BlockNode, k: usize, l: &BlockLayout) -> Vec<Stop> {
    match (&block.kind, k) {
        (Block::Env { title: inlines, .. } | Block::Item { term: inlines, .. }, 0) => {
            inline_stops(block, inlines, l)
        }
        (Block::Env { body, .. } | Block::Item { body, .. }, k) => {
            body.get(k - 1).map_or(vec![], |b| block_stops(b, l, false))
        }
        _ => block_stops(block, l, true),
    }
}

/// The part of top-level block `block` the caret at `cursor` is in, if
/// it is in one (not at an environment's edge).
pub fn part_of(block: &BlockNode, cursor: &CursorPath) -> Option<usize> {
    let Some(body) = block.kind.body() else {
        return Some(0);
    };
    if cursor.block == block.id {
        // In the title or term; at an edge (no path) in none.
        return (!cursor.path.is_empty()).then_some(0);
    }
    body.iter()
        .position(|b| b.contains(cursor.block))
        .map(|k| k + 1)
}

/// All caret positions of top-level block `block` from its parts (see
/// [`part_ids`]), in document order.
pub fn assemble(block: &BlockNode, parts: &[Rc<[Stop]>], l: &BlockLayout) -> Vec<Stop> {
    let inner: Vec<Stop> = parts.iter().flat_map(|p| p.iter().cloned()).collect();
    let out = match &block.kind {
        Block::Env { .. } => {
            let page = Rect {
                x: 0.0,
                y: 0.0,
                w: l.width,
                h: l.height,
            };
            with_edges(block, page, inner)
        }
        _ => inner,
    };
    match out.is_empty() {
        true => vec![empty_stop(block, Some(l))],
        false => out,
    }
}

fn inline_stops(block: &BlockNode, inlines: &[model::InlineNode], l: &BlockLayout) -> Vec<Stop> {
    list_stops(block, &[], inlines, l)
}

/// The stops of an inline list at `prefix` (a block's, or an inline call's
/// body).
fn list_stops(
    block: &BlockNode,
    prefix: &[Step],
    inlines: &[model::InlineNode],
    l: &BlockLayout,
) -> Vec<Stop> {
    let at = |i: usize| {
        let mut p = prefix.to_vec();
        p.push(Step::Index(i));
        p
    };
    // Per text inline: stop by char offset.
    let mut per: Vec<Vec<Option<Stop>>> = inlines
        .iter()
        .map(|i| match &i.kind {
            Inline::Text(s) | Inline::Raw(s) => vec![None; s.chars().count() + 1],
            Inline::Math(_) | Inline::Call { .. } | Inline::Ref(_) | Inline::Code(_) => vec![],
        })
        .collect();

    // Per formula or call: the stops inside it.
    let mut inner: Vec<Vec<Stop>> = vec![vec![]; inlines.len()];

    for (i, inline) in inlines.iter().enumerate() {
        let path = at(i);
        match &inline.kind {
            Inline::Call { name, body, .. } => {
                let mut p = path.clone();
                p.push(Step::Body);
                inner[i] = list_stops(block, &p, body, l);
                // A footnote's text is under the paragraph: just after it is
                // after its marker, on the line it is called from.
                let mark = per
                    .get(i.wrapping_sub(1))
                    .and_then(|v| v.last().cloned().flatten())
                    .filter(|_| name == "footnote");
                if let (Some(mark), Some(slot)) =
                    (mark, per.get_mut(i + 1).and_then(|v| v.first_mut()))
                {
                    slot.get_or_insert(Stop {
                        cursor: cursor(block, at(i + 1), 0),
                        x: mark.x + FOOTNOTE_MARK_PT,
                        ..mark
                    });
                }
                // Just before and after it: where its text starts and ends.
                let (first, last) = match (inner[i].first(), inner[i].last()) {
                    (Some(f), Some(e)) => (f.clone(), e.clone()),
                    _ => {
                        let Some(r) = l.box_of(inline.id) else {
                            continue;
                        };
                        let s = stop(block, vec![], 0, r.x, r.y, r.bottom(), l.line_near(r));
                        let e = Stop {
                            x: r.right(),
                            ..s.clone()
                        };
                        (s, e)
                    }
                };
                if i > 0 {
                    let offset = per[i - 1].len().saturating_sub(1);
                    let s = Stop {
                        cursor: cursor(block, at(i - 1), offset),
                        depth: 0,
                        ..first
                    };
                    if let Some(slot) = per[i - 1].last_mut() {
                        slot.get_or_insert(s);
                    }
                }
                if let Some(slot) = per.get_mut(i + 1).and_then(|v| v.first_mut()) {
                    let s = Stop {
                        cursor: cursor(block, at(i + 1), 0),
                        depth: 0,
                        ..last
                    };
                    slot.get_or_insert(s);
                }
            }
            Inline::Text(_) | Inline::Raw(_) => {
                let slots = &mut per[i];
                let glyphs = l.glyphs_of(inline.id);
                // A position takes the glyph that starts there (so a wrapped
                // line's first char wins over the previous line's end).
                let mut ends = vec![];
                for g in glyphs {
                    let n = g.chars.len().max(1);
                    for k in 0..n {
                        let x = g.rect.x + g.rect.w * k as f64 / n as f64;
                        let s = stop(
                            block,
                            path.clone(),
                            g.chars.start + k,
                            x,
                            g.rect.y,
                            g.rect.bottom(),
                            g.baseline,
                        );
                        if let Some(slot) = slots.get_mut(g.chars.start + k) {
                            slot.get_or_insert(s);
                        }
                    }
                    let s = stop(
                        block,
                        path.clone(),
                        g.chars.end,
                        g.rect.right(),
                        g.rect.y,
                        g.rect.bottom(),
                        g.baseline,
                    );
                    ends.push(s);
                }
                for s in ends {
                    if let Some(slot) = slots.get_mut(s.cursor.offset) {
                        slot.get_or_insert(s);
                    }
                }
                // Inline code: the texts around it end and start at its box.
                if let (Inline::Raw(_), Some(r)) = (&inline.kind, l.box_of(inline.id)) {
                    let line = l.line_near(r);
                    if i > 0 {
                        let offset = per[i - 1].len().saturating_sub(1);
                        let s = stop(block, at(i - 1), offset, r.x, r.y, r.bottom(), line);
                        if let Some(slot) = per[i - 1].last_mut() {
                            slot.get_or_insert(s);
                        }
                    }
                    if let Some(slot) = per.get_mut(i + 1).and_then(|v| v.first_mut()) {
                        let s = stop(block, at(i + 1), 0, r.right(), r.y, r.bottom(), line);
                        slot.get_or_insert(s);
                    }
                }
            }
            // A formula, or a reference or code piece (an atom): the texts
            // around it end and start at its box.
            Inline::Math(_) | Inline::Ref(_) | Inline::Code(_) => {
                let Some(r) = l.box_of(inline.id) else {
                    continue;
                };
                let line = l.line_near(r);
                if let Inline::Math(row) = &inline.kind {
                    row_stops(block, path.clone(), row, l, line, 1, &mut inner[i]);
                }
                // Just before and after it: where its first and last stops
                // are (a formula wrapped onto the next line ends there).
                let ends = |first: bool| {
                    let mut own = inner[i].iter().filter(|s| s.cursor.path == path);
                    let s = if first { own.next() } else { own.next_back() };
                    s.map(|s| (s.x, s.top, s.bottom, s.line))
                };
                let (x0, top0, bottom0, line0) = ends(true).unwrap_or((r.x, r.y, r.bottom(), line));
                let (x1, top1, bottom1, line1) =
                    ends(false).unwrap_or((r.right(), r.y, r.bottom(), line));
                if i > 0 {
                    let offset = per[i - 1].len().saturating_sub(1);
                    let s = stop(block, at(i - 1), offset, x0, top0, bottom0, line0);
                    if let Some(slot) = per[i - 1].last_mut() {
                        slot.get_or_insert(s);
                    }
                }
                if let Some(slot) = per.get_mut(i + 1).and_then(|v| v.first_mut()) {
                    let s = stop(block, at(i + 1), 0, x1, top1, bottom1, line1);
                    slot.get_or_insert(s);
                }
            }
        }
    }

    // Fill positions without a glyph from their neighbours.
    let mut out = vec![];
    for (slots, inner) in per.into_iter().zip(inner) {
        out.extend(inner);
        let mut filled: Vec<Option<Stop>> = slots.clone();
        for k in 1..filled.len() {
            if filled[k].is_none()
                && let Some(prev) = filled[k - 1].clone()
            {
                filled[k] = Some(Stop {
                    cursor: CursorPath {
                        offset: k,
                        ..prev.cursor.clone()
                    },
                    x: prev.x + SPACE_PT,
                    ..prev
                });
            }
        }
        for k in (0..filled.len().saturating_sub(1)).rev() {
            if filled[k].is_none()
                && let Some(next) = filled[k + 1].clone()
            {
                filled[k] = Some(Stop {
                    cursor: CursorPath {
                        offset: k,
                        ..next.cursor.clone()
                    },
                    x: next.x - SPACE_PT,
                    ..next
                });
            }
        }
        out.extend(filled.into_iter().flatten());
    }
    out
}

/// A mark over the formula being edited, where the render shows nothing:
/// an alignment point (`&`, a thin line between its neighbours) or a line
/// break (`\\`, after the end of its line). Drawn by the widget: in the
/// render a mark would change the formula's spacing (measured).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Align { x: f64, top: f64, bottom: f64 },
    Break { x: f64, top: f64, bottom: f64 },
}

/// The marks of the formula the caret is in (a display formula, or the
/// inline formula holding it), from the stops of its block; none when the
/// caret is not in a formula.
pub fn formula_marks(doc: &Document, caret: &CursorPath, stops: &[Stop]) -> Vec<Mark> {
    let Some(block) = doc.block(caret.block) else {
        return vec![];
    };
    let is_row = |path: &[Step]| matches!(doc.walk(block, path), Ok(Target::Row { .. }));
    // The path to the formula: none for display math, else through the
    // inline calls to the inline formula.
    let formula = match doc.inline_at(block, &caret.path) {
        _ if is_row(&[]) => &[][..],
        Some(at) if is_row(&caret.path[..at.prefix + 1]) => &caret.path[..at.prefix + 1],
        _ => return vec![],
    };
    let mut out = vec![];
    for s in stops {
        let c = &s.cursor;
        if c.block != caret.block || !c.path.starts_with(formula) {
            continue;
        }
        let Ok(Target::Row { row }) = doc.walk(block, &c.path) else {
            continue;
        };
        match row.nodes.get(c.offset).map(|n| &n.kind) {
            Some(MathKind::Align) => {
                let next = stops
                    .iter()
                    .find(|t| t.cursor.path == c.path && t.cursor.offset == c.offset + 1)
                    .map_or(s.x, |t| t.x);
                out.push(Mark::Align {
                    x: (s.x + next) / 2.0,
                    top: s.top,
                    bottom: s.bottom,
                });
            }
            Some(MathKind::Linebreak) => out.push(Mark::Break {
                x: s.x,
                top: s.top,
                bottom: s.bottom,
            }),
            _ => {}
        }
    }
    out
}

/// The outline of an inline call, inline code, or code or text in a
/// formula in `block`, given the path prefix of the positions inside it
/// (see `Editor::call_focus`): one box per line its text spans, from the
/// stops inside it (top, bottom and the extent of each line).
pub fn call_outline(stops: &[Stop], block: model::NodeId, body: &[Step]) -> Vec<Rect> {
    let inside: Vec<Stop> = stops
        .iter()
        .filter(|s| s.cursor.block == block && s.cursor.path.starts_with(body) && !s.tab)
        .cloned()
        .collect();
    // Code or text in a formula: from just before the atom (before the
    // `#` of open code), the stop on the formula's line.
    let before = match body {
        [row @ .., Step::Index(k), Step::Chars] => stops
            .iter()
            .find(|s| s.cursor.block == block && s.cursor.path == row && s.cursor.offset == *k),
        _ => None,
    };
    let mut rects: Vec<Rect> = lines(&inside)
        .into_iter()
        .map(|line| {
            let (mut x0, mut x1) = (f64::MAX, f64::MIN);
            let (mut top, mut bottom) = (f64::MAX, f64::MIN);
            for &i in &line {
                let s = &inside[i];
                x0 = x0.min(s.x);
                x1 = x1.max(s.x);
                top = top.min(s.top);
                bottom = bottom.max(s.bottom);
            }
            Rect {
                x: x0,
                y: top,
                w: x1 - x0,
                h: bottom - top,
            }
        })
        .collect();
    if let (Some(edge), Some(first)) = (before, rects.first_mut())
        && edge.x < first.x
    {
        first.w += first.x - edge.x;
        first.x = edge.x;
    }
    rects
}

/// The contour of the boxes of a call's lines (top to bottom), each
/// widened by `pad`: one polygon around lines that overlap horizontally
/// (gaps between them closed), so a call over several lines gets one
/// outline, not overlapping boxes. Lines that do not overlap the line
/// before start a polygon of their own. Points go clockwise.
pub fn contour(rects: &[Rect], pad: f64) -> Vec<Vec<(f64, f64)>> {
    let boxes: Vec<(f64, f64, f64, f64)> = rects
        .iter()
        .map(|r| (r.x - pad, r.right() + pad, r.y - pad, r.bottom() + pad))
        .collect();
    let mut groups: Vec<Vec<(f64, f64, f64, f64)>> = vec![];
    for b in boxes {
        match groups.last_mut() {
            Some(g) if g.last().is_some_and(|p| b.0 < p.1 && p.0 < b.1) => g.push(b),
            _ => groups.push(vec![b]),
        }
    }
    groups
        .into_iter()
        .map(|mut g| {
            // Consecutive lines meet halfway between them.
            for i in 1..g.len() {
                let mid = (g[i - 1].3 + g[i].2) / 2.0;
                g[i - 1].3 = mid;
                g[i].2 = mid;
            }
            let mut right = vec![];
            for &(_, x1, top, bottom) in &g {
                right.push((x1, top));
                right.push((x1, bottom));
            }
            let mut left = vec![];
            for &(x0, _, top, bottom) in g.iter().rev() {
                left.push((x0, bottom));
                left.push((x0, top));
            }
            let mut points: Vec<(f64, f64)> = right.into_iter().chain(left).collect();
            points.dedup();
            // Drop points in the middle of a straight edge.
            let n = points.len();
            let keep: Vec<bool> = (0..n)
                .map(|i| {
                    let (a, p, b) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
                    !(a.0 == p.0 && p.0 == b.0 || a.1 == p.1 && p.1 == b.1)
                })
                .collect();
            points
                .into_iter()
                .zip(keep)
                .filter(|(_, k)| *k)
                .map(|(p, _)| p)
                .collect()
        })
        .collect()
}

/// The stop for a caret. If the layout lacks it (the block is being
/// rendered, its layout is older than its text: a new paragraph, a new
/// subscript, text typed past the old end), the stop of the nearest
/// position before it in reading order that the layout has. `positions`:
/// the caret's top-level block's, in reading order (`Document::positions`).
/// The caret is just after that stop: on its line or a line further when
/// typing, never in another paragraph.
pub fn find<'a>(
    stops: &'a [Stop],
    cursor: &CursorPath,
    positions: impl FnOnce() -> Vec<CursorPath>,
) -> Option<&'a Stop> {
    let (found, known) = find_shown(stops, cursor, positions);
    found.or_else(|| known.then(|| stops.first()).flatten())
}

/// The stop of `cursor`, else of the nearest earlier position shown (see
/// [`find`]); `None` if no earlier one is. And whether `cursor` is one of
/// `positions` (if it is not shown).
pub fn find_shown<'a>(
    stops: &'a [Stop],
    cursor: &CursorPath,
    positions: impl FnOnce() -> Vec<CursorPath>,
) -> (Option<&'a Stop>, bool) {
    if let Some(stop) = stops.iter().find(|s| s.cursor == *cursor) {
        return (Some(stop), true);
    }
    let positions = positions();
    let Some(at) = positions.iter().position(|p| p == cursor) else {
        return (None, false);
    };
    let mut shown: HashMap<&CursorPath, &Stop> = HashMap::new();
    for stop in stops {
        shown.entry(&stop.cursor).or_insert(stop);
    }
    let found = positions[..at]
        .iter()
        .rev()
        .find_map(|p| shown.get(p).copied());
    (found, true)
}

/// Lines of a block: indices into `stops`, grouped by baseline, top to bottom.
pub fn lines(stops: &[Stop]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..stops.len()).collect();
    order.sort_by(|&a, &b| stops[a].line.total_cmp(&stops[b].line));
    let mut out: Vec<Vec<usize>> = vec![];
    for i in order {
        match out.last_mut() {
            Some(line) if (stops[line[0]].line - stops[i].line).abs() < LINE_TOLERANCE_PT => {
                line.push(i)
            }
            _ => out.push(vec![i]),
        }
    }
    out
}

/// Penalty in pt per nesting level, so ties go to the outer position: for
/// line moves (prefer staying out of formulas) and for clicks (only ties).
const DEPTH_PT: f64 = 0.5;
const CLICK_DEPTH_PT: f64 = 0.01;

/// The stops of `line` that line moves and clicks reach: not those of an
/// options tab (clicks on those are found first).
fn reachable<'a>(stops: &'a [Stop], line: &[usize]) -> Vec<&'a Stop> {
    line.iter().map(|&i| &stops[i]).filter(|s| !s.tab).collect()
}

/// The stop of `line` closest to `x` (preferring shallower positions).
pub fn nearest_in_line<'a>(stops: &'a [Stop], line: &[usize], x: f64) -> Option<&'a Stop> {
    let dist = |s: &Stop| (s.x - x).abs() + DEPTH_PT * s.depth as f64;
    reachable(stops, line)
        .into_iter()
        .min_by(|a, b| dist(a).total_cmp(&dist(b)))
}

/// The first or last stop of a line.
pub fn line_edge<'a>(stops: &'a [Stop], line: &[usize], end: bool) -> Option<&'a Stop> {
    // Home/End stay inside an environment: its edges only on a line of
    // nothing else.
    let inside = line.iter().any(|&i| !stops[i].edge);
    let stops = line
        .iter()
        .map(|&i| &stops[i])
        .filter(|s| !s.tab && !(inside && s.edge));
    if end {
        stops.max_by(|a, b| a.x.total_cmp(&b.x))
    } else {
        stops.min_by(|a, b| a.x.total_cmp(&b.x))
    }
}

/// The caret position for a click at `(x, y)` in block coordinates: the
/// nearest line vertically, then the nearest position on it.
pub fn hit(stops: &[Stop], x: f64, y: f64) -> Option<&Stop> {
    let lines = lines(stops);
    let line = lines.iter().min_by(|a, b| {
        let key = |line: &Vec<usize>| {
            let top = line
                .iter()
                .map(|&i| stops[i].top)
                .fold(f64::INFINITY, f64::min);
            let bottom = line
                .iter()
                .map(|&i| stops[i].bottom)
                .fold(f64::NEG_INFINITY, f64::max);
            let outside = (top - y).max(y - bottom).max(0.0);
            (outside, (stops[line[0]].line - y).abs())
        };
        let (ka, kb) = (key(a), key(b));
        ka.0.total_cmp(&kb.0).then(ka.1.total_cmp(&kb.1))
    })?;
    // In a line, nested rows (numerator over denominator) share x ranges, so
    // the vertical distance to each position's own row counts too.
    let dist = |s: &Stop| {
        let dy = (s.top - y).max(y - s.bottom).max(0.0);
        (s.x - x).abs() + 2.0 * dy + CLICK_DEPTH_PT * s.depth as f64
    };
    reachable(stops, line)
        .into_iter()
        .min_by(|a, b| dist(a).total_cmp(&dist(b)))
}

/// The environment whose heading ("Theorem 2.1.", drawn by its function,
/// with no caret position of its own) is at `(x, y)`: on the line of its
/// first position inside, between its outline and that position.
pub fn heading_at(stops: &[Stop], x: f64, y: f64) -> Option<model::NodeId> {
    stops.windows(2).find_map(|w| {
        let (before, first) = (&w[0], &w[1]);
        let on_line = first.top - LINE_TOLERANCE_PT <= y && y <= first.bottom + LINE_TOLERANCE_PT;
        let heading = before.edge && before.cursor.offset == 0 && x > before.x && x < first.x - 1.0;
        (heading && on_line).then_some(before.cursor.block)
    })
}

/// The stop in `row` (the row's cursor: its block and path) nearest to `x`
/// (↑/↓ into a given row). The block too: an environment's stops are those
/// of all its blocks, and two formulas can have a row at the same path.
pub fn nearest_in_row<'a>(stops: &'a [Stop], row: &CursorPath, x: f64) -> Option<&'a Stop> {
    stops
        .iter()
        .filter(|s| s.cursor.block == row.block && s.cursor.path == row.path)
        .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Document, ListKind};
    use typst_bridge::{Around, BridgeWorld, block_document, compile, raw_layout, serialize_block};

    /// The stops follow the model's positions: a figure's caption's text
    /// under its body, an environment's position after it last.
    #[test]
    fn stops_of_figures_and_environments() {
        let mut e = model::Editor::new(Document::new());
        e.insert_text("#figure Body");
        e.move_right();
        e.insert_text("Cap");
        let block = e.doc().blocks[0].clone();
        let l = layout_of(&block, 300.0);
        let s = super::stops(&block, Some(&l));
        let got: Vec<_> = s.iter().map(|s| s.cursor.clone()).collect();
        assert_eq!(got, e.doc().positions(&block));
        let caption = block.kind.body().unwrap()[1].id;
        let body_line = s
            .iter()
            .find(|s| s.cursor.block != caption && !s.edge)
            .unwrap()
            .line;
        assert!(
            s.iter()
                .any(|s| s.cursor.block == caption && s.line > body_line + 5.0)
        );
        // An environment: before the position after it.
        let mut e = model::Editor::new(Document::new());
        e.insert_text("#block x");
        let block = e.doc().blocks[0].clone();
        let l = layout_of(&block, 300.0);
        let s = super::stops(&block, Some(&l));
        let got: Vec<_> = s.iter().map(|s| s.cursor.clone()).collect();
        assert_eq!(got, e.doc().positions(&block));
    }

    /// Enter in an environment's paragraph, before the environment renders
    /// again: the old layout lacks the new paragraph, and the caret shows
    /// where the split was (the end of the first paragraph), not at the
    /// start of another paragraph further down (the view jumped there).
    #[test]
    fn caret_missing_from_old_layout_is_after_the_nearest_earlier_stop() {
        let mut e = model::Editor::new(Document::new());
        e.insert_text("#block First");
        e.enter();
        e.insert_text("Second");
        e.enter();
        e.insert_text("Third");
        let old = e.doc().blocks[0].clone();
        let layout = layout_of(&old, 300.0);
        let body = old.kind.body().unwrap();
        let first = body[0].id;
        let end_of_first = CursorPath {
            block: first,
            path: vec![Step::Index(0)],
            offset: "First".len(),
        };
        e.set_caret(end_of_first.clone());
        e.enter();
        let block = e.doc().blocks[0].clone();
        let new = block.kind.body().unwrap()[1].id;
        assert_eq!(e.caret().block, new);
        let s = super::stops(&block, Some(&layout));
        let found = super::find(&s, e.caret(), || e.doc().positions(&block)).unwrap();
        assert_eq!(found.cursor, end_of_first);
        // In the layout of the text, the caret's own stop.
        let s = super::stops(&block, Some(&layout_of(&block, 300.0)));
        let found = super::find(&s, e.caret(), || unreachable!()).unwrap();
        assert_eq!(found.cursor, *e.caret());
    }

    /// A `*` script on brackets (written `attach(..., t: *)`) has a box:
    /// the caret goes after it and the formula's frame covers it.
    #[test]
    fn star_script_on_brackets_has_a_box() {
        let right = |keys: &str| {
            let mut e = model::Editor::default();
            e.insert_text(keys);
            let block = e.doc().blocks[0].clone();
            let model::Block::Paragraph(p) = &block.kind else {
                unreachable!()
            };
            let l = layout_of(&block, 300.0);
            let last = super::stops(&block, Some(&l))
                .iter()
                .filter(|s| s.cursor.path.len() > 1)
                .map(|s| s.x)
                .fold(0.0, f64::max);
            (last, l.box_of(p[1].id).unwrap().right())
        };
        let (_, bare) = right("a $(x+y)");
        let (caret, frame) = right("a $(x+y)^*");
        assert!(frame > bare + 3.0, "{bare} → {frame}");
        assert!((caret - frame).abs() < 0.01, "{caret} {frame}");
    }

    /// ↑/↓ into a row (a script's base) stays in the caret's formula,
    /// though another formula of the same environment has a row at the same
    /// path nearer the column.
    #[test]
    fn row_moves_stay_in_their_formula() {
        let mut d = Document::empty();
        // Centred: the long formula's `A` far left, the short one's `B`
        // near the middle.
        let (a, i) = (d.ident("A"), d.ident("i"));
        let mut long = vec![d.scripts(vec![a], None, Some(vec![i]))];
        for name in ["x", "y", "z", "w"] {
            long.push(d.sym("+"));
            long.push(d.ident(name));
        }
        let one = d.display(long);
        let (b, j) = (d.ident("B"), d.ident("j"));
        let short = d.scripts(vec![b], None, Some(vec![j]));
        let two = d.display(vec![short]);
        let base = vec![Step::Index(0), Step::Base];
        let row = cursor(&one, base.clone(), 0);
        let env = d.env("proof", vec![one, two]);
        let mut world = BridgeWorld::new();
        let (snippet, map) = serialize_block(&env);
        let around = Around {
            header: "#let proof(body) = block(width: 100%, body)".into(),
            ..Around::default()
        };
        let (src, offset) = block_document(&around, &snippet, 300.0);
        let doc = compile(&mut world, &src).unwrap();
        let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
        let s = stops(&env, Some(&l));
        let at = |block| {
            s.iter()
                .find(|s| s.cursor.path == base && s.cursor.block == block)
                .unwrap()
                .x
        };
        let other = env.kind.body().unwrap()[1].id;
        let middle = at(other);
        assert!((middle - 150.0).abs() < 20.0 && at(row.block) < 120.0);
        let got = nearest_in_row(&s, &row, middle).unwrap();
        assert_eq!(got.cursor.block, row.block);
    }

    fn layout_of(block: &BlockNode, width: f64) -> BlockLayout {
        let mut world = BridgeWorld::new();
        let (snippet, map) = serialize_block(block);
        // An environment as a framed block.
        let around = Around {
            header: "#let lemma(body) = block(stroke: 0.5pt, inset: 4pt, body)".into(),
            ..Around::default()
        };
        let (src, offset) = block_document(&around, &snippet, width);
        let doc = compile(&mut world, &src).unwrap();
        raw_layout(&world, &doc.pages()[0], offset).resolve(&map)
    }

    /// What `BlockLayout::line_near` finds by its index, by scanning every
    /// glyph (as it did before the index).
    fn line_near_scanning(l: &BlockLayout, r: Rect) -> f64 {
        let cy = r.y + r.h / 2.0;
        let distance = |g: &typst_bridge::GlyphBox| {
            (g.rect.x - r.x)
                .abs()
                .min((g.rect.right() - r.right()).abs())
        };
        l.glyphs
            .iter()
            .filter(|g| g.rect.y <= cy && cy <= g.rect.bottom())
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .map_or(
                if l.glyphs.is_empty() {
                    l.baseline
                } else {
                    r.bottom()
                },
                |g| g.baseline,
            )
    }

    /// The layout's indexes find what a scan finds: each node's box and
    /// glyphs, and the line under every box, in a wrapped paragraph with
    /// formulas and in a multi-line display formula.
    #[test]
    fn layout_indexes_match_scans() {
        let mut d = Document::empty();
        let mut inlines = vec![];
        for k in 0..12 {
            inlines.push(d.text(&format!("Some words, then {k} ")));
            let x = d.ident("x");
            let two = d.num("2");
            let sup = d.scripts(vec![x], Some(vec![two]), None);
            inlines.push(d.math(vec![sup]));
        }
        let para = d.paragraph(inlines);
        let (a, b, br, c) = (
            d.ident("a"),
            d.sym("+"),
            d.node(MathKind::Linebreak),
            d.ident("c"),
        );
        let display = d.display(vec![a, b, br, c]);
        for block in [para, display] {
            let l = layout_of(&block, 200.0);
            assert!(!l.boxes.is_empty());
            for &(id, r) in &l.boxes {
                let first = l.boxes.iter().find(|(n, _)| *n == id).map(|(_, r)| *r);
                assert_eq!(l.box_of(id), first);
                let scanned: Vec<_> = l.glyphs.iter().filter(|g| g.node == id).collect();
                assert_eq!(l.glyphs_of(id).collect::<Vec<_>>(), scanned);
                assert_eq!(l.line_near(r), line_near_scanning(&l, r));
            }
        }
    }

    /// Stops made from parts (see [`part_ids`]) equal those of the whole
    /// block at once, and the caret's part alone finds what the whole
    /// block's stops find.
    #[test]
    fn parts_match_whole_blocks() {
        let mut d = Document::empty();
        let text = d.text("Let ");
        let (x, two) = (d.ident("x"), d.num("2"));
        let sup = d.scripts(vec![x], Some(vec![two]), None);
        let math = d.math(vec![sup]);
        let more = d.text(" be big, bigger than anything said before here.");
        let first = d.paragraph(vec![text, math, more]);
        let (a, b) = (d.ident("a"), d.ident("b"));
        let display = d.display(vec![a, b]);
        let then = d.text("Then it follows.");
        let second = d.paragraph(vec![then]);
        let lemma = d.env("lemma", vec![first.clone(), display.clone(), second]);
        let one = d.text("one item");
        let one = d.paragraph(vec![one]);
        let item = d.item(model::ListKind::Numbered, vec![one]);
        let empty = d.paragraph(vec![]);
        let empty_lemma = d.env("lemma", vec![empty.clone()]);
        for block in [lemma, item, first, display, empty, empty_lemma] {
            let l = layout_of(&block, 200.0);
            let mut whole = block_stops(&block, &l, true);
            if whole.is_empty() {
                whole.push(empty_stop(&block, Some(&l)));
            }
            assert_eq!(stops(&block, Some(&l)), whole, "{:?}", block.kind);
            for cursor in Document::empty().positions(&block) {
                let found = find(&whole, &cursor, || Document::empty().positions(&block));
                let Some(k) = part_of(&block, &cursor) else {
                    continue;
                };
                let part = part_stops(&block, k, &l);
                let positions = || Document::empty().positions(&block);
                if let Some(stop) = find_shown(&part, &cursor, positions).0 {
                    assert_eq!(Some(stop), found, "{cursor:?}");
                }
            }
        }
    }

    /// Code in a formula, open: a stop at every char of its source, in
    /// order, between the stops before and after the atom; the stops are
    /// the model's positions.
    #[test]
    fn stops_in_code_in_formulas() {
        let mut d = Document::empty();
        let (x, code, y) = (d.ident("x"), d.code("sym.dagger"), d.ident("y"));
        let id = code.id;
        let block = d.display(vec![x, code, y]);
        let (snippet, map) = typst_bridge::serialize_block_open(&block, None, &[id], &[]);
        let mut world = BridgeWorld::new();
        let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
        let doc = compile(&mut world, &src).unwrap();
        let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
        let s = super::stops(&block, Some(&l));
        let got: Vec<_> = s.iter().map(|s| s.cursor.clone()).collect();
        assert_eq!(got, d.positions(&block));
        let code: Vec<f64> = s
            .iter()
            .filter(|s| s.cursor.path.ends_with(&[Step::Chars]))
            .map(|s| s.x)
            .collect();
        assert_eq!(code.len(), 11);
        assert!(code.windows(2).all(|w| w[1] > w[0]), "{code:?}");
        let before = s
            .iter()
            .find(|s| s.cursor.offset == 1 && s.cursor.path.is_empty());
        let after = s
            .iter()
            .find(|s| s.cursor.offset == 2 && s.cursor.path.is_empty());
        assert!(before.unwrap().x < code[0] && code[10] <= after.unwrap().x + 0.5);
        // Outlined from before its `#` to its end.
        let outline = call_outline(&s, block.id, &[Step::Index(1), Step::Chars]);
        assert_eq!(outline.len(), 1);
        assert!((outline[0].x - before.unwrap().x).abs() < 0.01);
        assert!((outline[0].right() - code[10]).abs() < 0.01);
    }

    /// Text in a formula: a stop at every char, in order, where Typst
    /// draws them (`"if a"`: the space too).
    #[test]
    fn stops_in_text_in_formulas() {
        let mut d = Document::empty();
        let (x, text) = (d.ident("x"), d.node(MathKind::Text("if a".into())));
        let block = d.display(vec![x, text]);
        let l = layout_of(&block, 300.0);
        let s = super::stops(&block, Some(&l));
        let got: Vec<_> = s.iter().map(|s| s.cursor.clone()).collect();
        assert_eq!(got, d.positions(&block));
        let chars: Vec<f64> = s
            .iter()
            .filter(|s| s.cursor.path.ends_with(&[Step::Chars]))
            .map(|s| s.x)
            .collect();
        assert_eq!(chars.len(), 5);
        assert!(chars.windows(2).all(|w| w[1] > w[0] + 1.0), "{chars:?}");
    }

    /// An empty text just typed (`"`): its one stop is after what is before
    /// it, both once rendered and while the render is the one from before.
    #[test]
    fn stop_in_new_empty_text() {
        let mut d = Document::empty();
        let (x, y) = (d.ident("x"), d.ident("y"));
        let text = d.node(MathKind::Text(String::new()));
        let before = d.display(vec![x.clone(), y.clone()]);
        let old = layout_of(&before, 300.0);
        let mut block = before.clone();
        let Block::DisplayMath(row) = &mut block.kind else {
            unreachable!()
        };
        row.nodes.push(text);
        let new = layout_of(&block, 300.0);
        for (what, l) in [("stale", &old), ("rendered", &new)] {
            let y_right = l.box_of(y.id).unwrap().right();
            let s = super::stops(&block, Some(l));
            let inner: Vec<f64> = s
                .iter()
                .filter(|s| s.cursor.path.ends_with(&[Step::Chars]))
                .map(|s| s.x)
                .collect();
            assert_eq!(inner.len(), 1, "{what}");
            assert!(inner[0] >= y_right - 0.5, "{what}: {inner:?} vs {y_right}");
        }
    }

    /// A picture in a figure: stops at its box's edges, its options tab's
    /// stops above the box.
    #[test]
    fn picture_stops() {
        let mut d = Document::empty();
        let picture = d.image("images/box.svg");
        let id = picture.id;
        let caption = d.caption(vec![]);
        let figure = d.env("figure", vec![picture, caption]);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#;
        let mut files = model::Files::default();
        files.insert("images/box.svg", svg.as_bytes().to_vec());
        let mut world = BridgeWorld::new();
        world.set_files(files);
        let (snippet, map) = serialize_block(&figure);
        let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
        let doc = compile(&mut world, &src).unwrap();
        let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
        let r = l.box_of(id).unwrap();
        let s = super::stops(&figure, Some(&l));
        let mine: Vec<&Stop> = s.iter().filter(|s| s.cursor.block == id).collect();
        let (edges, tab): (Vec<&Stop>, Vec<&Stop>) = mine.into_iter().partition(|s| !s.tab);
        assert_eq!(edges.len(), 2);
        assert!((edges[0].x - r.x).abs() < 0.01 && (edges[1].x - r.right()).abs() < 0.01);
        assert_eq!(tab.len(), 1, "no options yet: one place");
        assert!(tab[0].bottom < r.y && tab[0].cursor.path == [Step::Opts]);
    }

    /// A formula in text that wraps onto the next line: every stop is one
    /// line high, on its own line, so the caret keeps its size and ↑ from
    /// the second line goes to the first; just after the formula is where
    /// it ends.
    #[test]
    fn wrapped_inline_formula() {
        let mut e = model::Editor::new(Document::new());
        e.insert_text("Some words before $a + b + c + d + e + f + g + h + i + j + k$ after.");
        let block = e.doc().blocks[0].clone();
        let s = stops(&block, Some(&layout_of(&block, 150.0)));
        let formula: Vec<&Stop> = s
            .iter()
            .filter(|s| s.cursor.path == [Step::Index(1)])
            .collect();
        assert!(
            formula.iter().all(|s| s.bottom - s.top < 13.0),
            "{formula:?}"
        );
        let mut baselines: Vec<f64> = formula.iter().map(|s| s.line).collect();
        baselines.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        assert_eq!(baselines.len(), 2, "{baselines:?}");
        // ↑ from the formula's second line: its first line.
        let lines = lines(&s);
        let at = |line: f64| {
            lines
                .iter()
                .position(|l| (s[l[0]].line - line).abs() < 0.5)
                .unwrap()
        };
        let up = nearest_in_line(&s, &lines[at(baselines[1]) - 1], 20.0).unwrap();
        assert!((up.line - baselines[0]).abs() < 0.5, "{up:?}");
        // After it: at its last stop.
        let last = formula.last().unwrap();
        let after = s
            .iter()
            .find(|s| s.cursor.path == [Step::Index(2)] && s.cursor.offset == 0)
            .unwrap();
        assert!((after.x - last.x).abs() < 0.01 && (after.line - last.line).abs() < 0.01);
    }

    /// A call over several lines gets one outline: the contour of its
    /// lines' boxes.
    #[test]
    fn outline_contour() {
        let r = |x: f64, y: f64, w: f64, h: f64| Rect { x, y, w, h };
        // Starts mid-line, a full line, ends early: one polygon around all.
        let lines = [
            r(50.0, 0.0, 50.0, 10.0),
            r(0.0, 12.0, 100.0, 10.0),
            r(0.0, 24.0, 30.0, 10.0),
        ];
        let c = contour(&lines, 1.0);
        assert_eq!(c.len(), 1);
        assert_eq!(
            c[0],
            [
                (101.0, -1.0),
                (101.0, 23.0),
                (31.0, 23.0),
                (31.0, 35.0),
                (-1.0, 35.0),
                (-1.0, 11.0),
                (49.0, 11.0),
                (49.0, -1.0),
            ]
        );
        // Lines that do not overlap: two shapes.
        let apart = [r(80.0, 0.0, 20.0, 10.0), r(0.0, 12.0, 20.0, 10.0)];
        assert_eq!(contour(&apart, 1.0).len(), 2);
    }

    /// The options tab of a math call: its stops (not among the model's
    /// positions, ←/→ skip them) are on the formula's line, above the
    /// call's box; line moves and clicks on the page skip them, `tab_hit`
    /// finds them.
    #[test]
    fn call_option_tabs() {
        let mut d = Document::empty();
        let (open, x, close) = (d.sym("("), d.ident("x"), d.sym(")"));
        let arg = d.row(vec![open, x, close]);
        let call = d.call_with("lr", "size: 80%", vec![arg]);
        let (a, plus) = (d.ident("a"), d.sym("+"));
        let block = d.display(vec![a, plus, call]);
        let l = layout_of(&block, 300.0);
        let s = super::stops(&block, Some(&l));
        let got: Vec<_> = s
            .iter()
            .filter(|s| !s.tab)
            .map(|s| s.cursor.clone())
            .collect();
        assert_eq!(got, d.positions(&block));
        let tab: Vec<&Stop> = s.iter().filter(|s| s.tab).collect();
        assert_eq!(tab.len(), 10);
        let inside = s
            .iter()
            .find(|s| s.cursor.path == [Step::Index(2), Step::Arg(0)])
            .unwrap();
        assert!(
            tab[0].bottom < inside.top,
            "{} {}",
            tab[0].bottom,
            inside.top
        );
        assert!((tab[0].line - inside.line).abs() < 0.01);
        assert!(hit(&s, tab[3].x, tab[3].top + 1.0).is_some_and(|h| !h.tab));
        let path = [Step::Index(2), Step::Opts];
        let h = tab_hit(&s, block.id, &path, tab[3].x + 0.5, tab[3].top + 2.0).unwrap();
        assert_eq!(h.cursor.offset, 3);
        assert!(tab_hit(&s, block.id, &path, tab[3].x, inside.bottom + 5.0).is_none());
    }

    /// A call being typed is set in a code font: every char still has its
    /// stop, evenly spaced (monospace), from the start of the line.
    #[test]
    fn stops_in_a_call_being_typed() {
        let mut d = Document::empty();
        let t = d.text("#align(c");
        let p = d.paragraph(vec![t]);
        let s = stops(&p, Some(&layout_of(&p, 300.0)));
        assert_eq!(s.len(), 9);
        let steps: Vec<f64> = s.windows(2).map(|w| w[1].x - w[0].x).collect();
        assert!(s[0].x.abs() < 1.0, "{}", s[0].x);
        assert!(
            steps.iter().all(|d| (d - steps[0]).abs() < 0.1 && *d > 3.0),
            "{steps:?}"
        );
    }

    /// A two-line aligned formula: the stops of each line have that line's
    /// height and baseline; the second line starts at its own left, not at
    /// the end of the first.
    #[test]
    fn stops_in_multi_line_formulas() {
        let mut d = Document::empty();
        let (a, b, c) = (d.ident("a"), d.ident("b"), d.ident("c"));
        let (eq1, eq2) = (d.sym("="), d.sym("="));
        let (al1, al2) = (d.node(MathKind::Align), d.node(MathKind::Align));
        let br = d.node(MathKind::Linebreak);
        let block = d.display(vec![a, al1, eq1, b, br, al2, eq2, c]);
        let l = layout_of(&block, 300.0);
        let s = stops(&block, Some(&l));
        assert_eq!(s.len(), 9);
        let (first, second) = (&s[..5], &s[5..]);
        let line1 = first[0].line;
        assert!(first.iter().all(|t| t.line == line1), "{first:?}");
        assert!(second.iter().all(|t| t.line > line1 + 5.0), "{second:?}");
        assert!(second[0].top >= first[0].bottom - 1.0, "own height");
        assert!(
            second[0].x < first[4].x,
            "line 2 starts left of line 1's end"
        );
        // Aligned at `&`: the `=` of both lines line up.
        assert!(
            (first[2].x - second[1].x).abs() < 0.5,
            "{first:?} {second:?}"
        );
    }

    /// A break at the end of a formula opens an empty line, which shows a
    /// placeholder; the caret after the break sits in it, below the first
    /// line.
    #[test]
    fn caret_on_an_empty_new_line() {
        let mut d = Document::empty();
        let a = d.ident("a");
        let br = d.node(MathKind::Linebreak);
        let block = d.display(vec![a, br]);
        let l = layout_of(&block, 300.0);
        let s = stops(&block, Some(&l));
        assert_eq!(s.len(), 3);
        let slot = l.box_of(block.rows()[0].nodes[1].id).unwrap();
        assert!(s[1].line == s[0].line, "{s:?}");
        assert!(s[2].line > s[0].line + 5.0, "{s:?}");
        assert!(s[2].top >= s[0].bottom - 1.0, "{s:?}");
        assert!(
            (s[2].x - (slot.x + slot.w / 2.0)).abs() < 0.01,
            "{s:?} {slot:?}"
        );
    }

    /// Marks show for the formula the caret is in: `&` between its
    /// neighbours, `\\` at the end of its line; none with the caret in
    /// text.
    #[test]
    fn marks_of_the_formula_being_edited() {
        let mut d = Document::empty();
        let (a, b, c) = (d.ident("a"), d.ident("b"), d.ident("c"));
        let eq = d.sym("=");
        let al = d.node(MathKind::Align);
        let br = d.node(MathKind::Linebreak);
        let block = d.display(vec![a, al, eq, b, br, c]);
        let id = block.id;
        let l = layout_of(&block, 300.0);
        let s = stops(&block, Some(&l));
        d.blocks = vec![block];
        let caret = CursorPath {
            block: id,
            path: vec![],
            offset: 0,
        };
        let marks = formula_marks(&d, &caret, &s);
        let [Mark::Align { x: ax, .. }, Mark::Break { x: bx, .. }] = marks[..] else {
            panic!("{marks:?}");
        };
        assert!(s[1].x < ax && ax < s[2].x, "{ax} {s:?}");
        assert_eq!(bx, s[4].x);
        let mut p = Document::empty();
        let text = p.paragraph(vec![]);
        let caret = CursorPath {
            block: text.id,
            path: vec![Step::Index(0)],
            offset: 0,
        };
        p.blocks = vec![text];
        assert!(formula_marks(&p, &caret, &s).is_empty());
    }

    /// A numbered display formula: the number belongs to no node, so the
    /// caret ends right after the formula (also with one node), and in an
    /// empty one sits in the middle of the placeholder.
    #[test]
    fn numbered_display_formulas() {
        let mut world = BridgeWorld::new();
        let around = Around {
            header: "#set math.equation(numbering: \"(1)\")\n".into(),
            ..Around::default()
        };
        let mut d = Document::empty();
        let x = d.ident("x");
        for (block, empty) in [(d.display(vec![x]), false), (d.display(vec![]), true)] {
            let (snippet, map) = serialize_block(&block);
            let (src, offset) = block_document(&around, &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap();
            let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
            let rb = l.box_of(block.rows()[0].id).unwrap();
            assert!(
                rb.right() < 200.0,
                "the row stops before the number: {rb:?}"
            );
            let end = stops(&block, Some(&l)).last().unwrap().x;
            let want = if empty { rb.x + rb.w / 2.0 } else { rb.right() };
            assert!((end - want).abs() < 0.01, "{end} vs {rb:?}");
        }
    }

    /// In a numbered heading without text the caret sits after the number,
    /// where typed text appears.
    #[test]
    fn empty_numbered_heading_puts_the_caret_after_the_number() {
        let mut d = Document::empty();
        let empty = d.heading(1, vec![]);
        let t = d.text("A");
        let full = d.heading(1, vec![t]);
        let layout = |block: &BlockNode| {
            let mut world = BridgeWorld::new();
            let (snippet, map) = serialize_block(block);
            let around = Around {
                header: typst_bridge::DEFAULT_HEADER.into(),
                ..Around::default()
            };
            let (src, offset) = block_document(&around, &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap();
            raw_layout(&world, &doc.pages()[0], offset).resolve(&map)
        };
        let s = stops(&empty, Some(&layout(&empty)));
        assert_eq!(s.len(), 1);
        let typed = stops(&full, Some(&layout(&full)))[0].x;
        assert!(s[0].x > 5.0, "after the number: {}", s[0].x);
        assert!((s[0].x - typed).abs() < 2.5, "{} vs {typed}", s[0].x);
    }

    /// Stops inside an environment come from its one render: after the
    /// environment's label in a fresh one, and for every char of its
    /// paragraphs, the second below the first.
    #[test]
    fn stops_inside_environments() {
        let header = "#let lemma(body) = block(width: 100%)[*Lemma 1.* #emph(body)]";
        let layout = |block: &BlockNode| {
            let mut world = BridgeWorld::new();
            let (snippet, map) = serialize_block(block);
            let around = Around {
                header: header.into(),
                ..Around::default()
            };
            let (src, offset) = block_document(&around, &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap();
            raw_layout(&world, &doc.pages()[0], offset).resolve(&map)
        };

        let mut d = Document::empty();
        let fresh = d.env("lemma", vec![]);
        let fresh_layout = layout(&fresh);
        let s = stops(&fresh, Some(&fresh_layout));
        // Just before it, inside it, just after it.
        let offsets: Vec<_> = s
            .iter()
            .map(|s| (s.cursor.block, s.cursor.offset))
            .collect();
        let body = fresh.kind.body().unwrap()[0].id;
        assert_eq!(offsets, [(fresh.id, 0), (body, 0), (fresh.id, 1)]);
        assert!(
            s[0].x < 0.0 && s[2].x > fresh_layout.width,
            "outside its box"
        );
        // Home/End on that line stay inside.
        let line: Vec<usize> = (0..s.len()).collect();
        assert_eq!(line_edge(&s, &line, true).unwrap().cursor.block, body);
        assert_eq!(line_edge(&s, &line, false).unwrap().cursor.block, body);
        let one = d.text("A");
        let p = d.paragraph(vec![one]);
        let typed = d.env("lemma", vec![p]);
        let typed_x = stops(&typed, Some(&layout(&typed)))[1].x;
        assert!(s[1].x > 30.0, "after the label: {}", s[1].x);
        assert!((s[1].x - typed_x).abs() < 1.0, "{} vs {typed_x}", s[1].x);
        // A click on "Lemma 1." is on its heading; after it, not.
        let mid = (s[1].top + s[1].bottom) / 2.0;
        assert_eq!(heading_at(&s, 10.0, mid), Some(fresh.id));
        assert_eq!(heading_at(&s, s[1].x + 5.0, mid), None);
        assert_eq!(heading_at(&s, 10.0, s[1].bottom + 20.0), None);

        let (first, second) = (d.text("First"), d.text("Second one"));
        let (p1, p2) = (d.paragraph(vec![first]), d.paragraph(vec![second]));
        let (id1, id2) = (p1.id, p2.id);
        let env = d.env("lemma", vec![p1, p2]);
        let s = stops(&env, Some(&layout(&env)));
        let of = |id| {
            s.iter()
                .filter(|s| s.cursor.block == id)
                .collect::<Vec<_>>()
        };
        assert_eq!(of(id1).len(), "First".len() + 1);
        assert_eq!(of(id2).len(), "Second one".len() + 1);
        assert!(
            of(id2)[0].top > of(id1)[0].bottom - 0.1,
            "second paragraph below"
        );
    }

    /// A formula split with `\\` in an environment, with text below: each
    /// stop is on the line it is drawn on (scripts too), the lines in order
    /// down the page, so ↓ from the first line reaches the second.
    #[test]
    fn split_formula_lines_in_environment() {
        let header = "#let lemma(body) = block(width: 100%)[*Lemma 1.* #emph(body)]";
        let mut d = Document::empty();
        let (x, i, y, j) = (d.ident("x"), d.ident("i"), d.ident("y"), d.ident("j"));
        let (xi, yj) = (
            d.scripts(vec![x], None, Some(vec![i])),
            d.scripts(vec![y], None, Some(vec![j])),
        );
        let brk = d.node(MathKind::Linebreak);
        let display = d.display(vec![xi, brk, yj]);
        let text = d.text("Below");
        let p = d.paragraph(vec![text]);
        let env = d.env("lemma", vec![display, p]);
        let mut world = BridgeWorld::new();
        let (snippet, map) = serialize_block(&env);
        let around = Around {
            header: header.into(),
            ..Around::default()
        };
        let (src, offset) = block_document(&around, &snippet, 300.0);
        let doc = compile(&mut world, &src).unwrap();
        let l = raw_layout(&world, &doc.pages()[0], offset).resolve(&map);
        let s: Vec<Stop> = stops(&env, Some(&l)).into_iter().collect();
        let lines = lines(&s);
        let mids: Vec<f64> = lines
            .iter()
            .map(|l| {
                let mut m: Vec<f64> = l.iter().map(|&i| (s[i].top + s[i].bottom) / 2.0).collect();
                m.sort_by(f64::total_cmp);
                m[m.len() / 2]
            })
            .collect();
        assert!(
            mids.windows(2).all(|w| w[0] < w[1]),
            "lines out of order: {mids:?}"
        );
        // `j` (in the second line's subscript) is on the line of `y`.
        let line_of = |path: &[Step]| {
            lines
                .iter()
                .position(|l| l.iter().any(|&k| s[k].cursor.path == path))
        };
        let base = [Step::Index(2), Step::Base];
        let sub = [Step::Index(2), Step::Sub];
        assert_eq!(line_of(&sub), line_of(&base));
        assert_ne!(line_of(&base), line_of(&[Step::Index(0), Step::Base]));
    }

    /// A title's stops come between "just before" and the body, inside the
    /// parentheses; an empty title (being typed) has one.
    #[test]
    fn stops_in_environment_titles() {
        let header = "#let lemma(..args) = {
  let (title, body) = if args.pos().len() > 1 { args.pos() } else { (none, ..args.pos()) }
  block(width: 100%)[*Lemma 1#if title != none [ (#title)].* #emph(body)]
}";
        let layout = |block: &BlockNode| {
            let mut world = BridgeWorld::new();
            let (snippet, map) = serialize_block(block);
            let around = Around {
                header: header.into(),
                ..Around::default()
            };
            let (src, offset) = block_document(&around, &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap();
            raw_layout(&world, &doc.pages()[0], offset).resolve(&map)
        };
        let mut d = Document::empty();
        for title in ["", "Key"] {
            let text = d.text("Text");
            let p = d.paragraph(vec![text]);
            let body = p.id;
            let mut env = d.env("lemma", vec![p]);
            let t = d.text(title);
            if let Block::Env { title, .. } = &mut env.kind {
                title.push(t);
            }
            let s = stops(&env, Some(&layout(&env)));
            let in_title: Vec<&Stop> = s
                .iter()
                .filter(|s| s.cursor.block == env.id && !s.cursor.path.is_empty())
                .collect();
            assert_eq!(in_title.len(), title.len() + 1, "title {title:?}");
            let body_x = s.iter().find(|s| s.cursor.block == body).unwrap().x;
            assert!(s[0].edge && s[1] == *in_title[0]);
            assert!(
                30.0 < in_title[0].x && in_title.last().unwrap().x + 5.0 < body_x,
                "title {title:?}: {} .. {}, body at {body_x}",
                in_title[0].x,
                in_title.last().unwrap().x
            );
        }
    }

    /// A list item's text has its stops after the marker; a nested item's
    /// further in, on the next line; an empty item has one.
    #[test]
    fn stops_in_list_items() {
        let layout = |block: &BlockNode| {
            let mut world = BridgeWorld::new();
            let (snippet, map) = serialize_block(block);
            let (src, offset) = block_document(&Around::default(), &snippet, 300.0);
            let doc = compile(&mut world, &src).unwrap();
            raw_layout(&world, &doc.pages()[0], offset).resolve(&map)
        };
        let mut d = Document::empty();
        let (a, b) = (d.text("Outer"), d.text("Inner"));
        let (pa, pb) = (d.paragraph(vec![a]), d.paragraph(vec![b]));
        let (ida, idb) = (pa.id, pb.id);
        let inner = d.item(ListKind::Bullet, vec![pb]);
        let outer = d.item(ListKind::Bullet, vec![pa, inner]);
        let s = stops(&outer, Some(&layout(&outer)));
        let first = |id| s.iter().find(|s| s.cursor.block == id).unwrap();
        assert_eq!(s.len(), "Outer".len() + "Inner".len() + 2);
        assert!(first(ida).x > 5.0, "after the bullet: {}", first(ida).x);
        assert!(first(idb).x > first(ida).x + 5.0);
        assert!(first(idb).top > first(ida).bottom - 0.1);

        let empty = d.item(ListKind::Bullet, vec![]);
        let s = stops(&empty, Some(&layout(&empty)));
        assert_eq!(s.len(), 1);
        assert!(s[0].x > 5.0, "after the bullet: {}", s[0].x);
    }

    /// The acceptance check of the prose milestone: clicking anywhere on a
    /// glyph puts the caret at one of its edges, the nearer one.
    #[test]
    fn click_lands_on_the_clicked_glyph() {
        let mut d = Document::empty();
        let t1 = d.text("Office fluffy text, wrapped over several lines of a narrow page: ");
        let x = d.ident("x");
        let m = d.math(vec![x]);
        let t2 = d.text(" and more words after the formula to wrap again.");
        let block = d.paragraph(vec![t1, m, t2]);
        let l = layout_of(&block, 150.0);
        let s = stops(&block, Some(&l));
        assert!(lines(&s).len() >= 3, "text wraps");
        for g in &l.glyphs {
            let y = g.rect.y + g.rect.h / 2.0;
            let n = g.chars.len();
            let line_end = !l
                .glyphs
                .iter()
                .any(|o| (o.baseline - g.baseline).abs() < 1.0 && o.rect.x > g.rect.x);
            for k in 0..n {
                // Ligatures: aim within the char's own share of the glyph.
                for (fx, want) in [(0.2, g.chars.start + k), (0.8, g.chars.start + k + 1)] {
                    let x = g.rect.x + g.rect.w * (k as f64 + fx) / n as f64;
                    let hit = hit(&s, x, y).unwrap();
                    assert_eq!(hit.cursor.path, vec![Step::Index(index_of(&block, g.node))]);
                    let got = hit.cursor.offset;
                    // After the last glyph of a wrapped line, the position
                    // may belong to the next line; then we land before it.
                    let ok = got == want || (line_end && got + 1 == want);
                    assert!(ok, "glyph {:?} at {fx}: got {got}, want {want}", g.chars);
                    assert!((hit.x - x).abs() <= g.rect.w, "caret within one glyph");
                }
            }
        }
    }

    fn index_of(block: &BlockNode, id: model::NodeId) -> usize {
        block
            .kind
            .inlines()
            .unwrap()
            .iter()
            .position(|i| i.id == id)
            .unwrap()
    }

    #[test]
    fn every_text_position_has_a_stop() {
        let mut d = Document::empty();
        let t1 = d.text("a  b ");
        let x = d.ident("x");
        let m = d.math(vec![x]);
        let t2 = d.text("");
        let block = d.paragraph(vec![t1, m, t2]);
        let l = layout_of(&block, 300.0);
        let s = stops(&block, Some(&l));
        let offsets: Vec<_> = s
            .iter()
            .map(|s| (s.cursor.path.clone(), s.cursor.offset))
            .collect();
        let want: Vec<_> = (0..=5)
            .map(|k| (vec![Step::Index(0)], k))
            .chain([(vec![Step::Index(1)], 0), (vec![Step::Index(1)], 1)])
            .chain([(vec![Step::Index(2)], 0)])
            .collect();
        assert_eq!(offsets, want);
        let xs: Vec<_> = s.iter().filter(|s| s.depth == 0).map(|s| s.x).collect();
        assert!(xs.windows(2).all(|w| w[0] <= w[1] + 0.01), "{xs:?}");
    }

    /// Every position of the document's model has a stop, in reading order
    /// (left to right on one line), inside bold, italic and calls too; the
    /// positions just before and after a call sit where its text starts and
    /// ends.
    #[test]
    fn stops_in_inline_calls() {
        for keys in [
            "Word#footnote[A note.] more.",
            "a `code` c",
            "`x y` and `` and `a`",
            "a\\ b\\ ",
            "a~b -- c",
            "a *bold* c",
            "*x _y $a$ z_*.",
            "see #underline[it] now",
            "x *",
            "*a*",
        ] {
            let mut e = model::Editor::new(Document::new());
            e.insert_text(keys);
            let block = e.doc().blocks[0].clone();
            let l = layout_of(&block, 300.0);
            let s = stops(&block, Some(&l));
            let got: Vec<_> = s.iter().map(|s| s.cursor.clone()).collect();
            let want = e.doc().positions(&block);
            if keys.contains("footnote") {
                // ←/→ visit a footnote's text after the paragraph's.
                assert_eq!(got.len(), want.len(), "{keys}");
                assert!(want.iter().all(|c| got.contains(c)), "{keys}");
            } else {
                assert_eq!(got, want, "{keys}");
            }
            // Left to right along each line (a line break or a footnote's
            // text below starts another one).
            let xs: Vec<_> = s
                .iter()
                .filter(|s| s.depth == 0)
                .map(|s| (s.x, s.line))
                .collect();
            for line in lines(&s) {
                let on: Vec<f64> = line.iter().map(|&i| s[i].x).collect();
                let ordered = line.windows(2).all(|w| w[0] < w[1]);
                assert!(
                    ordered && on.windows(2).all(|w| w[0] <= w[1] + 0.01),
                    "{keys}: {xs:?}"
                );
            }
        }
        // After a footnote at the end of a paragraph: right after its marker,
        // on its line (not after the footnote's text below).
        let mut e = model::Editor::new(Document::new());
        e.insert_text("End.#footnote[A note.]");
        let block = e.doc().blocks[0].clone();
        let s = stops(&block, Some(&layout_of(&block, 300.0)));
        let end = s
            .iter()
            .find(|s| s.cursor.path == [Step::Index(0)] && s.cursor.offset == 4);
        let after = s.iter().find(|s| s.cursor.path == [Step::Index(2)]);
        let (end, after) = (end.unwrap(), after.unwrap());
        assert!(
            (after.line - end.line).abs() < 0.5 && after.x > end.x,
            "{end:?} {after:?}"
        );
        // Every char of inline code has its own place (monospace: even steps).
        let mut e = model::Editor::new(Document::new());
        e.insert_text("a `code` c");
        let block = e.doc().blocks[0].clone();
        let s = stops(&block, Some(&layout_of(&block, 300.0)));
        let xs: Vec<f64> = s
            .iter()
            .filter(|s| s.cursor.path == [Step::Index(1)])
            .map(|s| s.x)
            .collect();
        let steps: Vec<f64> = xs.windows(2).map(|w| w[1] - w[0]).collect();
        assert_eq!(xs.len(), 5);
        assert!(
            steps.iter().all(|d| (d - steps[0]).abs() < 0.1 && *d > 3.0),
            "{xs:?}"
        );
        // After a line break the caret is at the start of the next line, on
        // an empty one too.
        let mut e = model::Editor::new(Document::new());
        e.insert_text("ab\\ ");
        let block = e.doc().blocks[0].clone();
        let s = stops(&block, Some(&layout_of(&block, 300.0)));
        assert_eq!(s.len(), 4);
        assert!(s[3].x.abs() < 0.5 && s[3].line > s[2].line + 5.0, "{s:?}");
    }

    /// The outline of a call covers its text, one box per line.
    #[test]
    fn outline_of_an_inline_call() {
        let mut e = model::Editor::new(Document::new());
        e.insert_text("a *bold* c");
        let block = e.doc().blocks[0].clone();
        let l = layout_of(&block, 300.0);
        let s = stops(&block, Some(&l));
        let call = [Step::Index(1), Step::Body];
        let boxes = call_outline(&s, block.id, &call);
        assert_eq!(boxes.len(), 1);
        let bold = l.box_of(block.kind.inlines().unwrap()[1].id).unwrap();
        let b = boxes[0];
        assert!(
            (b.x - bold.x).abs() < 0.5 && (b.right() - bold.right()).abs() < 0.5,
            "{b:?} {bold:?}"
        );
        // Wrapped over lines: a box per line.
        let mut e = model::Editor::new(Document::new());
        e.insert_text("a *bold words that go on and on over the end of a narrow line* c");
        let block = e.doc().blocks[0].clone();
        let l = layout_of(&block, 120.0);
        let s = stops(&block, Some(&l));
        assert!(call_outline(&s, block.id, &call).len() > 1);
        // Inline code: its positions are the code's own.
        let mut e = model::Editor::new(Document::new());
        e.insert_text("a `code` c");
        let block = e.doc().blocks[0].clone();
        let l = layout_of(&block, 300.0);
        let s = stops(&block, Some(&l));
        let boxes = call_outline(&s, block.id, &[Step::Index(1)]);
        let code = l.box_of(block.kind.inlines().unwrap()[1].id).unwrap();
        assert_eq!(boxes.len(), 1);
        assert!((boxes[0].x - code.x).abs() < 0.5 && (boxes[0].right() - code.right()).abs() < 0.5);
    }

    /// A sum with limits makes the caret tall only right next to it.
    #[test]
    fn caret_tall_only_next_to_a_sum() {
        let mut d = Document::empty();
        let b = d.display(vec![]);
        d.blocks = vec![b];
        let mut e = model::Editor::new(d);
        e.set_symbol_resolver(typst_bridge::resolve_symbol);
        e.insert_text("sum_(i,j)");
        e.move_right();
        let block = e.doc().blocks[0].clone();
        let l = layout_of(&block, 300.0);
        let s = stops(&block, Some(&l));
        let top_level: Vec<&Stop> = s.iter().filter(|s| s.cursor.path.is_empty()).collect();
        assert!(top_level.len() >= 2, "{s:?}");
        let tall = top_level[0].bottom - top_level[0].top;
        // Typed after it: `a + b`.
        e.insert_text("a + b");
        let block = e.doc().blocks[0].clone();
        let l = layout_of(&block, 300.0);
        let s = stops(&block, Some(&l));
        let top_level: Vec<&Stop> = s.iter().filter(|s| s.cursor.path.is_empty()).collect();
        let next = top_level[1].bottom - top_level[1].top;
        let end = top_level.last().unwrap();
        let end = end.bottom - end.top;
        assert!(
            (next - tall).abs() < 0.5,
            "next to the sum: {next} vs {tall}"
        );
        assert!(end < tall * 0.6, "at the end: {end} vs {tall}");
    }

    /// An inline formula's shading is one box per line, from its positions
    /// (`Editor::inline_formula_path`).
    #[test]
    fn outline_of_an_inline_formula() {
        // Typed with the caret left inside the formula.
        let shaded = |keys: &str, width: f64| {
            let mut e = model::Editor::new(Document::new());
            e.insert_text(keys);
            let path = e.inline_formula_path().expect("caret in an inline formula");
            let block = e.doc().blocks[0].clone();
            let l = layout_of(&block, width);
            let s = stops(&block, Some(&l));
            (call_outline(&s, block.id, &path), l, block)
        };
        let (boxes, l, block) = shaded("some text $x + y", 300.0);
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        let inlines = block.kind.inlines().unwrap();
        let formula = inlines
            .iter()
            .find(|i| matches!(i.kind, model::Inline::Math(_)));
        let formula = l.box_of(formula.unwrap().id).unwrap();
        assert!(
            (boxes[0].x - formula.x).abs() < 0.5
                && (boxes[0].right() - formula.right()).abs() < 0.5,
            "{boxes:?} {formula:?}"
        );
        // Wrapped: a box per line, the first not starting at the margin.
        let (boxes, ..) = shaded(
            "some text here $a + b + c + d + e + f + g + h + i + j",
            120.0,
        );
        assert!(boxes.len() > 1, "{boxes:?}");
        assert!(boxes[0].x > 10.0, "{boxes:?}");
    }

    #[test]
    fn clicks_reach_numerator_and_denominator() {
        let mut d = Document::empty();
        let (a, b, c) = (d.ident("a"), d.ident("b"), d.ident("c"));
        let f = d.frac(vec![a, b], vec![c]);
        let disp = d.display(vec![f]);
        let l = layout_of(&disp, 300.0);
        let s = stops(&disp, Some(&l));
        let model::Block::DisplayMath(row) = &disp.kind else {
            unreachable!()
        };
        let model::MathKind::Frac { num, den } = &row.nodes[0].kind else {
            unreachable!()
        };
        for rowid in [num.id, den.id] {
            let r = l.box_of(rowid).unwrap();
            let hit = hit(&s, r.x + r.w * 0.3, r.y + r.h / 2.0).unwrap();
            let want = if rowid == num.id {
                Step::Num
            } else {
                Step::Den
            };
            assert_eq!(hit.cursor.path, vec![Step::Index(0), want]);
        }
        // Every position of the block has a stop.
        assert_eq!(s.len(), 2 + 3 + 2);
    }

    #[test]
    fn empty_paragraph_and_display_math() {
        let mut d = Document::empty();
        let p = d.paragraph(vec![]);
        let l = layout_of(&p, 300.0);
        let s = stops(&p, Some(&l));
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].cursor.path, vec![Step::Index(0)]);
        assert_eq!(s[0].x, 0.0);

        let (a, b) = (d.ident("a"), d.ident("b"));
        let disp = d.display(vec![a, b]);
        let l = layout_of(&disp, 300.0);
        let s = stops(&disp, Some(&l));
        let offsets: Vec<_> = s.iter().map(|s| s.cursor.offset).collect();
        assert_eq!(offsets, [0, 1, 2]);
        assert!(s[0].x > 100.0, "centred");
        let all: Vec<usize> = (0..s.len()).collect();
        assert_eq!(line_edge(&s, &all, false).unwrap().cursor.offset, 0);
        assert_eq!(line_edge(&s, &all, true).unwrap().cursor.offset, 2);
    }
}
