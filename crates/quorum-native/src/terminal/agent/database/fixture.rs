//! Some tests compare their credentials against a literal CI fixture. Reuse
//! only its public test identity. Never use a workflow's network destination.
use super::{HOST, INVALID, Spec, identifier};
use crate::Result;
use nix::{
    dir::Dir,
    fcntl::{OFlag, openat},
    sys::stat::Mode,
};
use std::{fs::File, io::Read, os::unix::fs::MetadataExt, path::Path};
use yaml_rust2::{Event, Yaml, YamlLoader, parser::Parser};

pub(super) struct Identity {
    pub(super) login: String,
    pub(super) password: String,
    pub(super) database: String,
}

impl Identity {
    pub(super) fn resolve(spec: &Spec, project: &Path) -> Result<Self> {
        let Some(path) = &spec.fixture_from else {
            return Ok(Self {
                login: "postgres".into(),
                password: uuid::Uuid::new_v4().simple().to_string(),
                database: "postgres".into(),
            });
        };
        let text = workflow(project, filename(path).ok_or(INVALID)?)?;
        let identity = parse(&text, spec.major).ok_or(INVALID)?;
        if spec.roles.iter().any(|r| r.name == identity.login) {
            return Err(INVALID);
        }
        Ok(identity)
    }
}

pub(super) fn filename(path: &str) -> Option<&str> {
    let file = path.strip_prefix(".github/workflows/")?;
    let stem = file
        .strip_suffix(".yml")
        .or_else(|| file.strip_suffix(".yaml"))?;
    (stem.len() <= 64
        && stem.as_bytes().first()?.is_ascii_alphanumeric()
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then_some(file)
}

fn workflow(project: &Path, file: &str) -> Result<String> {
    // Pin each directory before resolving the next component. Even a concurrent
    // change must not redirect the read to a link, device, or another tree.
    const LIMIT: u64 = 256 * 1024;
    let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK;
    let dirs = flags | OFlag::O_DIRECTORY;
    let mut dir = Dir::open(project, dirs, Mode::empty()).map_err(|_| INVALID)?;
    for name in [".github", "workflows"] {
        dir = Dir::openat(&dir, name, dirs, Mode::empty()).map_err(|_| INVALID)?;
    }
    let file = File::from(openat(&dir, file, flags, Mode::empty()).map_err(|_| INVALID)?);
    let meta = file.metadata().map_err(|_| INVALID)?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > LIMIT {
        return Err(INVALID);
    }
    let mut text = String::new();
    file.take(LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|_| INVALID)?;
    if text.len() as u64 > LIMIT {
        return Err(INVALID);
    }
    Ok(text)
}

// Check the event stream before constructing a tree: anchors and tags may
// otherwise already have been expanded and deeply nested input recursed into.
pub(crate) fn document(text: &str) -> Option<Yaml> {
    let mut parser = Parser::new_from_str(text);
    let mut depth = 0usize;
    for _ in 0..16_384 {
        match parser.next_token().ok()?.0 {
            Event::StreamEnd => {
                // The loader checks duplicate keys. Suppress parser diagnostics,
                // as the offending token can contain a fixture password.
                let mut docs = YamlLoader::load_from_str(text).ok()?;
                return if docs.len() == 1 { docs.pop() } else { None };
            }
            Event::StreamStart | Event::DocumentStart | Event::DocumentEnd => {}
            Event::SequenceStart(0, None) | Event::MappingStart(0, None) if depth < 32 => {
                depth += 1
            }
            Event::SequenceEnd | Event::MappingEnd => depth = depth.checked_sub(1)?,
            Event::Scalar(value, _, 0, None) if value != "<<" => {}
            _ => return None,
        }
    }
    None
}

fn pg_version(tag: &str, major: u8) -> bool {
    let version = match tag.split_once('-') {
        Some((version, variant))
            if !variant.is_empty()
                && variant
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) =>
        {
            version
        }
        Some(_) => return false,
        None => tag,
    };
    let (number, minor) = version
        .split_once('.')
        .map_or((version, None), |(n, m)| (n, Some(m)));
    number == major.to_string()
        && minor
            .is_none_or(|m| !m.is_empty() && m.len() <= 3 && m.bytes().all(|b| b.is_ascii_digit()))
}

fn parse(text: &str, major: u8) -> Option<Identity> {
    let doc = document(text)?;
    let mut selected = None;
    if !doc["env"]["DATABASE_URL"].is_badvalue() {
        return None;
    }
    for (_, job) in doc["jobs"].as_hash()? {
        if !job["env"]["DATABASE_URL"].is_badvalue() {
            return None;
        }
        let mut urls = job["steps"]
            .as_vec()
            .into_iter()
            .flatten()
            .map(|step| &step["env"]["DATABASE_URL"])
            .filter(|url| !url.is_badvalue());
        let Some(first) = urls.next() else { continue };
        if selected.is_some() || urls.any(|other| other != first) {
            return None;
        }
        let mut services = job["services"]
            .as_hash()?
            .iter()
            .filter_map(|(_, service)| {
                let tag = service["image"].as_str()?.strip_prefix("postgres:")?;
                Some((tag, &service["env"]))
            });
        let (tag, env) = services.next()?;
        if services.next().is_some() || !pg_version(tag, major) {
            return None;
        }
        selected = Some(from_service(env, first.as_str()?)?);
    }
    selected
}

fn from_service(env: &Yaml, url: &str) -> Option<Identity> {
    let login = env["POSTGRES_USER"].as_str()?;
    let password = env["POSTGRES_PASSWORD"].as_str()?;
    let database = env["POSTGRES_DB"].as_str()?;
    if (!identifier(login) && login != "postgres")
        || (!identifier(database) && database != "postgres")
        || matches!(database, "template0" | "template1")
        || !(8..=64).contains(&password.len())
        || !password
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    let prefix = format!("postgresql://{login}:{password}@{HOST}:");
    let (port, name) = url.strip_prefix(&prefix)?.split_once('/')?;
    if name != database
        || !port.bytes().all(|b| b.is_ascii_digit())
        || port.parse::<u16>().ok()? == 0
    {
        return None;
    }
    Some(Identity {
        login: login.into(),
        password: password.into(),
        database: database.into(),
    })
}

#[cfg(test)]
pub(super) const SAMPLE: &str = r#"jobs:
  verify:
    services:
      local_db:
        image: postgres:17
        env:
          POSTGRES_DB: sample_app
          POSTGRES_USER: sample_test
          POSTGRES_PASSWORD: ephemeral_sample
    steps:
      - name: Initialize
        env:
          DATABASE_URL: postgresql://sample_test:ephemeral_sample@127.0.0.1:5432/sample_app
        run: npm run db:init
      - name: Test
        env:
          DATABASE_URL: 'postgresql://sample_test:ephemeral_sample@127.0.0.1:5432/sample_app'
          SAMPLE_PG_URL: postgresql://sample_test:ephemeral_sample@127.0.0.1:5432/postgres
        run: npm test
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn accepts_only_consistent_local_service_literals_from_the_same_job() {
        let identity = parse(SAMPLE, 17).unwrap();
        assert_eq!(identity.database, "sample_app");
        assert_eq!(identity.login, "sample_test");
        assert!(parse(SAMPLE, 16).is_none());
        assert!(
            parse(
                &SAMPLE
                    .replace("sample_test", "postgres")
                    .replace("sample_app", "postgres"),
                17
            )
            .is_some()
        );
        for version in ["17.4", "17-alpine", "17.10-bookworm"] {
            let workflow = SAMPLE
                .replace("postgres:17", &format!("postgres:{version}"))
                .replace("sample_test", "app_owner")
                .replace("ephemeral_sample", "generated_0123");
            assert!(parse(&workflow, 17).is_some());
        }
        for (from, to) in [
            ("verify:", "verify: |"),
            ("local_db:", "local_db: |"),
            ("services:", "run: |"),
            ("postgres:17", "postgres:170"),
            ("postgres:17", "other/postgres:17"),
            ("postgres:17", "postgres:17.x"),
            ("postgres:17", "postgres:17.2.1"),
            (
                "postgres:17",
                "postgres:17\n      extra: {image: postgres:17}",
            ),
            ("    steps:", "  other_job:\n    steps:"),
            ("POSTGRES_USER: sample_test", "POSTGRES_USER: other_test"),
            ("POSTGRES_DB: sample_app", "POSTGRES_DB: different_db"),
            (
                "POSTGRES_PASSWORD: ephemeral_sample",
                "POSTGRES_PASSWORD: ephemeral_other",
            ),
            ("sample_test", "pg_test"),
            ("sample_test", "bad_test\";DROP DATABASE postgres;--"),
            ("sample_app", "template0"),
            ("sample_app", "template1"),
            ("ephemeral_sample", "short"),
            ("ephemeral_sample", "ephemeral_sample'"),
            ("ephemeral_sample", "${{ secrets.TEST_PASSWORD }}"),
            ("127.0.0.1", "example.org"),
            ("127.0.0.1", "127.0.0.1@evil.org"),
            ("5432", "0"),
            ("5432", "70000"),
            ("5432", "5432?host=example.org"),
            ("/sample_app", "/sample_app?options=unsafe"),
        ] {
            assert!(parse(&SAMPLE.replace(from, to), 17).is_none(), "{from}");
        }
        assert!(parse(&SAMPLE.replacen(":5432/", ":5433/", 1), 17).is_none());
    }

    #[test]
    fn rejects_ambiguous_or_expandable_workflow_yaml() {
        for source in [
            "a: &anchor 1",
            "a: &anchor [1, 2]\nb: *anchor",
            "a: !!str hello",
            "a: !!map {}",
            "a: {<<: {x: 1}}",
            "a: 1\na: 2",
            "x: 1\n---",
            "env: {DATABASE_URL: secret}",
        ] {
            assert!(parse(&format!("{source}\n{SAMPLE}"), 17).is_none());
        }
        let deep = format!("nested: {}0{}\n{SAMPLE}", "[".repeat(33), "]".repeat(33));
        assert!(parse(&deep, 17).is_none());
        let many = format!("sequence: [{}]\n{SAMPLE}", "1,".repeat(16_384));
        assert!(parse(&many, 17).is_none());
    }

    #[test]
    fn workflow_read_is_bounded_and_never_follows_links() {
        for path in [
            "ci.yml",
            ".github/workflows/../ci.yml",
            "/.github/workflows/ci.yml",
            ".github/workflows/.ci.yml",
            ".github/workflows/ci.env",
            ".github/workflows/a/b.yml",
            ".github/workflows/ci.yml\n",
        ] {
            assert!(filename(path).is_none(), "{path}");
        }
        let outer = tempfile::tempdir().unwrap();
        let project = outer.path().join("project");
        let source = outer.path().join("source");
        let workflows = source.join("workflows");
        fs::create_dir_all(&workflows).unwrap();
        fs::create_dir(&project).unwrap();
        fs::write(workflows.join("ci.yml"), SAMPLE).unwrap();
        symlink(&source, project.join(".github")).unwrap();
        assert!(workflow(&project, "ci.yml").is_err());
        fs::remove_file(project.join(".github")).unwrap();
        fs::create_dir(project.join(".github")).unwrap();
        symlink(&workflows, project.join(".github/workflows")).unwrap();
        assert!(workflow(&project, "ci.yml").is_err());
        fs::remove_file(project.join(".github/workflows")).unwrap();
        let target = project.join(".github/workflows");
        fs::create_dir(&target).unwrap();
        symlink(workflows.join("ci.yml"), target.join("ci.yml")).unwrap();
        assert!(workflow(&project, "ci.yml").is_err());
        fs::hard_link(workflows.join("ci.yml"), target.join("linked.yml")).unwrap();
        assert!(workflow(&project, "linked.yml").is_err());
        fs::write(target.join("large.yml"), vec![b' '; 256 * 1024 + 1]).unwrap();
        assert!(workflow(&project, "large.yml").is_err());
        fs::write(target.join("valid.yml"), SAMPLE).unwrap();
        assert_eq!(workflow(&project, "valid.yml").unwrap(), SAMPLE);
    }
}
