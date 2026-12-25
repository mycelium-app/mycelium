use crate::config::{create_private_directory, write_private_file_at};
use anyhow::{Context, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, TimeDelta, Utc};
use rcgen::{BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rustls::ServerConfig;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};

const AUTHORITY_NAME: &str = "Mycelium firewall on this node";
const AUTHORITY_YEARS: i64 = 10;
const HOST_CERTIFICATE_DAYS: i64 = 90;
const HOST_CERTIFICATE_RENEWAL: TimeDelta = TimeDelta::days(30);
const MOST_HOSTS_KEPT: usize = 2048;
const PEM_LINE: usize = 64;

struct MadeFor {
    at: DateTime<Utc>,
    config: Arc<ServerConfig>,
}

pub struct Authority {
    issuer: Issuer<'static, KeyPair>,
    host_key: KeyPair,
    certificate: String,
    made: Mutex<HashMap<String, MadeFor>>,
    folder: PathBuf,
}

pub fn public_folder(state_dir: &Path) -> PathBuf {
    state_dir.join("firewall").join("public")
}

impl Authority {
    pub fn open(state_dir: &Path, extra: Option<&str>) -> Result<Authority> {
        let private = state_dir.join("firewall");
        let folder = public_folder(state_dir);
        create_private_directory(&private)?;
        create_private_directory(&folder)?;

        let key_file = private.join("ca-key.pem");
        let kept = std::fs::read_to_string(&key_file).ok().zip(std::fs::read_to_string(folder.join("ca.pem")).ok());
        let kept = kept.and_then(|(key, certificate)| Some((KeyPair::from_pem(&key).ok()?, certificate)));
        let (key, certificate) = match kept {
            Some(kept) => kept,
            None => {
                let key = KeyPair::generate().context("make the firewall's key")?;
                let certificate = authority_params(Utc::now())?.self_signed(&key).context("make the firewall's certificate")?.pem();
                write_private_file_at(&key_file, key.serialize_pem().as_bytes(), false)?;
                write_private_file_at(&folder.join("ca.pem"), certificate.as_bytes(), false)?;

                (key, certificate)
            }
        };

        let trusted = rustls_native_certs::load_native_certs();

        if trusted.certs.is_empty() {
            tracing::warn!("this node has no system certificates, so agents trust only the firewall's own");
        }

        let system: String = trusted.certs.iter().map(|root| pem(root)).collect();
        let bundle = format!("{system}{}{certificate}", extra.unwrap_or_default());
        write_private_file_at(&folder.join("ca-bundle.pem"), bundle.as_bytes(), false)?;

        Ok(Authority { issuer: Issuer::new(authority_params(Utc::now())?, key), host_key: KeyPair::generate()?, certificate, made: Mutex::default(), folder })
    }

    pub fn certificate(&self) -> &str {
        &self.certificate
    }

    pub fn certificate_file(&self) -> PathBuf {
        self.folder.join("ca.pem")
    }

    pub fn bundle_file(&self) -> PathBuf {
        self.folder.join("ca-bundle.pem")
    }

    pub fn server_config(&self, host: &str, now: DateTime<Utc>) -> Result<Arc<ServerConfig>> {
        let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
        let mut made = self.made.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some(kept) = made.get(&host).filter(|kept| now - kept.at < HOST_CERTIFICATE_RENEWAL) {
            return Ok(kept.config.clone());
        }

        let start = OffsetDateTime::from_unix_timestamp(now.timestamp())?;
        let mut params = CertificateParams::new(vec![host.clone()])?;
        params.distinguished_name = named(AUTHORITY_NAME);
        params.not_before = start - Duration::days(1);
        params.not_after = start + Duration::days(HOST_CERTIFICATE_DAYS);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.use_authority_key_identifier_extension = true;

        let certificate = params.signed_by(&self.host_key, &self.issuer)?;
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.host_key.serialize_der()));
        let mut config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], key)?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let config = Arc::new(config);

        if made.len() >= MOST_HOSTS_KEPT {
            made.clear();
        }

        made.insert(host, MadeFor { at: now, config: config.clone() });

        Ok(config)
    }
}

pub fn extra_certificates() -> Option<String> {
    let file = std::env::var_os("NODE_EXTRA_CA_CERTS")?;
    let text = std::fs::read_to_string(file).ok()?;

    Some(format!("{}\n", text.trim_end()))
}

fn authority_params(now: DateTime<Utc>) -> Result<CertificateParams> {
    let start = OffsetDateTime::from_unix_timestamp(now.timestamp())?;
    let mut params = CertificateParams::new(Vec::<String>::new())?;
    params.distinguished_name = named(AUTHORITY_NAME);
    params.not_before = start - Duration::days(1);
    params.not_after = start + Duration::days(365 * AUTHORITY_YEARS);
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];

    Ok(params)
}

fn named(name: &str) -> DistinguishedName {
    let mut distinguished = DistinguishedName::new();
    distinguished.push(DnType::CommonName, name);

    distinguished
}

fn pem(certificate: &[u8]) -> String {
    let encoded = STANDARD.encode(certificate);
    let lines: Vec<&str> = (0..encoded.len()).step_by(PEM_LINE).map(|start| &encoded[start..encoded.len().min(start + PEM_LINE)]).collect();

    format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_authority_is_made_once_and_kept_across_restarts() {
        let state = tempfile::tempdir().unwrap();
        let first = Authority::open(state.path(), None).unwrap().certificate().to_string();
        let again = Authority::open(state.path(), None).unwrap();

        assert_eq!(again.certificate(), first);
        assert!(std::fs::read_to_string(again.bundle_file()).unwrap().contains(first.trim()));
    }

    #[cfg(unix)]
    #[test]
    fn only_the_node_reads_the_private_key_and_it_stays_out_of_the_folder_agents_read() {
        use std::os::unix::fs::PermissionsExt;

        let state = tempfile::tempdir().unwrap();
        let authority = Authority::open(state.path(), None).unwrap();
        let key = state.path().join("firewall/ca-key.pem");

        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);

        for file in [authority.certificate_file(), authority.bundle_file()] {
            assert!(!std::fs::read_to_string(file).unwrap().contains("PRIVATE KEY"));
        }
    }

    #[test]
    fn a_host_keeps_its_certificate_until_it_is_due_for_renewal() {
        let state = tempfile::tempdir().unwrap();
        let authority = Authority::open(state.path(), None).unwrap();
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let first = authority.server_config("atlas.example.com", now).unwrap();

        assert!(Arc::ptr_eq(&first, &authority.server_config("ATLAS.example.com", now + TimeDelta::days(29)).unwrap()));
        assert!(!Arc::ptr_eq(&first, &authority.server_config("atlas.example.com", now + TimeDelta::days(31)).unwrap()));
    }
}
