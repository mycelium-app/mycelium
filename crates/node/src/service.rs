use anyhow::Result;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::watch;

pub const SERVICE_NAME: &str = "MyceliumNode";
pub const DISPLAY_NAME: &str = "Mycelium node";
pub const DESCRIPTION: &str = "Runs this machine's Mycelium node, whether or not anyone is signed in.";
pub const LOCAL_SERVICE: &str = r"NT AUTHORITY\LocalService";
pub const RESTART_DELAY: Duration = Duration::from_secs(3);
pub const SERVICE_CONNECT_CHECKS: usize = 60;
const PASSED_THROUGH: [&str; 4] = ["MYCELIUM_CLAUDE_ACP", "MYCELIUM_CODEX_ACP", "MYCELIUM_VIBE_ACP", "MYCELIUM_OPENCODE_ACP"];

#[derive(Debug, Clone, PartialEq)]
pub enum Account {
    LocalService,
    Named(String),
}

impl Account {
    pub fn parse(name: Option<&str>) -> Account {
        match name.map(str::trim).filter(|name| !name.is_empty()) {
            None => Account::LocalService,
            Some(name) if name.eq_ignore_ascii_case("LocalService") || name.eq_ignore_ascii_case(LOCAL_SERVICE) => Account::LocalService,
            Some(name) => Account::Named(name.to_string()),
        }
    }

    pub fn logon_name(&self) -> String {
        match self {
            Account::LocalService => LOCAL_SERVICE.to_string(),
            Account::Named(name) if name.contains('\\') || name.contains('@') => name.clone(),
            Account::Named(name) => format!(r".\{name}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServicePlan {
    pub executable: PathBuf,
    pub arguments: Vec<OsString>,
    pub account: Account,
    pub config: PathBuf,
    pub environment: Vec<(String, String)>,
}

pub fn shared_config(program_data: &Path) -> PathBuf {
    program_data.join("Mycelium").join("node.toml")
}

pub fn plan(executable: &Path, account: Account, user_config: &Path, program_data: &Path, environment: impl Fn(&str) -> Option<String>) -> ServicePlan {
    let config = match account {
        Account::LocalService => shared_config(program_data),
        Account::Named(_) => user_config.to_path_buf(),
    };
    let passed = PASSED_THROUGH.iter().filter_map(|name| environment(name).filter(|value| !value.is_empty()).map(|value| (name.to_string(), value)));
    let environment = std::iter::once(("MYCELIUM_NODE_CONFIG".to_string(), config.display().to_string())).chain(passed).collect();

    ServicePlan { executable: executable.to_path_buf(), arguments: ["node", "service", "run"].map(OsString::from).to_vec(), account, config, environment }
}

impl ServicePlan {
    pub fn environment_arguments(&self) -> Vec<String> {
        let block = self.environment.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join(r"\0");

        ["add", &format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{SERVICE_NAME}"), "/v", "Environment", "/t", "REG_MULTI_SZ", "/d", &block, "/f"].map(String::from).to_vec()
    }

    pub fn shared_folder_arguments(&self) -> Option<Vec<String>> {
        let folder = self.config.parent()?;

        (self.account == Account::LocalService).then(|| {
            [&folder.display().to_string(), "/inheritance:r", "/grant:r", "*S-1-5-19:(OI)(CI)M", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"].map(String::from).to_vec()
        })
    }
}

pub fn install_account(requested: Option<&str>, current_user: &str) -> Account {
    Account::parse(Some(requested.unwrap_or(current_user)))
}

pub fn switch_to_service(start: impl FnOnce() -> Result<()>, mut connected: impl FnMut() -> bool, checks: usize, wait: Duration, remove_service: impl FnOnce() -> Result<()>, stop_task: impl FnOnce() -> Result<()>) -> Result<()> {
    if let Err(error) = start() {
        remove_service()?;
        anyhow::bail!("The service did not start, so the node keeps running from the sign-in task: {error:#}");
    }

    for check in 0..checks {
        if connected() {
            return stop_task();
        }

        if check + 1 < checks {
            std::thread::sleep(wait);
        }
    }

    remove_service()?;
    anyhow::bail!("The service's node did not connect within {} seconds, so the service is removed and the node keeps running from the sign-in task.", (wait * checks as u32).as_secs())
}

pub fn task_removal_arguments(task: &str) -> [Vec<String>; 2] {
    [["/End", "/TN", task].map(String::from).to_vec(), ["/Delete", "/TN", task, "/F"].map(String::from).to_vec()]
}

pub fn task_node_stop_arguments(executable: &Path) -> Vec<String> {
    let binary = executable.display().to_string().replace('\'', "''");
    let script = format!(
        "Get-CimInstance Win32_Process -Filter \"Name = 'powershell.exe' or Name = 'mycelium.exe'\" | Where-Object {{ $_.SessionId -ne 0 -and $_.CommandLine -and ($_.CommandLine.Contains('node.ps1') -or ($_.ExecutablePath -eq '{binary}' -and $_.CommandLine -match '\\snode\\s+run(\\s|$)')) }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}"
    );

    ["-NoProfile", "-NonInteractive", "-Command", &script].map(String::from).to_vec()
}

pub fn node_command(executable: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(executable);
    command.args(["node", "run"]).env("MYCELIUM_SUPERVISED", "1").kill_on_drop(true);

    command
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Control {
    Stop,
    Shutdown,
    Preshutdown,
    Interrogate,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Response {
    StopNode,
    ReportStatus,
    NotImplemented,
}

pub fn respond(control: Control) -> Response {
    match control {
        Control::Stop | Control::Shutdown | Control::Preshutdown => Response::StopNode,
        Control::Interrogate => Response::ReportStatus,
        Control::Other => Response::NotImplemented,
    }
}

async fn until_stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stopped| *stopped).await;
}

pub async fn supervise(mut command: impl FnMut() -> tokio::process::Command, mut stop: watch::Receiver<bool>, delay: Duration) -> Result<()> {
    loop {
        if *stop.borrow() {
            return Ok(());
        }

        match command().spawn() {
            Ok(mut child) => {
                tokio::select! {
                    exited = child.wait() => {
                        if let Err(error) = exited {
                            eprintln!("mycelium service: waiting for the node failed: {error}");
                        }
                    }
                    () = until_stopped(&mut stop) => {
                        let _ = child.kill().await;

                        return Ok(());
                    }
                }
            }
            Err(error) => eprintln!("mycelium service: could not start the node: {error}"),
        }

        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            () = until_stopped(&mut stop) => return Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    NotInstalled,
    Installed { running: bool, account: String, automatic: bool },
}

pub fn describe(state: &State) -> String {
    match state {
        State::NotInstalled => "The Mycelium node service is not installed. Install it with: mycelium node service install\n".to_string(),
        State::Installed { running, account, automatic } => format!(
            "The Mycelium node service is {}, as {account}, and {}.\n",
            if *running { "running" } else { "stopped" },
            if *automatic { "starts when Windows starts" } else { "starts only when started by hand" },
        ),
    }
}

#[cfg(windows)]
pub use windows::{install, run, status, uninstall};

#[cfg(windows)]
mod windows {
    use super::*;
    use anyhow::{Context, anyhow, bail};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_service::service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    use windows_service::{define_windows_service, service_dispatcher};

    define_windows_service!(ffi_service_main, service_main);

    pub fn run() -> Result<()> {
        service_dispatcher::start(SERVICE_NAME, ffi_service_main).context("This command is started by Windows as the Mycelium node service, not from a terminal")
    }

    fn service_main(_arguments: Vec<OsString>) {
        if let Err(error) = serve() {
            eprintln!("mycelium service: {error:#}");
        }
    }

    fn status_of(state: ServiceState, exit_code: u32) -> ServiceStatus {
        ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN | ServiceControlAccept::PRESHUTDOWN } else { ServiceControlAccept::empty() },
            exit_code: ServiceExitCode::Win32(exit_code),
            checkpoint: 0,
            wait_hint: Duration::from_secs(10),
            process_id: None,
        }
    }

    fn serve() -> Result<()> {
        let (stopping, stop) = watch::channel(false);
        let handler = move |control: ServiceControl| {
            let control = match control {
                ServiceControl::Stop => Control::Stop,
                ServiceControl::Shutdown => Control::Shutdown,
                ServiceControl::Preshutdown => Control::Preshutdown,
                ServiceControl::Interrogate => Control::Interrogate,
                _ => Control::Other,
            };

            match respond(control) {
                Response::StopNode => {
                    let _ = stopping.send(true);

                    ServiceControlHandlerResult::NoError
                }
                Response::ReportStatus => ServiceControlHandlerResult::NoError,
                Response::NotImplemented => ServiceControlHandlerResult::NotImplemented,
            }
        };
        let handle = service_control_handler::register(SERVICE_NAME, handler)?;
        handle.set_service_status(status_of(ServiceState::Running, 0))?;

        let executable = std::env::current_exe()?;
        let runtime = tokio::runtime::Runtime::new()?;
        let supervised = runtime.block_on(supervise(|| node_command(&executable), stop, RESTART_DELAY));
        handle.set_service_status(status_of(ServiceState::Stopped, if supervised.is_ok() { 0 } else { 1 }))?;

        supervised
    }

    fn program_data() -> PathBuf {
        std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
    }

    fn task_name() -> String {
        std::env::var("MYCELIUM_TASK_NAME").ok().filter(|name| !name.is_empty()).unwrap_or_else(|| DISPLAY_NAME.to_string())
    }

    fn run_tool(program: &str, arguments: &[String]) -> Result<bool> {
        let status = std::process::Command::new(program).args(arguments).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().with_context(|| format!("Could not run {program}"))?;

        Ok(status.success())
    }

    pub fn install(account: Option<String>) -> Result<()> {
        let current_user = format!(r"{}\{}", std::env::var("USERDOMAIN").unwrap_or_else(|_| ".".into()), std::env::var("USERNAME").context("Could not tell which user is installing the service")?);
        let account = install_account(account.as_deref(), &current_user);
        let user_config = crate::config::config_path();
        let plan = plan(&std::env::current_exe()?, account, &user_config, &program_data(), |name| std::env::var(name).ok());

        if !plan.config.exists() {
            if !user_config.exists() {
                bail!("This node has not joined a control plane yet. Join it first with: mycelium node join <control plane url>");
            }

            std::fs::create_dir_all(plan.config.parent().unwrap_or(Path::new(".")))?;
            std::fs::copy(&user_config, &plan.config).with_context(|| format!("Could not copy {} to {}", user_config.display(), plan.config.display()))?;
        }

        if let Some(arguments) = plan.shared_folder_arguments()
            && !run_tool("icacls", &arguments)?
        {
            bail!("Could not give the LocalService account access to {}. Run this from an administrator terminal.", plan.config.display());
        }

        let password = match &plan.account {
            Account::LocalService => None,
            Account::Named(_) => {
                grant_service_logon(&plan.account.logon_name())?;

                Some(read_password(&plan.account.logon_name())?)
            }
        };
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE).context("Could not reach the Windows service manager. Run this from an administrator terminal.")?;
        let info = ServiceInfo {
            name: OsString::from(SERVICE_NAME),
            display_name: OsString::from(DISPLAY_NAME),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: plan.executable.clone(),
            launch_arguments: plan.arguments.clone(),
            dependencies: vec![],
            account_name: Some(OsString::from(plan.account.logon_name())),
            account_password: password.map(OsString::from),
        };
        let service = manager.create_service(&info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE).context("Could not create the Mycelium node service. It may already be installed: check with mycelium node service status")?;
        service.set_description(DESCRIPTION)?;
        let restart = ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(5) };
        service.update_failure_actions(ServiceFailureActions { reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)), reboot_msg: None, command: None, actions: Some(vec![restart.clone(), restart.clone(), restart]) })?;

        if !run_tool("reg", &plan.environment_arguments())? {
            bail!("Could not store the node's settings for the service.");
        }

        let state_dir = crate::config::NodeConfig::load(&plan.config)?.state_dir;
        let service_node_connected = || {
            let service_pid = service.query_status().ok().and_then(|status| status.process_id);
            let status = std::fs::read_to_string(crate::daemon::status_file_path(&state_dir)).ok().and_then(|text| serde_json::from_str::<crate::daemon::StatusFile>(&text).ok());

            match (service_pid, status) {
                (Some(service_pid), Some(status)) => status.connected && crate::commands::running_processes().get(&status.pid).is_some_and(|node| node.parent == service_pid),
                _ => false,
            }
        };
        let remove_service = || {
            let _ = service.stop();
            service.delete().context("Could not remove the service that did not come up")
        };
        let stop_task = || {
            for arguments in task_removal_arguments(&task_name()).into_iter().rev() {
                run_tool("schtasks", &arguments)?;
            }

            run_tool("powershell.exe", &task_node_stop_arguments(&plan.executable)).map(drop)
        };
        switch_to_service(|| service.start(&[] as &[&OsStr]).map_err(anyhow::Error::from), service_node_connected, SERVICE_CONNECT_CHECKS, Duration::from_secs(1), remove_service, stop_task)?;
        println!("The Mycelium node now runs as a Windows service, as {}, and starts when Windows starts. The sign-in task is removed.", plan.account.logon_name());

        Ok(())
    }

    pub fn uninstall() -> Result<()> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).context("Could not reach the Windows service manager. Run this from an administrator terminal.")?;
        let service = manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE).context("The Mycelium node service is not installed")?;

        if service.query_status()?.current_state != ServiceState::Stopped {
            service.stop()?;

            for _ in 0..30 {
                if service.query_status()?.current_state == ServiceState::Stopped {
                    break;
                }

                std::thread::sleep(Duration::from_secs(1));
            }
        }

        service.delete()?;
        println!("The Mycelium node service is removed. Run install.ps1 again to start the node when you sign in instead.");

        Ok(())
    }

    pub fn status() -> Result<()> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let state = match manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG) {
            Err(_) => State::NotInstalled,
            Ok(service) => {
                let config = service.query_config()?;

                State::Installed {
                    running: service.query_status()?.current_state == ServiceState::Running,
                    account: config.account_name.map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "LocalSystem".to_string()),
                    automatic: config.start_type == ServiceStartType::AutoStart,
                }
            }
        };
        print!("{}", describe(&state));

        Ok(())
    }

    fn wide(text: &str) -> Vec<u16> {
        OsStr::new(text).encode_wide().chain([0]).collect()
    }

    fn read_password(account: &str) -> Result<String> {
        use std::io::{BufRead, Write};
        use windows_sys::Win32::System::Console::{ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode};

        print!("Windows password for {account}: ");
        std::io::stdout().flush()?;

        let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        let mut mode = 0;
        let hidden = unsafe { GetConsoleMode(input, &mut mode) } != 0 && unsafe { SetConsoleMode(input, mode & !ENABLE_ECHO_INPUT) } != 0;
        let mut password = String::new();
        let read = std::io::stdin().lock().read_line(&mut password);

        if hidden {
            unsafe { SetConsoleMode(input, mode) };
            println!();
        }

        read?;

        let password = password.trim_end_matches(['\r', '\n']).to_string();

        if password.is_empty() {
            bail!("Enter the Windows password of {account}, so the service can sign in as it.");
        }

        Ok(password)
    }

    fn grant_service_logon(account: &str) -> Result<()> {
        use windows_sys::Win32::Security::Authentication::Identity::{LSA_OBJECT_ATTRIBUTES, LSA_UNICODE_STRING, LsaAddAccountRights, LsaClose, LsaNtStatusToWinError, LsaOpenPolicy, POLICY_CREATE_ACCOUNT, POLICY_LOOKUP_NAMES};
        use windows_sys::Win32::Security::{LookupAccountNameW, SID_NAME_USE};

        let name = wide(account);
        let mut sid_size = 0u32;
        let mut domain_size = 0u32;
        let mut kind: SID_NAME_USE = 0;
        unsafe { LookupAccountNameW(null(), name.as_ptr(), null_mut(), &mut sid_size, null_mut(), &mut domain_size, &mut kind) };

        if sid_size == 0 {
            bail!("There is no Windows account named {account}.");
        }

        let mut sid = vec![0u8; sid_size as usize];
        let mut domain = vec![0u16; domain_size as usize];

        if unsafe { LookupAccountNameW(null(), name.as_ptr(), sid.as_mut_ptr().cast(), &mut sid_size, domain.as_mut_ptr(), &mut domain_size, &mut kind) } == 0 {
            bail!("Could not look up the Windows account {account}: {}", std::io::Error::last_os_error());
        }

        let attributes: LSA_OBJECT_ATTRIBUTES = unsafe { std::mem::zeroed() };
        let mut policy = 0;
        let opened = unsafe { LsaOpenPolicy(null(), &attributes, (POLICY_CREATE_ACCOUNT | POLICY_LOOKUP_NAMES) as u32, &mut policy) };

        if opened != 0 {
            bail!("Could not open the local security policy: {}. Run this from an administrator terminal.", std::io::Error::from_raw_os_error(unsafe { LsaNtStatusToWinError(opened) } as i32));
        }

        let mut right: Vec<u16> = "SeServiceLogonRight".encode_utf16().collect();
        let right = LSA_UNICODE_STRING { Length: (right.len() * 2) as u16, MaximumLength: (right.len() * 2) as u16, Buffer: right.as_mut_ptr() };
        let added = unsafe { LsaAddAccountRights(policy, sid.as_mut_ptr().cast(), &right, 1) };
        unsafe { LsaClose(policy) };

        if added != 0 {
            return Err(anyhow!("Could not let {account} sign in as a service: {}", std::io::Error::from_raw_os_error(unsafe { LsaNtStatusToWinError(added) } as i32)));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passed(name: &str) -> Option<String> {
        (name == "MYCELIUM_CLAUDE_ACP").then(|| r"C:\Tools\claude-acp.cmd".to_string())
    }

    #[test]
    fn the_service_runs_the_installed_binary_as_node_service_run() {
        let plan = plan(Path::new(r"C:\Programs\Mycelium\mycelium.exe"), Account::LocalService, Path::new(r"C:\Users\sam\AppData\Roaming\mycelium\node.toml"), Path::new(r"C:\ProgramData"), passed);

        assert_eq!(plan.executable, Path::new(r"C:\Programs\Mycelium\mycelium.exe"));
        assert_eq!(plan.arguments, ["node", "service", "run"].map(OsString::from));
    }

    #[test]
    fn local_service_reads_a_shared_copy_of_the_config_and_a_named_account_reads_its_own() {
        let user_config = Path::new(r"C:\Users\sam\AppData\Roaming\mycelium\node.toml");
        let local = plan(Path::new("mycelium.exe"), Account::LocalService, user_config, Path::new(r"C:\ProgramData"), passed);
        let named = plan(Path::new("mycelium.exe"), Account::Named("sam".into()), user_config, Path::new(r"C:\ProgramData"), passed);

        assert_eq!(local.config, Path::new(r"C:\ProgramData").join("Mycelium").join("node.toml"));
        assert_eq!(named.config, user_config);
        assert_eq!(local.environment[0], ("MYCELIUM_NODE_CONFIG".to_string(), local.config.display().to_string()));
        assert_eq!(named.environment[0], ("MYCELIUM_NODE_CONFIG".to_string(), user_config.display().to_string()));
    }

    #[test]
    fn the_service_environment_carries_the_config_and_the_agent_adapters_set_at_install() {
        let plan = plan(Path::new("mycelium.exe"), Account::Named("sam".into()), Path::new(r"C:\node.toml"), Path::new(r"C:\ProgramData"), passed);

        assert_eq!(
            plan.environment_arguments(),
            ["add", r"HKLM\SYSTEM\CurrentControlSet\Services\MyceliumNode", "/v", "Environment", "/t", "REG_MULTI_SZ", "/d", r"MYCELIUM_NODE_CONFIG=C:\node.toml\0MYCELIUM_CLAUDE_ACP=C:\Tools\claude-acp.cmd", "/f"]
        );
    }

    #[test]
    fn only_local_service_gets_its_config_folder_shared_with_it() {
        let local = plan(Path::new("mycelium.exe"), Account::LocalService, Path::new("node.toml"), Path::new("data"), passed);
        let named = plan(Path::new("mycelium.exe"), Account::Named("sam".into()), Path::new("node.toml"), Path::new("data"), passed);

        assert_eq!(local.shared_folder_arguments().unwrap(), [Path::new("data").join("Mycelium").display().to_string().as_str(), "/inheritance:r", "/grant:r", "*S-1-5-19:(OI)(CI)M", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"]);
        assert_eq!(named.shared_folder_arguments(), None);
    }

    #[test]
    fn accounts_sign_in_as_local_service_a_local_user_or_a_domain_user() {
        assert_eq!(Account::parse(None).logon_name(), r"NT AUTHORITY\LocalService");
        assert_eq!(Account::parse(Some("localservice")).logon_name(), r"NT AUTHORITY\LocalService");
        assert_eq!(Account::parse(Some("sam")).logon_name(), r".\sam");
        assert_eq!(Account::parse(Some(r"ATLAS\sam")).logon_name(), r"ATLAS\sam");
        assert_eq!(Account::parse(Some("sam@example.com")).logon_name(), "sam@example.com");
    }

    #[test]
    fn a_service_whose_node_never_connects_is_removed_and_the_sign_in_task_keeps_running() {
        let stopped = std::cell::Cell::new(false);
        let removed = std::cell::Cell::new(false);

        let refused = switch_to_service(|| Ok(()), || false, 3, Duration::ZERO, || { removed.set(true); Ok(()) }, || { stopped.set(true); Ok(()) }).unwrap_err();

        assert!(!stopped.get(), "the sign-in task was stopped before the service connected");
        assert!(removed.get());
        assert!(refused.to_string().contains("keeps running from the sign-in task"), "{refused}");
    }

    #[test]
    fn a_service_that_does_not_start_is_removed_and_the_sign_in_task_keeps_running() {
        let stopped = std::cell::Cell::new(false);
        let removed = std::cell::Cell::new(false);

        let refused = switch_to_service(|| Err(anyhow::anyhow!("Access is denied.")), || true, 3, Duration::ZERO, || { removed.set(true); Ok(()) }, || { stopped.set(true); Ok(()) }).unwrap_err();

        assert!(!stopped.get());
        assert!(removed.get());
        assert!(refused.to_string().contains("Access is denied."), "{refused}");
    }

    #[test]
    fn the_sign_in_task_stops_only_once_the_service_node_has_connected() {
        let checks = std::cell::Cell::new(0);
        let stopped_after = std::cell::Cell::new(None);

        switch_to_service(|| Ok(()), || { checks.set(checks.get() + 1); checks.get() == 2 }, 5, Duration::ZERO, || Ok(()), || { stopped_after.set(Some(checks.get())); Ok(()) }).unwrap();

        assert_eq!(stopped_after.get(), Some(2));
    }

    #[test]
    fn the_service_runs_as_the_installing_user_unless_another_account_is_named() {
        assert_eq!(install_account(None, r"ATLAS\sam"), Account::Named(r"ATLAS\sam".into()));
        assert_eq!(install_account(Some("LocalService"), r"ATLAS\sam"), Account::LocalService);
        assert_eq!(install_account(Some("alex"), r"ATLAS\sam"), Account::Named("alex".into()));
    }

    #[test]
    fn stopping_the_sign_in_node_spares_the_service_node_in_session_zero() {
        let script = task_node_stop_arguments(Path::new(r"C:\Programs\Mycelium\mycelium.exe")).pop().unwrap();

        assert!(script.contains("$_.SessionId -ne 0"), "{script}");
    }

    #[test]
    fn installing_the_service_ends_and_deletes_the_sign_in_task() {
        assert_eq!(task_removal_arguments("Mycelium node"), [vec!["/End", "/TN", "Mycelium node"], vec!["/Delete", "/TN", "Mycelium node", "/F"]]);
    }

    #[test]
    fn the_supervised_node_runs_node_run_and_knows_it_is_supervised() {
        let command = node_command(Path::new(r"C:\Programs\Mycelium\mycelium.exe"));
        let command = command.as_std();

        assert_eq!(command.get_program(), r"C:\Programs\Mycelium\mycelium.exe");
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["node", "run"]);
        assert!(command.get_envs().any(|(name, value)| name == "MYCELIUM_SUPERVISED" && value == Some("1".as_ref())));
    }

    #[test]
    fn stop_shutdown_and_preshutdown_stop_the_node_and_other_controls_do_not() {
        assert_eq!(respond(Control::Stop), Response::StopNode);
        assert_eq!(respond(Control::Shutdown), Response::StopNode);
        assert_eq!(respond(Control::Preshutdown), Response::StopNode);
        assert_eq!(respond(Control::Interrogate), Response::ReportStatus);
        assert_eq!(respond(Control::Other), Response::NotImplemented);
    }

    #[test]
    fn status_says_whether_the_service_is_installed_running_and_as_whom() {
        assert_eq!(describe(&State::NotInstalled), "The Mycelium node service is not installed. Install it with: mycelium node service install\n");
        assert_eq!(
            describe(&State::Installed { running: true, account: LOCAL_SERVICE.into(), automatic: true }),
            "The Mycelium node service is running, as NT AUTHORITY\\LocalService, and starts when Windows starts.\n"
        );
    }

    #[cfg(unix)]
    fn counting(log: &Path, script: &str) -> impl FnMut() -> tokio::process::Command + use<> {
        let script = format!("echo started >> '{}'; {script}", log.display());

        move || {
            let mut command = tokio::process::Command::new("sh");
            command.args(["-c", &script]).kill_on_drop(true);

            command
        }
    }

    #[cfg(unix)]
    fn starts(log: &Path) -> usize {
        std::fs::read_to_string(log).map(|text| text.lines().count()).unwrap_or(0)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_node_that_exits_is_started_again_until_the_service_is_stopped() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("starts");
        let (stopping, stop) = watch::channel(false);
        let supervised = tokio::spawn(supervise(counting(&log, "exit 0"), stop, Duration::from_millis(10)));

        tokio::time::timeout(Duration::from_secs(10), async {
            while starts(&log) < 3 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        stopping.send(true).unwrap();

        tokio::time::timeout(Duration::from_secs(10), supervised).await.unwrap().unwrap().unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stopping_the_service_stops_a_running_node_at_once() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("starts");
        let (stopping, stop) = watch::channel(false);
        let supervised = tokio::spawn(supervise(counting(&log, "exec sleep 600"), stop, Duration::from_millis(10)));

        tokio::time::timeout(Duration::from_secs(10), async {
            while starts(&log) < 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        stopping.send(true).unwrap();

        tokio::time::timeout(Duration::from_secs(5), supervised).await.unwrap().unwrap().unwrap();
        assert_eq!(starts(&log), 1);
    }
}
