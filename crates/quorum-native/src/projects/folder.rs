//! Is a registered project folder usable right now? The answer is asked
//! again whenever it matters, so a returned disk needs no restart.
use std::{
    fs::Metadata,
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Problem {
    Moved,
    Permission,
    Changed,
    Store,
    Version,
    InUse,
}

impl Problem {
    /// The records of a project could not be opened.
    pub fn records(code: &str) -> Self {
        match code {
            "STORE_VERSION" => Self::Version,
            "IN_USE" => Self::InUse,
            _ => Self::Store,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Moved => "moved",
            Self::Permission => "permission",
            Self::Changed => "changed",
            Self::Store => "store",
            Self::Version => "version",
            Self::InUse => "in_use",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Moved => {
                "프로젝트 폴더를 찾을 수 없습니다. 이름을 바꾸었거나 외장 디스크가 연결되지 않았는지 확인하세요."
            }
            Self::Permission => {
                "프로젝트 폴더를 열 권한이 없습니다. 이 Mac에서 폴더 접근을 허용하세요."
            }
            Self::Changed => "등록한 위치의 폴더가 달라졌습니다. 프로젝트 위치를 다시 지정하세요.",
            Self::Store => "대화 기록을 읽지 못했습니다. 기록 파일은 그대로 두었습니다.",
            Self::Version => {
                "더 새로운 버전에서 저장한 기록입니다. 앱을 업데이트한 뒤 다시 여세요."
            }
            Self::InUse => {
                "다른 창이나 프로그램이 이 프로젝트를 사용하고 있습니다. 닫은 뒤 다시 여세요."
            }
        }
    }

    /// What helps: a folder can be pointed to again, records can be reopened.
    pub fn actions(self) -> &'static [&'static str] {
        match self {
            Self::Moved | Self::Permission | Self::Changed => &["relocate", "remove"],
            Self::Store | Self::Version | Self::InUse => &["reopen", "remove"],
        }
    }
}

/// Looks at the entry itself and never lists the folder, because that could
/// open a system permission dialog.
pub(crate) fn check(root: &Path) -> std::result::Result<(), Problem> {
    let denied = |e: std::io::Error| match e.kind() {
        ErrorKind::PermissionDenied => Problem::Permission,
        _ => Problem::Moved,
    };
    let meta = root.symlink_metadata().map_err(denied)?;
    if !meta.is_dir() || root.canonicalize().map_err(denied)? != root {
        return Err(Problem::Changed);
    }
    use nix::unistd::{AccessFlags, access};
    access(root, AccessFlags::R_OK | AccessFlags::X_OK).map_err(|_| Problem::Permission)
}

/// For a request that needs the folder.
pub(crate) fn require(root: &Path) -> crate::Result<()> {
    check(root).map_err(|problem| match problem {
        Problem::Permission => "PROJECT_ACCESS",
        _ => "PROJECT_FOLDER",
    })
}

fn mark(meta: &Metadata) -> Option<String> {
    let born = meta.created().ok()?.duration_since(UNIX_EPOCH).ok()?;
    meta.is_dir()
        .then(|| format!("{}-{}", meta.ino(), born.as_nanos()))
}

/// Recognizes a folder after a rename or a move on its disk. A copy, a new
/// clone or a folder on another disk gets a different mark.
pub(crate) fn identity(root: &Path) -> Option<String> {
    mark(&root.symlink_metadata().ok()?)
}

/// Somebody threw it away.
pub(crate) fn discarded(path: &Path) -> bool {
    path.components()
        .any(|part| part.as_os_str() == ".Trash" || part.as_os_str() == ".Trashes")
}

/// Where the folder with this mark is now, if it is still on the same disk.
#[cfg(target_os = "macos")]
pub(crate) fn whereabouts(root: &Path, saved: &str) -> Option<PathBuf> {
    use nix::fcntl::{FcntlArg, fcntl};
    use std::os::unix::fs::OpenOptionsExt;
    let (number, _) = saved.split_once('-')?;
    let disk = root
        .ancestors()
        .skip(1)
        .find_map(|p| p.symlink_metadata().ok())?
        .dev();
    let folder = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_EVTONLY)
        .open(format!("/.vol/{disk}/{number}"))
        .ok()?;
    let mut path = PathBuf::new();
    fcntl(&folder, FcntlArg::F_GETPATH(&mut path)).ok()?;
    (!discarded(&path) && identity(&path).as_deref() == Some(saved)).then_some(path)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn whereabouts(_: &Path, _: &str) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn a_folder_that_cannot_be_used_says_why() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("parent/project");
        assert_eq!(check(&root), Err(Problem::Moved));
        fs::create_dir_all(&root).unwrap();
        assert_eq!(check(&root), Ok(()));
        let allow = |path: &Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        allow(&root, 0o000);
        assert_eq!(check(&root), Err(Problem::Permission));
        allow(&root, 0o700);
        allow(root.parent().unwrap(), 0o000);
        assert_eq!(check(&root), Err(Problem::Permission));
        allow(root.parent().unwrap(), 0o700);
        fs::rename(&root, base.join("elsewhere")).unwrap();
        symlink(base.join("elsewhere"), &root).unwrap();
        assert_eq!(check(&root), Err(Problem::Changed));
        fs::remove_file(&root).unwrap();
        fs::write(&root, "a file").unwrap();
        assert_eq!(check(&root), Err(Problem::Changed));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_renamed_folder_is_found_again_but_a_copy_or_a_discarded_one_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (old, new) = (base.join("old"), base.join("other/new"));
        fs::create_dir_all(base.join("other")).unwrap();
        fs::create_dir(&old).unwrap();
        let mark = identity(&old).unwrap();
        fs::rename(&old, &new).unwrap();
        assert_eq!(whereabouts(&old, &mark), Some(new.clone()));
        assert_eq!(identity(&new), Some(mark.clone()));
        fs::create_dir(base.join(".Trash")).unwrap();
        fs::rename(&new, base.join(".Trash/new")).unwrap();
        assert_eq!(whereabouts(&old, &mark), None);
        fs::remove_dir(base.join(".Trash/new")).unwrap();
        fs::create_dir(&new).unwrap();
        assert_ne!(identity(&new), Some(mark.clone()));
        assert_eq!(whereabouts(&old, &mark), None);
        assert_eq!(whereabouts(&old, "nonsense"), None);
    }
}
