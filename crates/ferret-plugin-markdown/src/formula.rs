//! A formula inside of a line, as text: `x^2 \le \alpha` is read as x² ≤ α.

/// Reads one. What is not known is left with its name.
pub fn read(tex: &str) -> String {
    let chars: Vec<char> = tex.chars().take(4000).collect();
    let mut at = 0;
    let text = group(&chars, &mut at, 0);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Until the end or the `}` that closes it.
fn group(chars: &[char], at: &mut usize, deep: usize) -> String {
    let mut out = String::new();
    while *at < chars.len() {
        match chars[*at] {
            '}' if deep > 0 => break,
            c @ ('^' | '_') => {
                *at += 1;
                let what = piece(chars, at, deep);
                out.push_str(&raised(&what, c == '^'));
            }
            _ => out.push_str(&piece(chars, at, deep)),
        }
    }
    out
}

/// The next letter, command or group.
fn piece(chars: &[char], at: &mut usize, deep: usize) -> String {
    let Some(&c) = chars.get(*at) else {
        return String::new();
    };
    *at += 1;
    match c {
        '{' if deep < 50 => {
            let inside = group(chars, at, deep + 1);
            *at += 1;
            inside
        }
        '\\' => command(chars, at, deep),
        '~' | '&' => " ".into(),
        '\'' => "′".into(),
        c => c.to_string(),
    }
}

fn command(chars: &[char], at: &mut usize, deep: usize) -> String {
    let start = *at;
    while chars.get(*at).is_some_and(char::is_ascii_alphabetic) {
        *at += 1;
    }
    if start == *at {
        let c = chars.get(*at).copied().unwrap_or(' ');
        *at += 1;
        return match c {
            '{' | '}' | '$' | '%' | '&' | '#' | '_' | '|' => c.into(),
            '!' => String::new(),
            _ => " ".into(),
        };
    }
    let name: String = chars[start..*at].iter().collect();
    // A space after a name only ends it.
    let next = |at: &mut usize| {
        while chars.get(*at).is_some_and(|c| c.is_whitespace()) {
            *at += 1;
        }
        piece(chars, at, deep)
    };
    match name.as_str() {
        "frac" | "dfrac" | "tfrac" => {
            let (up, down) = (next(at), next(at));
            format!("{}/{}", closed(&up), closed(&down))
        }
        "sqrt" => format!("√{}", closed(&next(at))),
        "text" | "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathcal" | "operatorname" | "vec"
        | "hat" | "bar" | "overline" | "underline" | "boldsymbol" => next(at),
        "mathbb" => next(at)
            .chars()
            .map(|c| match c {
                'N' => 'ℕ',
                'Z' => 'ℤ',
                'Q' => 'ℚ',
                'R' => 'ℝ',
                'C' => 'ℂ',
                'P' => 'ℙ',
                other => other,
            })
            .collect(),
        "left" | "right" | "big" | "Big" | "bigl" | "bigr" | "displaystyle" | "limits" => {
            String::new()
        }
        "quad" | "qquad" => "  ".into(),
        other => match SIGNS.iter().find(|(n, _)| *n == other) {
            Some((_, sign)) => (*sign).into(),
            // `\sin`, `\log`…
            None => format!("{other} "),
        },
    }
}

fn closed(text: &str) -> String {
    let text = text.trim();
    if text.chars().all(char::is_alphanumeric) {
        text.into()
    } else {
        format!("({text})")
    }
}

/// With the small letters that exist, or with its sign.
fn raised(text: &str, up: bool) -> String {
    let (from, to) = if up {
        ("0123456789+-=()nixabTkm′*", "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿⁱˣᵃᵇᵀᵏᵐ′*")
    } else {
        ("0123456789+-=()aeoxnkmipstj", "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₒₓₙₖₘᵢₚₛₜⱼ")
    };
    let small = |c: char| from.chars().zip(to.chars()).find(|(f, _)| *f == c);
    if text.trim().is_empty() {
        return if up { "^" } else { "_" }.into();
    }
    let all: Option<String> = text.trim().chars().map(|c| Some(small(c)?.1)).collect();
    all.unwrap_or_else(|| {
        // More than one letter goes together, or only the first would seem raised.
        let text = text.trim();
        let mark = if up { '^' } else { '_' };
        if text.chars().count() > 1 {
            format!("{mark}({text})")
        } else {
            format!("{mark}{text}")
        }
    })
}

const SIGNS: &[(&str, &str)] = &[
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("varepsilon", "ε"),
    ("zeta", "ζ"),
    ("eta", "η"),
    ("theta", "θ"),
    ("iota", "ι"),
    ("kappa", "κ"),
    ("lambda", "λ"),
    ("mu", "μ"),
    ("nu", "ν"),
    ("xi", "ξ"),
    ("pi", "π"),
    ("rho", "ρ"),
    ("sigma", "σ"),
    ("tau", "τ"),
    ("upsilon", "υ"),
    ("phi", "φ"),
    ("varphi", "φ"),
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
    ("Phi", "Φ"),
    ("Psi", "Ψ"),
    ("Omega", "Ω"),
    ("le", "≤"),
    ("leq", "≤"),
    ("ge", "≥"),
    ("geq", "≥"),
    ("ne", "≠"),
    ("neq", "≠"),
    ("approx", "≈"),
    ("equiv", "≡"),
    ("sim", "∼"),
    ("cong", "≅"),
    ("ll", "≪"),
    ("gg", "≫"),
    ("times", "×"),
    ("cdot", "·"),
    ("div", "÷"),
    ("pm", "±"),
    ("mp", "∓"),
    ("ast", "∗"),
    ("circ", "∘"),
    ("oplus", "⊕"),
    ("otimes", "⊗"),
    ("sum", "∑"),
    ("prod", "∏"),
    ("int", "∫"),
    ("oint", "∮"),
    ("partial", "∂"),
    ("nabla", "∇"),
    ("infty", "∞"),
    ("propto", "∝"),
    ("in", "∈"),
    ("notin", "∉"),
    ("subset", "⊂"),
    ("subseteq", "⊆"),
    ("supset", "⊃"),
    ("cup", "∪"),
    ("cap", "∩"),
    ("emptyset", "∅"),
    ("forall", "∀"),
    ("exists", "∃"),
    ("neg", "¬"),
    ("land", "∧"),
    ("lor", "∨"),
    ("to", "→"),
    ("rightarrow", "→"),
    ("leftarrow", "←"),
    ("leftrightarrow", "↔"),
    ("Rightarrow", "⇒"),
    ("Leftarrow", "⇐"),
    ("Leftrightarrow", "⇔"),
    ("implies", "⇒"),
    ("iff", "⇔"),
    ("mapsto", "↦"),
    ("ldots", "…"),
    ("cdots", "⋯"),
    ("dots", "…"),
    ("langle", "⟨"),
    ("rangle", "⟩"),
    ("mid", "|"),
    ("hbar", "ℏ"),
    ("ell", "ℓ"),
    ("degree", "°"),
];

#[cfg(test)]
mod tests {
    use super::read;

    #[test]
    fn it_is_read_as_text() {
        for (tex, text) in [
            (r"x^2 \le \alpha", "x² ≤ α"),
            (r"\frac{a+b}{2}", "(a+b)/2"),
            (r"\sqrt{x}, \sin x", "√x, sin x"),
            (r"e^{i\pi}", "e^(iπ)"),
            (r"x \in \mathbb{R}", "x ∈ ℝ"),
            (r"\text{if } a_{10}", "if a₁₀"),
            (r"{{{", ""),
            (r"\", ""),
            ("^", "^"),
        ] {
            assert_eq!(read(tex), text, "{tex}");
        }
    }
}
