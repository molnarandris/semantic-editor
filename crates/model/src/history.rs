//! Undo/redo as stacks of inverse-op transactions.

use crate::cursor::CursorPath;
use std::collections::HashMap;

use crate::ops::{Items, Op, OpError, Seq};
use crate::tree::{BlockNode, Document, NodeId};

/// One undoable step: the ops that undo it, and where the caret was before
/// and after so undo/redo can restore it.
#[derive(Clone, Debug)]
struct Txn {
    ops: Vec<Op>,
    before: CursorPath,
    after: CursorPath,
}

#[derive(Clone, Debug, Default)]
pub struct History {
    undo: Vec<Txn>,
    redo: Vec<Txn>,
    /// Edits applied so far, undo and redo included (see [`Self::edits`]).
    edits: u64,
    /// The edit that last changed each block (see [`Self::revision`]).
    revisions: HashMap<NodeId, u64>,
    header_revision: u64,
}

/// The node a sequence is in: `Some(None)` for the header, `None` for the
/// document's block list (its blocks are marked by what is inserted).
fn seq_node(seq: &Seq) -> Option<Option<NodeId>> {
    match *seq {
        Seq::Blocks => None,
        Seq::Header => Some(None),
        Seq::Body(id)
        | Seq::Inlines(id)
        | Seq::Row(id)
        | Seq::Text(id)
        | Seq::Label(id)
        | Seq::Opts(id) => Some(Some(id)),
    }
}

/// The ids of `blocks` and of the blocks inside them.
fn block_ids(blocks: &[BlockNode], out: &mut Vec<NodeId>) {
    for b in blocks {
        out.push(b.id);
        if let Some(body) = b.kind.body() {
            block_ids(body, out);
        }
    }
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply an edit as one undoable transaction. Clears the redo stack.
    pub fn apply(
        &mut self,
        doc: &mut Document,
        ops: Vec<Op>,
        before: CursorPath,
        after: CursorPath,
    ) -> Result<(), OpError> {
        let ops = self.applied(doc, ops)?;
        self.edits += 1;
        self.undo.push(Txn { ops, before, after });
        self.redo.clear();
        Ok(())
    }

    /// Apply an edit and merge it into the last transaction (consecutive
    /// keystrokes). Falls back to a new transaction if there is none.
    pub fn apply_merged(
        &mut self,
        doc: &mut Document,
        ops: Vec<Op>,
        after: CursorPath,
    ) -> Result<(), OpError> {
        if self.undo.is_empty() {
            let before = after.clone();
            return self.apply(doc, ops, before, after);
        }
        let mut inverse = self.applied(doc, ops)?;
        self.edits += 1;
        let last = self.undo.last_mut().expect("checked above");
        // Undo the newer edit first.
        inverse.append(&mut last.ops);
        last.ops = inverse;
        last.after = after;
        self.redo.clear();
        Ok(())
    }

    /// Undo the last transaction; returns the caret to restore.
    pub fn undo(&mut self, doc: &mut Document) -> Option<CursorPath> {
        let txn = self.undo.pop()?;
        let ops = self.applied(doc, txn.ops).expect("undo ops apply");
        self.edits += 1;
        let caret = txn.before.clone();
        self.redo.push(Txn { ops, ..txn });
        Some(caret)
    }

    /// Redo the last undone transaction; returns the caret to restore.
    pub fn redo(&mut self, doc: &mut Document) -> Option<CursorPath> {
        let txn = self.redo.pop()?;
        let ops = self.applied(doc, txn.ops).expect("redo ops apply");
        self.edits += 1;
        let caret = txn.after.clone();
        self.undo.push(Txn { ops, ..txn });
        Some(caret)
    }

    /// How many edits were applied (undo and redo count too): unchanged
    /// means the document is unchanged, a cheap test for the view.
    pub fn edits(&self) -> u64 {
        self.edits
    }

    /// The edit that last changed block `id` (at any depth: an edit inside
    /// a block changes every block around it too); 0 if none did.
    pub fn revision(&self, id: NodeId) -> u64 {
        self.revisions.get(&id).copied().unwrap_or(0)
    }

    /// The edit that last changed the header; 0 if none did.
    pub fn header_revision(&self) -> u64 {
        self.header_revision
    }

    /// Apply `ops` to `doc` as edit number `edits + 1`, marking the blocks
    /// they change with it: looked up before (what they remove) and after
    /// (what they add) applying.
    fn applied(&mut self, doc: &mut Document, ops: Vec<Op>) -> Result<Vec<Op>, OpError> {
        let revision = self.edits + 1;
        self.mark(doc, &ops, revision);
        let inverse = doc.apply_all(ops)?;
        self.mark(doc, &inverse, revision);
        Ok(inverse)
    }

    fn mark(&mut self, doc: &Document, ops: &[Op], revision: u64) {
        for op in ops {
            let (seq_node, items) = match op {
                Op::Insert { seq, items, .. } | Op::Replace { seq, items, .. } => {
                    (seq_node(seq), Some(items))
                }
                Op::Delete { seq, .. } => (seq_node(seq), None),
                Op::Wrap { row, .. } | Op::Unwrap { row, .. } => (Some(Some(*row)), None),
                Op::SetFile { .. } => (None, None),
            };
            match seq_node {
                Some(Some(id)) => {
                    for block in doc.block_chain(id) {
                        self.revisions.insert(block, revision);
                    }
                }
                Some(None) => self.header_revision = revision,
                None => {}
            }
            if let Some(Items::Blocks(blocks)) = items {
                let mut all = vec![];
                block_ids(blocks, &mut all);
                for id in all {
                    self.revisions.insert(id, revision);
                }
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}
