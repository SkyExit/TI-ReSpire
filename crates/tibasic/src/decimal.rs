//! Scalar decimal-comma normalization for runtime calculator and Request inputs.

#[derive(Debug, Clone, PartialEq, Eq)]
enum Delimiter {
    List,
    MatrixOrIndex,
    Group,
    Call(String),
}

fn is_single_arg_math_function(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "sqrt"
            | "sin"
            | "cos"
            | "tan"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "arcsinh"
            | "arccosh"
            | "arctanh"
            | "ln"
            | "exp"
            | "abs"
            | "sign"
            | "floor"
            | "ceiling"
            | "int"
            | "approx"
            | "exact"
    )
}

fn is_scalar_delimiter_context(stack: &[Delimiter]) -> bool {
    match stack.last() {
        None | Some(Delimiter::Group) => true,
        Some(Delimiter::Call(name)) => is_single_arg_math_function(name),
        Some(Delimiter::List | Delimiter::MatrixOrIndex) => false,
    }
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_scalar_comma_at(input: &str, comma_idx: usize) -> bool {
    let before = &input[..comma_idx];
    let after = &input[comma_idx + 1..];

    // Both sides must immediately touch ASCII digits without spaces.
    let prev_digits = before
        .bytes()
        .rev()
        .take_while(u8::is_ascii_digit)
        .count();
    let next_digits = after.bytes().take_while(u8::is_ascii_digit).count();
    if prev_digits == 0 || next_digits == 0 {
        return false;
    }

    // Check what precedes the leading digits.
    let prefix = &before[..before.len() - prev_digits];
    if let Some(prev_ch) = prefix.chars().next_back() {
        if prev_ch == '.' || prev_ch == ',' || is_ident_continue(prev_ch) {
            return false;
        }
        // Reject scientific-notation exponents like `1e2,5` where `e`/`E` is part of a number.
        if matches!(prev_ch, 'e' | 'E') {
            let before_exp = &prefix[..prefix.len() - 1];
            if before_exp.bytes().last().is_some_and(|b| b.is_ascii_digit()) {
                return false;
            }
        }
        // Check unary `+`/`-` after `e`/`E` like `1e-2,5`.
        if matches!(prev_ch, '+' | '-') {
            let before_sign = &prefix[..prefix.len() - 1];
            if before_sign
                .bytes()
                .last()
                .is_some_and(|b| matches!(b, b'e' | b'E'))
            {
                let before_exp = &before_sign[..before_sign.len() - 1];
                if before_exp.bytes().last().is_some_and(|b| b.is_ascii_digit()) {
                    return false;
                }
            }
        }
    }

    // Check what follows the trailing digits.
    let suffix = &after[next_digits..];
    if let Some(next_ch) = suffix.chars().next() {
        if next_ch == '.' {
            return false;
        }
        if next_ch == ',' && suffix[1..].bytes().next().is_some_and(|b| b.is_ascii_digit()) {
            return false;
        }
    }

    true
}

/// Converts decimal commas in scalar numeric literals (e.g. `1,26` -> `1.26`) to dots
/// while preserving lists, matrices, multi-argument calls, strings, and comments.
pub fn normalize_scalar_decimal_commas(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut stack: Vec<Delimiter> = Vec::new();
    let mut in_string = false;
    let mut in_comment = false;
    let mut last_ident: Option<(String, usize)> = None;
    let mut iter = input.char_indices().peekable();

    while let Some((idx, ch)) = iter.next() {
        if in_comment {
            out.push(ch);
            if matches!(ch, '\n' | '\r') {
                in_comment = false;
            }
            continue;
        }
        if in_string {
            out.push(ch);
            if ch == '"' {
                if iter.peek().is_some_and(|&(_, next)| next == '"') {
                    if let Some((_, esc)) = iter.next() {
                        out.push(esc);
                    }
                } else {
                    in_string = false;
                }
            }
            continue;
        }

        match ch {
            '"' => {
                in_string = true;
                last_ident = None;
                out.push(ch);
            }
            '©' => {
                in_comment = true;
                last_ident = None;
                out.push(ch);
            }
            '{' => {
                stack.push(Delimiter::List);
                last_ident = None;
                out.push(ch);
            }
            '[' => {
                stack.push(Delimiter::MatrixOrIndex);
                last_ident = None;
                out.push(ch);
            }
            '(' => {
                let delim = match last_ident.take() {
                    Some((name, end)) if end == idx => Delimiter::Call(name),
                    _ => Delimiter::Group,
                };
                stack.push(delim);
                out.push(ch);
            }
            '}' | ']' | ')' => {
                let expected_list = ch == '}';
                let expected_mat = ch == ']';
                let expected_paren = ch == ')';
                if let Some(pos) = stack.iter().rposition(|d| match d {
                    Delimiter::List => expected_list,
                    Delimiter::MatrixOrIndex => expected_mat,
                    Delimiter::Group | Delimiter::Call(_) => expected_paren,
                }) {
                    stack.truncate(pos);
                }
                last_ident = None;
                out.push(ch);
            }
            ',' if is_scalar_delimiter_context(&stack) && is_scalar_comma_at(input, idx) => {
                last_ident = None;
                out.push('.');
            }
            c if c.is_alphabetic() || c == '_' => {
                let mut ident = String::new();
                ident.push(c);
                let mut end = idx + c.len_utf8();
                while let Some(&(next_idx, next_ch)) = iter.peek() {
                    if is_ident_continue(next_ch) {
                        ident.push(next_ch);
                        end = next_idx + next_ch.len_utf8();
                        iter.next();
                    } else {
                        break;
                    }
                }
                out.push_str(&ident);
                last_ident = Some((ident, end));
            }
            c if c.is_whitespace() => {
                out.push(ch);
            }
            _ => {
                last_ident = None;
                out.push(ch);
            }
        }
    }

    out
}

fn is_comma_delimited_command(statement: &str) -> bool {
    let trimmed = statement.trim_start();
    let Some(first) = trimmed.chars().next() else {
        return false;
    };
    if !(first.is_alphabetic() || first == '_') {
        return false;
    }
    let len = trimmed
        .char_indices()
        .take_while(|&(_, c)| is_ident_continue(c))
        .last()
        .map_or(0, |(i, c)| i + c.len_utf8());
    let ident = &trimmed[..len];
    matches!(
        ident.to_ascii_lowercase().as_str(),
        "disp"
            | "dispat"
            | "for"
            | "local"
            | "delvar"
            | "request"
            | "requeststr"
            | "text"
            | "pause"
            | "lbl"
            | "goto"
            | "define"
    )
}

/// Normalizes top-level calculator input statements by applying scalar decimal-comma
/// conversion to non-command statements while leaving comma-delimited TI-Basic commands intact.
pub fn normalize_calculator_input(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;
    let mut in_string = false;
    let mut in_comment = false;
    let mut stmt_start = 0usize;
    let mut iter = input.char_indices().peekable();

    while let Some((idx, ch)) = iter.next() {
        if in_comment {
            if matches!(ch, '\n' | '\r') {
                in_comment = false;
                let stmt = &input[stmt_start..idx];
                if is_comma_delimited_command(stmt) {
                    out.push_str(stmt);
                } else {
                    out.push_str(&normalize_scalar_decimal_commas(stmt));
                }
                out.push(ch);
                stmt_start = idx + ch.len_utf8();
            }
            continue;
        }
        if in_string {
            if ch == '"' {
                if iter.peek().is_some_and(|&(_, next)| next == '"') {
                    iter.next();
                } else {
                    in_string = false;
                }
            }
            continue;
        }

        match ch {
            '"' => in_string = true,
            '©' => in_comment = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '\n' | '\r' if depth == 0 => {
                let stmt = &input[stmt_start..idx];
                if is_comma_delimited_command(stmt) {
                    out.push_str(stmt);
                } else {
                    out.push_str(&normalize_scalar_decimal_commas(stmt));
                }
                out.push(ch);
                stmt_start = idx + ch.len_utf8();
            }
            ':' if depth == 0 && !iter.peek().is_some_and(|&(_, next)| next == '=') => {
                let stmt = &input[stmt_start..idx];
                if is_comma_delimited_command(stmt) {
                    out.push_str(stmt);
                } else {
                    out.push_str(&normalize_scalar_decimal_commas(stmt));
                }
                out.push(ch);
                stmt_start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }

    let tail = &input[stmt_start..];
    if is_comma_delimited_command(tail) {
        out.push_str(tail);
    } else {
        out.push_str(&normalize_scalar_decimal_commas(tail));
    }
    out
}
