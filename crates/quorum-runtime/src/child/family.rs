//! Everything that the CLI of a turn starts.
//!
//! Ending the process group of the CLI does not reach all of it. Claude gives
//! each command a group of its own, and a server can open its own session. As
//! soon as the shell in between has ended nothing links such a program to the
//! CLI any more, so a turn records its programs while it runs.

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use nix::errno::Errno;
use nix::sys::signal::{Signal, kill, killpg};
use nix::unistd::{Pid, getpgrp};
use tokio::process::Command;
use tokio::sync::Notify;
use tokio::time::{Instant, sleep, timeout};

use super::{TERM_GRACE, reaper};

/// Names the turn in the environment of everything that it starts. A program
/// that lost its parent before anybody looked is still recognised by it.
pub const MARK: &str = "QUORUM_AGENT_TURN";

const LOOK_EVERY: Duration = Duration::from_secs(2);
/// The shell of a command can be gone after a moment. While it runs it shows
/// where its programs come from.
const LOOK_SOON: Duration = Duration::from_millis(150);
const SOON: u32 = 4;
const POLL: Duration = Duration::from_millis(100);
const PS_LIMIT: Duration = Duration::from_secs(10);
/// Servers of the CLI itself end shortly after it.
const LAST_MOMENT: Duration = Duration::from_secs(1);
/// A new process shows the environment of its shell until it becomes the
/// program that was asked for.
const SETTLED: Duration = Duration::from_secs(5);

const UTF8: &str = if cfg!(target_os = "macos") {
    "UTF-8"
} else {
    "C.UTF-8"
};

/// The ID alone may belong to another process later.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Identity {
    pid: i32,
    started: String,
}

#[derive(Debug, PartialEq)]
struct Row {
    id: Identity,
    parent: i32,
    group: i32,
    age: Duration,
}

/// All processes of one moment by their ID.
struct Table(HashMap<i32, Row>);

pub struct Family {
    // The process of the CLI until the first look has recorded it.
    cli: Option<i32>,
    own_group: i32,
    // Only a whole turn has one. A single program owns what it starts itself.
    mark: Option<String>,
    // The folder of the turn. It is set when the turn is over, because only
    // then programs of unknown origin count as well.
    folder: Option<PathBuf>,
    since: Instant,
    // The value says whether only the user may end the process: it is an
    // application with windows, or it may not come from this turn.
    members: HashMap<Identity, bool>,
    // Processes that did not name the turn, and applications that did.
    asked: HashSet<Identity>,
    foreign: HashSet<Identity>,
    // As of the last look. The helper process ends them if the host is killed.
    groups: HashSet<i32>,
}

/// A program that outlived its turn, with everything it has started.
pub struct Program {
    pub pid: i32,
    pub name: String,
    pub command: String,
    pub age: Duration,
    tree: Family,
}

impl Family {
    /// `turn` is the value of [`MARK`] in the environment of the CLI.
    pub fn of(cli: Option<u32>, turn: &str) -> Self {
        let mut family = Self::tree(HashMap::new());
        family.cli = cli.and_then(|pid| i32::try_from(pid).ok());
        family.own_group = family.cli.unwrap_or_default();
        family.mark = Some(format!("{MARK}={turn}"));
        family
    }

    fn tree(members: HashMap<Identity, bool>) -> Self {
        Self {
            cli: None,
            own_group: 0,
            mark: None,
            folder: None,
            since: Instant::now(),
            members,
            asked: HashSet::new(),
            foreign: HashSet::new(),
            groups: HashSet::new(),
        }
    }

    /// Keep the record up to date for as long as the turn runs. `tool` tells
    /// that the CLI has just announced a tool.
    pub async fn watch(&mut self, tool: &Notify) -> Infallible {
        let mut soon = 0;
        loop {
            self.look().await;
            let pause = if soon > 0 { LOOK_SOON } else { LOOK_EVERY };
            tokio::select! {
                _ = tool.notified() => soon = SOON,
                _ = sleep(pause) => soon = soon.saturating_sub(1),
            }
        }
    }

    /// The last look before the CLI ends and takes the links with it.
    pub async fn note(&mut self) {
        self.look().await;
    }

    /// End what a turn that was broken off left running. An application may
    /// hold work of the user, and a program in `folder` may be the user's own.
    /// Both go on and are returned.
    pub async fn end(mut self, folder: &Path) -> Vec<Program> {
        self.terminate(false).await;
        self.remaining(folder).await
    }

    /// What goes on after a finished turn that worked in `folder`.
    pub async fn remaining(mut self, folder: &Path) -> Vec<Program> {
        self.folder = folder.canonicalize().ok();
        let deadline = Instant::now() + LAST_MOMENT;
        while self.look().await.is_some() && !self.members.is_empty() && Instant::now() < deadline {
            sleep(POLL).await;
        }
        self.programs().await
    }

    async fn look(&mut self) -> Option<Table> {
        let table = Table::read().await?;
        self.members.retain(|id, _| table.has(id));
        if let Some(cli) = self.cli.take().and_then(|pid| table.0.get(&pid)) {
            self.members.insert(cli.id.clone(), false);
        }
        loop {
            let mut found = self.linked(&table);
            if found.is_empty() {
                found = self.marked(&table).await;
            }
            let found = if found.is_empty() {
                self.unnamed(&table).await
            } else {
                with_kind(found).await
            };
            if found.is_empty() {
                break;
            }
            self.members.extend(found);
        }
        self.track_groups(&table);
        Some(table)
    }

    /// Started by a member, or in a group that a member belongs to.
    fn linked(&self, table: &Table) -> Vec<Identity> {
        let mut groups = HashSet::new();
        if self.mark.is_some() {
            // A group lives on after the command that it was made for.
            groups = self.current_groups(table);
            groups.extend(&self.groups);
        }
        table
            .0
            .values()
            .filter(|row| !self.owns(row))
            .filter(|row| self.parent(table, row).is_some() || groups.contains(&row.group))
            .map(|row| row.id.clone())
            .collect()
    }

    fn parent<'t>(&self, table: &'t Table, row: &Row) -> Option<&'t Row> {
        table.0.get(&row.parent).filter(|parent| self.owns(parent))
    }

    fn owns(&self, row: &Row) -> bool {
        self.members.contains_key(&row.id)
    }

    fn current_groups(&self, table: &Table) -> HashSet<i32> {
        let mut groups: HashSet<_> = table
            .0
            .values()
            .filter(|row| self.owns(row) && !self.in_application(table, &row.id))
            .map(|row| row.group)
            .collect();
        groups.remove(&getpgrp().as_raw());
        groups
    }

    /// Programs that lost their parent, recognised by a process below them
    /// that names this turn. macOS hides the environment of its own programs,
    /// such as a shell. Whatever comes from something older than the turn is
    /// somebody else's and is not asked.
    async fn marked(&mut self, table: &Table) -> Vec<Identity> {
        let Some(mark) = &self.mark else {
            return Vec::new();
        };
        let turn = self.since.elapsed() + Duration::from_secs(1);
        let asked: Vec<_> = table
            .0
            .values()
            .filter(|row| !self.owns(row) && !self.asked.contains(&row.id))
            .map(|row| (row, table.top(row)))
            .filter(|(_, top)| top.age <= turn && !self.foreign.contains(&top.id))
            .collect();
        let pids = asked.iter().map(|(row, _)| row.id.pid);
        let said = about(&["eww"], "command=", pids).await;
        let mut found = HashSet::new();
        for (row, top) in asked {
            if said
                .get(&row.id.pid)
                .is_some_and(|text| text.contains(mark))
            {
                found.insert(top.id.clone());
            } else if row.age >= SETTLED {
                self.asked.insert(row.id.clone());
            }
        }
        // `open` can pass the environment on to an application that it starts.
        // That one belongs to the user.
        let (applications, programs) = with_kind(found.into_iter().collect())
            .await
            .into_iter()
            .partition::<Vec<_>, _>(|(_, application)| *application);
        self.foreign
            .extend(applications.into_iter().map(|(id, _)| id));
        programs.into_iter().map(|(id, _)| id).collect()
    }

    /// Programs without a parent that do not show their environment, such as
    /// those of macOS itself. Only time and folder tell that this turn may
    /// have started them, so like an application they are not ended without a
    /// question.
    async fn unnamed(&self, table: &Table) -> Vec<(Identity, bool)> {
        let Some(folder) = self.folder.as_ref().filter(|_| cfg!(target_os = "macos")) else {
            return Vec::new();
        };
        let turn = self.since.elapsed() + Duration::from_secs(1);
        let lost = table
            .0
            .values()
            .filter(|row| row.parent == 1 && row.age <= turn)
            .filter(|row| !self.owns(row) && !self.foreign.contains(&row.id));
        let mut ids: HashMap<_, _> = lost.map(|row| (row.id.pid, &row.id)).collect();
        let places = folders(ids.keys().copied()).await;
        ids.retain(|pid, _| places.get(pid).is_some_and(|at| at.starts_with(folder)));
        let all = about(&["eww"], "command=", ids.keys().copied()).await;
        let command = about(&["-ww"], "command=", ids.keys().copied()).await;
        ids.into_iter()
            .filter(|(pid, _)| all.contains_key(pid) && all.get(pid) == command.get(pid))
            .map(|(_, id)| (id.clone(), true))
            .collect()
    }

    fn in_application(&self, table: &Table, id: &Identity) -> bool {
        self.line(table, id)
            .any(|row| self.members.get(&row.id) == Some(&true))
    }

    /// The process itself and the members it comes from.
    fn line<'t>(&'t self, table: &'t Table, id: &Identity) -> impl Iterator<Item = &'t Row> {
        std::iter::successors(table.0.get(&id.pid), |row| self.parent(table, row))
            .take(table.0.len())
    }

    fn track_groups(&mut self, table: &Table) {
        if self.mark.is_none() {
            return;
        }
        let mut groups = self.current_groups(table);
        groups.remove(&self.own_group);
        self.groups
            .difference(&groups)
            .for_each(|group| reaper::untrack(*group));
        groups
            .difference(&self.groups)
            .for_each(|group| reaper::track(*group));
        self.groups = groups;
    }

    async fn terminate(&mut self, applications: bool) {
        let deadline = Instant::now() + TERM_GRACE;
        let mut asked = HashSet::new();
        while let Some(table) = self.look().await {
            let left: Vec<_> = self
                .members
                .keys()
                .filter(|id| applications || !self.in_application(&table, id))
                .cloned()
                .collect();
            let force = Instant::now() >= deadline;
            for id in &left {
                // The table is only milliseconds old, so the ID still fits.
                if force {
                    let _ = kill(Pid::from_raw(id.pid), Signal::SIGKILL);
                } else if asked.insert(id.clone()) {
                    let _ = kill(Pid::from_raw(id.pid), Signal::SIGTERM);
                }
            }
            if force || left.is_empty() {
                return;
            }
            sleep(POLL).await;
        }
    }

    /// Hand the members over, one program for each tree.
    async fn programs(&mut self) -> Vec<Program> {
        let table = self.look().await;
        for group in self.groups.drain() {
            reaper::untrack(group);
        }
        let Some(table) = table else {
            return Vec::new();
        };
        let mut trees: HashMap<i32, HashMap<Identity, bool>> = HashMap::new();
        for (id, application) in &self.members {
            if let Some(top) = self.line(&table, id).last() {
                trees
                    .entry(top.id.pid)
                    .or_default()
                    .insert(id.clone(), *application);
            }
        }
        let mut names = about(&[], "comm=", trees.keys().copied()).await;
        let mut commands = about(&["-ww"], "command=", trees.keys().copied()).await;
        let mut programs: Vec<_> = trees
            .into_iter()
            .map(|(pid, members)| Program {
                pid,
                name: names.remove(&pid).map_or_else(String::new, file_name),
                command: commands.remove(&pid).unwrap_or_default(),
                age: table.0[&pid].age,
                tree: Self::tree(members),
            })
            .collect();
        programs.sort_by_key(|program| program.pid);
        programs
    }
}

impl Drop for Family {
    // Like the guard of the CLI, an abandoned turn cannot wait for anything.
    fn drop(&mut self) {
        for group in self.groups.drain() {
            let _ = killpg(Pid::from_raw(group), Signal::SIGKILL);
            reaper::untrack(group);
        }
    }
}

impl Program {
    pub fn running(&self) -> bool {
        self.tree
            .members
            .keys()
            .any(|id| kill(Pid::from_raw(id.pid), None) != Err(Errno::ESRCH))
    }

    /// Two turns that end in one folder can find the same program there.
    pub fn same(&self, other: &Self) -> bool {
        let other = &other.tree.members;
        self.tree.members.keys().any(|id| other.contains_key(id))
    }

    pub async fn end(mut self) {
        self.tree.terminate(true).await;
    }
}

impl Table {
    async fn read() -> Option<Self> {
        let text = ps(&["-A", "-o", "pid=,ppid=,pgid=,stat=,etime=,lstart="]).await?;
        let rows = text.lines().filter_map(row);
        Some(Self(rows.map(|row| (row.id.pid, row)).collect()))
    }

    fn has(&self, id: &Identity) -> bool {
        self.0.get(&id.pid).is_some_and(|row| row.id == *id)
    }

    /// The process below the first one of the system that this one comes from.
    fn top<'t>(&'t self, row: &'t Row) -> &'t Row {
        std::iter::successors(Some(row), |row| {
            self.0.get(&row.parent).filter(|parent| parent.id.pid != 1)
        })
        // A table read while processes change could contain a circle.
        .take(self.0.len())
        .last()
        .unwrap_or(row)
    }
}

fn row(line: &str) -> Option<Row> {
    let mut words = line.split_whitespace();
    let mut number = || words.next()?.parse().ok();
    let (pid, parent, group) = (number()?, number()?, number()?);
    let state = words.next()?;
    let age = seconds(words.next()?)?;
    let started = words.collect::<Vec<_>>().join(" ");
    // A process that only waits to be collected has already ended.
    (!state.starts_with('Z')).then_some(Row {
        id: Identity { pid, started },
        parent,
        group,
        age,
    })
}

/// `[[days-]hours:]minutes:seconds`
fn seconds(elapsed: &str) -> Option<Duration> {
    let (days, clock) = elapsed.split_once('-').unwrap_or(("0", elapsed));
    let clock = clock
        .split(':')
        .try_fold(0, |sum, part| Some(sum * 60 + part.parse::<u64>().ok()?))?;
    Some(Duration::from_secs(
        days.parse::<u64>().ok()? * 86_400 + clock,
    ))
}

/// The program is part of an application bundle. Interpreters such as Python
/// also come as a bundle, but inside a framework.
fn is_application(path: &str) -> bool {
    path.split_once(".app/Contents/MacOS/")
        .is_some_and(|(bundle, _)| !bundle.contains(".framework/"))
}

/// Whether each process is an application. One that nothing is known about
/// counts as such, because it is not ended without a question.
async fn with_kind(found: Vec<Identity>) -> Vec<(Identity, bool)> {
    let paths = about(&[], "comm=", found.iter().map(|id| id.pid)).await;
    found
        .into_iter()
        .map(|id| {
            let path = paths.get(&id.pid);
            let application = path.is_none_or(|path| is_application(path));
            (id, application)
        })
        .collect()
}

fn file_name(path: String) -> String {
    path.rsplit_once('/')
        .map_or(path.as_str(), |(_, name)| name)
        .to_owned()
}

/// One column of the given processes.
async fn about(
    flags: &[&str],
    column: &str,
    pids: impl Iterator<Item = i32>,
) -> HashMap<i32, String> {
    let Some(list) = joined(pids) else {
        return HashMap::new();
    };
    let columns = format!("pid=,{column}");
    let args = [flags, &["-o", &columns, "-p", &list]].concat();
    let text = ps(&args).await.unwrap_or_default();
    text.lines()
        .filter_map(|line| line.trim().split_once(' '))
        .filter_map(|(pid, value)| Some((pid.parse().ok()?, value.trim().to_owned())))
        .collect()
}

/// The working folder of each of the given processes.
async fn folders(pids: impl Iterator<Item = i32>) -> HashMap<i32, PathBuf> {
    let Some(list) = joined(pids) else {
        return HashMap::new();
    };
    // `-b` leaves out whatever could wait for a disk in the network.
    let args = [
        "-w", "-b", "-n", "-P", "-a", "-d", "cwd", "-F0pn", "-p", &list,
    ];
    let text = read("/usr/sbin/lsof", &args).await.unwrap_or_default();
    let mut found = HashMap::new();
    let mut process = None;
    for field in text.split('\0').map(|field| field.trim_start_matches('\n')) {
        if let Some(pid) = field.strip_prefix('p') {
            process = pid.parse().ok();
        } else if let (Some(pid), Some(path)) = (process, field.strip_prefix('n')) {
            found.insert(pid, path.into());
        }
    }
    found
}

fn joined(pids: impl Iterator<Item = i32>) -> Option<String> {
    let list = pids.map(|pid| pid.to_string()).collect::<Vec<_>>();
    (!list.is_empty()).then(|| list.join(","))
}

async fn ps(args: &[&str]) -> Option<String> {
    read("/bin/ps", args).await
}

async fn read(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .env_clear()
        // Paths stay readable, while the start time keeps one form.
        .env("LC_CTYPE", UTF8)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = timeout(PS_LIMIT, output).await.ok()?.ok()?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests;
