use crate::config::Config;
use aes_gcm::aead::{Aead, Generate, Key as CipherKey, KeyInit, Nonce};
use aes_gcm::Aes256Gcm;
use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Connection, Decode, Encode, PgConnection, Postgres, Type};
use std::io::Write;
use std::ops::Deref;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

pub const PREFIX: &str = "enc:v1:";
pub const KEY_FILE: &str = "secret.key";
const NONCE_LENGTH: usize = 12;
const SEALED_SETTINGS: [&str; 1] = ["encryption_password"];
const SEALED_COLUMNS: [(&str, &str, &str); 18] = [
    ("forges", "token", "token = $2"),
    ("forges", "webhook_secret", "webhook_secret = $2"),
    ("model_providers", "api_key", "api_key = $2"),
    ("model_providers", "admin_key", "admin_key = $2"),
    ("decision_providers", "api_key", "api_key = $2"),
    ("chat_tool_servers", "bearer_token", "bearer_token = $2"),
    ("chat_tool_servers", "oauth_refresh_token", "oauth_refresh_token = $2"),
    ("chat_tool_servers", "session_key", "session_key = $2"),
    ("chat_tool_servers", "settings->>'encryption_password'", "settings = jsonb_set(settings, '{encryption_password}', to_jsonb($2::text))"),
    ("chat_tool_servers", "oauth->>'client_secret'", "oauth = jsonb_set(oauth, '{client_secret}', to_jsonb($2::text))"),
    ("assistant_secrets", "value", "value = $2"),
    ("error_reporting", "api_token", "api_token = $2"),
    ("error_reporting_parts", "dsn", "dsn = $2"),
    ("error_report_routes", "secret", "secret = $2"),
    ("artefacts_connections", "signing_key", "signing_key = $2"),
    ("artefacts_connections", "person_token", "person_token = $2"),
    ("artefacts_connections", "network_token", "network_token = $2"),
    ("memories_connections", "token", "token = $2"),
];

static INSTALLED: OnceLock<RwLock<KeyRing>> = OnceLock::new();

#[derive(Clone)]
struct Key {
    id: String,
    cipher: Aes256Gcm,
}

#[derive(Clone)]
pub struct KeyRing {
    current: Key,
    previous: Vec<Key>,
}

fn parse_key(encoded: &str) -> Result<Key> {
    let bytes = STANDARD.decode(encoded.trim()).context("A secret key is not valid base64.")?;

    if bytes.len() != 32 {
        bail!("A secret key must be 32 bytes, base64 encoded. Generate one with `openssl rand -base64 32`.");
    }

    let id = Sha256::digest(&bytes).iter().take(4).map(|byte| format!("{byte:02x}")).collect();
    let key = CipherKey::<Aes256Gcm>::try_from(bytes.as_slice()).map_err(|_| anyhow::anyhow!("A secret key must be 32 bytes."))?;

    Ok(Key { id, cipher: Aes256Gcm::new(&key) })
}

pub fn generate_key() -> String {
    STANDARD.encode(rand::random::<[u8; 32]>())
}

impl KeyRing {
    pub fn parse(current: &str, previous: &[String]) -> Result<KeyRing> {
        let previous = previous.iter().map(|key| parse_key(key)).collect::<Result<Vec<_>>>()?;

        Ok(KeyRing { current: parse_key(current)?, previous })
    }

    pub fn seal(&self, plaintext: &str) -> String {
        let nonce = Nonce::<Aes256Gcm>::generate();
        let ciphertext = self.current.cipher.encrypt(&nonce, plaintext.as_bytes()).expect("AES-GCM encrypts any message this short.");
        let mut packed = nonce.to_vec();

        packed.extend(ciphertext);

        format!("{PREFIX}{}:{}", self.current.id, URL_SAFE_NO_PAD.encode(packed))
    }

    pub fn open(&self, stored: &str) -> Result<String> {
        let Some(rest) = stored.strip_prefix(PREFIX) else {
            return Ok(stored.to_string());
        };
        let (key_id, packed) = rest.split_once(':').context("A stored secret is malformed.")?;
        let key = std::iter::once(&self.current).chain(&self.previous).find(|key| key.id == key_id).with_context(|| format!("A stored secret was sealed with key {key_id}, which is not configured. Add it to MYCELIUM_SECRET_KEY_PREVIOUS."))?;
        let packed = URL_SAFE_NO_PAD.decode(packed).context("A stored secret is malformed.")?;

        if packed.len() < NONCE_LENGTH {
            bail!("A stored secret is malformed.");
        }

        let (nonce, ciphertext) = packed.split_at(NONCE_LENGTH);
        let nonce = Nonce::<Aes256Gcm>::try_from(nonce).map_err(|_| anyhow::anyhow!("A stored secret is malformed."))?;
        let plaintext = key.cipher.decrypt(&nonce, ciphertext).map_err(|_| anyhow::anyhow!("A stored secret did not decrypt with key {key_id}."))?;

        Ok(String::from_utf8(plaintext)?)
    }

    pub fn is_current(&self, stored: &str) -> bool {
        stored.strip_prefix(PREFIX).is_some_and(|rest| rest.split_once(':').is_some_and(|(key_id, _)| key_id == self.current.id))
    }
}

fn read_key_file(path: &Path) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("Could not read the secret key file {}.", path.display()))?;

    Ok(text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_string).collect())
}

pub fn load(config: &Config) -> Result<KeyRing> {
    let path = config.data_dir.join(KEY_FILE);

    if let Some(current) = &config.secret_key {
        let mut previous = config.previous_secret_keys.clone();

        if path.exists() {
            previous.extend(read_key_file(&path)?);
        }

        return KeyRing::parse(current, &previous);
    }

    if !path.exists() {
        std::fs::create_dir_all(&config.data_dir)?;

        let created = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).and_then(|mut file| file.write_all(format!("{}\n", generate_key()).as_bytes()));

        match created {
            Ok(()) => tracing::info!("no MYCELIUM_SECRET_KEY is set, so a secret key was generated at {}. Back this file up: without it the stored secrets cannot be read.", path.display()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error).with_context(|| format!("Could not create the secret key file {}.", path.display())),
        }
    }

    let keys = read_key_file(&path)?;
    let Some((current, retired)) = keys.split_first() else {
        bail!("The secret key file {} is empty.", path.display());
    };
    let mut previous = config.previous_secret_keys.clone();

    previous.extend(retired.iter().cloned());

    KeyRing::parse(current, &previous)
}

pub fn retire_current_key(config: &Config) -> Result<KeyRing> {
    if config.secret_key.is_some() {
        return load(config);
    }

    let path = config.data_dir.join(KEY_FILE);
    let mut keys = if path.exists() { read_key_file(&path)? } else { Vec::new() };

    keys.insert(0, generate_key());
    std::fs::write(&path, format!("{}\n", keys.join("\n")))?;

    load(config)
}

pub fn install(ring: KeyRing) {
    match INSTALLED.get() {
        Some(installed) => {
            if let Ok(mut current) = installed.write() {
                *current = ring;
            }
        }
        None => {
            let _ = INSTALLED.set(RwLock::new(ring));
        }
    }
}

fn installed() -> Result<KeyRing, BoxDynError> {
    let installed = INSTALLED.get().ok_or("The secret key has not been loaded.")?;
    let ring = installed.read().map_err(|_| "The secret key is unavailable.")?;

    Ok(ring.clone())
}

pub fn installed_ring() -> Result<KeyRing> {
    installed().map_err(|error| anyhow::anyhow!("{error}"))
}

pub async fn reseal(connection: &mut PgConnection, ring: &KeyRing) -> Result<u64> {
    let mut changed = 0;

    for (table, read, write) in SEALED_COLUMNS {
        let mut transaction = connection.begin().await?;
        let rows = sqlx::query_as::<_, (String, String)>(sqlx::AssertSqlSafe(format!("select ctid::text, {read} from {table} where {read} is not null for update"))).fetch_all(&mut *transaction).await?;

        for (row, stored) in rows {
            if ring.is_current(&stored) {
                continue;
            }

            let sealed = ring.seal(&ring.open(&stored)?);

            sqlx::query(sqlx::AssertSqlSafe(format!("update {table} set {write} where ctid = $1::text::tid"))).bind(row).bind(sealed).execute(&mut *transaction).await?;
            changed += 1;
        }

        transaction.commit().await?;
    }

    Ok(changed)
}

#[derive(Clone, PartialEq)]
pub struct Sealed(String);

impl Sealed {
    pub fn into_string(self) -> String {
        self.0
    }
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Sealed(..)")
    }
}

impl Deref for Sealed {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<String> for Sealed {
    fn from(value: String) -> Self {
        Sealed(value)
    }
}

impl From<&str> for Sealed {
    fn from(value: &str) -> Self {
        Sealed(value.to_string())
    }
}

impl Type<Postgres> for Sealed {
    fn type_info() -> PgTypeInfo {
        <String as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <String as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for Sealed {
    fn encode_by_ref(&self, buffer: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        let sealed = installed()?.seal(&self.0);

        <String as Encode<Postgres>>::encode(sealed, buffer)
    }
}

impl Decode<'_, Postgres> for Sealed {
    fn decode(value: PgValueRef<'_>) -> Result<Self, BoxDynError> {
        let stored = <String as Decode<Postgres>>::decode(value)?;
        let opened = installed()?.open(&stored)?;

        Ok(Sealed(opened))
    }
}

#[derive(Clone, Debug)]
pub struct SealedSettings(pub Value);

impl Deref for SealedSettings {
    type Target = Value;

    fn deref(&self) -> &Value {
        &self.0
    }
}

impl Type<Postgres> for SealedSettings {
    fn type_info() -> PgTypeInfo {
        <sqlx::types::Json<Value> as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <sqlx::types::Json<Value> as Type<Postgres>>::compatible(ty)
    }
}

impl Encode<'_, Postgres> for SealedSettings {
    fn encode_by_ref(&self, buffer: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        let mut settings = self.0.clone();

        for field in SEALED_SETTINGS {
            if let Some(plaintext) = settings[field].as_str().map(str::to_string) {
                settings[field] = Value::String(installed()?.seal(&plaintext));
            }
        }

        <sqlx::types::Json<Value> as Encode<Postgres>>::encode(sqlx::types::Json(settings), buffer)
    }
}

impl Decode<'_, Postgres> for SealedSettings {
    fn decode(value: PgValueRef<'_>) -> Result<Self, BoxDynError> {
        let sqlx::types::Json(mut settings) = <sqlx::types::Json<Value> as Decode<Postgres>>::decode(value)?;

        for field in SEALED_SETTINGS {
            if let Some(stored) = settings[field].as_str().map(str::to_string) {
                settings[field] = Value::String(installed()?.open(&stored)?);
            }
        }

        Ok(SealedSettings(settings))
    }
}
