use super::{Part, is_hole, layout};
use crate::live::SyncedCalcRow;

pub fn calculation(row: &SyncedCalcRow) -> String {
    let mut out = String::from("\\[\n\\begin{gathered}\n");
    write_parts(&mut out, &row.input, &row.input_parts);
    for line in &row.interactive_output {
        out.push_str(" \\\\\n");
        write_text(&mut out, line);
    }
    if let Some(result) = row.display_result.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(" \\\\\n");
        write_parts(&mut out, result, &row.display_result_parts);
    } else if let Some(result) = row.full_result.as_deref().filter(|s| !s.is_empty()) {
        out.push_str(" \\\\\n");
        write_parts(&mut out, result, &layout(result));
    }
    out.push_str("\n\\end{gathered}\n\\]");
    out
}

fn write_parts(out: &mut String, source: &str, parts: &[Part]) {
    for part in parts {
        match part {
            Part::Text { range, operand, .. } => {
                let text = &source[range.clone()];
                if *operand && is_hole(text) {
                    out.push_str(r"\text{\fbox{\phantom{0}}}");
                    continue;
                }
                write_formula_text(out, text);
            }
            Part::Fraction {
                numerator,
                denominator,
                ..
            } => {
                out.push_str(r"\frac{");
                write_parts(out, source, &numerator.parts);
                out.push_str("}{");
                write_parts(out, source, &denominator.parts);
                out.push('}');
            }
            Part::Power(base, exponent) => {
                out.push('{');
                write_parts(out, source, base);
                out.push_str("}^{");
                write_parts(out, source, exponent);
                out.push('}');
            }
            Part::Root(body, degree) => {
                out.push_str(r"\sqrt");
                if !degree.is_empty() {
                    out.push_str("[{");
                    write_parts(out, source, degree);
                    out.push_str("}]");
                }
                out.push('{');
                write_parts(out, source, body);
                out.push('}');
            }
            Part::Matrix(rows) => {
                let columns = rows.iter().map(Vec::len).max().unwrap_or(1);
                out.push_str(r"\left[\begin{array}{");
                out.extend(std::iter::repeat_n('c', columns));
                out.push('}');
                for (i, row) in rows.iter().enumerate() {
                    if i != 0 {
                        out.push_str(r" \\ ");
                    }
                    for (j, cell) in row.iter().enumerate() {
                        if j != 0 {
                            out.push_str(" & ");
                        }
                        write_parts(out, source, cell);
                    }
                }
                out.push_str(r"\end{array}\right]");
            }
        }
    }
}

fn write_formula_text(out: &mut String, text: &str) {
    let mut fragments = text.split('"').peekable();
    let mut in_string = false;
    while let Some(fragment) = fragments.next() {
        if in_string {
            out.push_str(r#"\text{\ttfamily ""#);
            write_text_chars(out, fragment);
            if fragments.peek().is_some() {
                out.push('"');
            }
            out.push('}');
        } else {
            for ch in fragment.chars() {
                write_math_char(out, ch);
            }
        }
        in_string = !in_string;
    }
}

fn write_math_char(out: &mut String, ch: char) {
    let mut buffer = [0; 4];
    match ch {
        '\\' => out.push_str(r"\backslash{}"),
        '^' | '~' | '\u{60}' => write_text(out, ch.encode_utf8(&mut buffer)),
        ch if ch.is_ascii() => write_text_chars(out, ch.encode_utf8(&mut buffer)),
        ch => match math_symbol(ch) {
            Some(symbol) => out.push_str(symbol),
            None => write_text(out, ch.encode_utf8(&mut buffer)),
        },
    }
}

fn math_symbol(ch: char) -> Option<&'static str> {
    Some(match ch {
        '−' => "-",
        '·' | '⋅' => r"\cdot{}",
        '×' => r"\times{}",
        '÷' => r"\div{}",
        '±' => r"\pm{}",
        '≤' => r"\le{}",
        '≥' => r"\ge{}",
        '≠' => r"\ne{}",
        '≈' => r"\approx{}",
        '∞' => r"\infty{}",
        '→' => r"\to{}",
        '⇒' => r"\Rightarrow{}",
        '∠' => r"\angle{}",
        '∫' => r"\int{}",
        '∑' => r"\sum{}",
        '∏' => r"\prod{}",
        '√' => r"\surd{}",
        '°' => r"{}^{\circ}",
        'ᵀ' | '\u{f002}' => r"{}^{\mathrm{T}}",
        '\u{f005}' => r"{}^{-1}",
        '\u{f008}' => r"\mathrm{d}",
        'ⅈ' | '𝐢' | '\u{f02f}' | '\u{f03e}' => r"\mathrm{i}",
        'ℯ' | '\u{f03f}' => r"\mathrm{e}",
        'α' => r"\alpha{}",
        'β' => r"\beta{}",
        'γ' => r"\gamma{}",
        'δ' => r"\delta{}",
        'ε' => r"\epsilon{}",
        'ζ' => r"\zeta{}",
        'η' => r"\eta{}",
        'θ' => r"\theta{}",
        'ι' => r"\iota{}",
        'κ' => r"\kappa{}",
        'λ' => r"\lambda{}",
        'μ' => r"\mu{}",
        'ν' => r"\nu{}",
        'ξ' => r"\xi{}",
        'ο' => "o",
        'π' => r"\pi{}",
        'ρ' => r"\rho{}",
        'σ' => r"\sigma{}",
        'τ' => r"\tau{}",
        'υ' => r"\upsilon{}",
        'φ' => r"\phi{}",
        'χ' => r"\chi{}",
        'ψ' => r"\psi{}",
        'ω' => r"\omega{}",
        'Γ' => r"\Gamma{}",
        'Δ' => r"\Delta{}",
        'Θ' => r"\Theta{}",
        'Λ' => r"\Lambda{}",
        'Ξ' => r"\Xi{}",
        'Π' => r"\Pi{}",
        'Σ' => r"\Sigma{}",
        'Υ' => r"\Upsilon{}",
        'Φ' => r"\Phi{}",
        'Ψ' => r"\Psi{}",
        'Ω' => r"\Omega{}",
        _ => return None,
    })
}

fn write_text(out: &mut String, text: &str) {
    out.push_str(r"\text{\ttfamily ");
    write_text_chars(out, text);
    out.push('}');
}

fn write_text_chars(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str(r"\textbackslash{}"),
            '~' => out.push_str(r"\textasciitilde{}"),
            '^' => out.push_str(r"\textasciicircum{}"),
            '%' | '$' | '&' | '#' | '_' | '{' | '}' => {
                out.push('\\');
                out.push(ch);
            }
            ' ' | '\t' | '\r' | '\n' => out.push_str(r"\ "),
            _ => {
                if let Some(symbol) = math_symbol(ch) {
                    out.push_str(r"\ensuremath{");
                    out.push_str(symbol);
                    out.push('}');
                } else {
                    out.push(ch);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_the_stored_input_and_display_result_without_rounding() {
        let input = "(2^3)/(sqrt(4))";
        let display = "4.00000";
        let row = SyncedCalcRow {
            input: input.into(),
            input_parts: layout(input),
            display_result: Some(display.into()),
            display_result_parts: layout(display),
            full_result: Some("4".into()),
            interactive_output: Vec::new(),
        };
        assert_eq!(
            calculation(&row),
            r"\[
\begin{gathered}
\frac{{2}^{3}}{\sqrt{4}} \\
4.00000
\end{gathered}
\]"
        );
    }

    #[test]
    fn preserves_output_order_escapes_text_and_supports_matrices() {
        let input = r#"show("a^2% & b")"#;
        let full = "[[π,-1/2][root(2,3),4]]";
        let row = SyncedCalcRow {
            input: input.into(),
            input_parts: layout(input),
            display_result: None,
            display_result_parts: Vec::new(),
            full_result: Some(full.into()),
            interactive_output: vec![r"first_{}%$\".into(), "π second".into()],
        };
        assert_eq!(
            calculation(&row),
            r#"\[
\begin{gathered}
show(\text{\ttfamily "a\textasciicircum{}2\%\ \&\ b"}) \\
\text{\ttfamily first\_\{\}\%\$\textbackslash{}} \\
\text{\ttfamily \ensuremath{\pi{}}\ second} \\
\left[\begin{array}{cc}\pi{} & \frac{-1}{2} \\ \sqrt[{3}]{2} & 4\end{array}\right]
\end{gathered}
\]"#
        );
    }
}
