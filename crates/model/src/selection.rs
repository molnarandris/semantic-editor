//! Selections: anchor + head cursors, normalized to whole subtrees in math.

use crate::cursor::{CursorPath, Step, Target};
use crate::tree::{BlockNode, Document, Inline, InlineNode, MathNode, NodeId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: CursorPath,
    pub head: CursorPath,
}

/// A normalized, ordered selection range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelRange {
    /// Whole blocks `start..end` (by index) of the innermost block list
    /// both ends are in: an environment's body (`parent`) or the
    /// document's (`None`).
    Blocks {
        parent: Option<NodeId>,
        start: usize,
        end: usize,
    },
    /// Chars `start..end` of one text inline or raw block at `path`.
    Text {
        block: NodeId,
        path: Vec<Step>,
        start: usize,
        end: usize,
    },
    /// Nodes `start..end` of the math row at `path`.
    Row {
        block: NodeId,
        path: Vec<Step>,
        start: usize,
        end: usize,
    },
    /// Across the inlines of one inline list (a paragraph's, a title's, a
    /// call's body, by `owner`; `prefix` is the path to it): from (inline,
    /// char) to (inline, char). Formulas, calls, code and references are
    /// covered whole.
    Inlines {
        block: NodeId,
        owner: NodeId,
        prefix: Vec<Step>,
        start: (usize, usize),
        end: (usize, usize),
    },
}

/// A copied piece of a document: what a selection covers, to be written
/// as Typst (copy) or put in at the caret (paste).
#[derive(Clone, Debug, PartialEq)]
pub enum Fragment {
    Blocks(Vec<BlockNode>),
    /// Inlines of a paragraph (texts, formulas, calls…).
    Inlines(Vec<InlineNode>),
    /// Nodes of a math row.
    Math(Vec<MathNode>),
    /// Chars of a label or of a call's options: copied as they are.
    Plain(String),
}

impl Selection {
    pub fn caret(cursor: CursorPath) -> Self {
        Self {
            anchor: cursor.clone(),
            head: cursor,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// Normalize to a range of whole subtrees. `None` if a cursor is invalid.
    pub fn normalized(&self, doc: &Document) -> Option<SelRange> {
        let (a, h) = (&self.anchor, &self.head);
        if !doc.is_valid(a) || !doc.is_valid(h) {
            return None;
        }
        if a.block != h.block {
            return common_blocks(doc, a.block, h.block);
        }
        let block_id = a.block;
        let block = doc.block(block_id)?;
        let d = a
            .path
            .iter()
            .zip(&h.path)
            .take_while(|(x, y)| x == y)
            .count();

        if d == a.path.len() && d == h.path.len() {
            let (start, end) = (a.offset.min(h.offset), a.offset.max(h.offset));
            let path = a.path.clone();
            return Some(match doc.walk(block, &a.path).ok()? {
                Target::Row { .. } => SelRange::Row {
                    block: block_id,
                    path,
                    start,
                    end,
                },
                _ => SelRange::Text {
                    block: block_id,
                    path,
                    start,
                    end,
                },
            });
        }

        let prefix = &a.path[..d];
        if let Ok(Target::Row { .. }) = doc.walk(block, prefix) {
            // Diverging inside this row: cover each side's branch whole.
            let bound = |c: &CursorPath| match c.path.get(d) {
                Some(Step::Index(k)) => (*k, *k + 1),
                _ => (c.offset, c.offset),
            };
            let (sa, ea) = bound(a);
            let (sh, eh) = bound(h);
            return Some(SelRange::Row {
                block: block_id,
                path: prefix.to_vec(),
                start: sa.min(sh),
                end: ea.max(eh),
            });
        }

        // Diverging between children of one structure in a row (numerator
        // and denominator): select the structure.
        if let Some(Step::Index(k)) = prefix.last()
            && let Ok(Target::Row { .. }) = doc.walk(block, &prefix[..d - 1])
        {
            return Some(SelRange::Row {
                block: block_id,
                path: prefix[..d - 1].to_vec(),
                start: *k,
                end: k + 1,
            });
        }

        // The innermost inline list both are in: the block's, or the body
        // of a call (a prefix ending `Body`).
        let k = (0..=d)
            .rev()
            .find(|&k| k == 0 || a.path[k - 1] == Step::Body)?;
        let at = doc.inline_at(block, &a.path[..=k])?;
        if at.prefix != k {
            return None;
        }
        let inlines = at.inlines;
        let bound = |c: &CursorPath| -> Option<((usize, usize), (usize, usize))> {
            let Some(Step::Index(i)) = c.path.get(k) else {
                return None;
            };
            let text = matches!(inlines.get(*i)?.kind, Inline::Text(_));
            Some(if text && c.path.len() == k + 1 {
                ((*i, c.offset), (*i, c.offset))
            } else {
                ((*i, 0), (*i + 1, 0))
            })
        };
        let (sa, ea) = bound(a)?;
        let (sh, eh) = bound(h)?;
        Some(SelRange::Inlines {
            block: block_id,
            owner: at.owner,
            prefix: a.path[..k].to_vec(),
            start: sa.min(sh),
            end: ea.max(eh),
        })
    }
}

/// The whole blocks from block `a` to block `b`: in the innermost block
/// list holding both (a proof's body when both are in the proof), each
/// end's block or the block it is nested in.
fn common_blocks(doc: &Document, a: NodeId, b: NodeId) -> Option<SelRange> {
    // Where a block and each block it is nested in sit, innermost first.
    let places = |id: NodeId| {
        let mut out = vec![doc.place(id)?];
        while let Some(parent) = out.last()?.parent {
            out.push(doc.place(parent)?);
        }
        Some(out)
    };
    let (pa, pb) = (places(a)?, places(b)?);
    pa.iter().find_map(|x| {
        let y = pb.iter().find(|y| y.parent == x.parent)?;
        Some(SelRange::Blocks {
            parent: x.parent,
            start: x.index.min(y.index),
            end: x.index.max(y.index) + 1,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paragraph "a $x + (1)/(b)$ c".
    fn sample() -> Document {
        let mut doc = Document::empty();
        let a = doc.text("a ");
        let x = doc.ident("x");
        let plus = doc.sym("+");
        let one = doc.num("1");
        let b = doc.ident("b");
        let f = doc.frac(vec![one], vec![b]);
        let m = doc.math(vec![x, plus, f]);
        let c = doc.text(" c");
        let p = doc.paragraph(vec![a, m, c]);
        let p2 = doc.paragraph(vec![]);
        doc.blocks = vec![p, p2];
        doc
    }

    fn cur(doc: &Document, path: Vec<Step>, offset: usize) -> CursorPath {
        CursorPath {
            block: doc.blocks[0].id,
            path,
            offset,
        }
    }

    #[test]
    fn numerator_to_denominator_selects_fraction() {
        let doc = sample();
        let block = doc.blocks[0].id;
        let s = Selection {
            anchor: cur(&doc, vec![Step::Index(1), Step::Index(2), Step::Num], 0),
            head: cur(&doc, vec![Step::Index(1), Step::Index(2), Step::Den], 1),
        };
        assert_eq!(
            s.normalized(&doc),
            Some(SelRange::Row {
                block,
                path: vec![Step::Index(1)],
                start: 2,
                end: 3
            })
        );
    }

    #[test]
    fn row_position_to_inside_structure_covers_structure() {
        let doc = sample();
        let block = doc.blocks[0].id;
        let s = Selection {
            anchor: cur(&doc, vec![Step::Index(1)], 0),
            head: cur(&doc, vec![Step::Index(1), Step::Index(2), Step::Den], 0),
        };
        assert_eq!(
            s.normalized(&doc),
            Some(SelRange::Row {
                block,
                path: vec![Step::Index(1)],
                start: 0,
                end: 3
            })
        );
    }

    #[test]
    fn text_into_math_covers_math_whole() {
        let doc = sample();
        let block = doc.blocks[0].id;
        let s = Selection {
            anchor: cur(&doc, vec![Step::Index(1), Step::Index(2), Step::Num], 1),
            head: cur(&doc, vec![Step::Index(0)], 1),
        };
        assert_eq!(
            s.normalized(&doc),
            Some(SelRange::Inlines {
                block,
                owner: block,
                prefix: vec![],
                start: (0, 1),
                end: (2, 0)
            })
        );
    }

    /// In a call's body: a range of its inlines.
    #[test]
    fn inside_a_call_body() {
        let mut doc = Document::empty();
        let (a, x, b) = (doc.text("a "), doc.text("x "), doc.text(" y"));
        let one = doc.num("1");
        let m = doc.math(vec![one]);
        let call = doc.inline_call("cl", "", vec![x, m, b]);
        let (call_id, c) = (call.id, doc.text(" c"));
        let p = doc.paragraph(vec![a, call, c]);
        let block = p.id;
        doc.blocks = vec![p];
        let at = |path: Vec<Step>, offset| CursorPath {
            block,
            path,
            offset,
        };
        let s = Selection {
            anchor: at(vec![Step::Index(1), Step::Body, Step::Index(0)], 1),
            head: at(vec![Step::Index(1), Step::Body, Step::Index(1)], 1),
        };
        assert_eq!(
            s.normalized(&doc),
            Some(SelRange::Inlines {
                block,
                owner: call_id,
                prefix: vec![Step::Index(1), Step::Body],
                start: (0, 1),
                end: (2, 0)
            })
        );
    }

    #[test]
    fn same_container_and_across_blocks() {
        let doc = sample();
        let block = doc.blocks[0].id;
        let s = Selection {
            anchor: cur(&doc, vec![Step::Index(2)], 2),
            head: cur(&doc, vec![Step::Index(2)], 0),
        };
        assert_eq!(
            s.normalized(&doc),
            Some(SelRange::Text {
                block,
                path: vec![Step::Index(2)],
                start: 0,
                end: 2
            })
        );
        let s = Selection {
            anchor: doc.start_of(&doc.blocks[1]),
            head: cur(&doc, vec![Step::Index(0)], 0),
        };
        assert_eq!(
            s.normalized(&doc),
            Some(SelRange::Blocks {
                parent: None,
                start: 0,
                end: 2
            })
        );
    }
}
