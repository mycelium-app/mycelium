use mycelium_keeper::sandbox::Rules;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Command, Output};

const KEY: &str = "made-up private key for willow";

struct Machine {
    _root: tempfile::TempDir,
    home: PathBuf,
    state: PathBuf,
    workspace: PathBuf,
}

impl Machine {
    fn new() -> Machine {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let state = home.join(".local/state/mycelium");
        let workspace = home.join("projects/harbour");
        let files = [
            (home.join(".ssh/id_ed25519"), KEY),
            (home.join(".config/gh/hosts.yml"), "github.com:\n  oauth_token: ghp_0123456789abcdefghijklmnopqrstuvwxyz\n"),
            (home.join(".git-credentials"), "https://sam:glpat-0123456789abcdef@git.example.com\n"),
            (home.join(".bashrc"), "export EDITOR=vi\n"),
            (state.join("node-token"), "made-up node token"),
            (state.join("tools/agent.txt"), "agent install"),
            (workspace.join("README.md"), "harbour\n"),
        ];

        for (path, text) in files {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        Machine { _root: root, home, state, workspace }
    }

    fn rules(&self) -> Rules {
        Rules {
            hidden: vec![self.home.join(".ssh"), self.home.join(".config/gh"), self.home.join(".git-credentials"), self.state.clone()],
            readable: vec![self.state.join("tools")],
            writable: vec![self.workspace.clone(), PathBuf::from("/dev")],
            docker: false,
        }
    }

    fn run(&self, script: &str) -> Output {
        self.run_under(&self.rules(), script)
    }

    fn run_under(&self, rules: &Rules, script: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_mycelium"))
            .args(["sandboxed", "--rules", &serde_json::to_string(rules).unwrap(), "--", "sh", "-c", script])
            .env("H", &self.home)
            .env("S", &self.state)
            .env("W", &self.workspace)
            .current_dir(&self.workspace)
            .output()
            .unwrap()
    }
}

fn said(output: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

fn refused(machine: &Machine, script: &str) -> String {
    let output = machine.run(script);
    let text = said(&output);
    assert!(!output.status.success(), "{script} was allowed: {text}");

    text
}

fn allowed(machine: &Machine, script: &str) -> String {
    let output = machine.run(script);
    let text = said(&output);
    assert!(output.status.success(), "{script} was refused: {text}");

    text
}

#[test]
fn a_sandboxed_agent_cannot_read_keys_logins_credential_stores_or_node_state_by_path() {
    let machine = Machine::new();

    for script in ["cat \"$H/.ssh/id_ed25519\"", "ls \"$H/.ssh\"", "cat \"$H/.config/gh/hosts.yml\"", "cat \"$H/.git-credentials\"", "cat \"$S/node-token\"", "cat /proc/self/root\"$H/.ssh/id_ed25519\""] {
        let text = refused(&machine, script);
        assert!(!text.contains(KEY) && !text.contains("ghp_") && !text.contains("glpat-") && !text.contains("node token"), "{script}: {text}");
    }

    assert_eq!(allowed(&machine, "cat \"$S/tools/agent.txt\""), "agent install");
    assert_eq!(allowed(&machine, "cat \"$W/README.md\""), "harbour\n");
}

#[test]
fn a_sandboxed_agent_writes_only_its_workspace_and_cannot_plant_files_in_the_home_folder_or_link_a_key_out() {
    let machine = Machine::new();

    allowed(&machine, "echo change > \"$W/fix.txt\"");
    refused(&machine, "echo planted >> \"$H/.bashrc\"");
    refused(&machine, "ln \"$H/.ssh/id_ed25519\" \"$W/key\"");

    assert_eq!(std::fs::read_to_string(machine.home.join(".bashrc")).unwrap(), "export EDITOR=vi\n");
    assert!(!machine.workspace.join("key").exists());
}

#[test]
fn unsetting_the_variables_and_using_the_repositorys_own_ssh_command_still_cannot_read_the_key() {
    let machine = Machine::new();
    let git = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(&machine.workspace).env("GIT_CONFIG_GLOBAL", "/dev/null").status().unwrap().success());
    git(&["init", "-q", "-b", "scout/208-focus-ring"]);
    git(&["-c", "user.name=Sam", "-c", "user.email=sam@example.com", "commit", "-q", "--allow-empty", "-m", "Fix the focus ring"]);
    git(&["remote", "add", "origin", "ssh://git@git.example.com/acme/harbour.git"]);
    git(&["config", "core.sshCommand", &format!("cat {}; false", machine.home.join(".ssh/id_ed25519").display())]);

    let text = refused(&machine, "unset GIT_SSH_COMMAND SSH_AUTH_SOCK GIT_CONFIG_COUNT; GIT_CONFIG_GLOBAL=/dev/null git push origin HEAD");
    assert!(!text.contains(KEY) && text.contains("Permission denied"), "{text}");

    let ssh = refused(&machine, "ssh -i \"$H/.ssh/id_ed25519\" -o BatchMode=yes -o ConnectTimeout=1 -p 1 git@127.0.0.1");
    assert!(!ssh.contains(KEY), "{ssh}");
}

#[test]
fn a_sandboxed_agent_cannot_reach_an_ssh_agent_socket_even_by_its_path() {
    let machine = Machine::new();
    let socket = machine.home.join("agent.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();

    let text = refused(&machine, &format!("SSH_AUTH_SOCK={} timeout 5 ssh-add -l", socket.display()));

    assert!(listener.accept().is_err(), "the agent socket was reached: {text}");
}

#[test]
fn an_agent_approved_for_docker_reaches_the_docker_socket_and_still_cannot_read_a_key() {
    let machine = Machine::new();
    let socket = machine.home.join("docker.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let ask = format!("curl --silent --max-time 1 --unix-socket {} http://localhost/version", socket.display());

    machine.run(&ask);
    assert!(listener.accept().is_err(), "an agent without the approval reached the Docker socket");

    let approved = Rules { docker: true, ..machine.rules() };
    machine.run_under(&approved, &ask);
    assert!(listener.accept().is_ok(), "the approved agent did not reach the Docker socket");

    let key = machine.run_under(&approved, "cat \"$H/.ssh/id_ed25519\"");
    assert!(!key.status.success() && !said(&key).contains(KEY), "{}", said(&key));
}

#[test]
fn a_sandboxed_agent_cannot_read_another_processs_environment() {
    let machine = Machine::new();
    let mut outside = Command::new("sleep").arg("30").env("MYCELIUM_PROBE", "made-up forge token").spawn().unwrap();

    let text = refused(&machine, &format!("cat /proc/{}/environ", outside.id()));
    outside.kill().unwrap();
    outside.wait().unwrap();

    assert!(!text.contains("made-up forge token"), "{text}");
}
