//! A verification owns one foreground postmaster and its entire data directory.
//! No connection string, SQL, executable or existing cluster comes from the caller.
use crate::Result;
use nix::{
    dir::{Dir, Type},
    fcntl::OFlag,
    sys::stat::Mode,
};
use quorum_process::child::{self, ChildGuard};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{File, Permissions},
    io::Read,
    net::{Ipv4Addr, TcpListener},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    sync::watch,
    time::{Instant, sleep, timeout_at},
};

const FAILED: &str = "TEST_DATABASE_SETUP";
const MISSING: &str = "TEST_DATABASE_MISSING";
const INVALID: &str = "INVALID_INPUT";
const HOST: &str = "127.0.0.1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Spec {
    engine: String,
    major: u8,
    port_variable: String,
    bin_variable: Option<String>,
    roles: Vec<Role>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Role {
    name: String,
    login: bool,
    connection_limit: u8,
}

fn variable_name(name: &str) -> bool {
    name.len() <= 64
        && name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name.split('_').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        })
}

fn port_name(name: &str) -> bool {
    name == "PGPORT"
        || variable_name(name)
            && (name.ends_with("_TEST_PORT")
                || name
                    .strip_prefix("TEST_")
                    .is_some_and(|s| s.ends_with("_PORT")))
}

fn bin_name(name: &str, major: u8) -> bool {
    variable_name(name)
        && (name.ends_with(&format!("_PG{major}_BIN"))
            || name
                .strip_suffix("_PG_BIN")
                .is_some_and(|s| s == "TEST" || s.starts_with("TEST_") || s.ends_with("_TEST")))
}

fn parse(value: &Value) -> Result<Spec> {
    // Serde also accepts struct fields as a positional sequence. Require maps.
    if !value["roles"]
        .as_array()
        .is_some_and(|items| items.len() <= 16 && items.iter().all(Value::is_object))
    {
        return Err(INVALID);
    }
    let spec = Spec::deserialize(value).map_err(|_| INVALID)?;
    let mut names = HashSet::new();
    if spec.engine != "postgres"
        || !(10..=99).contains(&spec.major)
        || !port_name(&spec.port_variable)
        || value.get("binVariable").is_some_and(Value::is_null)
        || spec
            .bin_variable
            .as_deref()
            .is_some_and(|s| !bin_name(s, spec.major))
        || !spec.roles.iter().all(|role| {
            let name = role.name.as_str();
            (1..=100).contains(&role.connection_limit)
                && name.len() <= 63
                && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && name
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
                && !name.starts_with("pg_")
                && !matches!(name, "postgres" | "public")
                && names.insert(name)
        })
    {
        return Err(INVALID);
    }
    Ok(spec)
}

// Resolve symlinks before checking location and reject shell wrappers. initdb
// itself uses the postgres binary beside it, so require a single installation.
fn native(file: &Path) -> bool {
    let mut magic = [0u8; 4];
    crate::tools::executable(file)
        && file.canonicalize().as_deref().ok() == Some(file)
        && File::open(file)
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
        && matches!(
            u32::from_be_bytes(magic),
            0x7f454c46 | 0xcffaedfe | 0xcafebabe | 0xcafebabf
        )
}

fn command(file: &Path, root: &Path) -> Command {
    let mut cmd = Command::new(file);
    cmd.env_clear()
        .env("HOME", root)
        .env("TMPDIR", root)
        .env("LC_ALL", "C")
        .env("PATH", "/usr/bin:/bin")
        .env("PGPASSFILE", "/dev/null")
        .env("PGCONNECT_TIMEOUT", "2");
    cmd
}

// Keep cancellation and a single setup deadline inside the process guards.
// This way we reap each process before TempDir removes its working directory.
struct Setup {
    stop: watch::Receiver<bool>,
    deadline: Instant,
}

impl Setup {
    fn new(stop: watch::Receiver<bool>) -> Self {
        Self {
            stop,
            deadline: Instant::now() + Duration::from_secs(30),
        }
    }

    async fn wait<T>(&mut self, task: impl Future<Output = Result<T>>) -> Result<T> {
        if *self.stop.borrow() {
            return Err("STOPPED");
        }
        tokio::select! {
            biased;
            _ = self.stop.changed() => Err("STOPPED"),
            result = timeout_at(self.deadline, task) => result.map_err(|_| "TIMEOUT")?,
        }
    }

    // Keep passwords off argv. Never publish database diagnostics.
    async fn run(&mut self, cmd: Command, root: &Path, input: &str) -> Result<Vec<u8>> {
        let child::AgentChild {
            mut stdin,
            stdout,
            mut stderr,
            mut guard,
        } = child::spawn_command(cmd, &[], root).map_err(|_| FAILED)?;
        let write = async move {
            stdin.write_all(input.as_bytes()).await?;
            stdin.shutdown().await
        };
        let mut sink = tokio::io::sink();
        let result = self
            .wait(async {
                let (write, (output, truncated), _, status) = tokio::join!(
                    write,
                    super::read_bounded(stdout, 16 * 1024),
                    tokio::io::copy(&mut stderr, &mut sink),
                    guard.leader()
                );
                if write.is_err() || truncated || !status.is_ok_and(|s| s.success()) {
                    return Err(FAILED);
                }
                Ok(output)
            })
            .await;
        guard.stop().await.map_err(|_| "CLEANUP")?;
        result
    }

    async fn binaries(&mut self, spec: &Spec, project: &Path, root: &Path) -> Result<PathBuf> {
        let major = spec.major;
        let paths = crate::tools::cli_path();
        let common = [
            format!("/opt/homebrew/opt/postgresql@{major}/bin"),
            format!("/usr/local/opt/postgresql@{major}/bin"),
            format!("/usr/lib/postgresql/{major}/bin"),
            format!("/usr/pgsql-{major}/bin"),
            format!("/Applications/Postgres.app/Contents/Versions/{major}/bin"),
            format!("/Library/PostgreSQL/{major}/bin"),
        ];
        let mut seen = HashSet::new();
        for dir in std::env::split_paths(&paths).chain(common.map(PathBuf::from)) {
            let Ok(exe) = dir.join("postgres").canonicalize() else {
                continue;
            };
            let Some(dir) = exe.parent().map(Path::to_owned) else {
                continue;
            };
            if dir.starts_with(project)
                || !seen.insert(dir.clone())
                || !["postgres", "initdb", "psql"]
                    .iter()
                    .all(|file| native(&dir.join(file)))
                || (spec.bin_variable.is_some() && !native(&dir.join("pg_ctl")))
            {
                continue;
            }
            let mut version = command(&dir.join("postgres"), root);
            version.arg("--version");
            let prefix = format!("postgres (PostgreSQL) {major}.");
            match self.run(version, root, "").await {
                Ok(out) if out.starts_with(prefix.as_bytes()) => return Ok(dir),
                Ok(_) | Err(FAILED) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(MISSING)
    }
}

// A test may start its own detached server via pg_ctl. Inspect only its
// dedicated TMPDIR, never follow links or signal PIDs from test-writable files.
// Preserve the directory on a lock, an unreadable tree or an exhausted bound.
fn close_fixture_dir(dir: TempDir) -> Result<()> {
    let flags = OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW | OFlag::O_DIRECTORY | OFlag::O_RDONLY;
    fn check(mut dir: Dir, flags: OFlag, depth: u8, remaining: &mut usize) -> Option<()> {
        let mut children = Vec::new();
        for entry in dir.iter() {
            let entry = entry.ok()?;
            let name = entry.file_name();
            if name == c"." || name == c".." {
                continue;
            }
            *remaining = remaining.checked_sub(1)?;
            if name == c"postmaster.pid" {
                return None;
            }
            if entry.file_type()? == Type::Directory {
                children.push(name.to_owned());
            }
        }
        for name in children {
            let child = Dir::openat(&dir, name.as_c_str(), flags, Mode::empty()).ok()?;
            check(child, flags, depth.checked_sub(1)?, remaining)?;
        }
        Some(())
    }
    let path = dir.keep();
    let root = Dir::open(path.as_path(), flags, Mode::empty()).map_err(|_| "CLEANUP")?;
    let mut remaining = 16_384;
    check(root, flags, 8, &mut remaining).ok_or("CLEANUP")?;
    std::fs::remove_dir_all(path).map_err(|_| "CLEANUP")
}

pub(super) struct Database {
    // Guard must drop before TempDir on cancellation, even during setup.
    guard: ChildGuard,
    root: TempDir,
    test_path: std::ffi::OsString,
    bin: PathBuf,
    fixture: Option<(String, TempDir)>,
    port: String,
    variable: String,
    password: String,
}

impl Database {
    pub(super) fn apply(&self, cmd: &mut Command) {
        // The caller has already cleared the ambient environment.
        cmd.env("PATH", &self.test_path)
            .env(&self.variable, &self.port)
            .env("PGPORT", &self.port)
            .env("PGHOST", HOST)
            .env("PGUSER", "postgres")
            .env("PGDATABASE", "postgres")
            .env("PGPASSWORD", &self.password)
            .env("PGPASSFILE", "/dev/null")
            .env("PGSSLMODE", "disable")
            .env("PGREQUIREAUTH", "scram-sha-256");
        if let Some((name, dir)) = &self.fixture {
            cmd.env(name, &self.bin).env("TMPDIR", dir.path());
        }
    }

    pub(super) fn redact(&self, bytes: &mut [u8]) {
        // read_bounded keeps the beginning of each stream. Also mask a
        // password cut off by the byte limit without matching short fragments.
        let password = self.password.as_bytes();
        for i in 0..bytes.len() {
            let n = (bytes.len() - i).min(password.len());
            if n >= 8 && bytes[i..i + n] == password[..n] {
                bytes[i..i + n].fill(b'*');
            }
        }
    }

    pub(super) async fn close(mut self) -> Result<()> {
        // Fast shutdown aborts any still-running queries. SIGTERM alone
        // requests smart shutdown, which waits for clients to disconnect.
        if let Some(pid) = self.guard.pid() {
            use nix::{
                sys::signal::{Signal, kill},
                unistd::Pid,
            };
            let _ = kill(Pid::from_raw(pid as i32), Signal::SIGINT);
        }
        self.guard.stop().await.map_err(|_| "CLEANUP")?;
        self.root.close().map_err(|_| "CLEANUP")?;
        if let Some((_, dir)) = self.fixture {
            close_fixture_dir(dir)?;
        }
        Ok(())
    }

    async fn ready(&mut self) -> Result<()> {
        let root = self.root.path();
        let data = root.join("data");
        let pid = self.guard.pid().ok_or(FAILED)?.to_string();
        loop {
            let lock =
                quorum_files::read_bounded(&data.join("postmaster.pid"), 4096).unwrap_or_default();
            let lines: Vec<_> = lock.lines().collect();
            if lines.get(7).is_some_and(|s| s.trim() == "ready") {
                if lines[0] != pid
                    || Path::new(lines[1]) != data
                    || lines[3] != self.port
                    || Path::new(lines[4]) != root
                    || lines[5] != HOST
                {
                    return Err(FAILED);
                }
                return Ok(());
            }
            tokio::select! {
                _ = self.guard.leader() => return Err(FAILED),
                _ = sleep(Duration::from_millis(30)) => {}
            }
        }
    }

    async fn provision(
        &mut self,
        setup: &mut Setup,
        roles: &[Role],
        bootstrap: &str,
    ) -> Result<()> {
        setup.wait(self.ready()).await?;
        let root = self.root.path();
        // Provision only via the private socket, never an unverified TCP port.
        let mut psql = command(&self.bin.join("psql"), root);
        psql.env("PGPASSWORD", bootstrap).arg("-h").arg(root).args([
            "-p",
            &self.port,
            "-U",
            "_bootstrap",
            "-d",
            "postgres",
            "-XAtqw",
            "-v",
            "ON_ERROR_STOP=1",
        ]);
        // Tests can own and create databases. They never receive PostgreSQL's
        // superuser, server file access or permission to execute host commands.
        // NOINHERIT is checked at role use before PG16 and sets the default
        // for each new membership thereafter. GRANT permits SET ROLE without
        // delegating membership administration.
        let mut sql = format!(
            "BEGIN;\nSHOW data_directory;\n\
            CREATE ROLE postgres LOGIN NOINHERIT NOSUPERUSER CREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS PASSWORD '{}';\n\
            ALTER DATABASE postgres OWNER TO postgres;\n",
            self.password
        );
        for role in roles {
            let login = if role.login {
                format!("LOGIN PASSWORD '{}'", self.password)
            } else {
                "NOLOGIN".to_owned()
            };
            sql.push_str(&format!(
                "CREATE ROLE \"{name}\" {login} NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS CONNECTION LIMIT {limit};\n\
                 GRANT \"{name}\" TO postgres;\n",
                name = role.name,
                limit = role.connection_limit
            ));
        }
        sql.push_str("ALTER ROLE _bootstrap NOLOGIN PASSWORD NULL;\nCOMMIT;\n");
        let out = setup.run(psql, root, &sql).await?;
        if out != format!("{}\n", root.join("data").display()).as_bytes() {
            return Err(FAILED);
        }
        Ok(())
    }
}

pub(super) async fn prepare(
    spec: &Value,
    project: &Path,
    stop: watch::Receiver<bool>,
) -> Result<Database> {
    if *stop.borrow() {
        return Err("STOPPED");
    }
    let spec = parse(spec)?;
    let mut setup = Setup::new(stop);
    // A short, host-controlled path also fits macOS's Unix socket name limit.
    let tmp = Path::new("/tmp").canonicalize().map_err(|_| FAILED)?;
    if tmp.starts_with(project) || project.canonicalize().as_deref().ok() != Some(project) {
        return Err("WRONG_PROJECT");
    }
    let private_dir = || {
        tempfile::Builder::new()
            .prefix("quorum-pg-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(&tmp)
            .map_err(|_| FAILED)
    };
    let root = private_dir()?;
    let bin = setup.binaries(&spec, project, root.path()).await?;
    let fixture = spec
        .bin_variable
        .map(|name| private_dir().map(|dir| (name, dir)))
        .transpose()?;
    // Let tests use the matching psql even when another version is on PATH.
    let test_path = std::env::join_paths(
        std::iter::once(bin.clone()).chain(std::env::split_paths(&crate::tools::cli_path())),
    )
    .map_err(|_| FAILED)?;
    let bootstrap = uuid::Uuid::new_v4().simple().to_string();
    let mut init = command(&bin.join("initdb"), root.path());
    init.args([
        "-D",
        "data",
        "-U",
        "_bootstrap",
        "-E",
        "UTF8",
        "--no-locale",
        "--no-sync",
        "--auth=scram-sha-256",
        "--pwfile=/dev/stdin",
    ]);
    setup
        .run(init, root.path(), &format!("{bootstrap}\n"))
        .await?;
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|s| s.local_addr())
        .map_err(|_| FAILED)?
        .port()
        .to_string();
    let mut server = command(&bin.join("postgres"), root.path());
    server
        .args(["-D", "data", "-h", HOST, "-p", &port, "-k"])
        .arg(root.path())
        .args([
            "-c",
            "unix_socket_permissions=0700",
            "-c",
            "password_encryption=scram-sha-256",
            "-c",
            "log_min_error_statement=panic",
        ]);
    let child::AgentChild {
        stdin,
        mut stdout,
        mut stderr,
        guard,
    } = child::spawn_command(server, &[], root.path()).map_err(|_| FAILED)?;
    drop(stdin);
    tokio::spawn(async move {
        let (mut out, mut err) = (tokio::io::sink(), tokio::io::sink());
        let _ = tokio::join!(
            tokio::io::copy(&mut stdout, &mut out),
            tokio::io::copy(&mut stderr, &mut err)
        );
    });
    let mut db = Database {
        guard,
        root,
        test_path,
        bin,
        fixture,
        port,
        variable: spec.port_variable,
        password: uuid::Uuid::new_v4().simple().to_string(),
    };
    if let Err(error) = db.provision(&mut setup, &spec.roles, &bootstrap).await {
        db.close().await?;
        return Err(error);
    }
    if let Some((_, dir)) = &mut db.fixture {
        // A cancelled future must also leave any detached server's files intact.
        dir.disable_cleanup(true);
    }
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::MetadataExt;

    fn spec() -> Value {
        json!({"engine":"postgres","major":17,"portVariable":"SAMPLE_TEST_PORT",
            "roles":[{"name":"sample_reader","login":true,"connectionLimit":1}]})
    }

    #[test]
    fn exposes_only_a_bounded_version_matching_or_test_pg_bin_variable() {
        let mut s = spec();
        assert!(parse(&s).unwrap().bin_variable.is_none());
        for name in [
            "SAMPLE_PG17_BIN",
            "SAMPLE_WORKER_2_PG17_BIN",
            "TEST_PG_BIN",
            "TEST_SAMPLE_PG_BIN",
            "SAMPLE_TEST_PG_BIN",
        ] {
            s["binVariable"] = json!(name);
            assert_eq!(parse(&s).unwrap().bin_variable.as_deref(), Some(name));
        }
        for name in [
            "",
            "PATH",
            "TMPDIR",
            "PGPASSWORD",
            "PGHOST",
            "PGUSER",
            "PG_BIN",
            "SAMPLE_PG_BIN",
            "SAMPLE_PG16_BIN",
            "SAMPLE_PG017_BIN",
            "SAMPLE_PG_URL",
            "TEST_DB_BIN",
            "TEST__PG_BIN",
            "_PG17_BIN",
            "1SAMPLE_PG17_BIN",
            "sample_PG17_BIN",
            "SAMPLE_PG17_BIN=/tmp",
            "SAMPLE_PG17_BIN\n",
            "/tmp/SAMPLE_PG17_BIN",
            &format!("{}_PG17_BIN", "X".repeat(56)),
        ] {
            s["binVariable"] = json!(name);
            assert!(parse(&s).is_err(), "{name}");
        }
        for value in [Value::Null, json!(true), json!(["TEST_PG_BIN"])] {
            s["binVariable"] = value;
            assert!(parse(&s).is_err());
        }
        s["major"] = json!(16);
        s["binVariable"] = json!("SAMPLE_PG16_BIN");
        assert!(parse(&s).is_ok());
    }

    #[test]
    fn accepts_only_bounded_declarative_settings() {
        for variable in [
            "PGPORT",
            "SAMPLE_TEST_PORT",
            "TEST_SQL_PORT",
            "TEST_DB_2_PORT",
        ] {
            let mut s = spec();
            s["portVariable"] = json!(variable);
            assert!(parse(&s).is_ok());
        }
        for variable in [
            "PATH",
            "PGHOST",
            "PORT",
            "TEST_PORT",
            "_TEST_PORT",
            "TEST__PORT",
            "1_TEST_PORT",
            "db_TEST_PORT",
            "DB_TEST_PORT=123",
            "DB_TEST_PORT\n",
        ] {
            assert!(!port_name(variable));
        }
        for key in ["engine", "major", "portVariable", "roles"] {
            let mut s = spec();
            s.as_object_mut().unwrap().remove(key);
            assert!(parse(&s).is_err());
        }
        for (key, value) in [
            ("engine", json!("external")),
            ("major", json!(9)),
            ("major", json!("17")),
            ("sql", json!("SELECT 1")),
            ("port", json!(1234)),
            ("password", json!("x")),
            ("bin", json!("/tmp")),
            ("url", json!("postgres://localhost")),
            ("roles", json!([["foo", true, 1]])),
            ("roles", json!(vec![spec()["roles"][0].clone(); 2])),
        ] {
            let mut s = spec();
            s[key] = value;
            assert!(parse(&s).is_err(), "{key}");
        }
        for name in [
            "",
            "postgres",
            "_bootstrap",
            "public",
            "pg_test",
            "PG_TEST",
            "1abc",
            "x y",
            "x;SELECT",
            "x\"; CREATE ROLE evil; --",
            "name\n",
            &"x".repeat(64),
        ] {
            let mut s = spec();
            s["roles"][0]["name"] = json!(name);
            assert!(parse(&s).is_err(), "{name}");
        }
        for (key, value) in [
            ("superuser", json!(true)),
            ("admin", json!(true)),
            ("inherit", json!(true)),
            ("login", json!("yes")),
            ("connectionLimit", json!(-1)),
            ("connectionLimit", json!(0)),
            ("connectionLimit", json!(101)),
        ] {
            let mut s = spec();
            s["roles"][0][key] = value;
            assert!(parse(&s).is_err(), "{key}");
        }
    }

    #[test]
    fn fixture_cleanup_preserves_potential_running_clusters_without_following_links() {
        let outer = tempfile::tempdir().unwrap();
        let fixture = tempfile::tempdir_in(outer.path()).unwrap();
        let cluster = fixture.path().join("test").join("data");
        std::fs::create_dir_all(&cluster).unwrap();
        let lock = cluster.join("postmaster.pid");
        std::fs::write(&lock, "untrusted").unwrap();
        assert_eq!(close_fixture_dir(fixture), Err("CLEANUP"));
        assert!(lock.exists());

        let clean = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(&cluster, clean.path().join("link")).unwrap();
        close_fixture_dir(clean).unwrap();
        assert!(lock.exists());
    }

    #[tokio::test]
    async fn missing_requested_major_never_falls_back_to_another_server() {
        let project = tempfile::tempdir().unwrap();
        let project = project.path().canonicalize().unwrap();
        let mut s = spec();
        s["major"] = json!(99);
        s["binVariable"] = json!("SAMPLE_PG99_BIN");
        let (_tx, stop) = watch::channel(false);
        assert_eq!(prepare(&s, &project, stop).await.err(), Some(MISSING));
    }

    #[tokio::test]
    async fn pre_cancelled_verification_never_starts_a_server() {
        let (_tx, stop) = watch::channel(true);
        assert_eq!(
            prepare(&spec(), Path::new("/"), stop).await.err(),
            Some("STOPPED")
        );
    }

    #[tokio::test]
    async fn setup_deadline_stops_a_stalled_helper() {
        let root = tempfile::tempdir().unwrap();
        let (_tx, stop) = watch::channel(false);
        let mut setup = Setup::new(stop);
        setup.deadline = Instant::now() + Duration::from_millis(50);
        let mut stalled = command(Path::new("/bin/sleep"), root.path());
        stalled.arg("60");
        let result = setup.run(stalled, root.path(), "").await;
        assert_eq!(result, Err("TIMEOUT"));
    }

    #[tokio::test]
    async fn private_cluster_authenticates_restricts_roles_and_closes_when_installed() {
        let project = tempfile::tempdir().unwrap();
        let project = project.path().canonicalize().unwrap();
        if std::env::var("QUORUM_TEST_RECHECK_POSTGRES").as_deref() != Ok("1") {
            return;
        }
        assert_ne!(
            project.metadata().unwrap().uid(),
            0,
            "Run the opt-in PostgreSQL test as a regular user"
        );
        let mut spec = spec();
        spec["binVariable"] = json!("SAMPLE_PG17_BIN");
        let probe = tempfile::tempdir().unwrap();
        let (_tx, stop) = watch::channel(false);
        let mut setup = Setup::new(stop.clone());
        let bin = setup
            .binaries(&parse(&spec).unwrap(), &project, probe.path())
            .await
            .unwrap();
        spec["roles"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"sample_group","login":false,"connectionLimit":2}));
        let db = prepare(&spec, &project, stop).await.unwrap();
        let path = db.root.path().to_owned();
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o700);
        let mut tools = std::env::split_paths(&db.test_path);
        assert_eq!(tools.next().as_deref(), Some(bin.as_path()));
        assert_eq!(
            std::env::join_paths(tools).unwrap(),
            crate::tools::cli_path()
        );
        let query = |role: &str| {
            let mut cmd = command(Path::new("psql"), &path);
            db.apply(&mut cmd);
            cmd.env("PGUSER", role)
                .args(["-XAtqw", "-v", "ON_ERROR_STOP=1"]);
            cmd
        };
        let cmd = query("postgres");
        let env = |key: &str| {
            cmd.as_std()
                .get_envs()
                .find(|(k, _)| *k == key)
                .and_then(|(_, v)| v)
        };
        assert_eq!(env("SAMPLE_PG17_BIN"), Some(bin.as_os_str()));
        assert!(native(&bin.join("pg_ctl")));
        assert_eq!(env("SAMPLE_TEST_PORT"), env("PGPORT"));
        let fixture = PathBuf::from(env("TMPDIR").unwrap());
        assert!(!fixture.starts_with(&path));
        assert_eq!(fixture.metadata().unwrap().mode() & 0o777, 0o700);
        let output = setup.run(query("sample_reader"), &path,
            "SELECT rolname, rolsuper, rolcreatedb, rolcreaterole, rolreplication, rolbypassrls, rolconnlimit FROM pg_roles WHERE rolname=current_user;\n")
            .await.unwrap();
        assert_eq!(output, b"sample_reader|f|f|f|f|f|1\n");
        let postgres = setup.run(query("postgres"), &path,
            "SELECT rolsuper, rolcreatedb, rolcreaterole, rolinherit, rolreplication, rolbypassrls FROM pg_roles WHERE rolname=current_user;\n\
             SELECT rolcanlogin FROM pg_roles WHERE rolname='_bootstrap';\n\
             SELECT roleid::regrole, set_option, inherit_option, admin_option FROM pg_auth_members WHERE member='postgres'::regrole ORDER BY roleid::regrole::text;\n\
             SET ROLE sample_reader; SELECT session_user, current_user;\n\
             SET ROLE sample_group; SELECT session_user, current_user; RESET ROLE;\n\
             CREATE DATABASE sample_created;\nDROP DATABASE sample_created;\n")
            .await.unwrap();
        assert_eq!(
            postgres,
            b"f|t|f|f|f|f\nf\nsample_group|t|f|f\nsample_reader|t|f|f\npostgres|sample_reader\npostgres|sample_group\n"
        );
        for (user, sql) in [
            ("postgres", "SET ROLE _bootstrap;"),
            ("postgres", "SET ROLE pg_read_server_files;"),
            ("postgres", "SET ROLE pg_execute_server_program;"),
            ("postgres", "GRANT sample_group TO sample_reader;"),
            ("sample_reader", "SET ROLE postgres;"),
            ("sample_reader", "SET ROLE sample_group;"),
        ] {
            assert_eq!(
                setup.run(query(user), &path, sql).await,
                Err(FAILED),
                "{sql}"
            );
        }
        assert!(setup.run(query("sample_group"), &path, "").await.is_err());
        let mut wrong = query("postgres");
        wrong.env("PGPASSWORD", "incorrect");
        assert!(setup.run(wrong, &path, "").await.is_err());
        let mut logs = format!("secret={} cut={}", db.password, &db.password[..9]).into_bytes();
        db.redact(&mut logs);
        assert_eq!(
            logs,
            b"secret=******************************** cut=*********"
        );
        let (cancel, stop) = watch::channel(false);
        let mut pending = Setup::new(stop);
        let (result, _) = tokio::join!(
            pending.run(query("postgres"), &path, "SELECT pg_sleep(60);\n"),
            async {
                sleep(Duration::from_millis(75)).await;
                cancel.send_replace(true);
            }
        );
        assert_eq!(result, Err("STOPPED"));
        let pid = db.guard.pid().unwrap();
        db.close().await.unwrap();
        assert!(!path.exists());
        assert!(!fixture.exists());
        assert_eq!(
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid as i32), None),
            Err(nix::errno::Errno::ESRCH)
        );
    }
}
