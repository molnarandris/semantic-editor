//! The vertical space between blocks, measured from Typst: the editor
//! typesets each block on its own, so the space Typst puts between them
//! (paragraph spacing, more around headings, the header's `set block(…)`
//! and show rules) is measured once per header from small samples. The gap
//! between two blocks is the height of both together minus their heights
//! alone.

use std::collections::HashMap;

use model::{Block, BlockNode};

use crate::compile::{Around, BLOCK_PAD_PT, block_document, compile};
use crate::world::BridgeWorld;

/// What a block's spacing depends on: its kind, a heading's level, an
/// environment's function.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SpaceKind {
    Paragraph,
    /// Levels from 3 on are one kind.
    Heading(u8),
    Math,
    Item,
    Env(String),
    Other,
}

impl SpaceKind {
    pub fn of(block: &BlockNode) -> SpaceKind {
        match &block.kind {
            Block::Paragraph(_) => SpaceKind::Paragraph,
            Block::Heading { level, .. } => SpaceKind::Heading((*level).clamp(1, 3)),
            Block::DisplayMath(_) => SpaceKind::Math,
            Block::Item { .. } => SpaceKind::Item,
            Block::Env { name, .. } => SpaceKind::Env(name.clone()),
            _ => SpaceKind::Other,
        }
    }

    /// A small block of this kind, as Typst source.
    fn sample(&self) -> String {
        match self {
            SpaceKind::Paragraph => "x".into(),
            SpaceKind::Heading(level) => format!("{} X", "=".repeat(*level as usize)),
            SpaceKind::Math => "$ x $".into(),
            SpaceKind::Item => "- x".into(),
            SpaceKind::Env(name) => format!("#{name}[x]"),
            SpaceKind::Other => "#block[x]".into(),
        }
    }
}

/// The gap in pt between blocks of each pair of kinds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spacing {
    gaps: HashMap<(SpaceKind, SpaceKind), f64>,
}

/// The gap used for a pair that was not measured (or failed to compile).
pub const DEFAULT_GAP_PT: f64 = 8.0;

impl Spacing {
    /// Measure the gaps between all pairs of `kinds` under `header`.
    pub fn measure(world: &mut BridgeWorld, header: &str, kinds: &[SpaceKind]) -> Spacing {
        let around = Around {
            header: header.into(),
            ..Around::default()
        };
        let mut height = |src: &str| {
            let (doc, _) = block_document(&around, src, 300.0);
            let doc = compile(world, &doc).ok()?;
            let page = doc.pages().first()?;
            Some(page.frame.height().to_pt() - 2.0 * BLOCK_PAD_PT)
        };
        let alone: Vec<Option<f64>> = kinds.iter().map(|k| height(&k.sample())).collect();
        let mut gaps = HashMap::new();
        for (a, ha) in kinds.iter().zip(&alone) {
            for (b, hb) in kinds.iter().zip(&alone) {
                let (Some(ha), Some(hb)) = (ha, hb) else {
                    continue;
                };
                // As the document is written: a list starts on the line
                // after the block before it, its items one tight list.
                let sep = if *b == SpaceKind::Item { "\n" } else { "\n\n" };
                let both = format!("{}{sep}{}", a.sample(), b.sample());
                if let Some(h) = height(&both) {
                    gaps.insert((a.clone(), b.clone()), (h - ha - hb).max(0.0));
                }
            }
        }
        Spacing { gaps }
    }

    /// The gap between a block of kind `a` and one of kind `b` below it.
    pub fn gap(&self, a: &SpaceKind, b: &SpaceKind) -> f64 {
        self.gaps
            .get(&(a.clone(), b.clone()))
            .copied()
            .unwrap_or(DEFAULT_GAP_PT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Typst's defaults: more space above a heading than between
    /// paragraphs; items of a list closer than paragraphs. The header's
    /// rules apply.
    #[test]
    fn gaps_from_typst() {
        let kinds = [
            SpaceKind::Paragraph,
            SpaceKind::Heading(1),
            SpaceKind::Heading(2),
            SpaceKind::Heading(3),
            SpaceKind::Math,
            SpaceKind::Item,
            SpaceKind::Other,
        ];
        let mut world = BridgeWorld::new();
        let s = Spacing::measure(&mut world, crate::DEFAULT_HEADER, &kinds);
        let (p, h) = (SpaceKind::Paragraph, SpaceKind::Heading(1));
        assert!(s.gap(&p, &h) > s.gap(&p, &p), "{s:?}");
        assert!(s.gap(&SpaceKind::Item, &SpaceKind::Item) < s.gap(&p, &p));
        let wide = Spacing::measure(
            &mut world,
            "#show heading: set block(above: 40pt)",
            &[p.clone(), h.clone()],
        );
        assert!((wide.gap(&p, &h) - 40.0).abs() < 0.5, "{wide:?}");
    }
}
