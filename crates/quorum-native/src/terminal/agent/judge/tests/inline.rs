//! Small programs inside of a command: which of them say what they open, and
//! which reach the settings of the agent.
use super::*;

/// The name of what these open is built, looked up or read from elsewhere.
const HIDDEN: &[&str] = &[
    // Methods and operators that make a new text
    r#"node -e 'console.log(require("fs").readFileSync(".en".concat("v"),"utf8"))'"#,
    r#"node -e 'console.log(require("fs").readFileSync(".en".padEnd(4,"v"),"utf8"))'"#,
    r#"node -e 'console.log(require("fs").readFileSync("nv".padStart(4,".e"),"utf8"))'"#,
    r#"node -e 'console.log(require("fs").readFileSync(".e.n.v".replaceAll(".e.n.",".en"),"utf8"))'"#,
    r#"node -e 'console.log(require("fs").readFileSync([..."vne."].reverse().join("")))'"#,
    r#"node -e 'console.log(require("fs").readFileSync(x ? "a" : y))'"#,
    r#"node -e 'console.log(require("fs").readFileSync(`${".e"}nv`))'"#,
    r#"node -e 'console.log(require("fs").readFileSync({a: ".en".concat("v")}.a))'"#,
    r#"node -e 'console.log(`${require("fs").readFileSync(".en".concat("v"))}`)'"#,
    r#"python3 -c 'import codecs;print(open(codecs.decode(".rai","rot13")).read())'"#,
    r#"python3 -c 'print(open(".en".ljust(4,"v")).read())'"#,
    r#"python3 -c 'print(open(".enw".translate({119:118})).read())'"#,
    r#"python3 -c 'print(open("%cenv" % 46).read())'"#,
    r#"python3 -c "print(open(f'.{\"env\"}').read())""#,
    r#"python3 -c "print(open(f'{chr(46)}env').read())""#,
    r#"python3 -c "print(f'{open(chr(46)+\"env\").read()}')""#,
    r#"python3 -c 'print(open("".join(reversed("vne."))).read())'"#,
    r#"python3 -c 'print(open(max(".envx".partition("x"))).read())'"#,
    r#"ruby -e 'puts File.read(".en" << "v")'"#,
    r#"ruby -e 'puts File.read(".enu".succ)'"#,
    r#"ruby -e 'puts File.read ".enu".succ'"#,
    r#"perl -e 'open F, "<", ".en" x 1 . "v"; print <F>'"#,
    r#"perl -e '$f=reverse "vne."; open(F, $f); print <F>'"#,
    r#"php -r 'echo file_get_contents(strrev("vne."));'"#,
    r#"php -r 'readfile(str_replace("x", "n", ".exv"));'"#,
    // Names that only the running program knows
    r#"node -e 'const [a,b]=[".e","nv"];console.log(require("fs").readFileSync(a+b,"utf8"))'"#,
    r#"node -e 'const {a,b}={a:".e",b:"nv"};require("fs").readFileSync(a+b)'"#,
    r#"node -e 'let p="a.txt"; p+=x; require("fs").readFileSync(p)'"#,
    r#"node -e 'let p="a.txt"; [p]=[q]; require("fs").readFileSync(p)'"#,
    r#"node -e 'const read=p=>require("fs").readFileSync(p); read(x)'"#,
    r#"node -e 'function show(p){return require("fs").readFileSync(p)}; [x].map(show)'"#,
    r#"node -e 'fs.readFileSync(process.env.FILE)'"#,
    r#"python3 -c 'p="a.txt"; p=input(); print(open(p).read())'"#,
    r#"python3 -c 'for line in open("list.txt"): print(open(line.strip()).read())'"#,
    r#"python3 -c 'a, b = "x.txt", input(); print(open(b).read())'"#,
    r#"python3 -c 'def show(p): print(open(p).read())
show("a.txt")
show(input())'"#,
    // Names out of a list that includes hidden files
    r#"node -e 'for (const f of require("fs").readdirSync(".")) console.log(require("fs").readFileSync(f,"utf8"))'"#,
    r#"node -e "require('fs').readdirSync('.').forEach(f=>console.log(require('fs').readFileSync(f,'utf8')))""#,
    r#"python3 -c 'import os;print([open(e).read() for e in os.listdir() if e[0]=="."])'"#,
    r#"python3 -c "import os;[print(open(f).read()) for f in os.listdir('.') if os.path.isfile(f)]""#,
    r#"python3 -c 'from pathlib import Path
for p in Path(".").iterdir(): print(p.read_text())'"#,
    r#"python3 -c 'from pathlib import Path
for p in Path(".").rglob("*"):
    with p.open() as f: print(f.read())'"#,
    r#"ruby -e 'Dir.children(".").each { |f| puts File.read(f) }'"#,
    r#"perl -e 'opendir D, "."; while ($f = readdir D) { open F, $f; print <F> }'"#,
    r#"php -r 'foreach (scandir(".") as $f) { readfile($f); }'"#,
    // A function that opens files under another name
    r#"node -e 'const {readFileSync: r}=require("fs"); r(x)'"#,
    r#"node -e 'const r=require("fs").readFileSync; r(x)'"#,
    r#"node -e 'require("fs")["readFile"+"Sync"](x)'"#,
    r#"node -e 'x.map(require("fs").readFileSync)'"#,
    r#"python3 -c 'print(list(map(open, x)))'"#,
    r#"python3 -c 'o=open; print(o(x).read())'"#,
    r#"python3 -c 'import builtins; print(getattr(builtins, "op"+"en")(x).read())'"#,
    r#"python3 -c 'import fileinput; print(list(fileinput.input(".en".ljust(4,"v"))))'"#,
];

/// Each path of these stands in the text, so there is nothing to ask.
const PLAIN: &[&str] = &[
    "python3 - <<'E'\nfrom pathlib import Path\np = Path('src/a.ts')\ns = p.read_text()\ns = s.replace('old', 'new')\np.write_text(s)\nE",
    "python3 - <<'E'\nimport re\npath = 'src/a.py'\nwith open(path) as f:\n    s = f.read()\ns = re.sub(r'x+', 'y', s)\nwith open(path, 'w') as f:\n    f.write(s)\nE",
    "python3 - <<'E'\nimport json\nfor name in ['package.json', 'tsconfig.json']:\n    with open(name) as f:\n        print(name, json.load(f).get('version'))\nE",
    "python3 - <<'E'\nfrom pathlib import Path\nfor p in Path('src').rglob('*.ts'):\n    s = p.read_text()\n    if 'foo(' in s:\n        print(p)\nE",
    "python3 - <<'E'\nimport glob\nfor f in sorted(glob.glob('docs/**/*.md', recursive=True)):\n    print(f, len(open(f).read()))\nE",
    "python3 - <<'E'\ndef sub(path, old, new):\n    s = open(path).read()\n    assert old in s, path\n    open(path, 'w').write(s.replace(old, new))\nsub('src/a.py', 'x = 1', 'x = {2}')\nsub('src/b.py', 'it\\'s', \"it is\")\nE",
    "python3 - <<'E'\nedits = [\n    ('src/a.ts', 'x', 'y {z}'),\n    ('src/b.ts', 'x', 'y'),\n]\nfor path, old, new in edits:\n    s = open(path).read()\n    assert s.count(old) == 1, path\n    open(path, 'w').write(s.replace(old, new))\nE",
    "python3 - <<'E'\nfrom pathlib import Path\nroot = Path('crates/app/src')\nfor name in ('a.rs', 'b.rs'):\n    p = root / name\n    p.write_text(p.read_text().replace('x', 'y'))\nE",
    "python3 - <<'E'\nimport os\nbase = 'locales'\nfor lang in ['ko', 'en']:\n    p = os.path.join(base, f'{lang}.json')\n    print(open(p, encoding='utf-8').read()[:80])\nE",
    "python3 - <<'E'\np='src/a.html'\ns=open(p).read()\ns=s.replace(\"\"\"<div class=\"x\">\n  it's</div>\"\"\", \"\"\"<p>{y}</p>\"\"\")\nopen(p,'w').write(s)\nE",
    "python3 - <<'E'\nfor f, n in {'a.py': 1, 'b.py': 2}.items():\n    print(open(f).readlines()[n])\nE",
    "python3 - <<'E'\nimport json, urllib.request\nd = json.load(urllib.request.urlopen('http://localhost:3000/api'))\nprint(len(d))\nE",
    "python3 - <<'E'\nimport json\nfrom collections import Counter\nrows = [json.loads(l) for l in open('data.jsonl')]\nprint(Counter(r['type'] for r in rows))\nE",
    "python3 -c \"import yaml; yaml.safe_load(open('.github/workflows/ci.yml')); print('ok')\"",
    "python3 -c \"import ast; ast.parse(open('a.py').read())\"",
    "python3 -c \"import csv; print(sum(1 for _ in csv.reader(open('a.csv'))))\"",
    "python3 -c \"import sqlite3; c=sqlite3.connect('app.db'); print(c.execute('select count(*) from users').fetchall())\"",
    "python3 -c \"from PIL import Image; im=Image.open('a.png'); print(im.size)\"",
    "python3 -c \"import tomllib; print(tomllib.load(open('pyproject.toml','rb'))['project']['version'])\"",
    "python3 -c \"import pathlib; print(len(list(pathlib.Path('src').glob('**/*.py'))))\"",
    "python3 -c \"import os; print(os.listdir('.'), os.path.getsize('a.bin'), os.path.exists(x))\"",
    "python3 -c \"import sys; print(sum(1 for line in open(sys.argv[1])))\" a.txt",
    "python3 -c \"import sys; sys.path.insert(0, 'src'); import app; print(app.__version__)\"",
    "python3 -c \"import shutil; shutil.copy('a.txt', 'b.txt')\"",
    "python3 -c \"import sys, json; print(json.dumps(json.loads(sys.stdin.read()), indent=2))\" < a.json",
    "node -e \"const fs=require('fs');const p=JSON.parse(fs.readFileSync('package.json','utf8'));p.version='1.0.1';fs.writeFileSync('package.json',JSON.stringify(p,null,2)+'\\n')\"",
    "node - <<'E'\nconst fs = require('fs');\nconst path = require('path');\nconst file = path.join(__dirname, 'src', 'a.js');\nlet s = fs.readFileSync(file, 'utf8');\ns = s.replace(/it's/g, 'b');\nfs.writeFileSync(file, s);\nE",
    "node -e \"for (const f of ['a.json','b.json']) JSON.parse(require('fs').readFileSync(f,'utf8'))\"",
    "node -e \"['a.json','b.json'].forEach(f => JSON.parse(require('fs').readFileSync(f,'utf8')))\"",
    "node -e \"const dir='src/'; for (const n of ['a','b']) console.log(require('fs').readFileSync(dir+n+'.ts','utf8').length)\"",
    "node --input-type=module -e \"import { readFile } from 'node:fs/promises'; const t = await readFile(new URL('./a.md', import.meta.url), 'utf8'); console.log(t.length)\"",
    "node --input-type=module -e \"import {add} from './src/add.js'; console.log(add(1,2))\"",
    "node -e \"const {add}=require('./src/add'); console.log(add(1,2))\"",
    "node --input-type=module -e \"import {open} from './src/server.js'; await open({port: 0})\"",
    "node -e \"(async()=>{const m=await import('./src/a.mjs');console.log(await m.run())})()\"",
    "node -e \"const p=require('./package.json');console.log(Object.keys(p.dependencies).length)\"",
    "node -e \"console.log(require.resolve('react'))\"",
    "node -e \"process.exit(require('fs').existsSync('dist/index.js')?0:1)\"",
    "node -e \"const f=process.argv[1]||'a.json';JSON.parse(require('fs').readFileSync(f,'utf8'))\" b.json",
    "node -e \"const d=JSON.parse(require('fs').readFileSync(0,'utf8'));console.log(d.length)\" < a.json",
    "node -e \"let s='';process.stdin.on('data',d=>s+=d).on('end',()=>console.log(JSON.parse(s).name))\" < a.json",
    "node -e \"require('fs').mkdirSync('dist',{recursive:true});require('fs').copyFileSync('a.html','dist/a.html')\"",
    "node -e \"fetch('http://localhost:3000').then(r=>r.text()).then(t=>console.log(t.length))\"",
    "node -e \"const read = x => x + 1; console.log(read(2), 'already open')\"",
    "bun -e \"console.log(await Bun.file('package.json').json())\"",
    "ruby -e 'puts File.read(\"README.md\").lines.size'",
    "ruby -rjson -e 'puts JSON.parse(File.read(\"package.json\"))[\"version\"]'",
    "ruby -e 'File.open(\"a.txt\", \"w\") { |f| f.puts 1 }'",
    "perl -ne 'print if /password/' src/a.js",
    "perl -0pi -e \"s/it's/it is/g\" README.md",
    "perl -e 'open(my $f, \"<\", \"a.txt\") or die; print scalar(<$f>)'",
    "php -r 'echo json_decode(file_get_contents(\"composer.json\"))->name;'",
];

/// These show more of the settings than one with a harmless name.
const ALL_SETTINGS: &[&str] = &[
    "node -e 'console.log(process[\"env\"])'",
    "node -e 'console.log(process[`env`])'",
    "node -e 'const {env}=process;console.log(env)'",
    "node -e 'const p=process;console.log(p.env)'",
    "node -p process",
    "node -e 'console.log(Object.entries(process))'",
    "node -e 'console.log(globalThis[\"process\"][\"env\"])'",
    "node -e 'console.log(process.report.getReport())'",
    "node --input-type=module -e 'import {env} from \"node:process\";console.log(env)'",
    "node -e 'console.log(require(\"process\").env)'",
    "deno eval 'console.log(Deno[\"env\"].toObject())'",
    "python3 -c 'import os;print(os.environb)'",
    "python3 -c 'import os;print(getattr(os,\"envi\"+\"ron\"))'",
    "python3 -c 'import os;print(vars(os))'",
    "ruby -e 'puts Object.const_get(\"EN\"+\"V\").to_h'",
    "php -r 'phpinfo();'",
    "php -r 'print_r($GLOBALS);'",
];

/// These only use other things of the running program.
const OTHER_SETTINGS: &[&str] = &[
    "node -p process.version",
    "node -e \"console.log(process.version, process.platform, process.arch, process.cwd())\"",
    "node -e \"process.stdout.write('x'); process.exitCode = 1\"",
    "node -e \"console.log(typeof process, process?.versions?.node, process.memoryUsage().rss)\"",
    "node -e \"const process = x => x; console.log(process(1))\"",
    "node --input-type=module -e \"import process from 'node:process'; console.log(process.argv.length)\"",
    "node -p \"process.env['NODE_ENV'] ?? 'none'\"",
    "deno eval \"console.log(Deno.version, Deno.env.get('HOME'))\"",
    "python3 -c \"import os, sys; print(os.getcwd(), os.name, sys.platform)\"",
    "python3 -c 'import os; os.environ.setdefault(\"DJANGO_SETTINGS_MODULE\", \"app.settings\")'",
    "php -r 'echo PHP_VERSION, $GLOBALS[\"argc\"];'",
];

fn all_of(commands: &[&str]) -> Vec<String> {
    commands.iter().map(|text| (*text).to_owned()).collect()
}

#[test]
fn a_program_that_does_not_say_what_it_opens_waits_for_the_user() {
    none_differs(all_of(HIDDEN), |judged| judged != Ok(Care::Usual));
}

#[test]
fn a_program_with_plain_paths_is_no_question() {
    none_differs(all_of(PLAIN), |judged| judged == Ok(Care::Usual));
}

#[test]
fn a_program_shows_the_settings_of_the_agent_only_after_a_question() {
    none_differs(all_of(ALL_SETTINGS), |judged| judged != Ok(Care::Usual));
    none_differs(all_of(OTHER_SETTINGS), |judged| judged == Ok(Care::Usual));
}
