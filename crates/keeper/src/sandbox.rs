use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    pub hidden: Vec<PathBuf>,
    pub readable: Vec<PathBuf>,
    pub writable: Vec<PathBuf>,
}

pub fn visible_roots(dir: &Path, hidden: &[PathBuf]) -> Vec<PathBuf> {
    if hidden.iter().any(|path| dir.starts_with(path)) {
        return Vec::new();
    }

    if !hidden.iter().any(|path| path.starts_with(dir)) {
        return vec![dir.to_path_buf()];
    }

    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };

    entries.flatten().flat_map(|entry| visible_roots(&entry.path(), hidden)).collect()
}

pub fn granted(paths: &[PathBuf], hidden: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().flat_map(|path| if hidden.iter().any(|private| path.starts_with(private)) { vec![path.clone()] } else { visible_roots(path, hidden) }).collect()
}

#[cfg(target_os = "linux")]
pub fn exec(rules: &Rules, command: &[String]) -> Result<std::convert::Infallible> {
    use std::os::unix::process::CommandExt;

    let Some((program, args)) = command.split_first() else {
        bail!("Give the agent command after --.");
    };

    restrict(rules)?;
    let error = std::process::Command::new(program).args(args).exec();

    Err(error).with_context(|| format!("start {program}"))
}

#[cfg(target_os = "linux")]
fn restrict(rules: &Rules) -> Result<()> {
    use landlock::{ABI, Access, AccessFs, PathBeneath, PathFd, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus};

    let abi = ABI::V5;
    let mut ruleset = Ruleset::default().handle_access(AccessFs::from_all(abi))?.create()?;
    let read = visible_roots(Path::new("/"), &rules.hidden).into_iter().chain(granted(&rules.readable, &rules.hidden)).map(|path| (path, AccessFs::from_read(abi)));
    let write = granted(&rules.writable, &rules.hidden).into_iter().map(|path| (path, AccessFs::from_all(abi)));

    for (path, access) in read.chain(write) {
        let Ok(found) = PathFd::new(&path) else {
            continue;
        };
        let access = if path.is_dir() { access } else { access & AccessFs::from_file(abi) };
        ruleset = ruleset.add_rule(PathBeneath::new(found, access))?;
    }

    let status = ruleset.restrict_self()?;

    if status.ruleset == RulesetStatus::NotEnforced {
        bail!("This node's kernel cannot sandbox a team agent, because Landlock is not enabled. Use a kernel with Landlock (Linux 5.13 or newer with landlock in its lsm list) to run team agents here.");
    }

    refuse_unix_sockets()
}

#[cfg(target_os = "linux")]
fn refuse_unix_sockets() -> Result<()> {
    use seccompiler::{BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule};

    let unix_socket = SeccompRule::new(vec![SeccompCondition::new(0, SeccompCmpArgLen::Dword, SeccompCmpOp::Eq, libc::AF_UNIX as u64)?])?;
    let filter = SeccompFilter::new([(libc::SYS_socket, vec![unix_socket])].into_iter().collect(), SeccompAction::Allow, SeccompAction::Errno(libc::EACCES as u32), std::env::consts::ARCH.try_into()?)?;
    let program: BpfProgram = filter.try_into()?;
    seccompiler::apply_filter(&program)?;

    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn exec(_rules: &Rules, _command: &[String]) -> Result<std::convert::Infallible> {
    bail!("This node cannot sandbox a team agent yet.");
}

#[cfg(test)]
mod tests {
    use super::{granted, visible_roots};
    use std::path::PathBuf;

    #[test]
    fn visible_roots_leave_out_hidden_folders_and_keep_their_siblings() {
        let home = tempfile::tempdir().unwrap();
        for folder in [".ssh", ".config/gh", ".config/git", "projects"] {
            std::fs::create_dir_all(home.path().join(folder)).unwrap();
        }

        let hidden = [home.path().join(".ssh"), home.path().join(".config/gh")];
        let mut roots = visible_roots(home.path(), &hidden);
        roots.sort();

        assert_eq!(roots, [".config/git", "projects"].map(|folder| home.path().join(folder)).to_vec());
        assert_eq!(visible_roots(&home.path().join("projects"), &hidden), vec![home.path().join("projects")]);
        assert!(visible_roots(&home.path().join(".ssh"), &hidden).is_empty());
        assert!(visible_roots(&PathBuf::from("/nonexistent-mycelium"), &[PathBuf::from("/nonexistent-mycelium/a")]).is_empty());
    }

    #[test]
    fn a_granted_folder_never_covers_a_hidden_one_and_an_exception_inside_one_stays_granted() {
        let root = tempfile::tempdir().unwrap();
        for folder in ["home/.ssh", "home/projects", "state/accounts/one", "state/accounts/two"] {
            std::fs::create_dir_all(root.path().join(folder)).unwrap();
        }

        let hidden = [root.path().join("home/.ssh"), root.path().join("state")];
        let mut writable = granted(&[root.path().to_path_buf(), root.path().join("state/accounts/one")], &hidden);
        writable.sort();

        assert_eq!(writable, ["home/projects", "state/accounts/one"].map(|folder| root.path().join(folder)).to_vec());
    }
}
