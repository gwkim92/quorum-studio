//! POSIX shell command-position analyzer for scoping room GitHub credentials.
//! Recognizes command heads, wrappers, substitutions, and execution flags
//! without relying on an allowlist of ordinary data-accepting commands.

#[derive(Clone, Debug)]
pub(super) struct Word {
    pub(super) unquoted: String,
    pub(super) substitutions: Vec<String>,
    pub(super) assignment: bool,
}

#[derive(Debug, Default)]
pub(super) struct Segment {
    pub(super) words: Vec<Word>,
    pub(super) redirs: Vec<Word>,
}

pub(super) fn is_shell_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn parse_balanced_parens(bytes: &[u8], mut i: usize) -> Result<(String, usize), ()> {
    let start = i;
    let mut depth = 1usize;
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
                i += 1;
                continue;
            }
            if b == b'$' && bytes.get(i + 1) == Some(&b'(') {
                let (_, end) = parse_balanced_parens(bytes, i + 2)?;
                i = end;
                continue;
            }
            if b == b'`' {
                let (_, end) = parse_backtick(bytes, i + 1)?;
                i = end;
                continue;
            }
            i += 1;
            continue;
        }
        match b {
            b'\\' if i + 1 < bytes.len() => i += 2,
            b'\\' => return Err(()),
            b'\'' => {
                in_single = true;
                i += 1;
            }
            b'"' => {
                in_double = true;
                i += 1;
            }
            b'`' => {
                let (_, end) = parse_backtick(bytes, i + 1)?;
                i = end;
            }
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    let inner = std::str::from_utf8(&bytes[start..i]).map_err(|_| ())?;
                    return Ok((inner.to_owned(), i + 1));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    Err(())
}

fn parse_backtick(bytes: &[u8], mut i: usize) -> Result<(String, usize), ()> {
    let mut inner = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'`' {
            let text = String::from_utf8(inner).map_err(|_| ())?;
            return Ok((text, i + 1));
        }
        if b == b'\\' {
            if i + 1 >= bytes.len() {
                return Err(());
            }
            let next = bytes[i + 1];
            if matches!(next, b'$' | b'`' | b'\\') {
                inner.push(next);
            } else if next != b'\n' {
                inner.push(b'\\');
                inner.push(next);
            }
            i += 2;
            continue;
        }
        inner.push(b);
        i += 1;
    }
    Err(())
}

pub(super) fn tokenize(input: &str) -> Result<Vec<Segment>, ()> {
    let bytes = input.as_bytes();
    let mut segments = Vec::new();
    let mut seg = Segment::default();
    let mut cur: Option<Word> = None;
    let mut saw_quote_or_escape = false;
    let mut expect_redir = false;
    let mut i = 0usize;

    let flush_word =
        |seg: &mut Segment, cur: &mut Option<Word>, saw_qe: &mut bool, expect_redir: &mut bool| {
            if let Some(mut w) = cur.take() {
                if !*saw_qe {
                    if let Some((lhs, _)) = w.unquoted.split_once('=') {
                        if is_shell_ident(lhs) {
                            w.assignment = true;
                        }
                    }
                }
                if *expect_redir {
                    seg.redirs.push(w);
                    *expect_redir = false;
                } else {
                    seg.words.push(w);
                }
            }
            *saw_qe = false;
        };

    let push_seg = |segments: &mut Vec<Segment>, seg: &mut Segment| {
        if !seg.words.is_empty() || !seg.redirs.is_empty() {
            segments.push(std::mem::take(seg));
        }
    };

    while i < bytes.len() {
        let b = bytes[i];

        if b == b' ' || b == b'\t' || b == b'\r' {
            flush_word(
                &mut seg,
                &mut cur,
                &mut saw_quote_or_escape,
                &mut expect_redir,
            );
            i += 1;
            continue;
        }

        if b == b'#' && cur.is_none() {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Process substitutions <(cmd) and >(cmd)
        if matches!(b, b'<' | b'>') && bytes.get(i + 1) == Some(&b'(') {
            let (inner, end) = parse_balanced_parens(bytes, i + 2)?;
            let word = cur.get_or_insert_with(|| Word {
                unquoted: String::new(),
                substitutions: Vec::new(),
                assignment: false,
            });
            word.substitutions.push(inner);
            i = end;
            continue;
        }

        // Redirection operators: >, >>, >&, <, <<, <<<, <& and fd-prefixed 2>&1, 2>file, etc.
        let fd_prefix = cur.as_ref().is_some_and(|w| {
            !saw_quote_or_escape
                && !w.unquoted.is_empty()
                && w.unquoted.bytes().all(|c| c.is_ascii_digit())
                && w.substitutions.is_empty()
        });
        let amp_redir = b == b'&' && matches!(bytes.get(i + 1), Some(b'>' | b'<'));
        if matches!(b, b'>' | b'<') || amp_redir {
            if fd_prefix {
                cur = None;
                saw_quote_or_escape = false;
            } else {
                flush_word(
                    &mut seg,
                    &mut cur,
                    &mut saw_quote_or_escape,
                    &mut expect_redir,
                );
            }
            if amp_redir {
                i += 1;
            }
            let op = bytes[i];
            i += 1;
            if bytes.get(i) == Some(&op) {
                i += 1;
                if op == b'<' && bytes.get(i) == Some(&b'<') {
                    i += 1;
                }
            } else if matches!(bytes.get(i), Some(b'&' | b'>')) {
                i += 1;
            }
            expect_redir = true;
            continue;
        }

        // Command separators
        if matches!(b, b';' | b'|' | b'&' | b'\n' | b'(' | b')') {
            flush_word(
                &mut seg,
                &mut cur,
                &mut saw_quote_or_escape,
                &mut expect_redir,
            );
            expect_redir = false;
            push_seg(&mut segments, &mut seg);
            if (matches!(b, b'|' | b'&' | b';') && bytes.get(i + 1) == Some(&b))
                || (b == b'|' && bytes.get(i + 1) == Some(&b'&'))
            {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        let word = cur.get_or_insert_with(|| Word {
            unquoted: String::new(),
            substitutions: Vec::new(),
            assignment: false,
        });

        match b {
            b'\'' => {
                saw_quote_or_escape = true;
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b'\'' {
                    i += 1;
                }
                if i >= bytes.len() {
                    return Err(());
                }
                let text = std::str::from_utf8(&bytes[start..i]).map_err(|_| ())?;
                word.unquoted.push_str(text);
                i += 1;
            }
            b'"' => {
                saw_quote_or_escape = true;
                i += 1;
                let mut closed = false;
                while i < bytes.len() {
                    let ch = bytes[i];
                    if ch == b'"' {
                        closed = true;
                        i += 1;
                        break;
                    }
                    if ch == b'\\' {
                        if i + 1 >= bytes.len() {
                            return Err(());
                        }
                        let next = bytes[i + 1];
                        if next == b'\n' {
                            i += 2;
                            continue;
                        }
                        if matches!(next, b'"' | b'\\' | b'$' | b'`') {
                            word.unquoted.push(next as char);
                        } else {
                            word.unquoted.push('\\');
                            word.unquoted.push(next as char);
                        }
                        i += 2;
                        continue;
                    }
                    if ch == b'$' && bytes.get(i + 1) == Some(&b'(') {
                        let (inner, end) = parse_balanced_parens(bytes, i + 2)?;
                        word.substitutions.push(inner);
                        i = end;
                        continue;
                    }
                    if ch == b'`' {
                        let (inner, end) = parse_backtick(bytes, i + 1)?;
                        word.substitutions.push(inner);
                        i = end;
                        continue;
                    }
                    let rest = std::str::from_utf8(&bytes[i..]).map_err(|_| ())?;
                    let c = rest.chars().next().ok_or(())?;
                    word.unquoted.push(c);
                    i += c.len_utf8();
                }
                if !closed {
                    return Err(());
                }
            }
            b'\\' => {
                saw_quote_or_escape = true;
                if i + 1 >= bytes.len() {
                    return Err(());
                }
                if bytes[i + 1] == b'\n' {
                    i += 2;
                    continue;
                }
                let rest = std::str::from_utf8(&bytes[i + 1..]).map_err(|_| ())?;
                let c = rest.chars().next().ok_or(())?;
                word.unquoted.push(c);
                i += 1 + c.len_utf8();
            }
            b'$' if bytes.get(i + 1) == Some(&b'(') => {
                let (inner, end) = parse_balanced_parens(bytes, i + 2)?;
                word.substitutions.push(inner);
                i = end;
            }
            b'`' => {
                let (inner, end) = parse_backtick(bytes, i + 1)?;
                word.substitutions.push(inner);
                i = end;
            }
            _ => {
                let rest = std::str::from_utf8(&bytes[i..]).map_err(|_| ())?;
                let c = rest.chars().next().ok_or(())?;
                word.unquoted.push(c);
                i += c.len_utf8();
            }
        }
    }

    flush_word(
        &mut seg,
        &mut cur,
        &mut saw_quote_or_escape,
        &mut expect_redir,
    );
    if expect_redir {
        return Err(());
    }
    push_seg(&mut segments, &mut seg);
    Ok(segments)
}

fn basename(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

fn mentions_gh_token(s: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric() && !"/_-.".contains(c))
        .any(|tok| basename(tok) == "gh")
}

fn check_flag_value(value: &str, depth: usize, as_shell: bool) -> bool {
    if as_shell {
        invokes_gh_depth(value, depth + 1)
    } else {
        basename(value) == "gh" || mentions_gh_token(value)
    }
}

fn option_value<'a>(words: &'a [Word], idx: &mut usize, names: &[&str]) -> Option<&'a str> {
    let w = &words[*idx].unquoted;
    if let Some((flag, val)) = w.split_once('=') {
        if names.contains(&flag) {
            return Some(val);
        }
    }
    if names.contains(&w.as_str()) {
        if let Some(next) = words.get(*idx + 1) {
            *idx += 1;
            return Some(&next.unquoted);
        }
        return Some("");
    }
    None
}

fn has_short_c(flag: &str) -> bool {
    flag.starts_with('-') && !flag.starts_with("--") && flag.len() >= 2 && flag[1..].contains('c')
}

fn check_command_slice(words: &[Word], depth: usize) -> bool {
    if depth > 8 {
        return true;
    }
    let mut pos = 0;
    while pos < words.len() && words[pos].assignment {
        pos += 1;
    }
    let rest = &words[pos..];
    let Some(head_word) = rest.first() else {
        return false;
    };
    let head = basename(&head_word.unquoted);
    if head == "gh" {
        return true;
    }
    let args = &rest[1..];

    // POSIX & common command-prefix wrappers
    match head {
        "env" => {
            let mut i = 0;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    return check_command_slice(&args[i + 1..], depth + 1);
                }
                if args[i].assignment {
                    i += 1;
                    continue;
                }
                if let Some(val) = option_value(args, &mut i, &["-S", "--split-string"]) {
                    if invokes_gh_depth(val, depth + 1) {
                        return true;
                    }
                    i += 1;
                    continue;
                }
                if option_value(args, &mut i, &["-u", "--unset", "-C", "--chdir"]).is_some() {
                    i += 1;
                    continue;
                }
                if w.starts_with('-') {
                    i += 1;
                    continue;
                }
                return check_command_slice(&args[i..], depth + 1);
            }
            return false;
        }
        "command" => {
            let mut i = 0;
            let mut lookup_only = false;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    return !lookup_only && check_command_slice(&args[i + 1..], depth + 1);
                }
                if w.starts_with('-') {
                    if w.contains('v') || w.contains('V') {
                        lookup_only = true;
                    }
                    i += 1;
                    continue;
                }
                return !lookup_only && check_command_slice(&args[i..], depth + 1);
            }
            return false;
        }
        "exec" | "nohup" | "time" | "sudo" | "doas" | "nice" | "watch" | "timeout" | "stdbuf"
        | "ionice" | "xargs" => {
            let value_flags: &[&str] = match head {
                "nice" => &["-n", "--adjustment"],
                "watch" => &["-n", "--interval"],
                "timeout" => &["-k", "--kill-after", "-s", "--signal"],
                "stdbuf" => &["-i", "--input", "-o", "--output", "-e", "--error"],
                "ionice" => &["-c", "--class", "-n", "--classdata", "-p", "-P", "-u"],
                "xargs" => &[
                    "-n",
                    "--max-args",
                    "-L",
                    "--max-lines",
                    "-I",
                    "-J",
                    "--replace",
                    "-P",
                    "--max-procs",
                    "-d",
                    "--delimiter",
                    "-E",
                    "--eof",
                    "-s",
                    "--max-chars",
                    "-a",
                    "--arg-file",
                ],
                "sudo" | "doas" => &["-u", "--user", "-g", "--group", "-C", "-h", "-p"],
                _ => &[],
            };
            let mut i = 0;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    return check_command_slice(&args[i + 1..], depth + 1);
                }
                if !value_flags.is_empty() && option_value(args, &mut i, value_flags).is_some() {
                    i += 1;
                    continue;
                }
                if w.starts_with('-') {
                    i += 1;
                    continue;
                }
                // `timeout` takes duration before command
                if head == "timeout" {
                    return check_command_slice(&args[i + 1..], depth + 1);
                }
                return check_command_slice(&args[i..], depth + 1);
            }
            return false;
        }
        "eval" => {
            let joined = args
                .iter()
                .map(|w| w.unquoted.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            return invokes_gh_depth(&joined, depth + 1);
        }
        "sh" | "bash" | "zsh" | "dash" | "ksh" => {
            let mut i = 0;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    break;
                }
                if has_short_c(w) {
                    if let Some(script) = args.get(i + 1) {
                        return invokes_gh_depth(&script.unquoted, depth + 1);
                    }
                    return true;
                }
                if w == "-o" || w == "+o" {
                    i += 2;
                    continue;
                }
                if !w.starts_with('-') {
                    break;
                }
                i += 1;
            }
            return false;
        }
        "npm" | "pnpm" | "yarn" | "bun" => {
            let mut i = 0;
            let mut sub: Option<(usize, &str)> = None;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    break;
                }
                if let Some(val) = option_value(args, &mut i, &["--script-shell"]) {
                    if check_flag_value(val, depth, false) {
                        return true;
                    }
                    i += 1;
                    continue;
                }
                if !w.starts_with('-') && sub.is_none() {
                    sub = Some((i, w.as_str()));
                    if matches!(w.as_str(), "exec" | "dlx") {
                        let tail = &args[i + 1..];
                        let mut j = 0;
                        while j < tail.len() {
                            if tail[j].unquoted == "--" {
                                return check_command_slice(&tail[j + 1..], depth + 1);
                            }
                            if !tail[j].unquoted.starts_with('-') {
                                return check_command_slice(&tail[j..], depth + 1);
                            }
                            j += 1;
                        }
                        return false;
                    }
                }
                i += 1;
            }
            return false;
        }
        "npx" => {
            let mut i = 0;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    return check_command_slice(&args[i + 1..], depth + 1);
                }
                if let Some(val) = option_value(args, &mut i, &["-c", "--call"]) {
                    if invokes_gh_depth(val, depth + 1) {
                        return true;
                    }
                    i += 1;
                    continue;
                }
                if let Some(val) = option_value(args, &mut i, &["-p", "--package"]) {
                    if check_flag_value(val, depth, false) {
                        return true;
                    }
                    i += 1;
                    continue;
                }
                if w.starts_with('-') {
                    i += 1;
                    continue;
                }
                return basename(w) == "gh";
            }
            return false;
        }
        "node" => {
            let mut i = 0;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    break;
                }
                if let Some(val) = option_value(
                    args,
                    &mut i,
                    &[
                        "-e",
                        "--eval",
                        "-p",
                        "--print",
                        "-r",
                        "--require",
                        "--import",
                        "--loader",
                        "--experimental-loader",
                        "--run",
                    ],
                ) {
                    if check_flag_value(val, depth, false) {
                        return true;
                    }
                    i += 1;
                    continue;
                }
                if !w.starts_with('-') {
                    break;
                }
                i += 1;
            }
            return false;
        }
        "python" | "python3" => {
            let mut i = 0;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    break;
                }
                if let Some(val) = option_value(args, &mut i, &["-c"]) {
                    if mentions_gh_token(val) {
                        return true;
                    }
                    i += 1;
                    continue;
                }
                if let Some(val) = option_value(args, &mut i, &["-m"]) {
                    if val == "pytest" {
                        return check_pytest_args(&args[i + 1..], depth);
                    }
                    break;
                }
                if !w.starts_with('-') {
                    break;
                }
                i += 1;
            }
            return false;
        }
        "pytest" => return check_pytest_args(args, depth),
        "go" => {
            if matches!(
                args.first().map(|w| w.unquoted.as_str()),
                Some("test" | "run" | "generate")
            ) {
                let mut i = 1;
                while i < args.len() {
                    let w = &args[i].unquoted;
                    if w == "--" {
                        break;
                    }
                    if let Some(val) = option_value(
                        args,
                        &mut i,
                        &["-exec", "--exec", "-toolexec", "--toolexec"],
                    ) {
                        if check_flag_value(val, depth, true) {
                            return true;
                        }
                        i += 1;
                        continue;
                    }
                    i += 1;
                }
            }
            return false;
        }
        "cargo" => {
            let mut i = 0;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    break;
                }
                if let Some(val) = option_value(args, &mut i, &["--config"]) {
                    if mentions_gh_token(val) {
                        return true;
                    }
                    i += 1;
                    continue;
                }
                i += 1;
            }
            return false;
        }
        "rg" => {
            let mut i = 0;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    break;
                }
                if let Some(val) = option_value(args, &mut i, &["--pre"]) {
                    if check_flag_value(val, depth, true) {
                        return true;
                    }
                    i += 1;
                    continue;
                }
                if !w.starts_with('-') {
                    break;
                }
                i += 1;
            }
            return false;
        }
        "git" => {
            let mut i = 0;
            while i < args.len() {
                let w = &args[i].unquoted;
                if w == "--" {
                    break;
                }
                if let Some(val) = option_value(args, &mut i, &["-c"]) {
                    if mentions_gh_token(val) {
                        return true;
                    }
                    i += 1;
                    continue;
                }
                if option_value(args, &mut i, &["-C", "--git-dir", "--work-tree"]).is_some() {
                    i += 1;
                    continue;
                }
                if w.starts_with('-') {
                    i += 1;
                    continue;
                }
                let sub = w.as_str();
                let tail = &args[i + 1..];
                match sub {
                    "rebase" | "filter-branch" => {
                        let mut j = 0;
                        while j < tail.len() {
                            if tail[j].unquoted == "--" {
                                break;
                            }
                            if let Some(val) = option_value(tail, &mut j, &["-x", "--exec"]) {
                                if check_flag_value(val, depth, true) {
                                    return true;
                                }
                                j += 1;
                                continue;
                            }
                            j += 1;
                        }
                    }
                    "grep" => {
                        let mut j = 0;
                        while j < tail.len() {
                            if tail[j].unquoted == "--" {
                                break;
                            }
                            if let Some(val) =
                                option_value(tail, &mut j, &["-O", "--open-files-in-pager"])
                            {
                                if check_flag_value(val, depth, true) {
                                    return true;
                                }
                                j += 1;
                                continue;
                            }
                            j += 1;
                        }
                    }
                    "difftool" | "mergetool" => {
                        let mut j = 0;
                        while j < tail.len() {
                            if tail[j].unquoted == "--" {
                                break;
                            }
                            if let Some(val) = option_value(tail, &mut j, &["-x", "--extcmd"]) {
                                if check_flag_value(val, depth, true) {
                                    return true;
                                }
                                j += 1;
                                continue;
                            }
                            j += 1;
                        }
                    }
                    "exec" => return check_command_slice(tail, depth + 1),
                    _ => {}
                }
                break;
            }
            return false;
        }
        "find" => {
            let mut i = 0;
            while i < args.len() {
                if matches!(
                    args[i].unquoted.as_str(),
                    "-exec" | "-execdir" | "-ok" | "-okdir"
                ) {
                    let rest = &args[i + 1..];
                    let end = rest
                        .iter()
                        .position(|w| matches!(w.unquoted.as_str(), ";" | "+"))
                        .unwrap_or(rest.len());
                    if check_command_slice(&rest[..end], depth + 1) {
                        return true;
                    }
                    i += 1 + end;
                }
                i += 1;
            }
            return false;
        }
        _ => {}
    }
    false
}

fn check_pytest_args(args: &[Word], depth: usize) -> bool {
    let mut i = 0;
    while i < args.len() {
        let w = &args[i].unquoted;
        if w == "--" {
            break;
        }
        if let Some(val) = option_value(args, &mut i, &["-p", "--pdbcls"]) {
            if check_flag_value(val, depth, false) {
                return true;
            }
            i += 1;
            continue;
        }
        i += 1;
    }
    false
}

fn invokes_gh_depth(command: &str, depth: usize) -> bool {
    if depth > 8 {
        return true;
    }
    let Ok(segments) = tokenize(command) else {
        return true;
    };
    for seg in segments {
        for word in seg.words.iter().chain(seg.redirs.iter()) {
            for sub in &word.substitutions {
                if invokes_gh_depth(sub, depth + 1) {
                    return true;
                }
            }
        }
        if check_command_slice(&seg.words, depth) {
            return true;
        }
    }
    false
}

pub(super) fn invokes_gh(command: &str) -> bool {
    invokes_gh_depth(command, 0)
}

pub(super) fn is_direct_gh(command: &str) -> bool {
    let Ok(segments) = tokenize(command) else {
        return false;
    };
    segments.len() == 1
        && segments[0].redirs.is_empty()
        && segments[0]
            .words
            .iter()
            .all(|w| !w.assignment && w.substitutions.is_empty())
        && segments[0]
            .words
            .first()
            .is_some_and(|w| w.unquoted == "gh")
}
