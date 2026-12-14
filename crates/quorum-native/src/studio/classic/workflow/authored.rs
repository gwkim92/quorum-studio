//! Only authored text can select a provider or activate a project skill.
//! The original message, including all source material, remains in the transcript.
use std::collections::HashSet;

// The shared composer puts citation blocks before the request but after an
// optional /command. Source names and terminal commands are also reference data.
fn citation_header(line: &str) -> Option<&str> {
    let (prefix, header) = line.split_at(line.find('[')?);
    if !(prefix.is_empty() || prefix.starts_with('/') && prefix.ends_with(char::is_whitespace)) {
        return None;
    }
    let header = header.trim();
    (header == "[인용]" || header.starts_with("[인용 · ") || header.starts_with("[터미널 출력: "))
        .then_some(prefix)
}

fn fence_width(line: &str, marker: char) -> usize {
    line.chars().take_while(|&c| c == marker).count()
}

pub(crate) fn direct_input(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut block = None;
    let mut span = 0;
    let mut quote = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some((marker, width)) = block {
            let count = fence_width(trimmed, marker);
            if count >= width && trimmed[count..].trim().is_empty() {
                block = None;
            }
            continue;
        }
        if span == 0 && quote.is_none() {
            if trimmed.starts_with('>') || line.starts_with("    ") || line.starts_with('\t') {
                continue;
            }
            if let Some(prefix) = citation_header(trimmed) {
                out.push_str(prefix);
                out.push('\n');
                continue;
            }
            if let Some(marker @ ('`' | '~')) = trimmed.chars().next() {
                let width = fence_width(trimmed, marker);
                if width >= 3 && (marker == '~' || !trimmed[width..].contains('`')) {
                    block = Some((marker, width));
                    continue;
                }
            }
        }

        let mut rest = line;
        while let Some(ch) = rest.chars().next() {
            if ch == '`' && quote.is_none() {
                let width = fence_width(rest, ch);
                if span == 0 {
                    span = width;
                    out.push(' ');
                } else if span == width {
                    span = 0;
                }
                rest = &rest[width..];
                continue;
            }
            rest = &rest[ch.len_utf8()..];
            if span != 0 {
                continue;
            }
            if ch == '\\' && !rest.is_empty() {
                let escaped = rest.chars().next().unwrap();
                if quote.is_none() {
                    out.push(ch);
                    out.push(escaped);
                }
                rest = &rest[escaped.len_utf8()..];
                continue;
            }
            if let Some(end) = quote {
                if ch == end {
                    quote = None;
                }
                continue;
            }
            let closing = match ch {
                '“' => '”',
                '‘' => '’',
                '「' => '」',
                '『' => '』',
                '"' => '"',
                '\'' if !out.ends_with(char::is_alphanumeric) => '\'',
                _ => {
                    out.push(ch);
                    continue;
                }
            };
            quote = Some(closing);
            out.push(' ');
        }
        out.push('\n');
    }
    out.trim().to_owned()
}

// Match whole, delimited tokens in request order. A hyphen is part of a
// name, so $ui-a-design never selects $ui or $ui-a.
pub(super) fn references(text: &str, marker: char) -> Vec<String> {
    let mut seen = HashSet::new();
    text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '(' | ')' | '[' | ']' | ',' | '!' | '?' | ';' | '，' | '。'
            )
    })
    .filter_map(|word| word.strip_prefix(marker))
    .map(|name| {
        // @codex:요약 is an address. A colon inside a skill name belongs
        // to that skill, so $pack:skill must not activate $pack.
        let name = if marker == '@' {
            name.split_once(':').map_or(name, |(alias, _)| alias)
        } else {
            name
        };
        name.trim_end_matches(['.', ':']).to_lowercase()
    })
    .filter(|name| !name.is_empty() && seen.insert(name.clone()))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_references_exclude_composer_sources_and_markdown_literals() {
        let text = "/check [인용 · @anti $one ]\r\n> @claude $two\n> /ship\n\n\
                    [터미널 출력: `@claude $three`]\n````\n```\n@anti $four\n````\n\n\
                    @Codex $UI-a-design. (`@anti $five`) ‘문장 @anti $six’\n\
                    ~~~js\n@claude $seven\n~~~\n\
                    ``a ` @claude $eight\n`` [@코덱] $ui-a-design ($blog)\n    @anti $nine";
        let direct = direct_input(text);
        assert!(direct.starts_with("/check"));
        assert_eq!(references(&direct, '@'), ["codex", "코덱"]);
        assert_eq!(references(&direct, '$'), ["ui-a-design", "blog"]);
    }

    #[test]
    fn authored_references_preserve_word_boundaries_and_do_not_reopen_unclosed_fences() {
        let direct = direct_input(
            "don't @codex, me@claude.io @anti.example @클로! user$ui \\$ui \"@anti $abc\"\n\
             $ui-more $ui_v2 $ui.test $ui/abc $ui한글\n```\n@anti $skip\n~~~\n@claude",
        );
        assert_eq!(super::super::recipients(&direct), ["codex", "claude"]);
        assert_eq!(
            super::super::recipients("@codex:이 인용 요약해줘 @anti.example me@claude.io"),
            ["codex"]
        );
        assert_eq!(references("$pack:skill", '$'), ["pack:skill"]);
        assert_eq!(
            references(&direct, '$'),
            ["ui-more", "ui_v2", "ui.test", "ui/abc", "ui한글"]
        );
    }
}
