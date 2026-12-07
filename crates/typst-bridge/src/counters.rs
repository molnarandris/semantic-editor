//! Counter state chained through blocks.
//!
//! Every block compiles as its own document, so Typst counters (heading
//! numbers, equation numbers, theorem numbers, the header's own counters)
//! would restart in each one. A counter-sensitive block therefore gets a
//! prefix that sets the counters to their values at its start, and a suffix
//! that reports their values at its end as labelled metadata, which the next
//! sensitive block starts from.
//!
//! The state is a list of counters as Typst expressions with their values.
//! It starts with the counters named in the document's code; the suffix adds
//! the counter of every figure kind the block contains
//! (`counter(figure.where(kind: "lemma"))`), so theorems built as figures are
//! numbered on without the editor knowing their kinds.
//!
//! Theorem packages that count in a `state` instead (ctheorems) have their
//! states in `THEOREM_STATES`; one joins the chain from the block that
//! first sets it. Values travel as Typst source (`repr`), so only states
//! holding plain data (numbers, arrays, dictionaries) can be listed.

use typst::foundations::{Label, Value};
use typst::introspection::{Introspector, MetadataElem};
use typst::utils::PicoStr;
use typst_layout::PagedDocument;

use crate::serialize::quoted;

/// Counters and states (Typst expressions) and their values (Typst source,
/// `(2, 1)` for a counter).
pub type CounterState = Vec<(String, String)>;

/// States that theorem packages count in: ctheorems 1.1.3 (`thm`) and
/// 2.0.0 (`thm-counters`), as key and the package's initial value: states
/// of one key share updates but not the initial value, and the package's
/// updates fail on any other.
const THEOREM_STATES: &[(&str, &str)] = &[
    ("thm", "(counters: (heading: ()), latest: ())"),
    ("thm-counters", "(:)"),
];

/// Label of the metadata that reports a block's end state.
const END_LABEL: &str = "sem-end";

/// The counters to carry from block to block from the start: headings,
/// equations, footnotes, and every `counter("…")` that `code` (header and
/// code blocks) names.
pub fn tracked_counters(code: &str) -> Vec<String> {
    let mut tracked = vec![
        "counter(heading)".to_string(),
        "counter(math.equation)".to_string(),
        "counter(footnote)".to_string(),
    ];
    let mut rest = code;
    while let Some(start) = rest.find("counter(\"") {
        let name_start = start + "counter(\"".len();
        let Some(len) = rest[name_start..].find('"') else {
            break;
        };
        let expr = format!("counter(\"{}\")", &rest[name_start..name_start + len]);
        if !tracked.contains(&expr) {
            tracked.push(expr);
        }
        rest = &rest[name_start + len..];
    }
    tracked
}

/// The counters at the start of a document.
pub fn initial_state(tracked: &[String]) -> CounterState {
    tracked.iter().map(|e| (e.clone(), "(0,)".into())).collect()
}

/// Typst code around a sensitive block's snippet: the prefix sets the
/// counters to `start`, the suffix reports them (and the counters of the
/// block's figure kinds, and the theorem states it set) at the end.
pub fn chain_code(start: &CounterState) -> (String, String) {
    let mut prefix = String::new();
    for (expr, value) in start {
        prefix.push_str(&format!("#{expr}.update({value})\n"));
    }
    let known: Vec<String> = start.iter().map(|(e, _)| quoted(e)).collect();
    let states: Vec<String> = THEOREM_STATES
        .iter()
        .map(|(key, init)| {
            let expr = format!("state({}, {init})", quoted(key));
            format!("({}, {})", quoted(&expr), quoted(init))
        })
        .collect();
    let suffix = format!(
        "\n#context [#metadata({{
  let known = ({},)
  for f in query(figure) {{
    let e = \"counter(figure.where(kind: \" + repr(f.kind) + \"))\"
    if e not in known {{ known.push(e) }}
  }}
  for (e, init) in ({},) {{
    if e not in known and eval(e).get() != eval(init) {{ known.push(e) }}
  }}
  known.map(e => (e, repr(eval(e).get())))
}}) <{END_LABEL}>]",
        known.join(", "),
        states.join(", ")
    );
    (prefix, suffix)
}

/// The end state a compiled block reported, if it has a chain suffix.
pub fn end_state(doc: &PagedDocument) -> Option<CounterState> {
    let label = Label::new(PicoStr::intern(END_LABEL))?;
    let content = doc.introspector().query_label(label).ok()?;
    counter_state(&content.to_packed::<MetadataElem>()?.value)
}

/// A reported `((expr, value source), …)` array.
fn counter_state(value: &Value) -> Option<CounterState> {
    let Value::Array(counters) = value else {
        return None;
    };
    counters
        .iter()
        .map(|pair| {
            let Value::Array(pair) = pair else {
                return None;
            };
            let [Value::Str(expr), Value::Str(value)] = pair.as_slice() else {
                return None;
            };
            Some((expr.to_string(), value.to_string()))
        })
        .collect()
}

/// What a label points to, as a block that defines it reports: the counter
/// a reference to it shows (a Typst expression, as in [`CounterState`]) and
/// its value there, and the heading counter and theorem states there
/// (ctheorems numbers a reference from these).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LabelTarget {
    pub label: String,
    pub counter: String,
    pub value: Vec<i64>,
    pub before: CounterState,
    /// Its number as the document shows it ("4.3" for a theorem numbered
    /// within sections, whose counter is at 3), without the brackets or
    /// dots around it: what a reference by number is typed with.
    #[serde(default)]
    pub shown: String,
}

impl LabelTarget {
    /// Its number as shown ("4.3"); the counter's value ("3") from a
    /// layout cached before numbers were reported as shown.
    pub fn number(&self) -> String {
        if !self.shown.is_empty() {
            return self.shown.clone();
        }
        let n: Vec<String> = self.value.iter().map(i64::to_string).collect();
        n.join(".")
    }
}

/// The heading counter and theorem states, as Typst expressions.
fn theorem_context() -> Vec<String> {
    let mut exprs = vec!["counter(heading)".to_string()];
    for (key, init) in THEOREM_STATES {
        exprs.push(format!("state({}, {init})", quoted(key)));
    }
    exprs
}

/// Label of the metadata that reports a block's labels.
const LABELS_LABEL: &str = "sem-labels";

/// Typst code reporting what `labels` (defined in the block) point to: for
/// each, the counter a reference shows and its value, or `none` if it
/// cannot be referenced (no numbering, defined twice, or not a heading,
/// equation or figure). After the block, a page per label with a reference
/// to it (none if it cannot be referenced): the number it shows, however a
/// package makes it (ctheorems: from its state). Only the first page is
/// drawn.
pub fn label_report(labels: &[String]) -> String {
    if labels.is_empty() {
        return String::new();
    }
    let items: Vec<String> = labels
        .iter()
        .map(|l| format!("label({})", quoted(l)))
        .collect();
    format!(
        "\n#context [#metadata(({items},).map(l => {{
  let found = query(l)
  if found.len() != 1 {{ return none }}
  let el = found.first()
  let f = el.func()
  let expr = if f == heading {{ \"counter(heading)\" }} else if f == math.equation {{
    \"counter(math.equation)\"
  }} else if f == figure {{
    \"counter(figure.where(kind: \" + repr(el.kind) + \"))\"
  }} else {{ return none }}
  if el.numbering == none {{ return none }}
  let before = ({context},).map(e => (e, repr(eval(e).at(el.location()))))
  (str(l), expr, eval(expr).at(el.location()), before)
}})) <{LABELS_LABEL}>]
#for l in ({items},) {{
  pagebreak()
  context if query(l).len() == 1 and query(l).first().func() in (heading, math.equation, figure) and query(l).first().numbering != none {{ ref(l) }}
}}",
        items = items.join(", "),
        context = theorem_context()
            .iter()
            .map(|e| quoted(e))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// The labels a compiled block reported (see [`label_report`]); those that
/// cannot be referenced are left out.
pub fn label_targets(doc: &PagedDocument) -> Vec<LabelTarget> {
    let Some(label) = Label::new(PicoStr::intern(LABELS_LABEL)) else {
        return vec![];
    };
    let Ok(content) = doc.introspector().query_label(label) else {
        return vec![];
    };
    let Some(Value::Array(items)) = content.to_packed::<MetadataElem>().map(|m| &m.value) else {
        return vec![];
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let Value::Array(item) = item else {
                return None;
            };
            let [
                Value::Str(label),
                Value::Str(counter),
                Value::Array(value),
                before,
            ] = item.as_slice()
            else {
                return None;
            };
            let value = value
                .iter()
                .map(|v| match v {
                    Value::Int(n) => Some(*n),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(LabelTarget {
                label: label.to_string(),
                counter: counter.to_string(),
                value,
                before: counter_state(before)?,
                // The reference to it, on the page after the block's for
                // each label (see `label_report`).
                shown: doc
                    .pages()
                    .get(i + 1)
                    .map(|p| bare_number(&frame_text(&p.frame)))
                    .unwrap_or_default(),
            })
        })
        .collect()
}

/// The text of a frame, in order.
fn frame_text(frame: &typst::layout::Frame) -> String {
    let mut out = String::new();
    for (_, item) in frame.items() {
        match item {
            typst::layout::FrameItem::Group(g) => out.push_str(&frame_text(&g.frame)),
            typst::layout::FrameItem::Text(t) => out.push_str(&t.text),
            _ => {}
        }
    }
    out
}

/// A number as shown, without what surrounds it: `(4.3)` → `4.3`,
/// `Lemma A.1.` → `A.1` (its last word).
fn bare_number(shown: &str) -> String {
    let outer = |c: char| !c.is_alphanumeric();
    let last = shown.trim_matches(outer).rsplit(char::is_whitespace).next();
    last.unwrap_or("").trim_matches(outer).to_string()
}

/// Typst code, after a block, making `target` resolvable there: an
/// invisible `element` (a heading, equation or environment call like the
/// one labelled) with the label, its counter set so the element gets the
/// target's number (and the heading counter and theorem states as there,
/// for ctheorems). References in the block then render as in the full
/// document, with the header's supplements and numbering.
pub fn ref_stub(target: &LabelTarget, element: &str) -> String {
    let mut value = target.value.clone();
    if let Some(last) = value.last_mut() {
        *last -= 1; // the element steps the counter back up
    }
    let items: Vec<String> = value.iter().map(i64::to_string).collect();
    let comma = if items.len() == 1 { "," } else { "" };
    let before: String = target
        .before
        .iter()
        .map(|(expr, value)| format!("\n#{expr}.update({value})"))
        .collect();
    format!(
        "{before}\n#{}.update(({}{comma}))\n#place(hide[{element} <{}>])",
        target.counter,
        items.join(", "),
        target.label
    )
}

/// An invisible element like the one `target` labels, known only from its
/// counter (a label in raw Typst): a heading, an equation, or a figure of a
/// built-in kind. `None` for other figures (their supplement is unknown).
pub fn stand_in(target: &LabelTarget) -> Option<String> {
    match target.counter.as_str() {
        "counter(heading)" => Some(format!("#heading(level: {})[]", target.value.len())),
        "counter(math.equation)" => Some("#math.equation(block: true)[]".to_string()),
        c => {
            let kind = c
                .strip_prefix("counter(figure.where(kind: ")?
                .strip_suffix("))")?;
            ["image", "table", "raw"]
                .contains(&kind)
                .then(|| format!("#figure(kind: {kind})[]"))
        }
    }
}

/// Typst code, before a block, showing references to `label` as a red
/// `@label` (a missing, unnumbered or duplicate target) instead of failing.
pub fn missing_ref(label: &str) -> String {
    format!(
        "#show ref.where(target: label({})): _ => text(fill: rgb(\"#c01c28\"), {})\n",
        quoted(label),
        quoted(&format!("@{label}"))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Around, BridgeWorld, block_document, compile};

    /// Numbered headings and equations, a custom counter, and theorem
    /// environments built as figures of their own kinds (as real papers do).
    const HEADER: &str = "\
#set heading(numbering: \"1.1\")
#set math.equation(numbering: \"(1)\")
#let thm-count = counter(\"thm\")
#let env(kind, name) = body => figure(kind: kind, supplement: name, numbering: \"1\", body)
#let lemma = env(\"lemma\", \"Lemma\")
#let theorem = env(\"theorem\", \"Theorem\")
";

    /// Counter-sensitive blocks of a small document.
    const BLOCKS: &[&str] = &[
        "= Intro",
        "$ a = b $",
        "#lemma[First lemma.]",
        "== Details",
        "#counter(\"thm\").step()\n*Claim #context counter(\"thm\").display().*",
        "#lemma[Second lemma.]\n#theorem[A theorem.]",
        "$ c = d $",
        "= Next",
        "== More",
        "#theorem[Another theorem.]",
        "#counter(\"thm\").step()",
        "$ e = f $",
    ];

    fn compile_block(world: &mut BridgeWorld, around: &Around, snippet: &str) -> PagedDocument {
        let (src, _) = block_document(around, snippet, 300.0);
        compile(world, &src).unwrap()
    }

    #[test]
    fn finds_the_named_counters() {
        assert_eq!(
            tracked_counters(HEADER),
            [
                "counter(heading)",
                "counter(math.equation)",
                "counter(footnote)",
                "counter(\"thm\")"
            ]
        );
    }

    /// The chained end state of every block equals the counters at the same
    /// place in a compile of the whole document, theorem kinds included.
    #[test]
    fn chained_counters_match_a_full_compile() {
        let mut world = BridgeWorld::new();
        let mut chained = vec![];
        let mut state = initial_state(&tracked_counters(HEADER));
        for snippet in BLOCKS {
            let (prefix, suffix) = chain_code(&state);
            let around = Around {
                header: HEADER.into(),
                prefix,
                suffix,
                ..Around::default()
            };
            state = end_state(&compile_block(&mut world, &around, snippet)).unwrap();
            chained.push(state.clone());
        }

        // The whole document, with a probe of the same counters after every
        // block.
        let mut src = format!("{HEADER}\n");
        for (i, (snippet, state)) in BLOCKS.iter().zip(&chained).enumerate() {
            let exprs: Vec<String> = state.iter().map(|(e, _)| quoted(e)).collect();
            src.push_str(&format!(
                "{snippet}\n#context [#metadata(({},).map(e => repr(eval(e).get()))) <probe-{i}>]\n\n",
                exprs.join(", ")
            ));
        }
        let doc = compile(&mut world, &src).unwrap();
        for (i, state) in chained.iter().enumerate() {
            let label = Label::new(PicoStr::intern(&format!("probe-{i}"))).unwrap();
            let probe = doc.introspector().query_label(label).unwrap();
            let Value::Array(values) = &probe.to_packed::<MetadataElem>().unwrap().value else {
                panic!("not an array");
            };
            let full: Vec<String> = values
                .iter()
                .map(|v| v.clone().cast::<String>().unwrap())
                .collect();
            let chain: Vec<String> = state.iter().map(|(_, v)| v.clone()).collect();
            assert_eq!(full, chain, "after block {i}: {}", BLOCKS[i]);
        }

        let value = |state: &CounterState, expr: &str| {
            state
                .iter()
                .find(|(e, _)| e == expr)
                .map(|(_, v)| v.clone())
        };
        let last = chained.last().unwrap();
        assert_eq!(value(last, "counter(heading)"), Some("(2, 1)".into()));
        assert_eq!(value(last, "counter(math.equation)"), Some("(3,)".into()));
        assert_eq!(value(last, "counter(\"thm\")"), Some("(2,)".into()));
        let lemma = "counter(figure.where(kind: \"lemma\"))";
        let theorem = "counter(figure.where(kind: \"theorem\"))";
        assert_eq!(value(last, lemma), Some("(2,)".into()));
        assert_eq!(value(last, theorem), Some("(2,)".into()));
        // A kind is tracked from the block that first has one.
        assert_eq!(value(&chained[1], lemma), None);
        assert_eq!(value(&chained[2], lemma), Some("(1,)".into()));
    }

    /// Restoring and reporting counters adds no visible content.
    #[test]
    fn chain_code_does_not_change_the_render() {
        let mut world = BridgeWorld::new();
        let mut start = initial_state(&tracked_counters(HEADER));
        start[0].1 = "(2, 3)".into();
        start.push((
            "counter(figure.where(kind: \"lemma\"))".into(),
            "(4,)".into(),
        ));
        for snippet in [
            "= Intro",
            "== Sub",
            "$ a = b $",
            "Some *raw* text",
            "#lemma[L.]",
        ] {
            let plain = Around {
                header: HEADER.into(),
                ..Around::default()
            };
            let (prefix, suffix) = chain_code(&start);
            let chained = Around {
                prefix,
                suffix,
                ..plain.clone()
            };
            let a = compile_block(&mut world, &plain, snippet);
            let b = compile_block(&mut world, &chained, snippet);
            assert_eq!(a.pages().len(), 1, "{snippet}");
            assert_eq!(b.pages().len(), 1, "{snippet}");
            let (fa, fb) = (&a.pages()[0].frame, &b.pages()[0].frame);
            assert_eq!(fa.size(), fb.size(), "{snippet}");
            assert_eq!(fa.baseline(), fb.baseline(), "{snippet}");
        }
    }

    /// The text of a page, hidden content left out.
    fn page_text(frame: &typst::layout::Frame, out: &mut String) {
        for (_, item) in frame.items() {
            match item {
                typst::layout::FrameItem::Group(g) => page_text(&g.frame, out),
                typst::layout::FrameItem::Text(t) => out.push_str(&t.text),
                _ => {}
            }
        }
    }

    /// ctheorems counts in a state: chained blocks are numbered as in the
    /// full document, in both supported versions.
    #[test]
    fn ctheorems_numbering_through_the_chain() {
        let headers = [
            "#import \"@preview/ctheorems:1.1.3\": *\n#show: thmrules\n\
             #set heading(numbering: \"1.1\")\n\
             #let lemma = thmbox(\"lemma\", \"Lemma\", base_level: 1)\n",
            "#import \"@preview/ctheorems:2.0.0\": *\n#show: thm-rules\n\
             #set heading(numbering: \"1.1\")\n\
             #let lemma = thm.with(supplement: \"Lemma\")\n",
        ];
        let blocks = [
            "= One",
            "#lemma[A.]",
            "Prose.",
            "#lemma[B.]",
            "= Two",
            "#lemma[C.]",
            "#lemma[D.]",
        ];
        let mut world = BridgeWorld::new();
        for header in headers {
            let mut chained = String::new();
            let mut state = initial_state(&tracked_counters(header));
            for snippet in blocks {
                let (prefix, suffix) = chain_code(&state);
                let around = Around {
                    header: header.into(),
                    prefix,
                    suffix,
                    ..Around::default()
                };
                let doc = compile_block(&mut world, &around, snippet);
                page_text(&doc.pages()[0].frame, &mut chained);
                state = end_state(&doc).unwrap();
            }
            let doc = compile(&mut world, &format!("{header}\n{}", blocks.join("\n\n"))).unwrap();
            let mut full = String::new();
            for page in doc.pages() {
                page_text(&page.frame, &mut full);
            }
            assert!(full.contains("Lemma 2.2"), "{full}");
            assert_eq!(chained, full, "{header}");
        }
    }

    /// A reference to a ctheorems 2.0.0 theorem in another section shows
    /// its number: ctheorems numbers a reference from its state and the
    /// heading counter at the stand-in, not from the figure counter.
    #[test]
    fn ctheorems_references_through_stand_ins() {
        let header = "#import \"@preview/ctheorems:2.0.0\": *\n#show: thm-rules\n\
                      #set heading(numbering: \"1.1\")\n\
                      #let lemma = thm.with(supplement: \"Lemma\")\n";
        let defining = "= One\n\n#lemma[A.]\n\n#lemma[B.] <b>";
        let citing = "= Two\n\n#lemma[C.]\n\nSee @b.";
        let mut world = BridgeWorld::new();
        let start = initial_state(&tracked_counters(header));
        let (prefix, suffix) = chain_code(&start);
        let around = Around {
            header: header.into(),
            prefix,
            suffix: suffix + &label_report(&["b".into()]),
            ..Around::default()
        };
        let doc = compile_block(&mut world, &around, defining);
        let targets = label_targets(&doc);
        let (prefix, suffix) = chain_code(&end_state(&doc).unwrap());
        let around = Around {
            header: header.into(),
            prefix,
            suffix: suffix + &ref_stub(&targets[0], "#lemma[]"),
            ..Around::default()
        };
        let mut text = String::new();
        page_text(
            &compile_block(&mut world, &around, citing).pages()[0].frame,
            &mut text,
        );
        assert!(text.ends_with("See Lemma\u{a0}1.2."), "{text:?}");
    }

    /// A target's number as shown, which references by number are typed
    /// with (`@Prop. 2.2`): within sections for ctheorems and an equation
    /// numbered by a function, as the counter for plain numberings.
    #[test]
    fn targets_report_their_number_as_shown() {
        let ctheorems = [
            "#import \"@preview/ctheorems:1.1.3\": *\n#show: thmrules\n\
             #set heading(numbering: \"1.1\")\n\
             #let prop = thmbox(\"prop\", \"Proposition\", base_level: 1)\n",
            "#import \"@preview/ctheorems:2.0.0\": *\n#show: thm-rules\n\
             #set heading(numbering: \"1.1\")\n\
             #let prop = thm.with(supplement: \"Proposition\")\n",
        ];
        let by_section = "#set heading(numbering: \"1.\")\n\
             #set math.equation(numbering: n => numbering(\"(1.1)\", counter(heading).get().first(), n))\n";
        let cases = [
            (
                ctheorems[0],
                "= One\n\n= Two\n\n#prop[A.]\n\n#prop[B.] <p>",
                "2.2",
            ),
            (
                ctheorems[1],
                "= One\n\n= Two\n\n#prop[A.]\n\n#prop[B.] <p>",
                "2.2",
            ),
            (by_section, "= One\n\n= Two\n\n$ x $\n\n$ y $ <p>", "2.2"),
            (HEADER, "#lemma[A.]\n\n#lemma[B.] <p>", "2"),
            (HEADER, "= One\n\n== Two <p>", "1.1"),
            (HEADER, "$ x $ <p>", "1"),
        ];
        let mut world = BridgeWorld::new();
        let mut got = vec![];
        for (header, snippet, shown) in cases {
            let around = Around {
                header: header.into(),
                suffix: label_report(&["p".into()]),
                ..Around::default()
            };
            let targets = label_targets(&compile_block(&mut world, &around, snippet));
            assert_eq!(targets.len(), 1, "{header}{snippet}");
            got.push((targets[0].shown.clone(), shown));
        }
        assert!(got.iter().all(|(a, b)| a == b), "{got:?}");
        assert_eq!(bare_number("(4.3)"), "4.3");
        assert_eq!(bare_number("Lemma\u{a0}A.1."), "A.1");
    }

    /// Labelled blocks report their targets; a block referencing them with
    /// stand-in targets shows the references as in the full document, and
    /// the stand-ins take no space; a missing label shows in red.
    #[test]
    fn references_through_stand_ins() {
        let mut world = BridgeWorld::new();
        let report = |labels: &[&str]| {
            label_report(&labels.iter().map(|l| l.to_string()).collect::<Vec<_>>())
        };
        let mut targets = vec![];
        for (prefix, snippet, label) in [
            ("", "= One\n\n== Two <sec:two>", "sec:two"),
            ("#counter(math.equation).update((2,))\n", "$ x $ <eq>", "eq"),
            ("", "#lemma[Claim.] <lem>", "lem"),
        ] {
            let around = Around {
                header: HEADER.into(),
                prefix: prefix.into(),
                suffix: report(&[label]),
                ..Around::default()
            };
            targets.extend(label_targets(&compile_block(&mut world, &around, snippet)));
        }
        let want = |label: &str, counter: &str, value: &[i64]| {
            (label.to_string(), counter.to_string(), value.to_vec())
        };
        assert_eq!(
            targets
                .iter()
                .map(|t| (t.label.clone(), t.counter.clone(), t.value.clone()))
                .collect::<Vec<_>>(),
            [
                want("sec:two", "counter(heading)", &[1, 1]),
                want("eq", "counter(math.equation)", &[3]),
                want("lem", "counter(figure.where(kind: \"lemma\"))", &[1]),
            ]
        );
        let elements = [
            "#heading(level: 2)[]",
            "#math.equation(block: true)[]",
            "#lemma[]",
        ];
        let around = Around {
            header: HEADER.into(),
            prefix: missing_ref("gone"),
            suffix: targets
                .iter()
                .zip(elements)
                .map(|(t, e)| ref_stub(t, e))
                .collect(),
            ..Around::default()
        };
        let doc = compile_block(&mut world, &around, "See @sec:two, @eq, @lem and @gone.");
        let mut text = String::new();
        page_text(&doc.pages()[0].frame, &mut text);
        // The same references in one whole document.
        let whole = compile_block(
            &mut world,
            &Around {
                header: HEADER.into(),
                ..Around::default()
            },
            "= One\n\n== Two <sec:two>\n\n#counter(math.equation).update((2,))\n$ x $ <eq>\n\n\
             #lemma[Claim.] <lem>\n\nSee @sec:two, @eq, @lem and",
        );
        let mut full = String::new();
        page_text(&whole.pages()[0].frame, &mut full);
        let refs = &full[full.rfind("See").unwrap()..];
        assert_eq!(format!("{refs} @gone."), text);
        let plain = compile_block(
            &mut world,
            &Around {
                header: HEADER.into(),
                ..Around::default()
            },
            &format!("{} \\@gone.", refs.replace('@', "\\@")),
        );
        assert_eq!(doc.pages()[0].frame.size(), plain.pages()[0].frame.size());
    }

    /// A reference half typed (`@Eq.`) or by number (`@Eq. 18`) has no
    /// target yet: it shows red, the block still compiles (it failed with
    /// "label <Eq> does not exist"), in the editor as in the export.
    #[test]
    fn half_typed_references_show_red() {
        let mut world = BridgeWorld::new();
        let styles = [crate::Style::Readable, crate::Style::Edit];
        for (label, style) in ["Eq.", "Eq. 18", "lem:"]
            .iter()
            .flat_map(|l| styles.map(|s| (*l, s)))
        {
            let mut d = model::Document::empty();
            let (see, r) = (d.text("See "), d.reference(label));
            let p = d.paragraph(vec![see, r]);
            let (snippet, _) = crate::serialize_block_styled(&p, style);
            let around = Around {
                header: HEADER.into(),
                prefix: missing_ref(label),
                ..Around::default()
            };
            let mut text = String::new();
            page_text(
                &compile_block(&mut world, &around, &snippet).pages()[0].frame,
                &mut text,
            );
            assert_eq!(text, format!("See @{label}"), "{snippet}");
        }
    }
}
