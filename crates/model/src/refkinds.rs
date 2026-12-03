//! References by number (`@Eq. 15`, `@Lemma 3`): the kinds a reference can
//! name, how a typed kind word matches them, and the label a referenced
//! block without one gets.

use crate::tree::{Block, BlockNode, Document, NodeId};

/// Short forms that are not a start of the kind's name, both ways
/// (`Thm` for a theorem, `Theorem` for an environment named `thm`).
const ALIASES: &[(&str, &str)] = &[
    ("thm", "theorem"),
    ("defn", "definition"),
    ("sec", "section"),
    ("eq", "equation"),
];

/// What a reference to this block calls it: `equation`, `section`, or an
/// environment's name (`lemma`); `None` if it cannot be referenced.
pub fn ref_kind(block: &Block) -> Option<&str> {
    match block {
        Block::Heading { .. } => Some("section"),
        Block::DisplayMath(_) => Some("equation"),
        Block::Env { name, .. } => Some(name.as_str()),
        _ => None,
    }
}

/// Whether the word typed for a kind (`Eq.`, `lem`, `Thm`) names `kind`:
/// a start of its name, ignoring case and a final dot, short forms too.
pub fn kind_matches(kind: &str, typed: &str) -> bool {
    let typed = typed.trim_end_matches('.').to_lowercase();
    if typed.is_empty() {
        return false;
    }
    let long = |w: &str| -> String {
        ALIASES
            .iter()
            .find(|(short, _)| *short == w)
            .map_or(w.to_string(), |(_, long)| long.to_string())
    };
    let kind = kind.to_lowercase();
    long(&kind).starts_with(&long(&typed)) || kind.starts_with(&typed)
}

impl Document {
    /// The blocks a reference can name, in document order (environments
    /// before their bodies).
    pub fn referable(&self) -> Vec<&BlockNode> {
        let mut out = vec![];
        fn walk<'a>(blocks: &'a [BlockNode], out: &mut Vec<&'a BlockNode>) {
            for block in blocks {
                if ref_kind(&block.kind).is_some() {
                    out.push(block);
                }
                if let Some(body) = block.kind.body() {
                    walk(body, out);
                }
            }
        }
        walk(&self.blocks, &mut out);
        out
    }

    /// Whether `typed` names the kind of some block a reference can name.
    pub fn is_ref_kind(&self, typed: &str) -> bool {
        self.referable()
            .iter()
            .filter_map(|b| ref_kind(&b.kind))
            .any(|kind| kind_matches(kind, typed))
    }

    /// The label block `id` gets when it is referenced by number: its kind's
    /// short name and its id (`eq-42`, `sec-7`, `lemma-12`), with a suffix
    /// if that is taken (`eq-42-2`).
    pub fn new_label(&self, id: NodeId) -> Option<String> {
        let kind = ref_kind(&self.block(id)?.kind)?;
        let short = match kind {
            "equation" => "eq",
            "section" => "sec",
            k => k,
        };
        let base = format!("{short}-{}", id.0);
        let taken = |l: &str| self.labels().iter().any(|(x, _)| *x == l);
        if !taken(&base) {
            return Some(base);
        }
        (2..).map(|n| format!("{base}-{n}")).find(|l| !taken(l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_words() {
        for typed in ["Eq.", "eq", "Equation", "EQU"] {
            assert!(kind_matches("equation", typed), "{typed}");
        }
        assert!(kind_matches("theorem", "Thm"));
        assert!(kind_matches("thm", "Theorem"));
        assert!(kind_matches("thm", "thm."));
        assert!(kind_matches("lemma", "Lem."));
        assert!(kind_matches("section", "Sec"));
        assert!(!kind_matches("lemma", "Le x"));
        assert!(!kind_matches("lemma", "Thm"));
        assert!(!kind_matches("equation", ""));
        assert!(!kind_matches("equation", "."));
    }

    #[test]
    fn new_labels_never_clash() {
        let mut d = Document::empty();
        let x = d.ident("x");
        let eq = d.display(vec![x]);
        let id = eq.id;
        let t = d.text("A");
        let mut taken = d.heading(1, vec![t]);
        taken.label = format!("eq-{}", id.0);
        d.blocks = vec![eq, taken];
        assert_eq!(d.new_label(id), Some(format!("eq-{}-2", id.0)));
        let heading = d.blocks[1].id;
        assert_eq!(d.new_label(heading), Some(format!("sec-{}", heading.0)));
    }
}
