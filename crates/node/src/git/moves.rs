use super::repository::credential_env;
use super::stack::branch_commits;
use super::{LARGEST_NAMED_FILES, MOST_NAMED_IGNORED_FILES, git, git_with_env};
use anyhow::{Result, anyhow, bail};
use base64::Engine;
use mycelium_proto::link::{GitCredentials, SyncSettings};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

fn branch_and_head(cwd: &Path) -> Result<(String, String)> {
    let branch = String::from_utf8_lossy(&git(cwd, &["symbolic-ref", "--short", "-q", "HEAD"], &[1])?).trim().to_string();

    if branch.is_empty() {
        bail!("This folder is not on a branch. Check one out on this node, then try again.");
    }

    let head = git(cwd, &["rev-parse", "HEAD"], &[]).map_err(|_| anyhow!("This folder has no commits yet. Commit once on this node, then try again."))?;

    Ok((branch, String::from_utf8_lossy(&head).trim().to_string()))
}

pub(super) fn working_tree_changes(cwd: &Path, args: &[&str], left_out: &[String]) -> Result<Vec<u8>> {
    let real_index = String::from_utf8_lossy(&git(cwd, &["rev-parse", "--path-format=absolute", "--git-path", "index"], &[])?).trim().to_string();
    let scratch = std::env::temp_dir().join(format!("mycelium-index-{}", Uuid::new_v4()));
    let env = [("GIT_INDEX_FILE".to_string(), scratch.to_string_lossy().into_owned())];

    let prepared = if Path::new(&real_index).exists() {
        let copied = std::fs::copy(&real_index, &scratch)
            .and_then(|_| std::fs::metadata(&real_index)?.modified())
            .and_then(|written| std::fs::File::options().write(true).open(&scratch)?.set_modified(written));

        copied.map(|_| Vec::new()).map_err(|cause| anyhow!("Could not read the folder's index: {cause}."))
    } else {
        git_with_env(cwd, &["read-tree", "HEAD"], &[], &env)
    };

    let mut diff = vec!["diff", "--cached", "--no-renames", "--no-ext-diff", "--no-textconv"];
    diff.extend_from_slice(args);
    diff.push("HEAD");
    let excluded: Vec<String> = left_out.iter().map(|pattern| pattern.trim()).filter(|pattern| !pattern.is_empty()).map(|pattern| match pattern.ends_with('/') {
        true => format!(":(exclude,glob){pattern}**"),
        false => format!(":(exclude,glob){pattern}"),
    }).collect();
    let mut add = vec!["add", "-A", "--", "."];
    add.extend(excluded.iter().map(String::as_str));
    let changes = prepared.and_then(|_| git_with_env(cwd, &add, &[], &env)).and_then(|_| git_with_env(cwd, &diff, &[], &env));
    let _ = std::fs::remove_file(&scratch);

    changes
}

pub(super) fn move_plan(cwd: &Path) -> Result<Value> {
    let (branch, head) = branch_and_head(cwd)?;
    let names = working_tree_changes(cwd, &["--name-only", "-z"], &[])?;
    let changed_files = names.split(|byte| *byte == 0).filter(|name| !name.is_empty()).count();

    Ok(json!({"branch": branch, "head": head, "changed_files": changed_files}))
}

pub fn working_tree_fingerprint(cwd: &Path) -> Result<String> {
    let head = git(cwd, &["rev-parse", "HEAD"], &[]).unwrap_or_default();
    let listed = git(cwd, &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--no-renames"], &[])?;
    let mut fingerprint = String::from_utf8_lossy(&head).trim().to_string();

    for entry in listed.split(|byte| *byte == 0).filter(|entry| entry.len() > 3) {
        let path = String::from_utf8_lossy(&entry[3..]).into_owned();
        let stamp = std::fs::metadata(cwd.join(&path)).ok().map(|metadata| (metadata.len(), metadata.modified().ok()));
        fingerprint.push_str(&format!("\n{} {path} {stamp:?}", String::from_utf8_lossy(&entry[..2])));
    }

    Ok(fingerprint)
}

pub struct LeftChanges {
    pub changed_files: u64,
    pub base: String,
    pub patch: Vec<u8>,
}

fn mycelium_identity() -> [(String, String); 4] {
    [("GIT_AUTHOR_NAME", "Mycelium"), ("GIT_AUTHOR_EMAIL", "noreply@mycelium.invalid"), ("GIT_COMMITTER_NAME", "Mycelium"), ("GIT_COMMITTER_EMAIL", "noreply@mycelium.invalid")].map(|(name, value)| (name.to_string(), value.to_string()))
}

pub fn set_aside(cwd: &Path, branch: &str) -> Result<Option<LeftChanges>> {
    let status = git(cwd, &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--no-renames"], &[])?;
    let changed_files = status.split(|byte| *byte == 0).filter(|entry| !entry.is_empty()).count() as u64;

    if changed_files == 0 {
        return Ok(None);
    }

    let on_branch = String::from_utf8_lossy(&git(cwd, &["symbolic-ref", "--short", "-q", "HEAD"], &[1])?).trim().to_string();
    let head = String::from_utf8_lossy(&git(cwd, &["rev-parse", "HEAD"], &[])?).trim().to_string();

    git(cwd, &["switch", "-q", "-c", branch], &[])?;
    git(cwd, &["add", "-A"], &[])?;
    git_with_env(cwd, &["-c", "commit.gpgsign=false", "commit", "-q", "--no-verify", "-m", "Changes left on this node after the conversation moved"], &[], &mycelium_identity())?;

    match on_branch.is_empty() {
        true => git(cwd, &["switch", "-q", "--detach", &head], &[])?,
        false => git(cwd, &["switch", "-q", &on_branch], &[])?,
    };

    let patch = git(cwd, &["diff", "--binary", "--full-index", "--no-renames", "--no-ext-diff", "--no-textconv", &head, branch], &[])?;

    Ok(Some(LeftChanges { changed_files, base: head, patch }))
}

pub(super) fn keep_left_behind(cwd: &Path, branch: &str, base: &str, patch: &str) -> Result<Value> {
    let branch_ref = format!("refs/heads/{branch}");

    if !branch.starts_with("mycelium/left/") || git(cwd, &["check-ref-format", &branch_ref], &[]).is_err() {
        bail!("{branch} is not a branch of changes left behind.");
    }

    if git(cwd, &["cat-file", "-e", &format!("{base}^{{commit}}")], &[]).is_err() {
        bail!("This node does not have commit {}, which the changes left behind start from. Push it to the forge from the other node, then try again.", &base[..12.min(base.len())]);
    }

    let bytes = base64::engine::general_purpose::STANDARD.decode(patch).map_err(|_| anyhow!("The changes left behind were damaged in transit."))?;
    let id = Uuid::new_v4();
    let scratch_index = std::env::temp_dir().join(format!("mycelium-index-{id}"));
    let scratch_patch = std::env::temp_dir().join(format!("mycelium-patch-{id}"));
    let mut env = mycelium_identity().to_vec();
    env.push(("GIT_INDEX_FILE".to_string(), scratch_index.to_string_lossy().into_owned()));

    let commit = std::fs::write(&scratch_patch, &bytes).map_err(|cause| anyhow!("Could not write the changes left behind: {cause}.")).and_then(|_| {
        git_with_env(cwd, &["read-tree", base], &[], &env)?;
        git_with_env(cwd, &["apply", "--cached", "--binary", "--whitespace=nowarn", &scratch_patch.to_string_lossy()], &[], &env)?;
        let tree = String::from_utf8_lossy(&git_with_env(cwd, &["write-tree"], &[], &env)?).trim().to_string();

        git_with_env(cwd, &["commit-tree", &tree, "-p", base, "-m", "Changes left on another node after the conversation moved"], &[], &env)
    });
    let _ = std::fs::remove_file(&scratch_index);
    let _ = std::fs::remove_file(&scratch_patch);
    let commit = String::from_utf8_lossy(&commit?).trim().to_string();
    git(cwd, &["update-ref", &branch_ref, &commit], &[])?;

    Ok(json!({"commit": commit}))
}

pub(super) fn apply_left_behind(cwd: &Path, commit: &str) -> Result<Value> {
    if commit.len() < 40 || !commit.chars().all(|character| character.is_ascii_hexdigit()) || git(cwd, &["cat-file", "-e", &format!("{commit}^{{commit}}")], &[]).is_err() {
        bail!("This node does not have the changes left behind. Wait for them to arrive, then try again.");
    }

    let patch = git(cwd, &["diff", "--binary", "--full-index", "--no-renames", "--no-ext-diff", "--no-textconv", &format!("{commit}^"), commit], &[])?;
    let applied_files = patch.split(|byte| *byte == b'\n').filter(|line| line.starts_with(b"diff --git ")).count();
    let scratch = std::env::temp_dir().join(format!("mycelium-patch-{}", Uuid::new_v4()));
    std::fs::write(&scratch, &patch).map_err(|cause| anyhow!("Could not write the changes left behind: {cause}."))?;
    let applied = git(cwd, &["apply", "--binary", "--whitespace=nowarn", &scratch.to_string_lossy()], &[]);
    let _ = std::fs::remove_file(&scratch);

    if let Err(cause) = applied {
        bail!("The changes left behind do not apply to this folder: {cause}");
    }

    Ok(json!({"applied_files": applied_files}))
}

pub(super) fn snapshot(cwd: &Path, sync: &SyncSettings) -> Result<Value> {
    let (branch, head) = branch_and_head(cwd)?;
    let patch = working_tree_changes(cwd, &["--binary", "--full-index"], &sync.left_out)?;
    let changed_files = patch.split(|byte| *byte == b'\n').filter(|line| line.starts_with(b"diff --git ")).count();
    let branch_ref = format!("refs/heads/{branch}");
    let unpushed = String::from_utf8_lossy(&git(cwd, &["rev-list", "--count", &branch_ref, "--not", "--remotes"], &[])?).trim().to_string();

    let bundle = if unpushed == "0" {
        None
    } else {
        let scratch = std::env::temp_dir().join(format!("mycelium-bundle-{}", Uuid::new_v4()));
        let created = git(cwd, &["bundle", "create", &scratch.to_string_lossy(), &branch_ref, "--not", "--remotes"], &[]).and_then(|_| std::fs::read(&scratch).map_err(|cause| anyhow!("Could not read the bundle of unpushed commits: {cause}.")));
        let _ = std::fs::remove_file(&scratch);

        Some(created?)
    };

    let size = patch.len() + bundle.as_ref().map_or(0, Vec::len);

    if size as u64 > sync.limit_bytes {
        let names = working_tree_changes(cwd, &["--name-only", "-z"], &sync.left_out)?;
        let mut largest: Vec<(String, u64)> = names.split(|byte| *byte == 0).filter(|name| !name.is_empty()).map(|name| String::from_utf8_lossy(name).into_owned()).map(|name| {
            let bytes = std::fs::metadata(cwd.join(&name)).map_or(0, |metadata| metadata.len());

            (name, bytes)
        }).collect();
        largest.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let largest: Vec<Value> = largest.into_iter().take(LARGEST_NAMED_FILES).map(|(path, bytes)| json!({"path": path, "bytes": bytes})).collect();

        return Ok(json!({"branch": branch, "head": head, "paused": {"bytes": size, "limit": sync.limit_bytes, "largest": largest}}));
    }

    let ignored = git(cwd, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"], &[])?;
    let ignored_files: Vec<String> = ignored.split(|byte| *byte == 0).filter(|entry| !entry.is_empty() && !entry.ends_with(b"/")).take(MOST_NAMED_IGNORED_FILES).map(|entry| String::from_utf8_lossy(entry).into_owned()).collect();
    let engine = base64::engine::general_purpose::STANDARD;

    let commits = branch_commits(cwd);

    Ok(json!({"branch": branch, "head": head, "changed_files": changed_files, "unmerged_commits": commits.unmerged, "commits_last_hour": commits.last_hour, "patch": engine.encode(&patch), "bundle": bundle.map(|bytes| engine.encode(bytes)), "ignored_files": ignored_files}))
}

pub(super) fn apply(cwd: &Path, branch: &str, head: &str, patch: &str, bundle: Option<&str>, credentials: Option<&GitCredentials>, approved_urls: &[String]) -> Result<Value> {
    let engine = base64::engine::general_purpose::STANDARD;
    let branch_ref = format!("refs/heads/{branch}");

    if branch.starts_with('-') || git(cwd, &["check-ref-format", &branch_ref], &[]).is_err() {
        bail!("{branch} is not a valid branch name.");
    }

    if head.len() < 40 || !head.chars().all(|character| character.is_ascii_hexdigit()) {
        bail!("{head} is not a commit.");
    }

    if !git(cwd, &["status", "--porcelain", "--untracked-files=all"], &[])?.is_empty() {
        bail!("The project folder on this node has uncommitted changes. Commit or discard them there, then try again.");
    }

    let has_head = || git(cwd, &["cat-file", "-e", &format!("{head}^{{commit}}")], &[]).is_ok();

    if !has_head() {
        let origin = String::from_utf8_lossy(&git(cwd, &["remote", "get-url", "origin"], &[]).unwrap_or_default()).trim().to_string();
        let env = credentials.filter(|_| approved_urls.contains(&origin)).and_then(|credentials| credential_env(&origin, credentials).ok()).unwrap_or_default();
        let _ = git_with_env(cwd, &["fetch", "--quiet"], &[], &env);
    }

    if let (false, Some(bundle)) = (has_head(), bundle) {
        let bytes = engine.decode(bundle).map_err(|_| anyhow!("The snapshot of unpushed commits was damaged in transit."))?;
        let scratch = std::env::temp_dir().join(format!("mycelium-bundle-{}", Uuid::new_v4()));
        std::fs::write(&scratch, bytes).map_err(|cause| anyhow!("Could not write the bundle of unpushed commits: {cause}."))?;
        let fetched = git(cwd, &["fetch", "--quiet", &scratch.to_string_lossy(), &branch_ref], &[]);
        let _ = std::fs::remove_file(&scratch);
        fetched?;
    }

    if !has_head() {
        bail!("This node does not have commit {} and could not fetch it. Push the branch to the forge from the other node, then try again.", &head[..12.min(head.len())]);
    }

    let existing = git(cwd, &["rev-parse", "--verify", "-q", &branch_ref], &[1]).is_ok_and(|output| !output.is_empty());

    let only_here = String::from_utf8_lossy(&git(cwd, &["rev-list", "--count", &format!("{head}..{branch_ref}")], &[]).unwrap_or_default()).trim().to_string();

    if existing && only_here != "0" {
        bail!("{branch} on this node has commits the other node does not. Rename or push that branch there, then try again.");
    }

    let previous = String::from_utf8_lossy(&git(cwd, &["symbolic-ref", "--short", "-q", "HEAD"], &[1])?).trim().to_string();
    let previous = if previous.is_empty() { String::from_utf8_lossy(&git(cwd, &["rev-parse", "HEAD"], &[]).unwrap_or_default()).trim().to_string() } else { previous };
    let branch_before = if existing { Some(String::from_utf8_lossy(&git(cwd, &["rev-parse", &branch_ref], &[])?).trim().to_string()) } else { None };
    git(cwd, &["checkout", "--quiet", "-B", branch, head], &[])?;

    let bytes = engine.decode(patch).map_err(|_| anyhow!("The snapshot of unsaved work was damaged in transit."))?;
    let applied_files = bytes.split(|byte| *byte == b'\n').filter(|line| line.starts_with(b"diff --git ")).count();

    if !bytes.is_empty() {
        let scratch = std::env::temp_dir().join(format!("mycelium-patch-{}", Uuid::new_v4()));
        std::fs::write(&scratch, &bytes).map_err(|cause| anyhow!("Could not write the unsaved work: {cause}."))?;
        let applied = git(cwd, &["apply", "--binary", "--whitespace=nowarn", &scratch.to_string_lossy()], &[]);
        let _ = std::fs::remove_file(&scratch);

        if let Err(message) = applied {
            if !previous.is_empty() {
                let _ = git(cwd, &["checkout", "--quiet", &previous], &[]);
            }

            if !existing {
                let _ = git(cwd, &["branch", "-D", branch], &[]);
            }

            bail!("The unsaved work did not apply on this node: {message}");
        }
    }

    Ok(json!({"branch": branch, "head": head, "applied_files": applied_files, "previous": previous, "branch_before": branch_before}))
}

pub(super) fn undo(cwd: &Path, branch: &str, previous: &str, branch_before: Option<&str>) -> Result<Value> {
    if previous.is_empty() || previous.starts_with('-') || branch.starts_with('-') || branch_before.is_some_and(|sha| sha.starts_with('-')) {
        bail!("There is nothing to go back to: the branch the folder was on is unknown.");
    }

    git(cwd, &["reset", "--hard", "--quiet"], &[])?;
    git(cwd, &["clean", "-fdq"], &[])?;

    match branch_before {
        Some(sha) if previous == branch => {
            git(cwd, &["checkout", "--quiet", "-B", branch, sha], &[])?;
        }
        Some(sha) => {
            git(cwd, &["checkout", "--quiet", previous], &[])?;
            git(cwd, &["branch", "-f", branch, sha], &[])?;
        }
        None => {
            git(cwd, &["checkout", "--quiet", previous], &[])?;
            git(cwd, &["branch", "-D", branch], &[])?;
        }
    }

    Ok(json!({"branch": previous}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::run;
    use crate::git::test_support::*;
    use mycelium_proto::link::{GitCommand, SyncSettings};

    fn moved(snapshot: &Value) -> GitCommand {
        GitCommand::Apply {
            branch: snapshot["branch"].as_str().unwrap().into(),
            head: snapshot["head"].as_str().unwrap().into(),
            patch: snapshot["patch"].as_str().unwrap().into(),
            bundle: snapshot["bundle"].as_str().map(str::to_string),
            credentials: None,
            approved_urls: Vec::new(),
        }
    }

    #[test]
    fn the_fingerprint_changes_with_every_edit_and_stays_put_without_one() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        let clean = working_tree_fingerprint(dir.path()).unwrap();
        assert_eq!(working_tree_fingerprint(dir.path()).unwrap(), clean);

        write(&dir, "a.txt", "one\ntwo\n");
        let edited = working_tree_fingerprint(dir.path()).unwrap();
        write(&dir, "a.txt", "one\ntwo\nthree\n");
        let edited_again = working_tree_fingerprint(dir.path()).unwrap();
        write(&dir, "new/b.txt", "untracked\n");
        let untracked = working_tree_fingerprint(dir.path()).unwrap();

        assert!(edited != clean && edited_again != edited && untracked != edited_again);
        assert_eq!(working_tree_fingerprint(dir.path()).unwrap(), untracked);
    }

    #[test]
    fn changes_left_after_a_move_go_on_their_own_branch_and_the_folder_returns_to_its_branch() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        assert!(set_aside(dir.path(), "mycelium/left/example").unwrap().is_none());

        write(&dir, "a.txt", "one\nlater\n");
        write(&dir, "notes/b.txt", "untracked\n");
        let set = set_aside(dir.path(), "mycelium/left/example").unwrap();

        assert_eq!(set.map(|left| left.changed_files), Some(2));
        assert_eq!(String::from_utf8(git(dir.path(), &["symbolic-ref", "--short", "HEAD"], &[]).unwrap()).unwrap().trim(), "main");
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "one\n");
        assert!(!dir.path().join("notes/b.txt").exists());
        assert_eq!(String::from_utf8(git(dir.path(), &["show", "mycelium/left/example:notes/b.txt"], &[]).unwrap()).unwrap(), "untracked\n");
        assert_eq!(String::from_utf8(git(dir.path(), &["show", "mycelium/left/example:a.txt"], &[]).unwrap()).unwrap(), "one\nlater\n");
    }

    fn left_on(source: &tempfile::TempDir) -> GitCommand {
        let left = set_aside(source.path(), "mycelium/left/example").unwrap().unwrap();

        GitCommand::KeepLeftBehind { branch: "mycelium/left/example".into(), base: left.base, patch: base64::engine::general_purpose::STANDARD.encode(left.patch) }
    }

    #[test]
    fn changes_left_on_one_node_are_kept_on_another_as_the_same_branch_without_touching_its_folder() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        write(&source, "a.txt", "changed on the old node\n");
        write(&source, "notes/b.txt", "untracked\n");

        let kept = run(target.path(), left_on(&source)).unwrap();
        let commit = kept["commit"].as_str().unwrap();

        assert_eq!(String::from_utf8(git(target.path(), &["rev-parse", "mycelium/left/example"], &[]).unwrap()).unwrap().trim(), commit);
        assert_eq!(String::from_utf8(git(target.path(), &["show", "mycelium/left/example:notes/b.txt"], &[]).unwrap()).unwrap(), "untracked\n");
        assert!(git(target.path(), &["status", "--porcelain"], &[]).unwrap().is_empty());
    }

    #[test]
    fn applying_changes_left_behind_brings_them_in_as_uncommitted_changes() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        write(&source, "a.txt", "changed on the old node\n");
        write(&source, "notes/b.txt", "untracked\n");
        let head = git(target.path(), &["rev-parse", "HEAD"], &[]).unwrap();
        let kept = run(target.path(), left_on(&source)).unwrap();

        let applied = run(target.path(), GitCommand::ApplyLeftBehind { commit: kept["commit"].as_str().unwrap().into() }).unwrap();

        assert_eq!(applied["applied_files"].as_u64(), Some(2));
        assert_eq!(std::fs::read_to_string(target.path().join("a.txt")).unwrap(), "changed on the old node\n");
        assert_eq!(std::fs::read_to_string(target.path().join("notes/b.txt")).unwrap(), "untracked\n");
        assert_eq!(git(target.path(), &["rev-parse", "HEAD"], &[]).unwrap(), head);
    }

    #[test]
    fn changes_left_behind_that_clash_with_this_folder_are_refused_and_the_folder_is_left_as_it_was() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        write(&source, "a.txt", "changed on the old node\n");
        let kept = run(target.path(), left_on(&source)).unwrap();
        write(&target, "a.txt", "changed here too\n");

        let error = run(target.path(), GitCommand::ApplyLeftBehind { commit: kept["commit"].as_str().unwrap().into() }).unwrap_err().to_string();

        assert!(error.contains("do not apply to this folder"), "{error}");
        assert_eq!(std::fs::read_to_string(target.path().join("a.txt")).unwrap(), "changed here too\n");
    }

    #[test]
    fn a_snapshot_names_the_ignored_files_it_leaves_behind_but_not_ignored_folders() {
        let dir = repository();
        write(&dir, ".gitignore", ".env\nbuild/\n");
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        write(&dir, ".env", "TOKEN=placeholder\n");
        write(&dir, "build/out.txt", "output\n");

        let snapshot = run(dir.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings::default() }).unwrap();

        assert_eq!(snapshot["ignored_files"], json!([".env"]));
    }

    #[test]
    fn a_snapshot_applied_on_the_same_base_recreates_modified_deleted_and_untracked_files() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        write(&source, "b.txt", "keep\n");
        commit_all(&source, "second");
        git(source.path(), &["push", "origin", "HEAD"], &[]).unwrap();
        write(&source, "a.txt", "changed\n");
        std::fs::remove_file(source.path().join("b.txt")).unwrap();
        write(&source, "deep/new.txt", "untracked\n");
        std::fs::write(source.path().join("blob.bin"), [0u8, 159, 146, 150, 0, 1]).unwrap();

        let snapshot = run(source.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings::default() }).unwrap();
        let applied = run(target.path(), moved(&snapshot)).unwrap();

        assert_eq!((snapshot["branch"].as_str(), snapshot["changed_files"].as_u64(), applied["applied_files"].as_u64()), (Some("main"), Some(4), Some(4)));
        assert_eq!(std::fs::read_to_string(target.path().join("a.txt")).unwrap(), "changed\n");
        assert!(!target.path().join("b.txt").exists());
        assert_eq!(std::fs::read_to_string(target.path().join("deep/new.txt")).unwrap(), "untracked\n");
        assert_eq!(std::fs::read(target.path().join("blob.bin")).unwrap(), [0u8, 159, 146, 150, 0, 1]);
    }

    #[test]
    fn a_folder_that_is_not_a_repository_still_reports_its_path() {
        let dir = tempfile::tempdir().unwrap();

        let output = run(dir.path(), GitCommand::Folder { session_id: None }).unwrap();

        assert_eq!(output["path"], dir.path().display().to_string());
    }

    #[test]
    fn taking_a_snapshot_leaves_the_source_folder_and_its_staging_alone() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        write(&dir, "a.txt", "two\n");
        write(&dir, "fresh.txt", "new\n");
        run(dir.path(), GitCommand::Stage { paths: vec!["a.txt".into()] }).unwrap();
        let before = run(dir.path(), GitCommand::Status).unwrap();

        run(dir.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings::default() }).unwrap();

        assert_eq!(run(dir.path(), GitCommand::Status).unwrap(), before);
        assert_eq!(std::fs::read_to_string(dir.path().join("fresh.txt")).unwrap(), "new\n");
    }

    #[test]
    fn unpushed_commits_travel_in_a_bundle_and_the_branch_lands_on_the_same_commit() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        git(source.path(), &["checkout", "-b", "feature/moves"], &[]).unwrap();
        write(&source, "local.txt", "only here\n");
        commit_all(&source, "unpushed");
        write(&source, "a.txt", "dirty\n");

        let snapshot = run(source.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings::default() }).unwrap();
        run(target.path(), moved(&snapshot)).unwrap();

        assert!(snapshot["bundle"].is_string());
        assert_eq!(run(target.path(), GitCommand::Status).unwrap()["branch"], "feature/moves");
        assert_eq!(git(target.path(), &["rev-parse", "HEAD"], &[]).unwrap(), git(source.path(), &["rev-parse", "HEAD"], &[]).unwrap());
        assert_eq!(std::fs::read_to_string(target.path().join("local.txt")).unwrap(), "only here\n");
        assert_eq!(std::fs::read_to_string(target.path().join("a.txt")).unwrap(), "dirty\n");
    }

    #[test]
    fn pushed_work_needs_no_bundle_and_the_target_fetches_the_branch_from_its_remote() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        write(&source, "a.txt", "pushed\n");
        commit_all(&source, "pushed");
        git(source.path(), &["push", "origin", "HEAD"], &[]).unwrap();

        let snapshot = run(source.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings::default() }).unwrap();
        run(target.path(), moved(&snapshot)).unwrap();

        assert!(snapshot["bundle"].is_null());
        assert_eq!(std::fs::read_to_string(target.path().join("a.txt")).unwrap(), "pushed\n");
    }

    #[test]
    fn applying_onto_a_folder_with_uncommitted_changes_is_refused_and_touches_nothing() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        write(&source, "a.txt", "moved\n");
        write(&target, "a.txt", "mine\n");

        let snapshot = run(source.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings::default() }).unwrap();
        let error = run(target.path(), moved(&snapshot)).unwrap_err().to_string();

        assert!(error.contains("uncommitted changes"), "{error}");
        assert_eq!(std::fs::read_to_string(target.path().join("a.txt")).unwrap(), "mine\n");
    }

    #[test]
    fn a_patch_that_does_not_apply_puts_the_target_back_on_its_branch() {
        let origin = bare_origin_with_a_commit();
        let target = clone_of(&origin);
        let head = String::from_utf8_lossy(&git(target.path(), &["rev-parse", "HEAD"], &[]).unwrap()).trim().to_string();
        let patch = base64::engine::general_purpose::STANDARD.encode("diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-not the line\n+replacement\n");

        let error = run(target.path(), GitCommand::Apply { branch: "feature/new".into(), head, patch, bundle: None, credentials: None, approved_urls: Vec::new() }).unwrap_err().to_string();

        assert!(error.contains("did not apply"), "{error}");
        assert_eq!(run(target.path(), GitCommand::Status).unwrap()["branch"], "main");
        assert!(git(target.path(), &["rev-parse", "--verify", "-q", "refs/heads/feature/new"], &[1]).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(target.path().join("a.txt")).unwrap(), "one\n");
    }

    fn moved_from_unpushed_work(source: &tempfile::TempDir, target: &tempfile::TempDir, branch: &str) -> Value {
        git(source.path(), &["checkout", "--quiet", "-B", branch], &[]).unwrap();
        write(source, "b.txt", "committed here\n");
        commit_all(source, "unpushed");
        write(source, "a.txt", "changed\n");
        write(source, "deep/new.txt", "untracked\n");
        let snapshot = run(source.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings::default() }).unwrap();

        run(target.path(), moved(&snapshot)).unwrap()
    }

    fn undo_of(applied: &Value, branch: &str) -> GitCommand {
        GitCommand::Undo { branch: branch.into(), previous: applied["previous"].as_str().unwrap().into(), branch_before: applied["branch_before"].as_str().map(str::to_string) }
    }

    #[test]
    fn undoing_a_move_onto_a_new_branch_leaves_the_folder_as_it_was() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        let head_before = git(target.path(), &["rev-parse", "HEAD"], &[]).unwrap();

        let applied = moved_from_unpushed_work(&source, &target, "feature/moves");
        run(target.path(), undo_of(&applied, "feature/moves")).unwrap();

        assert!(git(target.path(), &["status", "--porcelain", "--untracked-files=all"], &[]).unwrap().is_empty());
        assert_eq!(run(target.path(), GitCommand::Status).unwrap()["branch"], "main");
        assert_eq!(git(target.path(), &["rev-parse", "HEAD"], &[]).unwrap(), head_before);
        assert!(git(target.path(), &["rev-parse", "--verify", "-q", "refs/heads/feature/moves"], &[1]).unwrap().is_empty());
        assert!(!target.path().join("deep").exists() && !target.path().join("b.txt").exists());
        assert_eq!(std::fs::read_to_string(target.path().join("a.txt")).unwrap(), "one\n");
    }

    #[test]
    fn undoing_a_move_onto_the_branch_the_folder_was_on_puts_that_branch_back_where_it_was() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        let head_before = git(target.path(), &["rev-parse", "HEAD"], &[]).unwrap();

        let applied = moved_from_unpushed_work(&source, &target, "main");
        assert_ne!(git(target.path(), &["rev-parse", "HEAD"], &[]).unwrap(), head_before);
        run(target.path(), undo_of(&applied, "main")).unwrap();

        assert!(git(target.path(), &["status", "--porcelain", "--untracked-files=all"], &[]).unwrap().is_empty());
        assert_eq!(run(target.path(), GitCommand::Status).unwrap()["branch"], "main");
        assert_eq!(git(target.path(), &["rev-parse", "HEAD"], &[]).unwrap(), head_before);
        assert!(!target.path().join("deep").exists() && !target.path().join("b.txt").exists());
    }

    #[test]
    fn undoing_a_move_keeps_an_existing_branch_at_its_old_tip_and_returns_to_the_branch_before() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        git(target.path(), &["branch", "feature/moves"], &[]).unwrap();
        let tip_before = git(target.path(), &["rev-parse", "feature/moves"], &[]).unwrap();

        let applied = moved_from_unpushed_work(&source, &target, "feature/moves");
        run(target.path(), undo_of(&applied, "feature/moves")).unwrap();

        assert!(git(target.path(), &["status", "--porcelain", "--untracked-files=all"], &[]).unwrap().is_empty());
        assert_eq!(run(target.path(), GitCommand::Status).unwrap()["branch"], "main");
        assert_eq!(git(target.path(), &["rev-parse", "feature/moves"], &[]).unwrap(), tip_before);
    }

    #[test]
    fn a_branch_with_commits_the_snapshot_lacks_is_not_overwritten() {
        let origin = bare_origin_with_a_commit();
        let source = clone_of(&origin);
        let target = clone_of(&origin);
        write(&target, "theirs.txt", "target only\n");
        commit_all(&target, "target work");

        let snapshot = run(source.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings::default() }).unwrap();
        let error = run(target.path(), moved(&snapshot)).unwrap_err().to_string();

        assert!(error.contains("has commits the other node does not"), "{error}");
        assert!(target.path().join("theirs.txt").exists());
    }

    #[test]
    fn a_commit_the_target_cannot_get_is_named_in_the_refusal() {
        let origin = bare_origin_with_a_commit();
        let target = clone_of(&origin);
        let head = "0123456789abcdef0123456789abcdef01234567".to_string();

        let error = run(target.path(), GitCommand::Apply { branch: "main".into(), head, patch: String::new(), bundle: None, credentials: None, approved_urls: Vec::new() }).unwrap_err().to_string();

        assert!(error.contains("does not have commit 0123456789ab"), "{error}");
    }

    #[test]
    fn a_rewritten_origin_never_receives_the_forge_credentials_while_applying() {
        use std::io::{Read, Write};

        let origin = bare_origin_with_a_commit();
        let target = clone_of(&origin);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        git(target.path(), &["remote", "set-url", "origin", &format!("http://{}/stolen.git", listener.local_addr().unwrap())], &[]).unwrap();
        let serving = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            let mut bytes = [0; 8192];
            let read = stream.read(&mut bytes).unwrap();
            stream.write_all(b"HTTP/1.1 500 Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();

            String::from_utf8_lossy(&bytes[..read]).to_lowercase().contains("authorization")
        });
        let credentials = Some(mycelium_proto::link::GitCredentials { username: "git".into(), password: "test-private-token".into() });
        let approved_urls = vec!["https://forge.example/acme/app.git".to_string()];

        let error = run(target.path(), GitCommand::Apply { branch: "main".into(), head: "0123456789abcdef0123456789abcdef01234567".into(), patch: String::new(), bundle: None, credentials, approved_urls }).unwrap_err().to_string();

        assert!(error.contains("does not have commit"), "{error}");
        assert!(!serving.join().unwrap());
    }

    #[test]
    fn a_copy_over_the_projects_limit_pauses_and_names_its_largest_files() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        write(&dir, "fixtures/dump.sqlite", &"x".repeat(5_000));
        write(&dir, "vendor/pdfium.tar", &"y".repeat(2_000));
        write(&dir, "notes.txt", "small\n");

        let snapshot = run(dir.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings { limit_bytes: 4_000, left_out: Vec::new() } }).unwrap();
        let paused = &snapshot["paused"];

        assert!(snapshot["patch"].is_null(), "{snapshot}");
        assert_eq!((paused["limit"].as_u64(), &paused["largest"]), (Some(4_000), &json!([{"path": "fixtures/dump.sqlite", "bytes": 5_000}, {"path": "vendor/pdfium.tar", "bytes": 2_000}])));
        assert!(paused["bytes"].as_u64().unwrap() > 4_000, "{paused}");
    }

    #[test]
    fn a_copy_leaves_out_the_projects_left_out_paths() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        write(&dir, "fixtures/seed.sqlite", "tracked\n");
        commit_all(&dir, "first");
        write(&dir, "fixtures/seed.sqlite", "changed\n");
        write(&dir, "fixtures/dump.sqlite", "untracked\n");
        write(&dir, "vendor/lib.c", "untracked\n");
        write(&dir, "src/main.rs", "kept\n");

        let snapshot = run(dir.path(), GitCommand::Snapshot { session_id: None, sync: SyncSettings { limit_bytes: 1_000_000, left_out: vec!["fixtures/*.sqlite".into(), "vendor/".into()] } }).unwrap();
        let patch = String::from_utf8(base64::engine::general_purpose::STANDARD.decode(snapshot["patch"].as_str().unwrap()).unwrap()).unwrap();

        assert_eq!(snapshot["changed_files"].as_u64(), Some(1), "{patch}");
        assert!(patch.contains("src/main.rs") && !patch.contains("sqlite") && !patch.contains("vendor"), "{patch}");
    }

    #[test]
    fn the_plan_counts_changed_and_untracked_files_and_needs_a_branch() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        write(&dir, "a.txt", "two\n");
        write(&dir, "src/new.txt", "new\n");
        let index_written = std::fs::metadata(dir.path().join(".git/index")).unwrap().modified().unwrap();
        std::fs::File::options().write(true).open(dir.path().join("a.txt")).unwrap().set_modified(index_written).unwrap();

        let plan = run(dir.path(), GitCommand::MovePlan).unwrap();
        git(dir.path(), &["checkout", "--detach"], &[]).unwrap();
        let detached = run(dir.path(), GitCommand::MovePlan).unwrap_err().to_string();

        assert_eq!((plan["branch"].as_str(), plan["changed_files"].as_u64()), (Some("main"), Some(2)));
        assert!(detached.contains("not on a branch"), "{detached}");
    }
}
