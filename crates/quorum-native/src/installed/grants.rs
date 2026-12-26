//! The registered projects in host.json. Every change holds the lock of the
//! private folder and replaces the file as a whole.
use super::private_config;
use crate::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Grant {
    pub root: PathBuf,
    pub edits: bool,
    /// The former folder, only while its records are being carried over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<PathBuf>,
}

fn change(dir: &Path, edit: impl FnOnce(&Path, &mut Vec<Grant>) -> Result<()>) -> Result<()> {
    use nix::fcntl::{Flock, FlockArg};
    let _lock = Flock::lock(
        std::fs::File::open(dir).map_err(|_| "HOST_DIR")?,
        FlockArg::LockExclusiveNonblock,
    )
    .map_err(|_| "BUSY")?;
    let (dir, mut config) = private_config(dir)?;
    edit(&dir, &mut config.projects)?;
    let text = serde_json::to_string(&config).map_err(|_| "HOST_CONFIG")?;
    if text.len() > 65536 {
        return Err("HOST_CONFIG");
    }
    quorum_files::write(&dir.join("host.json"), &text)
}

fn position(list: &[Grant], root: &Path) -> Result<usize> {
    list.iter()
        .position(|g| g.root == root)
        .ok_or("PROJECT_MISSING")
}

/// A project folder is a real folder apart from the app data and from every
/// other project.
fn separate<'a>(
    root: &Path,
    dir: &Path,
    mut others: impl Iterator<Item = &'a Grant>,
) -> Result<()> {
    let apart = |other: &Path| !other.starts_with(root) && !root.starts_with(other);
    if root.canonicalize().map_err(|_| "PROJECT")? != root
        || !apart(dir)
        || !others.all(|g| apart(&g.root))
    {
        return Err("PROJECT_OVERLAP");
    }
    Ok(())
}

/// Those of the folders that a relocation would accept.
pub(crate) fn accepted(dir: &Path, from: &Path, mut to: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    let (dir, config) = private_config(dir)?;
    let others = || config.projects.iter().filter(|g| g.root != from);
    to.retain(|to| separate(to, &dir, others()).is_ok());
    Ok(to)
}

pub(crate) fn add(dir: &Path, root: &Path, edits: bool) -> Result<()> {
    change(dir, |dir, list| {
        separate(root, dir, list.iter())?;
        list.push(Grant {
            root: root.to_owned(),
            edits,
            from: None,
        });
        Ok(())
    })
}

pub(crate) fn remove(dir: &Path, root: &Path) -> Result<()> {
    change(dir, |_, list| {
        list.remove(position(list, root)?);
        Ok(())
    })
}

/// First half of a relocation. The former folder stays on record until its
/// conversations are carried over, so an interrupted move ends at start-up.
pub(crate) fn begin_move(dir: &Path, from: &Path, to: &Path, edits: bool) -> Result<()> {
    change(dir, |dir, list| {
        let index = position(list, from)?;
        separate(to, dir, list.iter().filter(|g| g.root != from))?;
        list[index] = Grant {
            root: to.to_owned(),
            edits,
            from: Some(from.to_owned()),
        };
        Ok(())
    })
}

pub(crate) fn end_move(dir: &Path, to: &Path) -> Result<()> {
    change(dir, |_, list| {
        let index = position(list, to)?;
        list[index].from = None;
        Ok(())
    })
}

/// Nothing was carried over: the grant names the former folder again.
pub(crate) fn cancel_move(dir: &Path, to: &Path, edits: bool) -> Result<()> {
    change(dir, |_, list| {
        let index = position(list, to)?;
        let root = list[index].from.take().ok_or("HOST_CONFIG")?;
        list[index] = Grant {
            root,
            edits,
            from: None,
        };
        Ok(())
    })
}
