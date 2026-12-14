//! Small, bounded lexical checks for installations without a JS parser.
//! Only report direct contradictions. No expression evaluation, imports or
//! project configuration. Never present these checks as TypeScript's compiler.
use super::{Value, diagnostics::problem};

#[derive(Clone, Copy)]
struct Token<'a> {
    word: &'a str,
    pos: usize,
}

fn issue(path: &str, text: &str, pos: usize, message: &str) -> Value {
    let before = &text[..pos];
    let line = before.as_bytes().iter().filter(|b| **b == b'\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .encode_utf16()
        .count()
        + 1;
    problem(path, line, column, message)
}

fn literal(word: &str) -> Option<&'static str> {
    if word.starts_with(['\'', '"']) {
        return Some("string");
    }
    if matches!(word, "true" | "false") {
        return Some("boolean");
    }
    if word.as_bytes().first().is_some_and(u8::is_ascii_digit) && word.parse::<f64>().is_ok() {
        return Some("number");
    }
    None
}

// Require an entire literal initializer, not a prefix of an expression or a
// type assertion. A union or inferred type is deliberately out of scope.
fn assignment(tokens: &[Token], path: &str, text: &str) -> Option<Value> {
    let [decl, name, colon, ty, eq, value] = tokens else {
        return None;
    };
    if !matches!(decl.word, "const" | "let" | "var")
        || name.word.is_empty()
        || colon.word != ":"
        || !matches!(
            ty.word,
            "string" | "number" | "boolean" | "bigint" | "symbol"
        )
        || eq.word != "="
    {
        return None;
    }
    let got = literal(value.word)?;
    (ty.word != got).then(|| {
        issue(
            path,
            text,
            name.pos,
            &format!("Type '{got}' is not assignable to type '{}'.", ty.word),
        )
    })
}

fn quoted(bytes: &[u8], mut at: usize, quote: u8) -> Option<usize> {
    let mut class = false;
    while let Some(&ch) = bytes.get(at) {
        at += 1;
        if ch == b'\\' {
            at += 1;
            continue;
        }
        if quote == b'/' {
            if ch == b'[' {
                class = true
            }
            if ch == b']' {
                class = false
            }
        }
        if !class && ch == quote {
            return Some(at);
        }
        if quote != b'`' && ch == b'\n' {
            break;
        }
    }
    None
}

pub(super) fn check(path: &str, text: &str, ext: &str, syntax: bool) -> Vec<Value> {
    let bytes = text.as_bytes();
    let mut issues = Vec::new();
    let mut delimiters = Vec::new();
    let mut recent = std::collections::VecDeque::<Token>::with_capacity(6);
    let mut i = 0;
    // JSX text and nested template expressions need a real parser. Do not
    // guess about unmatched delimiters in those regions.
    let brackets = syntax && !matches!(ext, "jsx" | "tsx") && !text.contains("${");
    let types = matches!(ext, "ts" | "mts" | "cts" | "tsx") && !text.contains("@ts-nocheck");
    while i < bytes.len() && issues.len() < 60 {
        let ch = bytes[i];
        let next = bytes.get(i + 1).copied();
        if ch.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let pos = i;
        let prev = recent.back().map_or("", |t| t.word);
        if (ch == b'/' && next == Some(b'/')) || (i == 0 && ch == b'#' && next == Some(b'!')) {
            i += bytes[i..]
                .iter()
                .position(|&c| c == b'\n')
                .unwrap_or(bytes.len() - i);
            continue;
        }
        if ch == b'/' && next == Some(b'*') {
            let Some(end) = text[i + 2..].find("*/") else {
                if brackets {
                    issues.push(issue(path, text, pos, "Unterminated block comment."))
                }
                return issues;
            };
            i += end + 4;
            continue;
        }
        let regex = ch == b'/'
            && matches!(
                prev,
                "" | "=" | "(" | "[" | "," | ":" | "return" | "!" | "?" | "|" | "&" | ";" | ">"
            );
        if matches!(ch, b'\'' | b'"' | b'`') || regex {
            let Some(end) = quoted(bytes, i + 1, ch) else {
                if brackets && !regex {
                    issues.push(issue(path, text, pos, "Unterminated string literal."))
                }
                return issues;
            };
            i = end;
        } else if ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'$') || ch >= 128 {
            while let Some(&c) = bytes.get(i) {
                if !(c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$') || c >= 128) {
                    break;
                }
                i += 1;
            }
        } else {
            i += 1;
        }
        let word = &text[pos..i];
        if syntax
            && word == "="
            && matches!(prev, "const" | "var" | "let")
            && recent.iter().rev().nth(1).is_none_or(|t| t.word != ".")
        {
            issues.push(issue(
                path,
                text,
                pos,
                "Expected a binding name before '='.",
            ));
        }
        if syntax && prev == "=" && matches!(word, ";" | ")" | "]" | "}" | ",") {
            issues.push(issue(path, text, pos, "Expected an expression after '='."));
        }
        if brackets {
            match ch {
                b'(' | b'[' | b'{' => delimiters.push((ch, pos)),
                b')' | b']' | b'}' => {
                    let opener = match ch {
                        b')' => b'(',
                        b']' => b'[',
                        _ => b'{',
                    };
                    if delimiters.pop().is_none_or(|(c, _)| c != opener) {
                        issues.push(issue(path, text, pos, "Unmatched closing delimiter."));
                        return issues;
                    }
                }
                _ => (),
            }
        }
        if types && word == ";" {
            if let Some(v) = assignment(recent.make_contiguous(), path, text) {
                issues.push(v)
            }
        }
        if recent.len() == 6 {
            recent.pop_front();
        }
        recent.push_back(Token { word, pos });
    }
    if types {
        issues.extend(assignment(recent.make_contiguous(), path, text));
    }
    if brackets && i == bytes.len() {
        if let Some((_, pos)) = delimiters.pop() {
            issues.push(issue(path, text, pos, "Unclosed delimiter."));
        } else if let Some(token) = recent.back().filter(|t| t.word == "=") {
            issues.push(issue(
                path,
                text,
                token.pos,
                "Expected an expression after '='.",
            ));
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_types_and_syntax_ignore_strings_comments_and_expressions() {
        let text = r#"const a = "const z: number = 'hi';";
            /* const z: string = 2; */ const regex = /[(]/g;
            export const value: string = true;
            let valid: string = 1 + "second";
            const days: number = 'three'"#;
        let found = check("demo.ts", text, "ts", true);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0]["line"], 3);
        assert_eq!(found[1]["line"], 5);
        assert_eq!(check("x.js", "export const bad = ;", "js", true).len(), 1);
        assert_eq!(check("x.js", "function bad(}", "js", true).len(), 1);
        assert!(check("x.jsx", "const el = <span>it's fine</span>;", "jsx", true).is_empty());
    }
}
