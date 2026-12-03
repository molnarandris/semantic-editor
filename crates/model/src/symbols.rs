//! Symbol shortcuts for math input: names typed as words (`chi`, `\\alpha`)
//! and operator pairs (`<=`, `->`).

/// Typst's predefined math operators (`typst-library` `math/op.rs`): name,
/// displayed text (`liminf` has a thin space, U+2009), and whether
/// attachments go above/below in display math. Typed, they stay
/// identifiers, which the serializer writes as these operators.
pub const OPERATORS: &[(&str, &str, bool)] = &[
    ("arccos", "arccos", false),
    ("arcsin", "arcsin", false),
    ("arctan", "arctan", false),
    ("arg", "arg", false),
    ("cos", "cos", false),
    ("cosh", "cosh", false),
    ("cot", "cot", false),
    ("coth", "coth", false),
    ("csc", "csc", false),
    ("csch", "csch", false),
    ("ctg", "ctg", false),
    ("deg", "deg", false),
    ("det", "det", true),
    ("dim", "dim", false),
    ("exp", "exp", false),
    ("gcd", "gcd", true),
    ("lcm", "lcm", true),
    ("hom", "hom", false),
    ("id", "id", false),
    ("im", "im", false),
    ("inf", "inf", true),
    ("ker", "ker", false),
    ("lg", "lg", false),
    ("lim", "lim", true),
    ("liminf", "lim\u{2009}inf", true),
    ("limsup", "lim\u{2009}sup", true),
    ("ln", "ln", false),
    ("log", "log", false),
    ("max", "max", true),
    ("min", "min", true),
    ("mod", "mod", false),
    ("Pr", "Pr", true),
    ("sec", "sec", false),
    ("sech", "sech", false),
    ("sin", "sin", false),
    ("sinc", "sinc", false),
    ("sinh", "sinh", false),
    ("sup", "sup", true),
    ("tan", "tan", false),
    ("tanh", "tanh", false),
    ("tg", "tg", false),
    ("tr", "tr", false),
];

/// Bare words that become symbols, following Typst's math names.
const WORDS: &[(&str, &str)] = &[
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("zeta", "ζ"),
    ("eta", "η"),
    ("theta", "θ"),
    ("iota", "ι"),
    ("kappa", "κ"),
    ("lambda", "λ"),
    ("mu", "μ"),
    ("nu", "ν"),
    ("xi", "ξ"),
    ("omicron", "ο"),
    ("pi", "π"),
    ("rho", "ρ"),
    ("sigma", "σ"),
    ("tau", "τ"),
    ("upsilon", "υ"),
    ("phi", "φ"),
    ("chi", "χ"),
    ("psi", "ψ"),
    ("omega", "ω"),
    ("Gamma", "Γ"),
    ("Delta", "Δ"),
    ("Theta", "Θ"),
    ("Lambda", "Λ"),
    ("Xi", "Ξ"),
    ("Pi", "Π"),
    ("Sigma", "Σ"),
    ("Upsilon", "Υ"),
    ("Phi", "Φ"),
    ("Psi", "Ψ"),
    ("Omega", "Ω"),
    ("oo", "∞"),
    ("infinity", "∞"),
    ("sum", "∑"),
    ("product", "∏"),
    ("integral", "∫"),
    ("partial", "∂"),
    ("nabla", "∇"),
    ("in", "∈"),
    ("times", "×"),
    ("dot", "⋅"),
    ("dots", "…"),
    ("forall", "∀"),
    ("exists", "∃"),
    ("emptyset", "∅"),
    ("dagger", "†"),
];

/// `\name` commands (TeX names) beyond the bare words.
const COMMANDS: &[(&str, &str)] = &[
    ("epsilon", "ϵ"),
    ("varepsilon", "ε"),
    ("phi", "ϕ"),
    ("varphi", "φ"),
    ("vartheta", "ϑ"),
    ("infty", "∞"),
    ("prod", "∏"),
    ("int", "∫"),
    ("cdot", "⋅"),
    ("ldots", "…"),
    ("cdots", "⋯"),
    ("pm", "±"),
    ("mp", "∓"),
    ("leq", "≤"),
    ("le", "≤"),
    ("geq", "≥"),
    ("ge", "≥"),
    ("neq", "≠"),
    ("ne", "≠"),
    ("approx", "≈"),
    ("equiv", "≡"),
    ("sim", "∼"),
    ("propto", "∝"),
    ("to", "→"),
    ("rightarrow", "→"),
    ("leftarrow", "←"),
    ("Rightarrow", "⇒"),
    ("Leftrightarrow", "⇔"),
    ("iff", "⇔"),
    ("mapsto", "↦"),
    ("hbar", "ℏ"),
    ("ell", "ℓ"),
    ("otimes", "⊗"),
    ("oplus", "⊕"),
    ("langle", "⟨"),
    ("rangle", "⟩"),
    ("subset", "⊂"),
    ("subseteq", "⊆"),
    ("cup", "∪"),
    ("cap", "∩"),
    ("perp", "⊥"),
    ("parallel", "∥"),
];

/// Operator pairs: the previous symbol and the typed char.
const PAIRS: &[(&str, char, &str)] = &[
    ("<", '=', "≤"),
    (">", '=', "≥"),
    ("!", '=', "≠"),
    ("-", '>', "→"),
    ("−", '>', "→"),
    ("<", '-', "←"),
    ("←", '>', "↔"),
    ("=", '>', "⇒"),
    ("≤", '>', "⇔"),
    ("<", '<', "≪"),
    (">", '>', "≫"),
    ("+", '-', "±"),
    ("-", '+', "∓"),
    (":", '=', "≔"),
    ("∼", '~', "≈"),
    ("|", '-', "⊢"),
    ("⊢", '>', "↦"),
];

/// The symbol for a finished word, if it names one. `command` if it was
/// typed with a leading backslash.
pub fn word(name: &str, command: bool) -> Option<&'static str> {
    let find =
        |table: &[(&str, &'static str)]| table.iter().find(|(n, _)| *n == name).map(|(_, s)| *s);
    if command {
        find(COMMANDS).or_else(|| find(WORDS))
    } else {
        find(WORDS)
    }
}

/// The symbol replacing `prev` when `c` is typed right after it.
pub fn pair(prev: &str, c: char) -> Option<&'static str> {
    PAIRS
        .iter()
        .find(|(p, ch, _)| *p == prev && *ch == c)
        .map(|(_, _, s)| *s)
}

/// How a typed operator char is stored: `*` is a centred dot (`dot.c`),
/// its other variants a Tab away (see [`variants`]).
pub fn typed_symbol(c: char) -> String {
    match c {
        '~' => "∼".into(),
        '*' => "⋅".into(),
        _ => c.to_string(),
    }
}

/// Symbols Tab cycles through right after one of them (as TeXmacs's
/// variant key), each group starting with what the keys give.
const VARIANTS: &[&[&str]] = &[
    &["⋅", "×", "∗", "⋆", "∘", "⊗"],
    &["+", "⊕", "±"],
    &["-", "⊖", "∓"],
    &["=", "≡", "≈", "≃", "≅"],
    &["∼", "≈", "≃", "≅"],
    &["<", "⟨", "≺", "⊂", "◁"],
    &[">", "⟩", "≻", "⊃", "▷"],
    &["≤", "⩽", "≼", "⊆"],
    &["≥", "⩾", "≽", "⊇"],
    &["→", "↦", "⟶", "⇒"],
];

/// The variants of a symbol just typed (`sym` what the keys gave): the
/// group it starts.
pub fn variants(sym: &str) -> Option<&'static [&'static str]> {
    VARIANTS.iter().find(|g| g[0] == sym).copied()
}

/// The variants of a symbol in a formula: the group it starts, else the
/// first it is in (a `*` read from Typst is the star `∗`).
pub fn variant_group(sym: &str) -> Option<&'static [&'static str]> {
    let sym = if sym == "*" { "∗" } else { sym };
    variants(sym).or_else(|| VARIANTS.iter().find(|g| g.contains(&sym)).copied())
}

/// Symbols that behave like letters: they can be the numerator or base
/// picked up by `/`, `^` and `_`.
pub fn is_letterlike(s: &str) -> bool {
    s.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '∞' | '∂' | '∇' | '∅' | 'ℏ' | 'ℓ' | '†'))
}

/// Large operators (∑, ∏, ∫, ⋃, ⨁, …): they take limits or scripts, so
/// `^` and `_` attach to them (but `/` does not take them as numerator).
pub fn is_large_op(s: &str) -> bool {
    let mut chars = s.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return false;
    };
    matches!(c, '∏' | '∐' | '∑' | '∫'..='∳' | '⋀'..='⋃' | '⨀'..='⨜')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        assert_eq!(word("chi", false), Some("χ"));
        assert_eq!(word("log", false), None);
        assert_eq!(word("leq", false), None);
        assert_eq!(word("leq", true), Some("≤"));
        assert_eq!(word("alpha", true), Some("α"));
        assert_eq!(pair("<", '='), Some("≤"));
        assert_eq!(pair("≤", '='), None);
        assert!(is_letterlike("χ") && is_letterlike("∞") && !is_letterlike("+"));
        assert!(is_large_op("∑") && is_large_op("∮") && is_large_op("⨁"));
        assert!(!is_large_op("+") && !is_large_op("∑∑"));
    }
}
