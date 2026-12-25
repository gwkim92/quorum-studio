//! What the rule costs: commands as agents write them all day.
use super::*;

/// Usual commands that delete or move files of the project or temporary ones.
const DELETING: &[&str] = &[
    // Cleaning what a build has made
    "rm -rf dist",
    "rm -rf dist build",
    "rm -rf build/",
    "rm -rf ./dist",
    "rm -rf dist/*",
    "rm -rf coverage .nyc_output",
    "rm -rf node_modules",
    "rm -rf node_modules/.cache",
    "rm -rf node_modules/.vite",
    "rm -rf .next",
    "rm -rf .next out",
    "rm -rf .turbo .parcel-cache",
    "rm -rf target/debug/incremental",
    "rm -rf target/tmp",
    "rm -rf __pycache__ .pytest_cache",
    "rm -rf .venv",
    "rm -rf *.egg-info build dist",
    "rm -rf web/dist web/build",
    "rm -rf DerivedData",
    "rm -rf .gradle build",
    "rm -rf dist && mkdir dist",
    "rm -rf dist && mkdir -p dist/assets",
    "rm -rf build; mkdir -p build",
    "rm -rf dist && ls",
    "rm -rf out && echo cleaned",
    "rm -rf test-results playwright-report",
    "rm -rf node_modules package-lock.json",
    "rm -f package-lock.json",
    "rm -f tsconfig.tsbuildinfo",
    "rm -f .eslintcache",
    "cd web && rm -rf dist",
    "cd web && rm -rf node_modules/.cache dist",
    "git clean -n",
    "git clean -fd",
    "git clean -fdx dist",
    "git clean -fdX",
    "rm -rf dist && npm run build",
    "rm -rf .next && npm run build",
    "rm -rf node_modules && npm ci",
    "rm -rf node_modules package-lock.json && npm install",
    "rm -rf coverage && npm test -- --coverage",
    "rm -rf node_modules/.vite && npm run dev",
    "cd web && rm -rf dist && npm run build",
    "rm -rf dist && npx tsc -p .",
    "npm run build && rm -rf dist/tmp",
    "npx rimraf dist",
    // Files that are no longer needed
    "rm src/old.ts",
    "rm src/a.ts src/lib/b.ts",
    "rm -f src/unused.ts test/unused.test.ts",
    "rm -v docs/a.md",
    "rm -r src/lib",
    "rm -rf src/legacy docs/legacy",
    "rm -- src/a.ts",
    "rm \"docs/release notes.md\"",
    "rm 'src/a copy.ts'",
    "rm test/fixtures/old.json",
    "rm -rf test/__snapshots__",
    "rm -f test/fixtures/*.snap",
    "rm public/old-*.svg",
    "rm -f crates/app/src/old.rs",
    "rm src/old.ts && git status --short",
    "rm src/old.ts && git diff --stat",
    "rm src/old.ts && grep -rn 'old' src",
    "rm -f .env.example.bak",
    "rmdir src/empty",
    "rmdir src/empty 2>/dev/null",
    "unlink away",
    "rm away",
    "rm -f .git/index.lock",
    "git rm src/old.ts",
    "git rm -r --cached dist",
    "git rm --cached .env",
    "git rm -q src/a.ts src/lib/b.ts",
    "git rm -r docs/legacy && git status --short",
    "rm src/old.ts && npm test",
    "rm src/old.ts && npx tsc --noEmit",
    // New names and new places
    "mv src/a.ts src/b.ts",
    "mv docs/a.md docs/guide.md",
    "mv src/utils.js src/utils.ts",
    "mv src/a.ts src/lib/",
    "mv src/a.ts src/lib/a.ts",
    "mv -n src/a.ts src/c.ts",
    "mv src/*.test.ts test/",
    "mv README.txt README.md",
    "mv package.json.new package.json",
    "mv build/app.js dist/app.js",
    "mv dist dist.old",
    "mkdir -p docs/old && mv docs/a.md docs/old/",
    "mkdir -p src/hooks && mv src/useA.ts src/useB.ts src/hooks/",
    "mkdir -p assets/img; mv logo.png assets/img/logo.png",
    "mv src/a.ts src/b.ts && grep -rn \"from './a'\" src",
    "mv a.txt b.txt && mv docs/a.md docs/b.md",
    "mv src/Button.tsx src/button.tmp && ls src",
    "mv /tmp/shot.png docs/shot.png",
    "mv config.example.json config.json",
    "mv 'docs/My Notes.md' docs/notes.md",
    "cd src && mv a.ts b.ts",
    "cd docs && mv a.md b.md && ls",
    "git mv src/a.ts src/b.ts",
    "git mv docs/a.md docs/b.md && git status -s",
    "git mv src/lib src/core",
    "mkdir -p docs/old && git mv docs/a.md docs/old/a.md",
    "cp src/a.ts src/b.ts && rm src/a.ts",
    "cp docs/a.md docs/b.md; rm docs/a.md",
    "mv src/a.ts src/b.ts && sed -i '' 's/a/b/' src/index.ts",
    "for f in src/*.js; do mv \"$f\" \"${f%.js}.ts\"; done",
    "for f in *.jpeg; do mv -- \"$f\" \"${f%.jpeg}.jpg\"; done",
    // Temporary files
    "rm -f /tmp/out.txt",
    "rm -rf /tmp/work",
    "rm -rf /tmp/build-test /tmp/build-test.log",
    "rm -f /tmp/test.py",
    "rm -f /tmp/*.png",
    "rm -rf /tmp/demo && mkdir -p /tmp/demo",
    "rm -rf /tmp/demo; mkdir -p /tmp/demo; ls /tmp/demo",
    "cat /tmp/out.txt; rm -f /tmp/out.txt",
    "tail -20 /tmp/out.txt && rm /tmp/out.txt",
    "rm -f a.log b.log",
    "rm -f *.log",
    "rm -f npm-debug.log*",
    "rm -f nohup.out",
    "rm -rf tmp/",
    "rm -rf tmp/screens tmp/logs",
    "rm -f tmp/*",
    "rm -f test.js test.out",
    "rm check.mjs",
    "rm -f server.pid server.log",
    "rm -f dump.rdb",
    "rm -rf .cache/x",
    "rm -f data/test.db data/test.db-wal data/test.db-shm",
    "rm -f test.db && touch test.db",
    "OUT=/tmp/demo; rm -rf \"$OUT\"; mkdir -p \"$OUT\"",
    "D=tmp/run; rm -rf $D && mkdir -p $D",
    "node /tmp/test.mjs; rm -f /tmp/test.mjs",
    "node check.mjs && rm check.mjs",
    "python3 check.py; rm check.py",
    "npm test > /tmp/out.txt 2>&1; tail -40 /tmp/out.txt; rm -f /tmp/out.txt",
    "T=$(mktemp -d); ls \"$T\"; rm -rf \"$T\"",
    "TMP=$(mktemp) && npm test > \"$TMP\" 2>&1; tail -5 \"$TMP\"; rm -f \"$TMP\"",
    "cat > t.mjs <<'EOF'\nconsole.log(1)\nEOF\nnode t.mjs; rm t.mjs",
    "kill 4242; rm -f server.pid",
    "curl -s localhost:3000 -o out.html; rm out.html",
    // Many files at once
    "find . -name '*.orig' -delete",
    "find . -name '.DS_Store' -delete",
    "find . -name '*.pyc' -delete",
    "find src -name '*.js.map' -type f -delete",
    "find . -name '*.log' -not -path './node_modules/*' -delete",
    "find dist -name '*.map' -delete",
    "find src -type d -empty -delete",
    "find . -type f -name '*.bak' -print -delete",
    "find tmp -mtime +7 -delete",
    "find . -maxdepth 1 -name '*.tgz' -delete",
    "find . -type d -name __pycache__ -exec rm -rf {} +",
    "find . -name node_modules -type d -prune -exec rm -rf {} +",
    "find . -name '*.snap' | xargs rm",
    "git ls-files -o --exclude-standard | xargs rm -f",
    "rsync -a --delete dist/ site/",
    // Generated files
    "rm -rf src/generated",
    "rm -rf src/generated && mkdir -p src/generated",
    "rm -f src/generated/*.ts",
    "rm -rf src/__generated__ && npm run codegen",
    "rm -f schema.sql.new",
    "mv schema.sql.new schema.sql",
    "rm -rf migrations/0002_test.sql",
    "rm -rf docs/api && mkdir docs/api",
    "rm -f dist/app.js.map dist/app.css.map",
    "cp dist/app.js public/app.js && rm -rf dist",
    "rm -rf public/build && cp build/app.js public/",
    "rm -f icon.tmp.png && file icon.png",
    "set -e; rm -rf out; mkdir out; ls -la out",
    "[ -d dist ] && rm -rf dist",
    "test -f a.txt && rm a.txt",
    "ls dist && rm -rf dist && ls",
    "rm -rf dist || true",
    "rm -f a.txt; ls | head",
    // The same in a few lines of a program
    "node -e \"require('fs').rmSync('dist',{recursive:true,force:true})\"",
    "python3 -c \"import shutil; shutil.rmtree('build', ignore_errors=True)\"",
    "python3 - <<'EOF'\nimport os\nos.rename('a.txt', 'b.txt')\nEOF",
];

/// Commands without a deletion. Many of them have a word of one.
pub(super) const WITHOUT: &[&str] = &[
    "ls -la src",
    "cat package.json",
    "grep -rn password src",
    "grep -rn 'delete' src",
    "grep -rn \"removeItem(\" src | head",
    "rg -n 'DELETE FROM' src",
    "cat > src/a.js <<'EOF'\nlocalStorage.removeItem('x');\nEOF",
    "rg -n \"unlinked|removed\" src",
    "sed -n '1,80p' src/index.ts",
    "sed -i '' 's/remove/delete/g' src/a.ts",
    "find . -type f -name '*.ts' -not -path './node_modules/*' | head -100",
    "find src -name '*.test.*' -exec grep -l describe {} +",
    "grep -rln useState src | xargs sed -n 1,5p",
    "for f in src/*.js; do node --check \"$f\"; done",
    "if [ -d dist ]; then ls dist; else echo none; fi",
    "mkdir -p src/lib && touch src/lib/a.ts",
    "cp -R src/a src/b",
    "cat > src/a.ts <<'EOF'\nexport const a = `x ${1}`;\nEOF",
    "cat > src/a.ts <<'EOF'\nitems.delete(id); list.remove(x); map.clear();\nEOF",
    "python3 - <<'EOF'\np='src/a.py'\ns=open(p).read()\ns=s.replace('old','new')\nopen(p,'w').write(s)\nEOF",
    "node -e \"const fs=require('fs');const p='a.json';const j=JSON.parse(fs.readFileSync(p));j.x=1;fs.writeFileSync(p,JSON.stringify(j,null,2))\"",
    "node -e \"console.log(process.env.HOME)\"",
    "python3 -c 'print(1+1)'",
    "python3 -c \"import os; print(os.getcwd().replace('/', '-'))\"",
    "python3 - <<'EOF'\nfrom os import path\nprint(path.join('a', 'b').replace('a', 'c'))\nEOF",
    "node -e \"const p = new URL('http://x/a').pathname; const o = {p}; delete o.p\"",
    "npm test",
    "npm test 2>&1 | tail -40",
    "npm run build",
    "npm run clean",
    "npm ci && npm run build",
    "npm install --force",
    "npm uninstall left-pad",
    "npm prune",
    "npm test -- --test-name-pattern delete",
    "npx vitest run src/a.test.ts -t 'deletes a room'",
    "node --test test/remove-room.test.js",
    "cargo test removal",
    "cargo clean",
    "cargo test -p app --lib -- parser::tests --nocapture",
    "make clean",
    "./gradlew clean build",
    "go test ./... -run TestDelete -v",
    "docker run --rm -it x sh",
    "docker compose down",
    "curl -s -X DELETE http://localhost:3000/api/rooms/1",
    "curl -s http://localhost:3000/api | jq '.items | length'",
    "psql -c 'delete from rooms where id = 1'",
    "sqlite3 test.db 'select count(*) from rooms'",
    "git status --short",
    "git diff --name-only main...HEAD | head -5",
    "git log --oneline --grep remove",
    "git log --diff-filter=D --summary",
    "git add -A && git commit -m \"Add x\"",
    "git commit -m 'Rename the password field'",
    "git commit -m 'Remove the old page and delete its styles'",
    "git add src/a.ts && git commit -m \"$(cat <<'EOF'\nMove the rule to a file of its own\n\nIt was removed from the page.\nEOF\n)\"",
    "git branch -d done",
    "git push origin --delete done",
    "git stash && npm test; git stash pop",
    "git checkout -- src/a.ts",
    "git worktree list",
    "git remote remove old",
    "gh pr view 5 --json title",
    "echo 'export {}' > src/c.ts",
    "nohup npm run dev > dev.log 2>&1 &",
    "kill -9 $(lsof -ti:3000)",
    // Looking for the words of a deletion
    "cat lib/fs/rename.js | head -40",
    "git add lib/fs/rename.js && git commit -m \"x\"",
    "npx prettier --write src/os/remove.ts",
    "git commit -m \"Remove fs helpers\"",
    "cargo test 'rename('",
    "grep -rn 'rm -rf' scripts",
    "grep -rn \"rm -rf\" package.json .github",
    "grep -rnE 'unlink|rmdir|rmSync' src test",
    "grep -rn \"fs.unlink\" src --include=*.ts",
    "grep -rln 'shutil.rmtree' . --include='*.py'",
    "grep -n 'rm(' src/files.ts",
    "grep -c 'fs::remove_file' crates/app/src/store.rs",
    "grep -rn 'remove_dir_all' crates | wc -l",
    "grep -rn 'unlink(' src | sort | uniq -c | sort -rn | head -20",
    "grep -nE '^(rm|mv) ' scripts/release.sh | cat",
    "grep -rn --exclude-dir=node_modules 'git clean' .",
    "grep -A3 -B3 -n 'os.remove' tools/build.py",
    "rg -n 'rm -rf' -g '!node_modules'",
    "rg -n --hidden 'rmdir|unlink' src",
    "rg -l 'renameSync' src test | sort",
    "rg -n -C 2 \"fs.rm\\(\" src/server",
    "rg -c 'unlinkSync' --type ts",
    "rg --files | rg 'unlink|rename'",
    "rg -n 'mv ' Makefile scripts/*.sh",
    "rg -n 'File::Delete|file.delete' lib",
    "git grep -n 'rm -rf'",
    "git grep -n unlinkSync -- src test",
    "git grep -l 'shutil.rmtree' | head",
    "cd web && grep -rn 'rm -rf' .",
    "cd ../other && grep -n unlink src/a.ts",
    "ls -la && grep -n 'rm -f' Makefile",
    "ls src | grep -v rm",
    "find . -name '*unlink*' -not -path './node_modules/*'",
    "find src -type f -name '*.ts' | grep rm",
    "awk '/rm -rf/ {print FNR \": \" $0}' scripts/clean.sh",
    // Reading files about it, and parts of them
    "cat scripts/rm.sh",
    "cat docs/rm.md | head -40",
    "sed -n '/unlink/,/^}/p' src/files.ts",
    "sed -n '10,60p' src/unlink.ts",
    "sed -n 1,40p src/unlink.ts; sed -n 80,120p src/unlink.ts",
    "head -50 test/rmdir.test.js",
    "tail -n +20 src/rm.rs",
    "wc -l src/rm.rs src/mv.rs",
    "ls -la src/rm",
    "cat package.json | grep -n rimraf",
    "cat package.json | jq '.scripts.clean' | grep 'rm -rf'",
    "diff src/rm.ts src/rm.old.ts",
    "echo '== rm ==' && cat src/rm.ts",
    "echo \"checking unlink\"; npm test",
    "test -f src/rm.ts && echo yes",
    "[ -f scripts/rm.sh ] && cat scripts/rm.sh",
    "stat src/rm.rs",
    "file src/rm.rs",
    "which rm",
    "command -v trash-put",
    // The history of files with such a name, and of such words
    "git log --oneline -- src/rm.ts",
    "git log --oneline -10 -S 'rm -rf'",
    "git log -p --follow -- src/unlink.rs | head -200",
    "git log --all --oneline --grep='unlink'",
    "git --no-pager log --oneline -5 -- src/mv.ts",
    "git diff HEAD~1 -- src/rm.ts",
    "git diff --stat -- src/rm.ts src/mv.ts",
    "git diff main -- src/rm.ts | head -80",
    "git show HEAD:src/rm.ts | sed -n 1,80p",
    "git show --stat HEAD -- src/rm.ts",
    "git status --short src/rm",
    "git blame -L 10,40 src/rm.ts",
    "git ls-files | grep rm",
    "git add src/rm.ts test/rm.test.ts",
    "git add -A src/rm && git status --short",
    "git add src/unlink.ts && git diff --cached --stat",
    // Messages about it
    "git commit -m 'Use fs.rm instead of rimraf'",
    "git commit -m \"Do not run rm -rf on an empty variable\"",
    "git commit -q -m 'Replace unlink() with a safe rename()'",
    "git add -A && git commit -m 'Drop the rm -rf step from the build'",
    "git add src/rm.ts && git commit -m 'Keep mv across disks' && git log -1 --oneline",
    "git commit -m 'Add git clean to the docs' -m 'It says what git rm does as well.'",
    "git commit -am 'Fix the unlink of a socket that isn'\\''t there'",
    "git commit --amend -m 'Move files with mv -n'",
    "git commit -m 'fix: rm temp files' | tail -3",
    "gh pr create --title 'Ask before rm -rf' --body 'The app asks before it runs rm or mv.'",
    "gh pr create --draft --base main --title \"Handle unlink errors\" --body \"unlink can fail.\"",
    "gh issue create --title 'rm asks twice' --body 'Run rm -rf dist with full access.'",
    "gh issue comment 12 --body 'It was git clean -fdx.'",
    "gh pr list --search 'rename'",
    // Tests, formatting and rules for such files
    "cargo test rm::tests",
    "cargo test -p app unlink -- --nocapture",
    "cargo test --lib mv 2>&1 | tail -20",
    "cargo clippy --all-targets -- -D warnings",
    "cargo fmt --check",
    "node --test test/rm.test.js",
    "node --test --test-name-pattern 'rm -rf' test/run.test.js",
    "node --test test/unlink.test.js 2>&1 | grep -E '^(not ok|# )' | head",
    "node --check src/rm.js",
    "npx prettier --check src/rm.ts",
    "npx prettier --write src/rm.ts test/rm.test.ts",
    "npx eslint src/rm.ts --fix",
    "npx tsc --noEmit",
    "npx tsc --noEmit | grep rm.ts",
    "npx vitest run test/rm.test.ts",
    "npx vitest run -t 'unlink removes a file'",
    "npx jest src/rm.test.js -t 'rm -rf'",
    "npx playwright test rm.spec.ts",
    "pnpm exec eslint src/rm.ts",
    "npm test -- test/rm.test.js",
    "npm run lint -- src/rm.ts",
    "npm run test:unit -- rm",
    "yarn test rm.test.ts",
    "pytest tests/test_rm.py -q",
    "pytest -k 'unlink or rmtree'",
    "python3 -m pytest tests/test_unlink.py::test_rm",
    "go test ./internal/rm/...",
    "gofmt -l internal/rm",
    "rustfmt --check src/rm.rs",
    "ruff check src/rm.py",
    // New files that have it in their text
    "cat > scripts/clean.sh <<'EOF'\n#!/bin/sh\nset -e\nrm -rf dist\nEOF",
    "cat > src/files.ts <<'EOF'\nimport { rm } from 'node:fs/promises';\nawait rm('x', { force: true });\nEOF",
    "cat <<'EOF' > docs/clean.md\nRun `rm -rf dist` and then `npm ci`.\nEOF",
    "cat >> docs/clean.md <<EOF\nUse git clean -fd for the rest.\nEOF",
    "tee docs/mv.md <<'EOF'\nmv a b\nEOF",
    "mkdir -p tools && cat > tools/build.py <<\"PY\"\nimport shutil\nshutil.rmtree('build')\nPY",
    "cat > src/a.rs <<'EOF'\nstd::fs::remove_file(path)?;\nEOF\ncat > src/b.rs <<'EOF'\nstd::fs::rename(a, b)?;\nEOF\nls src",
    "cat > scripts/clean.sh <<'EOF'\nrm -rf dist\nEOF\nchmod +x scripts/clean.sh",
    // Other work of a day
    "pwd && ls -la",
    "ls -la dist && du -sh dist",
    "tree -L 2",
    "wc -l src/*.ts | sort -n | tail -5",
    "cat src/a.ts | grep -n import",
    "sort -u list.txt",
    "touch src/new.ts",
    "chmod +x scripts/run.sh",
    "node index.js",
    "node scripts/build.mjs --watch=false",
    "npm run dev",
    "npm run format",
    "npm view react version",
    "npm outdated",
    "npm ls --depth=0",
    "npx tsx scripts/seed.ts",
    "pnpm install --frozen-lockfile",
    "yarn install",
    "yarn build",
    "bun install",
    "bun run build",
    "pip install -r requirements.txt",
    "python3 manage.py migrate",
    "python3 -m http.server 8000",
    "cargo build --release",
    "cargo run -- --help",
    "cargo add serde --features derive",
    "cargo check 2>&1 | grep -E '^(error|warning)' | head -40",
    "go build ./...",
    "go mod tidy",
    "make -j4",
    "cmake --build build",
    "docker build -t app .",
    "docker ps -a",
    "docker compose up -d",
    "docker logs app --tail 50",
    "curl -sI http://localhost:3000",
    "lsof -i :3000",
    "ps aux | grep node",
    "git fetch origin",
    "git pull --rebase",
    "git checkout -b feature/x",
    "git switch main",
    "git merge --no-ff feature/x",
    "git rebase main",
    "git cherry-pick abc1234",
    "git reset --soft HEAD~1",
    "git tag v1.0.0",
    "git push -u origin feature/x",
    "git log --oneline -5 && git status -sb",
    "gh run list --limit 5",
    "gh pr checks 5",
    // The text of a commit or a request, and a setting for one test
    "git commit -m \"$(cat <<'EOF'\nDrop rm -rf\n\nThe build used `rm` (and mv) before.\nEOF\n)\"",
    "git add -A && git commit -q -m \"$(cat <<'EOF'\nReplace unlink()\n\nIt isn't safe to rm a link.\nEOF\n)\" && git push",
    "gh pr create --title 'Drop rm -rf' --body \"$(cat <<'EOF'\n## Why\n\n- `rm -rf \"$X\"` is risky\nEOF\n)\"",
    "git commit -m 'Drop rm -rf' && git push -u origin HEAD && gh pr create --fill",
    "RUST_BACKTRACE=1 cargo test rm",
    "RUST_LOG=debug,x=trace RUST_BACKTRACE=full cargo test rm -- --nocapture",
    "CI=1 npx vitest run -t 'rm a room'",
    "NODE_ENV=test FORCE_COLOR=0 node --test test/rm.test.js | tail -5",
    "NO_COLOR=1 npm test -- -t rm",
    // Programs whose folder or whole name is a value
    "$HOME/.cargo/bin/cargo build",
    "\"$DIR/bin/run.sh\" --all",
    "$(npm bin)/eslint src",
    "${CC:-cc} -o x x.c && \"$CC\" --version",
    "for f in src/*.ts; do \"$TOOL\" $f$X; done",
    "args+=(--x \"$a/$b\" $c$d); LINE=$a$b; run \"${args[@]}\"",
    "echo $((A+B)); if [[ $a$b == x ]]; then echo $a$b; fi",
    "node - <<'EOF'\nconsole.log(\n${a}${b}\n)\nEOF",
    "cat > src/a.sh <<'EOF'\n$A$B --x\nEOF",
    "# don't run ${A}${B}\nls",
    "sleep 2 && curl -s localhost:3000/health",
    "export NODE_ENV=test && npm test",
    "NODE_ENV=test npm test",
    "openssl version",
    "date +%Y-%m-%d",
    "for i in 1 2 3; do echo $i; done",
    "while ! curl -s localhost:3000; do sleep 1; done",
];

/// The first lines of the messages in the history of this repository.
const SUBJECTS: &str = include_str!("subjects.txt");

/// Why somebody has to answer, for the list of forms that ask.
fn form(command: &str) -> &'static str {
    let has = |parts: &[&str]| parts.iter().any(|part| command.contains(part));
    let runs = ["npm ", "npx ", "node ", "python3 check", "kill ", "curl "];
    if has(&["-e \"", "-c \"", "<<'EOF'\nimport"]) {
        "a program text"
    } else if command[1..].starts_with('=') {
        "a variable of one letter"
    } else if has(&["$(", "<<"]) {
        "a substitution or a here-document"
    } else if has(&["for "]) {
        "a loop"
    } else if has(&["git mv", "git rm"]) {
        "git mv and git rm"
    } else if has(&["| ", "||", "-exec", "rsync"]) {
        "a pipeline, ||, find -exec or rsync"
    } else if has(&runs) || has(&["sed "]) {
        "beside a program of the project or another one"
    } else {
        "anything else"
    }
}

/// The share is a promise to the user, who gave full access to be asked
/// rarely. Change the limit only together with the rule.
#[test]
fn most_usual_deletions_are_no_question() {
    assert!(DELETING.len() >= 150);
    let files = Files::new();
    let mut forms = std::collections::BTreeMap::<_, Vec<_>>::new();
    for command in DELETING {
        if files.asks(command).is_some() {
            forms.entry(form(command)).or_default().push(command);
        }
    }
    let asked: usize = forms.values().map(Vec::len).sum();
    let share = asked * 100 / DELETING.len();
    let shown = format!("{asked} of {} ask, {share} %: {forms:#?}", DELETING.len());
    println!("{shown}");
    assert!(!forms.contains_key("anything else"), "{shown}");
    assert!(share <= 15, "{shown}");
}

#[test]
fn a_message_about_a_deletion_is_no_question() {
    let files = Files::new();
    let mut about = 0;
    for subject in SUBJECTS.lines() {
        // One about a deletion is as good as each other one.
        for message in [subject.to_owned(), format!("{subject} (rm -rf)")] {
            let single = message.replace('\'', "'\\''");
            let mut commands = vec![format!("git commit -m '{single}'")];
            if !message.contains(['$', '`', '\\', '"']) {
                commands.push(format!("git add -A && git commit -m \"{message}\""));
            }
            for command in commands {
                about += usize::from(mentions_removal(&command));
                assert_eq!(files.asks(&command), None, "{command}");
            }
        }
    }
    assert!(about > 1000, "{about}");
}

/// The sources of this repository stand for the files that agents write.
#[test]
fn a_file_written_in_the_text_itself_is_seldom_a_question() {
    fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let kind = path.extension().and_then(|kind| kind.to_str());
            if path.is_dir() {
                sources(&path, found);
            } else if matches!(kind, Some("js" | "mjs" | "css" | "html" | "rs" | "py")) {
                found.push(path);
            }
        }
    }
    let host = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repository = host.parent().and_then(Path::parent).unwrap();
    let mut found = Vec::new();
    for folder in [
        "crates/quorum-native/src",
        "public",
        "src",
        "scripts",
        "test",
    ] {
        let folder = repository.join(folder);
        if folder.is_dir() {
            sources(&folder, &mut found);
        }
    }
    let files = Files::new();
    // The name of the file if somebody has to answer
    let asks = |path: &PathBuf| {
        let name = path.strip_prefix(repository).unwrap().display();
        let text = fs::read_to_string(path).unwrap();
        let end = if text.ends_with('\n') { "" } else { "\n" };
        let command = format!("cat > '{name}' <<'EOF'\n{text}{end}EOF");
        files.asks(&command).map(|_| name.to_string())
    };
    let asked: Vec<String> = std::thread::scope(|scope| {
        let parts = found.chunks(found.len() / 6 + 1);
        let parts = parts.map(|part| scope.spawn(|| part.iter().filter_map(asks).collect()));
        let parts: Vec<_> = parts.collect();
        let parts = parts.into_iter().map(|part| part.join().unwrap());
        parts.collect::<Vec<Vec<String>>>().concat()
    });
    let about = |path: &&PathBuf| {
        let text = fs::read_to_string(path).unwrap();
        ["fs::remove_", "fs::rename", "rmSync", "unlink"]
            .iter()
            .any(|word| text.contains(word))
    };
    let about = found.iter().filter(about).count();
    let shown = format!("{} of {} ask: {asked:#?}", asked.len(), found.len());
    println!("{shown}");
    assert!(about > 100, "{about}");
    assert!(asked.len() * 50 <= found.len(), "{shown}");
}
