use anyhow::{Result, anyhow, bail};
use sha2::{Digest, Sha256};
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const NIX_MESSAGE: &str = "This node was installed by Nix; update it through the flake";

pub fn is_current(own: &str, wanted: &str) -> bool {
    let Some(own) = numbers(own) else {
        return false;
    };
    let Some(wanted) = numbers(wanted) else {
        return true;
    };

    own >= wanted
}

fn numbers(version: &str) -> Option<Vec<u64>> {
    let release = version.trim().trim_start_matches('v').split(['-', '+']).next()?;

    release.split('.').map(|part| part.parse().ok()).collect()
}

pub fn asset_name(os: &str, arch: &str) -> Result<String> {
    match (os, arch) {
        ("linux", "x86_64") => Ok("mycelium-linux-x86_64".into()),
        ("windows", "aarch64") => Ok("mycelium-windows-arm64.exe".into()),
        ("macos", "aarch64") => Ok("mycelium-macos-arm64".into()),
        _ => Err(anyhow!("No build for {os} {arch}")),
    }
}

pub async fn install(client: &reqwest::Client, releases_url: &str, version: &str, asset: &str, target: &Path) -> Result<()> {
    let base = format!("{}/{version}/{asset}", releases_url.trim_end_matches('/'));
    let binary = download(client, &base).await?;
    let checksum = download(client, &format!("{base}.sha256")).await?;
    let expected = String::from_utf8_lossy(&checksum).split_whitespace().next().unwrap_or_default().to_lowercase();
    let actual: String = Sha256::digest(&binary).iter().map(|byte| format!("{byte:02x}")).collect();

    if expected != actual {
        bail!("The download of {asset} {version} did not match its checksum, so it was not installed.");
    }

    swap(&binary, target).map_err(|error| match error.kind() {
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => anyhow!(NIX_MESSAGE),
        _ => anyhow!("Could not replace {}: {error}", target.display()),
    })
}

pub fn running_binary() -> Result<PathBuf> {
    std::env::current_exe().map_err(|error| anyhow!("Could not find the running binary: {error}"))
}

#[cfg(unix)]
pub fn relaunch(target: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt;

    let error = std::process::Command::new(target).args(std::env::args_os().skip(1)).exec();

    Err(anyhow!("Could not start {}: {error}", target.display()))
}

#[cfg(windows)]
pub fn relaunch(target: &Path) -> Result<()> {
    if std::env::var_os("MYCELIUM_SUPERVISED").is_some() {
        return Ok(());
    }

    std::process::Command::new(target)
        .args(std::env::args_os().skip(1))
        .spawn()
        .map(drop)
        .map_err(|error| anyhow!("Could not start {}: {error}", target.display()))
}

async fn download(client: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let response = client.get(url).send().await.map_err(|error| anyhow!("Could not download {url}: {error}"))?;

    if !response.status().is_success() {
        bail!("Could not download {url}: it answered {}", response.status());
    }

    let bytes = response.bytes().await.map_err(|error| anyhow!("Could not download {url}: {error}"))?;

    Ok(bytes.to_vec())
}

fn beside(target: &Path, suffix: &str) -> PathBuf {
    let mut path = target.as_os_str().to_owned();
    path.push(suffix);

    PathBuf::from(path)
}

fn swap(binary: &[u8], target: &Path) -> std::io::Result<()> {
    let staged = beside(target, ".new");

    std::fs::write(&staged, binary)?;
    #[cfg(unix)]
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;

    #[cfg(windows)]
    let renamed = replace_running(&staged, target);
    #[cfg(not(windows))]
    let renamed = std::fs::rename(&staged, target);

    if renamed.is_err() {
        let _ = std::fs::remove_file(&staged);
    }

    renamed
}

#[cfg(windows)]
fn replace_running(staged: &Path, target: &Path) -> std::io::Result<()> {
    let previous = beside(target, ".old");
    let _ = std::fs::remove_file(&previous);

    std::fs::rename(target, &previous)?;
    let renamed = std::fs::rename(staged, target);

    if renamed.is_err() {
        let _ = std::fs::rename(&previous, target);
    }

    renamed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_current_by_number_not_by_text() {
        assert!(is_current("v0.1.10", "v0.1.9"));
        assert!(is_current("0.2.0", "v0.2.0"));
        assert!(!is_current("v0.1.9", "v0.1.10"));
    }

    #[test]
    fn only_linux_x86_64_windows_arm64_and_macos_arm64_have_a_build() {
        assert_eq!(asset_name("linux", "x86_64").unwrap(), "mycelium-linux-x86_64");
        assert_eq!(asset_name("windows", "aarch64").unwrap(), "mycelium-windows-arm64.exe");
        assert_eq!(asset_name("windows", "x86_64").unwrap_err().to_string(), "No build for windows x86_64");
        assert_eq!(asset_name("macos", "aarch64").unwrap(), "mycelium-macos-arm64");
        assert_eq!(asset_name("macos", "x86_64").unwrap_err().to_string(), "No build for macos x86_64");
    }
}
