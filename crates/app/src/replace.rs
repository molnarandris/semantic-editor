//! Replacements from Claude (`#replace(about: "…", (`find`, `by`), …)`):
//! Claude writes the rule, the app finds the places. Matching is on each
//! block's Typst as Claude reads it (the export's), a block's own text only:
//! its nested blocks are matched on their own, so no place crosses blocks.
//! Spaces in the find text match any spaces or none; a hole `{1}`, `{2}`, …
//! matches a nonempty piece with balanced brackets that does not cross a
//! `$`, the shortest that lets the rest match, and the same hole in the
//! replacement puts it back. Places do not overlap; the pairs are tried in
//! order at each place.
//! The find bar uses the same matching with its own [`Rules`]: no holes,
//! spaces in formulas skipped, a formula alone found only in formulas.

use std::collections::HashMap;
use std::ops::Range;

use model::{Anchor, Block, BlockNode, Document, MathRow, NodeId, Point};
use typst_bridge::Style;

/// One pair of a replacement: what to find, what to replace it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pair {
    pub find: String,
    pub by: String,
}

/// Stands in for the text of a nested block: nothing matches it.
const NESTED: char = '\u{1}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Char(char),
    Spaces,
    Hole(usize),
}

/// The find text as tokens: a run of spaces is one token, `{n}` a hole
/// (with `holes`).
fn tokens(find: &str, holes: bool) -> Vec<Token> {
    let mut out = vec![];
    let mut rest = find;
    while let Some(c) = rest.chars().next() {
        if c.is_whitespace() {
            rest = rest.trim_start();
            out.push(Token::Spaces);
            continue;
        }
        if let Some((n, len)) = hole(rest).filter(|_| holes) {
            out.push(Token::Hole(n));
            rest = &rest[len..];
            continue;
        }
        out.push(Token::Char(c));
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// A hole `{n}` at the start of `s`: its number and length.
fn hole(s: &str) -> Option<(usize, usize)> {
    let inner = s.strip_prefix('{')?;
    let digits = inner.len() - inner.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let n = inner[..digits].parse().ok()?;
    inner[digits..].strip_prefix('}')?;
    Some((n, digits + 2))
}

/// How find texts are matched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    /// `{1}`, `{2}`, … are holes (Claude's replacements), else plain text.
    pub holes: bool,
    /// Spaces inside the paper's formulas may be skipped (`a+b` finds
    /// `a + b`).
    pub math_spaces: bool,
    /// Places only inside formulas (a formula alone in the find box).
    pub in_math: bool,
}

/// The rules of Claude's replacements.
pub const CLAUDE: Rules = Rules {
    holes: true,
    math_spaces: false,
    in_math: false,
};

/// The rules of the find bar: no holes, the exact spacing does not matter.
pub const FIND: Rules = Rules {
    holes: false,
    math_spaces: true,
    in_math: false,
};

/// What the find box's Typst searches for: a formula alone (`$x^2$`)
/// finds its inside in formulas only; `None` for an empty box.
pub fn query(typst: &str) -> Option<(String, Rules)> {
    let text = typst.trim();
    // No `$` inside but escaped ones.
    let lone = |inner: &&str| {
        let mut escaped = false;
        inner.chars().all(|c| {
            let ok = c != '$' || escaped;
            escaped = c == '\\' && !escaped;
            ok
        })
    };
    let formula = text
        .strip_prefix('$')
        .and_then(|t| t.strip_suffix('$'))
        .filter(lone);
    match formula.map(str::trim) {
        Some(inner) if !inner.is_empty() => Some((
            inner.to_string(),
            Rules {
                in_math: true,
                ..FIND
            },
        )),
        _ if text.is_empty() => None,
        _ => Some((text.to_string(), FIND)),
    }
}

/// A place found in a text: which pair, its byte range and what replaces
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub pair: usize,
    pub range: Range<usize>,
    pub by: String,
}

/// The places of `pairs` in `text`, in order.
pub fn find_in(text: &str, pairs: &[Pair], rules: Rules) -> Vec<Found> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let m = Matcher {
        math: math_flags(&chars),
        chars,
        rules,
    };
    let chars = &m.chars;
    let offset = |j: usize| chars.get(j).map_or(text.len(), |&(i, _)| i);
    let patterns: Vec<Vec<Token>> = pairs.iter().map(|p| tokens(&p.find, rules.holes)).collect();
    let mut out = vec![];
    let mut j = 0;
    'places: while j < chars.len() {
        for (k, pattern) in patterns.iter().enumerate() {
            let mut holes = vec![];
            let Some(end) = m.matches(pattern, j, j, &mut holes) else {
                continue;
            };
            if end == j || rules.in_math && !m.math[j..end].iter().all(|&x| x) {
                continue;
            }
            let piece = |n: usize| {
                holes
                    .iter()
                    .find(|&&(m, _, _)| m == n)
                    .map(|&(_, a, b)| &text[offset(a)..offset(b)])
            };
            let by = match rules.holes {
                true => fill(&pairs[k].by, piece),
                false => pairs[k].by.clone(),
            };
            out.push(Found {
                pair: k,
                range: offset(j)..offset(end),
                by,
            });
            j = end;
            continue 'places;
        }
        j += 1;
    }
    out
}

/// For each char, whether it is inside a formula (between `$`s, not
/// counting them; an escaped `\$` is no `$`).
fn math_flags(chars: &[(usize, char)]) -> Vec<bool> {
    let mut out = Vec::with_capacity(chars.len());
    let (mut inside, mut escaped) = (false, false);
    for &(_, c) in chars {
        match c {
            '$' if !escaped => {
                out.push(false);
                inside = !inside;
            }
            _ => out.push(inside),
        }
        escaped = c == '\\' && !escaped;
    }
    out
}

/// A text to match in, with how.
struct Matcher {
    chars: Vec<(usize, char)>,
    math: Vec<bool>,
    rules: Rules,
}

impl Matcher {
    /// Where `pattern` matching from char `j` ends (the place starting at
    /// `start`), the holes it set (number, start, end) in `holes`.
    fn matches(
        &self,
        pattern: &[Token],
        start: usize,
        mut j: usize,
        holes: &mut Vec<(usize, usize, usize)>,
    ) -> Option<usize> {
        let chars = &self.chars;
        let Some((&token, rest)) = pattern.split_first() else {
            return Some(j);
        };
        match token {
            Token::Char(c) => {
                // Spaces in a formula, not at the place's start.
                while self.rules.math_spaces
                    && j > start
                    && self.math.get(j) == Some(&true)
                    && chars[j].1.is_whitespace()
                    && chars[j].1 != c
                {
                    j += 1;
                }
                match chars.get(j) {
                    Some(&(_, d)) if d == c => self.matches(rest, start, j + 1, holes),
                    _ => None,
                }
            }
            Token::Spaces => {
                let run = chars[j.min(chars.len())..]
                    .iter()
                    .take_while(|(_, c)| c.is_whitespace())
                    .count();
                (0..=run)
                    .rev()
                    .find_map(|n| self.matches(rest, start, j + n, holes))
            }
            // The same hole again: the same text.
            Token::Hole(n) if holes.iter().any(|h| h.0 == n) => {
                let &(_, a, b) = holes.iter().find(|h| h.0 == n)?;
                let same =
                    (0..b - a).all(|k| chars.get(j + k).map(|c| c.1) == Some(chars[a + k].1));
                match same {
                    true => self.matches(rest, start, j + b - a, holes),
                    false => None,
                }
            }
            Token::Hole(n) => {
                let mut open = vec![];
                let mut e = j;
                while let Some(&(_, c)) = chars.get(e) {
                    match c {
                        '$' | NESTED => return None,
                        '\\' => e += 1,
                        '(' | '[' | '{' => open.push(c),
                        ')' | ']' | '}' => {
                            let expected = match c {
                                ')' => '(',
                                ']' => '[',
                                _ => '{',
                            };
                            if open.pop() != Some(expected) {
                                return None;
                            }
                        }
                        _ => {}
                    }
                    e = (e + 1).min(chars.len());
                    if open.is_empty() {
                        holes.push((n, j, e));
                        if let Some(end) = self.matches(rest, start, e, holes) {
                            return Some(end);
                        }
                        holes.pop();
                    }
                }
                None
            }
        }
    }
}

/// `by` with each hole `{n}` replaced by its piece (left as it is if the
/// find text has no such hole).
fn fill<'a>(by: &str, piece: impl Fn(usize) -> Option<&'a str>) -> String {
    let mut out = String::new();
    let mut rest = by;
    while let Some(c) = rest.chars().next() {
        if let Some((n, len)) = hole(rest)
            && let Some(p) = piece(n)
        {
            out.push_str(p);
            rest = &rest[len..];
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// A block to replace and its new Typst.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub block: NodeId,
    /// What kind of block (`paragraph`, `lemma`, …), for the card.
    pub kind: String,
    pub new: String,
    /// How many places it has (its nested blocks' included).
    pub places: usize,
}

/// The places of a replacement in a document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// How many places each pair finds.
    pub counts: Vec<usize>,
    /// How many blocks have places.
    pub blocks: usize,
    /// The blocks to replace: those with places, but not inside another
    /// one (that is replaced with them), a caption's figure for a caption.
    pub changes: Vec<Change>,
    /// The places as ranges of the paper, in order, to show them; a place
    /// with no text or formula in it (in a label) has none.
    pub ranges: Vec<Anchor>,
}

impl Places {
    pub fn total(&self) -> usize {
        self.counts.iter().sum()
    }
}

/// The places of `pairs` in `doc`'s blocks (not in its header, code,
/// drawings, pictures, the bibliography or the title block).
pub fn places(doc: &Document, pairs: &[Pair], rules: Rules) -> Places {
    places_at(doc, pairs, rules, None)
}

/// [`places`], only the place shown as range `only` if given (to replace
/// just the place selected).
pub fn places_at(doc: &Document, pairs: &[Pair], rules: Rules, only: Option<Anchor>) -> Places {
    let mut out = Places {
        counts: vec![0; pairs.len()],
        ..Places::default()
    };
    for top in &doc.blocks {
        let (text, map) = typst_bridge::serialize_block_styled(top, Style::Readable);
        // Each block with places (its parent, places), in document order.
        let mut found: Vec<(Option<&BlockNode>, &BlockNode, Vec<Found>)> = vec![];
        let mut ends = None;
        let mut stack = vec![(None, top)];
        while let Some((parent, block)) = stack.pop() {
            let children = block.kind.body().map(|b| &b[..]).unwrap_or_default();
            stack.extend(children.iter().rev().map(|c| (Some(block), c)));
            let Some(range) = map.range(block.id).filter(|_| matched(&block.kind)) else {
                continue;
            };
            let mut own = text[range.clone()].to_string();
            for child in children {
                if let Some(r) = map.range(child.id) {
                    let (a, b) = (r.start - range.start, r.end - range.start);
                    own.replace_range(a..b, &NESTED.to_string().repeat(b - a));
                }
            }
            let mut places = find_in(&own, pairs, rules);
            for p in &mut places {
                p.range = p.range.start + range.start..p.range.end + range.start;
            }
            if let Some(only) = only {
                let ends = ends.get_or_insert_with(|| position_bytes(doc, top, &map));
                places.retain(|p| anchor_of(top, ends, p) == Some(only));
            }
            if places.is_empty() {
                continue;
            }
            for p in &places {
                out.counts[p.pair] += 1;
            }
            out.blocks += 1;
            found.push((parent, block, places));
        }
        let mut all: Vec<&Found> = found.iter().flat_map(|f| &f.2).collect();
        all.sort_by_key(|p| p.range.start);
        if !all.is_empty() {
            let ends = ends.get_or_insert_with(|| position_bytes(doc, top, &map));
            out.ranges
                .extend(all.iter().filter_map(|p| anchor_of(top, ends, p)));
        }
        // Replace the outermost blocks with places, with all inside them.
        let mut covered: Vec<Range<usize>> = vec![];
        for (parent, block, _) in &found {
            let block = match (&block.kind, parent) {
                (Block::Caption(_), Some(figure)) => figure,
                _ => block,
            };
            let Some(range) = map.range(block.id) else {
                continue;
            };
            if covered
                .iter()
                .any(|c| c.start <= range.start && range.end <= c.end)
            {
                continue;
            }
            let inside: Vec<&&Found> = all
                .iter()
                .filter(|p| range.start <= p.range.start && p.range.end <= range.end)
                .collect();
            let mut new = text[range.clone()].to_string();
            for p in inside.iter().rev() {
                new.replace_range(
                    p.range.start - range.start..p.range.end - range.start,
                    &p.by,
                );
            }
            let kind = match &block.kind {
                Block::Env { name, .. } => name.clone(),
                _ => block.label().to_string(),
            };
            out.changes.push(Change {
                block: block.id,
                kind,
                new,
                places: inside.len(),
            });
            covered.push(range);
        }
    }
    out
}

/// Each caret position of top-level block `top` (serialized with `map`):
/// where it is as a range's start and as its end, see [`byte_of`].
fn position_bytes(
    doc: &Document,
    top: &BlockNode,
    map: &typst_bridge::SpanMap,
) -> Vec<(usize, usize, Point)> {
    let rows = rows_of(top);
    doc.positions(top)
        .iter()
        .filter_map(|c| {
            let point = doc.point_at(c)?;
            let (start, end) = byte_of(&rows, map, point)?;
            Some((start, end, point))
        })
        .collect()
}

/// The formula rows of `top` and the blocks inside it, at any depth, by
/// id: looked up for each caret position (searching the whole paper for
/// each made the find bar slow).
fn rows_of(top: &BlockNode) -> HashMap<NodeId, &MathRow> {
    fn add<'a>(row: &'a MathRow, out: &mut HashMap<NodeId, &'a MathRow>) {
        out.insert(row.id, row);
        for node in &row.nodes {
            for (_, child) in node.children() {
                add(child, out);
            }
        }
    }
    let mut out = HashMap::new();
    let mut stack = vec![top];
    while let Some(block) = stack.pop() {
        for row in block.rows() {
            add(row, &mut out);
        }
        stack.extend(block.kind.body().into_iter().flatten());
    }
    out
}

/// A place in top-level block `top` as a range of the paper: from the
/// first caret position at or after its start to the last one at or before
/// its end (`ends` from [`position_bytes`]); `None` if nothing is between
/// (a place in a label).
fn anchor_of(top: &BlockNode, ends: &[(usize, usize, Point)], place: &Found) -> Option<Anchor> {
    let (a, b) = (place.range.start, place.range.end);
    let (i, start) = ends
        .iter()
        .filter(|e| e.0 >= a)
        .min_by_key(|e| e.0)
        .map(|e| (e.0, e.2))?;
    let (j, end) = ends
        .iter()
        .filter(|e| e.1 <= b)
        .max_by_key(|e| e.1)
        .map(|e| (e.1, e.2))?;
    (i < j).then_some(Anchor::Range {
        block: top.id,
        start,
        end_block: top.id,
        end,
    })
}

/// Where caret point `p` is in a block's Typst serialized with `map`, as
/// the start and as the end of a range: in a text, before its char (both);
/// in a formula, before the node after it and after the node before it
/// (spaces between nodes are in neither). `rows`: the block's, see
/// [`rows_of`].
fn byte_of(
    rows: &HashMap<NodeId, &MathRow>,
    map: &typst_bridge::SpanMap,
    p: Point,
) -> Option<(usize, usize)> {
    if let Some(byte) = map.text_byte_of(p.node, p.offset) {
        return Some((byte, byte));
    }
    let row = rows.get(&p.node)?;
    let around = map.range(row.id);
    let after = row.nodes.get(p.offset).and_then(|n| map.range(n.id));
    let before = p
        .offset
        .checked_sub(1)
        .and_then(|k| map.range(row.nodes.get(k)?.id));
    let start = after.as_ref().or(around.as_ref())?.start;
    let end = before.as_ref().or(around.as_ref())?;
    Some((start, if before.is_some() { end.end } else { end.start }))
}

/// Whether a block's own Typst is searched: text and formulas, with the
/// titles of environments and terms, not code or files.
fn matched(kind: &Block) -> bool {
    matches!(
        kind,
        Block::Heading { .. }
            | Block::Paragraph(_)
            | Block::DisplayMath(_)
            | Block::Env { .. }
            | Block::Item { .. }
            | Block::Caption(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(find: &str, by: &str) -> Pair {
        Pair {
            find: find.into(),
            by: by.into(),
        }
    }

    fn replaced(text: &str, pairs: &[Pair]) -> String {
        let mut out = text.to_string();
        for p in find_in(text, pairs, CLAUDE).iter().rev() {
            out.replace_range(p.range.clone(), &p.by);
        }
        out
    }

    /// A hole takes the shortest balanced piece; spaces in the find text
    /// match any spaces or none.
    #[test]
    fn holes_and_spaces() {
        let hat = [pair(r"\^ ({1})", "hat({1})")];
        assert_eq!(
            replaced(r"$\^(x) + \^ (f(y)) = \^(a)_(b)$", &hat),
            "$hat(x) + hat(f(y)) = hat(a)_(b)$"
        );
        // Not balanced, or across a `$`: no place.
        assert_eq!(replaced(r"$\^(x$ and $y)$", &hat), r"$\^(x$ and $y)$");
        let swap = [pair("f({1}, {2})", "f({2}, {1})")];
        assert_eq!(replaced("f(a, g(b, c))", &swap), "f(g(b, c), a)");
        // An escaped bracket does not count.
        assert_eq!(replaced(r"\^(\()", &hat), r"hat(\()");
    }

    /// Only the place at a range: replacing the place selected.
    #[test]
    fn one_place() {
        let doc = typst_bridge::import_typ("A cat, a cat.\n\nAnd a cat.");
        let pairs = [pair("cat", "dog")];
        let all = places(&doc, &pairs, FIND);
        assert_eq!((all.total(), all.ranges.len()), (3, 3));
        let second = places_at(&doc, &pairs, FIND, Some(all.ranges[1]));
        assert_eq!((second.total(), second.ranges), (1, vec![all.ranges[1]]));
        assert_eq!(second.changes[0].new, "A cat, a dog.");
    }

    /// The find bar's rules: spaces in formulas do not matter, braces are
    /// plain text, and a formula alone finds only inside formulas.
    #[test]
    fn find_rules() {
        let ranges = |text: &str, find: &str, rules: Rules| -> Vec<Range<usize>> {
            find_in(text, &[pair(find, "")], rules)
                .into_iter()
                .map(|f| f.range)
                .collect()
        };
        assert_eq!(ranges("$a + b$ and a+b", "a+b", FIND), [1..6, 12..15]);
        assert!(ranges("$a + b$", "a+b", CLAUDE).is_empty());
        assert_eq!(ranges("$ a+b $", "a + b", FIND), vec![(2..5)]);
        assert_eq!(ranges("x {1} x", "{1}", FIND), vec![(2..5)]);
        let math = Rules {
            in_math: true,
            ..FIND
        };
        assert_eq!(ranges("x and $x^2 + x$", "x", math), [7..8, 13..14]);
        assert!(ranges(r"\$x\$ $y$", "x", math).is_empty());
    }

    /// The find box's Typst: a formula alone searches inside formulas.
    #[test]
    fn find_queries() {
        let math = Rules {
            in_math: true,
            ..FIND
        };
        assert_eq!(query(" $ x^2 $ "), Some(("x^2".into(), math)));
        assert_eq!(query("$a$ or $b$"), Some(("$a$ or $b$".into(), FIND)));
        assert_eq!(query("costs \\$5"), Some(("costs \\$5".into(), FIND)));
        assert_eq!(query("  "), None);
        assert_eq!(query("$$"), Some(("$$".into(), FIND)));
    }

    /// Places do not overlap, the first pair wins at a place, and a
    /// replacement is not searched again.
    #[test]
    fn places_in_order() {
        let pairs = [pair("ab", "b"), pair("b", "ab")];
        let found = find_in("abb", &pairs, CLAUDE);
        assert_eq!(
            found
                .iter()
                .map(|f| (f.pair, f.range.clone()))
                .collect::<Vec<_>>(),
            [(0, 0..2), (1, 2..3)]
        );
        assert_eq!(replaced("abb", &pairs), "bab");
        assert!(find_in("x", &[pair(" ", "y")], CLAUDE).is_empty());
    }

    /// The places in a document: nested blocks on their own, a theorem's
    /// title in the theorem, a caption's change is its figure's; one block
    /// replaced for places in it and in a block inside it.
    #[test]
    fn places_in_a_document() {
        let doc = typst_bridge::import_typ(
            "#lemma[Of $tilde(x)$][\n  Let $tilde(y)$.\n]\n\nNo.\n\n- $tilde(z)$\n\n#figure(image(\"a.png\"), caption: [$tilde(w)$])",
        );
        let places = places(&doc, &[pair("tilde({1})", "{1}'")], CLAUDE);
        assert_eq!(places.counts, [4]);
        assert_eq!(places.blocks, 4);
        let new: Vec<_> = places
            .changes
            .iter()
            .map(|c| (c.kind.as_str(), c.places))
            .collect();
        assert_eq!(
            new,
            [("lemma", 2), ("paragraph", 1), ("figure", 1)],
            "{places:?}"
        );
        assert!(places.changes[0].new.contains("Of $x'$"));
        assert!(places.changes[0].new.contains("Let $y'$."));
        assert!(places.changes[2].new.contains("caption: [$w'$]"));
        assert_eq!(places.ranges.len(), 4);
    }

    /// A place as a range of the paper: in text, from its first char to
    /// after its last; in a formula, over its nodes.
    #[test]
    fn places_as_ranges() {
        let doc = typst_bridge::import_typ("Let all $a + hat(b) + c$ be.");
        let ends = |places: &Places| match places.ranges[..] {
            [Anchor::Range { start, end, .. }] => (start, end),
            _ => panic!("{places:?}"),
        };
        let (start, end) = ends(&places(&doc, &[pair("all", "every")], CLAUDE));
        let text = doc.inline(start.node).map(|i| &i.kind);
        let Some(model::Inline::Text(text)) = text else {
            panic!("{text:?}");
        };
        let chars: String = text
            .chars()
            .skip(start.offset)
            .take(end.offset - start.offset)
            .collect();
        assert_eq!((end.node, chars.as_str()), (start.node, "all"));
        let (start, end) = ends(&places(&doc, &[pair("hat({1})", "{1}")], CLAUDE));
        assert_eq!((end.node, end.offset), (start.node, start.offset + 1));
        let row = doc.find_row(start.node).unwrap();
        let hat = typst_bridge::serialize_math_node(&row.nodes[start.offset]);
        assert!(hat.contains("hat"), "{hat}");
    }
}
