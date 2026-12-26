use mycelium_keeper::sandbox::Rules;
use std::path::{Path, PathBuf};

const PRIVATE_IN_HOME: [&str; 15] = [
    ".ssh",
    ".gnupg",
    ".netrc",
    ".git-credentials",
    ".config/git/credentials",
    ".config/gh",
    ".config/glab-cli",
    ".docker/config.json",
    ".claude",
    ".claude.json",
    ".codex",
    ".vibe",
    ".config/opencode",
    ".local/share/opencode",
    ".aws",
];

const CACHES_IN_HOME: [&str; 4] = [".cache", ".npm", ".cargo/registry", ".cargo/git"];

pub struct Places<'a> {
    pub home: &'a Path,
    pub state_dir: &'a Path,
    pub config_file: &'a Path,
    pub workspace: &'a Path,
    pub session_dir: &'a Path,
    pub account_dir: &'a Path,
}

pub fn rules(places: &Places, docker: bool) -> Rules {
    let mut hidden: Vec<PathBuf> = PRIVATE_IN_HOME.iter().map(|path| places.home.join(path)).collect();
    hidden.push(places.state_dir.to_path_buf());
    hidden.extend(places.config_file.parent().map(Path::to_path_buf));

    let mut writable = vec![places.workspace.to_path_buf(), places.session_dir.to_path_buf(), places.account_dir.to_path_buf(), std::env::temp_dir(), PathBuf::from("/dev")];

    if places.account_dir == places.home.join(".claude") {
        writable.push(places.home.join(".claude.json"));
    }

    writable.extend(CACHES_IN_HOME.iter().map(|path| places.home.join(path)));

    Rules { hidden: hidden.into_iter().map(resolved).collect(), readable: vec![resolved(places.state_dir.join("tools")), resolved(crate::firewall::authority::public_folder(places.state_dir))], writable: writable.into_iter().map(resolved).collect(), docker }
}

fn resolved(path: PathBuf) -> PathBuf {
    path.canonicalize().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::{Places, rules};
    use std::path::Path;

    #[test]
    fn a_team_agent_sees_its_own_account_and_workspace_and_none_of_the_logins_keys_or_node_state() {
        let home = Path::new("/home/sam");
        let state = home.join(".local/state/mycelium");
        let account = state.join("accounts/claude/account-1");
        let places = Places { home, state_dir: &state, config_file: &home.join(".config/mycelium/node.toml"), workspace: &home.join("projects/harbour"), session_dir: &state.join("sessions/s1"), account_dir: &account };

        let rules = rules(&places, false);

        for private in [".ssh", ".config/gh", ".config/glab-cli", ".git-credentials", ".config/git/credentials", ".claude", ".codex", ".config/mycelium", ".local/state/mycelium"] {
            assert!(rules.hidden.contains(&home.join(private)), "{private} is not hidden");
        }

        assert!(rules.writable.contains(&account) && rules.writable.contains(&home.join("projects/harbour")) && rules.writable.contains(&state.join("sessions/s1")));
        assert!(!rules.writable.contains(&home.to_path_buf()) && !rules.writable.contains(&home.join(".claude.json")));
        assert!(!rules.docker);
        assert_eq!(rules.readable, vec![state.join("tools"), state.join("firewall/public")]);
    }

    #[test]
    fn the_default_claude_account_may_write_its_own_settings_file() {
        let home = Path::new("/home/sam");
        let state = home.join(".local/state/mycelium");
        let places = Places { home, state_dir: &state, config_file: &home.join(".config/mycelium/node.toml"), workspace: &home.join("projects/harbour"), session_dir: &state.join("sessions/s1"), account_dir: &home.join(".claude") };

        let rules = rules(&places, false);

        assert!(rules.writable.contains(&home.join(".claude")) && rules.writable.contains(&home.join(".claude.json")));
    }
}
