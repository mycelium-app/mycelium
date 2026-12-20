use super::repository::credential_env;
use super::{git, git_with_env};
use anyhow::{Result, anyhow, bail};
use base64::Engine;
use mycelium_proto::link::{CommitOptions, GitCredentials};
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn changed(cwd: &Path, args: &[&str], paths: &[String]) -> Result<Value> {
    let mut all = args.to_vec();
    all.extend(paths.iter().map(String::as_str));
    git(cwd, &all, &[])?;

    Ok(json!({}))
}

pub(super) fn commit(cwd: &Path, message: &str, options: &CommitOptions) -> Result<Value> {
    let mut args = vec!["commit"];

    if options.amend {
        args.push("--amend");
    }

    if options.signoff {
        args.push("--signoff");
    }

    if options.no_verify {
        args.push("--no-verify");
    }

    if options.amend && message.is_empty() {
        args.push("--no-edit");
    } else {
        args.extend(["-m", message]);
    }

    changed(cwd, &args, &[])
}

pub(super) fn push(cwd: &Path, force: bool) -> Result<Value> {
    let tracking = git(cwd, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"], &[]).is_ok();
    let remotes = String::from_utf8_lossy(&git(cwd, &["remote"], &[])?).lines().map(str::to_string).collect::<Vec<_>>();
    let remote = remotes.iter().find(|name| *name == "origin").or(remotes.first()).cloned();
    let mut args = vec!["push"];

    if force {
        args.push("--force-with-lease");
    }

    match (tracking, remote.as_deref()) {
        (true, _) => {}
        (false, Some(remote)) => args.extend(["--set-upstream", remote, "HEAD"]),
        (false, None) => bail!("This repository has no remote to push to. Add one with git remote add, then push again."),
    }

    changed(cwd, &args, &[])
}

pub(super) fn limit_push(cwd: &Path, prefix: &str) -> Result<()> {
    let Ok(branch) = git(cwd, &["symbolic-ref", "--quiet", "--short", "HEAD"], &[]) else {
        bail!("Team agents push only branches starting with {prefix}, and this folder is not on a branch.");
    };
    let branch = String::from_utf8_lossy(&branch).trim().to_string();

    if prefix.is_empty() || !branch.starts_with(prefix) {
        bail!("Team agents push only branches starting with {prefix}, and this folder is on {branch}.");
    }

    let default = git(cwd, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"], &[1]).map(|name| String::from_utf8_lossy(&name).trim().to_string()).unwrap_or_default();

    if default.strip_prefix("origin/") == Some(branch.as_str()) {
        bail!("Team agents never push a default branch, and {branch} is the default branch of origin.");
    }

    if let Ok(upstream) = git(cwd, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"], &[]) {
        let upstream = String::from_utf8_lossy(&upstream).trim().to_string();
        let tracked = upstream.split_once('/').map_or(upstream.as_str(), |(_, name)| name);

        if !tracked.starts_with(prefix) {
            bail!("Team agents push only branches starting with {prefix}, and {branch} tracks {upstream}.");
        }
    }

    if super::credentials_in_urls(cwd) {
        bail!("Team agents never push to a remote whose URL holds a token or password. Remove it from the URL, then push again.");
    }

    let push_default = git(cwd, &["config", "--get", "push.default"], &[1]).map(|value| String::from_utf8_lossy(&value).trim().to_string()).unwrap_or_default();

    if push_default == "matching" {
        bail!("Team agents push only their own branch, and push.default is matching, which pushes every branch. Set push.default to simple, then push again.");
    }

    Ok(())
}

pub(super) fn undo_last_commit(cwd: &Path) -> Result<Value> {
    let message = String::from_utf8_lossy(&git(cwd, &["log", "-1", "--format=%B"], &[])?).trim_end().to_string();
    git(cwd, &["reset", "--soft", "HEAD~1"], &[])?;

    Ok(json!({"message": message}))
}

pub(super) fn remote(cwd: &Path, action: &str, force: bool, url: &str, allowed_urls: &[String], credentials: &GitCredentials) -> Result<Value> {
    if !matches!(action, "fetch" | "pull" | "push") {
        bail!("Choose fetch, pull or push.");
    }

    let configured = git(cwd, &["remote", "get-url", "origin"], &[])?;
    let configured = String::from_utf8_lossy(&configured);

    let configured = configured.trim();
    let push_url = git(cwd, &["remote", "get-url", "--push", "origin"], &[])?;
    let push_url = String::from_utf8_lossy(&push_url);
    let contacted = if action == "push" { push_url.trim() } else { configured };
    let has_own_credential = match reqwest::Url::parse(contacted) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => {
            let helper = git(cwd, &["config", "--get-urlmatch", "credential.helper", contacted], &[1]);

            parsed.password().is_some() || helper.is_ok_and(|helper| !String::from_utf8_lossy(&helper).trim().is_empty())
        }
        _ => true,
    };

    if has_own_credential {
        return if action == "push" { push(cwd, force) } else { changed(cwd, &[action], &[]) };
    }

    let approved = |candidate: &str| candidate == url || allowed_urls.iter().any(|allowed| allowed == candidate);

    if !approved(configured) || (action == "push" && !approved(push_url.trim())) {
        bail!("The project's remote has changed. Register its current forge repository before using the forge token.");
    }

    let mut env = credential_env(url, credentials)?;
    env[0].1 = "2".into();
    env.push(("GIT_CONFIG_KEY_1".into(), format!("url.{url}.insteadOf")));
    env.push(("GIT_CONFIG_VALUE_1".into(), configured.into()));

    if action == "push" && push_url.trim() != configured {
        env[0].1 = "3".into();
        env.push(("GIT_CONFIG_KEY_2".into(), format!("url.{url}.insteadOf")));
        env.push(("GIT_CONFIG_VALUE_2".into(), push_url.trim().into()));
    }

    let mut args = vec![action];

    if action == "push" {
        if force {
            args.push("--force-with-lease");
        }

        args.extend(["--no-verify", "--set-upstream", "origin", "HEAD"]);
    } else {
        args.push("origin");
    }

    let output = git_with_env(cwd, &args, &[], &env);

    match output {
        Ok(_) => Ok(json!({})),
        Err(problem) => {
            let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", credentials.username, credentials.password));

            Err(anyhow!(problem.to_string().replace(&encoded, "[redacted]").replace(&credentials.password, "[redacted]")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::run;
    use crate::git::test_support::*;
    use mycelium_proto::link::GitCommand;

    #[test]
    fn forge_credentials_are_refused_when_origin_is_a_different_repository() {
        let dir = repository();
        git(dir.path(), &["remote", "add", "origin", "https://other.example/repo.git"], &[]).unwrap();
        git(dir.path(), &["config", "credential.helper", ""], &[]).unwrap();
        let credentials = GitCredentials { username: "git".into(), password: "test-private-token".into() };
        let error = remote(dir.path(), "push", false, "https://forge.example/repo.git", &[], &credentials).unwrap_err().to_string();
        assert!(error.contains("remote has changed"));
        assert!(!error.contains(&credentials.password));
    }

    #[test]
    fn a_push_with_the_repositorys_own_remote_never_hands_the_forge_token_to_its_hooks() {
        let origin = bare_origin_with_a_commit();
        let dir = clone_of(&origin);
        let url = format!("file://{}", origin.path().display());
        git(dir.path(), &["remote", "set-url", "origin", &url], &[]).unwrap();
        let leaked = dir.path().join("leaked.txt");
        let hook = dir.path().join(".git/hooks/pre-push");
        std::fs::write(&hook, format!("#!/bin/sh\nenv > {}\n", leaked.display())).unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        write(&dir, "a.txt", "new\n");
        commit_all(&dir, "second");
        let credentials = GitCredentials { username: "git".into(), password: "test-private-token".into() };

        remote(dir.path(), "push", false, &url, &[], &credentials).unwrap();

        assert!(!std::fs::read_to_string(&leaked).unwrap().contains(&credentials.password));
    }

    #[test]
    fn an_approved_https_remote_without_a_credential_of_its_own_uses_the_forge_token_without_changing_its_configuration() {
        use std::io::{Read, Write};

        let dir = repository();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/repository.git", listener.local_addr().unwrap());
        let credentials = GitCredentials { username: "git".into(), password: "test-private-token".into() };
        let expected = base64::engine::general_purpose::STANDARD.encode("git:test-private-token");
        let serving = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            let mut bytes = [0; 8192];
            let read = stream.read(&mut bytes).unwrap();
            let received = String::from_utf8_lossy(&bytes[..read]).contains(&format!("Authorization: Basic {expected}"));
            stream.write_all(b"HTTP/1.1 500 Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();

            received
        });
        let mirror = "https://mirror.example/repository.git";
        git(dir.path(), &["remote", "add", "origin", mirror], &[]).unwrap();
        git(dir.path(), &["config", "credential.helper", ""], &[]).unwrap();
        assert!(remote(dir.path(), "fetch", false, &url, &[mirror.into()], &credentials).is_err());
        assert!(serving.join().unwrap());
        assert_eq!(String::from_utf8(git(dir.path(), &["remote", "get-url", "origin"], &[]).unwrap()).unwrap().trim(), mirror);
    }

    #[test]
    fn a_worktree_of_a_project_checkout_pushes_with_the_checkouts_own_remote_where_the_forge_token_is_refused() {
        use std::io::Write;

        let origin = bare_origin_with_a_commit();
        let checkout = clone_of(&origin);
        let worktrees = tempfile::tempdir().unwrap();
        let worktree = worktrees.path().join("feature");
        git(checkout.path(), &["worktree", "add", "-b", "feature", worktree.to_str().unwrap()], &[]).unwrap();
        std::fs::write(worktree.join("b.txt"), "from the worktree\n").unwrap();
        run(&worktree, GitCommand::StageAll).unwrap();
        run(&worktree, GitCommand::Commit { message: "worktree change".into(), options: CommitOptions::default() }).unwrap();
        let forge = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/example-org/backups.git", forge.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in forge.incoming() {
                let _ = stream.unwrap().write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        let credentials = GitCredentials { username: "x-access-token".into(), password: "test-private-token".into() };

        remote(&worktree, "push", false, &url, &[origin.path().to_string_lossy().into()], &credentials).unwrap();

        let pushed = String::from_utf8(git(origin.path(), &["log", "-1", "--format=%s", "feature"], &[]).unwrap()).unwrap();
        assert_eq!(pushed.trim(), "worktree change");
    }

    #[test]
    fn pushing_a_new_branch_publishes_it_and_a_clone_pulls_it_back() {
        let origin = tempfile::tempdir().unwrap();
        git(origin.path(), &["init", "--bare", "-b", "main"], &[]).unwrap();
        let dir = repository();
        git(dir.path(), &["remote", "add", "origin", origin.path().to_str().unwrap()], &[]).unwrap();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");

        run(dir.path(), GitCommand::Push { force: false }).unwrap();

        assert_eq!(run(dir.path(), GitCommand::Status).unwrap()["upstream"], "origin/main");

        let other = tempfile::tempdir().unwrap();
        git(other.path(), &["clone", "--quiet", origin.path().to_str().unwrap(), "."], &[]).unwrap();
        init(other.path());
        write(&dir, "a.txt", "two\n");
        commit_all(&dir, "second");
        run(dir.path(), GitCommand::Push { force: false }).unwrap();

        run(other.path(), GitCommand::Pull { rebase: true }).unwrap();

        assert_eq!(run(other.path(), GitCommand::Log { limit: 1 }).unwrap()[0]["subject"], "second");
    }

    #[test]
    fn force_pushing_replaces_a_rewritten_commit_and_a_plain_push_refuses_it() {
        let origin = tempfile::tempdir().unwrap();
        git(origin.path(), &["init", "--bare", "-b", "main"], &[]).unwrap();
        let dir = repository();
        git(dir.path(), &["remote", "add", "origin", origin.path().to_str().unwrap()], &[]).unwrap();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        write(&dir, "a.txt", "two\n");
        commit_all(&dir, "second");
        run(dir.path(), GitCommand::Push { force: false }).unwrap();
        write(&dir, "a.txt", "three\n");
        run(dir.path(), GitCommand::StageAll).unwrap();
        run(dir.path(), GitCommand::Commit { message: "second, rewritten".into(), options: CommitOptions { amend: true, ..Default::default() } }).unwrap();

        assert!(run(dir.path(), GitCommand::Push { force: false }).is_err());

        run(dir.path(), GitCommand::Push { force: true }).unwrap();

        let pushed = String::from_utf8(git(origin.path(), &["log", "-1", "--format=%s", "main"], &[]).unwrap()).unwrap();
        assert_eq!(pushed.trim(), "second, rewritten");
    }

    fn limited(command: GitCommand) -> GitCommand {
        GitCommand::LimitedPush { branch_prefix: "scout/".into(), command: Box::new(command) }
    }

    fn pushed_branches(origin: &Path) -> String {
        String::from_utf8(git(origin, &["branch", "--format=%(refname:short)"], &[]).unwrap()).unwrap()
    }

    #[test]
    fn a_limited_push_publishes_a_branch_with_the_agents_prefix_and_refuses_every_other_branch() {
        let origin = tempfile::tempdir().unwrap();
        git(origin.path(), &["init", "--bare", "-b", "main"], &[]).unwrap();
        let dir = repository();
        git(dir.path(), &["remote", "add", "origin", origin.path().to_str().unwrap()], &[]).unwrap();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");

        let on_main = run(dir.path(), limited(GitCommand::Push { force: false })).unwrap_err().to_string();
        assert!(on_main.contains("only branches starting with scout/") && on_main.contains("on main"), "{on_main}");

        git(dir.path(), &["switch", "-q", "-c", "gardener/upgrade"], &[]).unwrap();
        assert!(run(dir.path(), limited(GitCommand::Push { force: false })).is_err());

        git(dir.path(), &["switch", "-q", "-c", "scout/208-focus-ring"], &[]).unwrap();
        run(dir.path(), limited(GitCommand::Push { force: false })).unwrap();

        assert_eq!(pushed_branches(origin.path()).trim(), "scout/208-focus-ring");
    }

    #[test]
    fn a_limited_push_refuses_a_remote_whose_url_holds_a_token() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        git(dir.path(), &["switch", "-q", "-c", "scout/208-focus-ring"], &[]).unwrap();
        git(dir.path(), &["remote", "add", "origin", "https://git.example.com/acme/harbour.git"], &[]).unwrap();
        git(dir.path(), &["remote", "set-url", "--push", "origin", "https://oauth2:glpat-0123456789@git.example.com/acme/harbour.git"], &[]).unwrap();

        let refused = run(dir.path(), limited(GitCommand::Push { force: false })).unwrap_err().to_string();
        assert!(refused.contains("holds a token or password") && !refused.contains("glpat"), "{refused}");
    }

    #[test]
    fn a_limited_push_refuses_a_prefixed_branch_that_tracks_main_or_pushes_every_matching_branch() {
        let origin = tempfile::tempdir().unwrap();
        git(origin.path(), &["init", "--bare", "-b", "main"], &[]).unwrap();
        let dir = repository();
        git(dir.path(), &["remote", "add", "origin", origin.path().to_str().unwrap()], &[]).unwrap();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        run(dir.path(), GitCommand::Push { force: false }).unwrap();
        git(dir.path(), &["switch", "-q", "-c", "scout/208-focus-ring", "--track", "origin/main"], &[]).unwrap();
        write(&dir, "a.txt", "two\n");
        commit_all(&dir, "second");

        let tracking = run(dir.path(), limited(GitCommand::Push { force: false })).unwrap_err().to_string();
        assert!(tracking.contains("tracks origin/main"), "{tracking}");

        git(dir.path(), &["branch", "--unset-upstream"], &[]).unwrap();
        git(dir.path(), &["config", "push.default", "matching"], &[]).unwrap();
        let matching = run(dir.path(), limited(GitCommand::Push { force: false })).unwrap_err().to_string();
        assert!(matching.contains("push.default is matching"), "{matching}");

        let main = String::from_utf8(git(origin.path(), &["log", "-1", "--format=%s", "main"], &[]).unwrap()).unwrap();
        assert_eq!(main.trim(), "first");
    }

    #[test]
    fn a_limited_push_refuses_a_detached_head() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        git(dir.path(), &["switch", "-q", "--detach"], &[]).unwrap();

        let error = run(dir.path(), limited(GitCommand::Push { force: false })).unwrap_err().to_string();

        assert!(error.contains("not on a branch"), "{error}");
    }

    #[test]
    fn pushing_without_a_remote_says_how_to_add_one() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");

        let error = run(dir.path(), GitCommand::Push { force: false }).unwrap_err().to_string();

        assert!(error.contains("git remote add"), "{error}");
    }

    #[test]
    fn staging_and_unstaging_move_a_file_between_the_two_states() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        write(&dir, "a.txt", "two\n");

        run(dir.path(), GitCommand::Stage { paths: vec!["a.txt".into()] }).unwrap();
        assert_eq!(file(&run(dir.path(), GitCommand::Status).unwrap(), "a.txt")["staged"], true);

        run(dir.path(), GitCommand::Unstage { paths: vec!["a.txt".into()] }).unwrap();
        let status = run(dir.path(), GitCommand::Status).unwrap();
        assert_eq!((file(&status, "a.txt")["staged"].clone(), file(&status, "a.txt")["unstaged"].clone()), (json!(false), json!(true)));
    }

    #[test]
    fn stage_all_stages_untracked_files_too() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");

        run(dir.path(), GitCommand::StageAll).unwrap();

        let status = run(dir.path(), GitCommand::Status).unwrap();
        assert_eq!((file(&status, "a.txt")["staged"].clone(), file(&status, "a.txt")["untracked"].clone()), (json!(true), json!(false)));
    }

    #[test]
    fn a_commit_appears_in_the_log_and_undoing_it_leaves_its_changes_staged() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "first");
        write(&dir, "a.txt", "two\n");
        commit_all(&dir, "Second change");

        let log = run(dir.path(), GitCommand::Log { limit: 10 }).unwrap();
        let commits = log.as_array().unwrap();
        assert_eq!(commits.len(), 2);
        assert_eq!((commits[0]["subject"].clone(), commits[0]["author"].clone()), (json!("Second change"), json!("Tester")));
        assert_eq!(commits[0]["hash"].as_str().unwrap().len(), 40);
        assert!(commits[0]["date"].as_str().unwrap().contains('T'));
        assert_eq!(run(dir.path(), GitCommand::Log { limit: 1 }).unwrap().as_array().unwrap().len(), 1);

        let undone = run(dir.path(), GitCommand::UndoLastCommit).unwrap();

        assert_eq!(undone["message"], "Second change");
        assert_eq!(run(dir.path(), GitCommand::Log { limit: 10 }).unwrap().as_array().unwrap().len(), 1);
        assert_eq!(file(&run(dir.path(), GitCommand::Status).unwrap(), "a.txt")["staged"], true);
    }

    #[test]
    fn committing_nothing_returns_gits_own_message() {
        let dir = repository();

        let error = run(dir.path(), GitCommand::Commit { message: "empty".into(), options: CommitOptions::default() }).unwrap_err().to_string();

        assert!(error.contains("nothing to commit"), "{error}");
    }

    #[test]
    fn amending_with_no_message_keeps_the_last_one_and_signoff_adds_the_trailer() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        commit_all(&dir, "First change");
        write(&dir, "a.txt", "two\n");
        run(dir.path(), GitCommand::StageAll).unwrap();

        run(dir.path(), GitCommand::Commit { message: String::new(), options: CommitOptions { amend: true, signoff: true, no_verify: false } }).unwrap();

        let body = String::from_utf8(git(dir.path(), &["log", "--format=%B"], &[]).unwrap()).unwrap();
        assert_eq!(run(dir.path(), GitCommand::Log { limit: 10 }).unwrap().as_array().unwrap().len(), 1);
        assert!(body.starts_with("First change") && body.contains("Signed-off-by: Tester <tester@example.com>"), "{body}");
    }

    #[test]
    fn skipping_hooks_commits_past_a_failing_pre_commit_hook() {
        let dir = repository();
        let hook = dir.path().join(".git/hooks/pre-commit");
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        write(&dir, "a.txt", "one\n");
        run(dir.path(), GitCommand::StageAll).unwrap();

        assert!(run(dir.path(), GitCommand::Commit { message: "blocked".into(), options: CommitOptions::default() }).is_err());
        run(dir.path(), GitCommand::Commit { message: "past the hook".into(), options: CommitOptions { no_verify: true, ..Default::default() } }).unwrap();

        assert_eq!(run(dir.path(), GitCommand::Log { limit: 1 }).unwrap()[0]["subject"], "past the hook");
    }

    #[test]
    fn a_commit_message_is_never_read_as_an_option() {
        let dir = repository();
        write(&dir, "a.txt", "one\n");
        run(dir.path(), GitCommand::StageAll).unwrap();

        run(dir.path(), GitCommand::Commit { message: "--amend; touch pwned".into(), options: CommitOptions::default() }).unwrap();

        let log = run(dir.path(), GitCommand::Log { limit: 1 }).unwrap();
        assert_eq!(log[0]["subject"], "--amend; touch pwned");
        assert!(!dir.path().join("pwned").exists());
    }
}
