use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, Generate, Key, KeyInit, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use prost::Message as _;
use serde_json::{Value, json};
use sha2::Sha512;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);
const KEY_LENGTH: usize = 32;
const TAG_LENGTH: usize = 16;
const LEGACY_ITERATIONS: u32 = 10_000;
const MOST_ITERATIONS: u32 = 10_000_000;
const SYNC_CONTENT_TYPE: &str = "application/actual-sync";
const TOKEN_HEADER: &str = "x-actual-token";
const FILE_HEADER: &str = "x-actual-file-id";

#[derive(Clone, PartialEq, prost::Message)]
pub struct EncryptedData {
    #[prost(bytes = "vec", tag = "1")]
    pub iv: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub auth_tag: Vec<u8>,
    #[prost(bytes = "vec", tag = "3")]
    pub data: Vec<u8>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Message {
    #[prost(string, tag = "1")]
    pub dataset: String,
    #[prost(string, tag = "2")]
    pub row: String,
    #[prost(string, tag = "3")]
    pub column: String,
    #[prost(string, tag = "4")]
    pub value: String,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct MessageEnvelope {
    #[prost(string, tag = "1")]
    pub timestamp: String,
    #[prost(bool, tag = "2")]
    pub is_encrypted: bool,
    #[prost(bytes = "vec", tag = "3")]
    pub content: Vec<u8>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncRequest {
    #[prost(message, repeated, tag = "1")]
    pub messages: Vec<MessageEnvelope>,
    #[prost(string, tag = "2")]
    pub file_id: String,
    #[prost(string, tag = "3")]
    pub group_id: String,
    #[prost(string, tag = "5")]
    pub key_id: String,
    #[prost(string, tag = "6")]
    pub since: String,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SyncResponse {
    #[prost(message, repeated, tag = "1")]
    pub messages: Vec<MessageEnvelope>,
    #[prost(string, tag = "2")]
    pub merkle: String,
}

pub struct Stamped {
    pub timestamp: String,
    pub message: Message,
}

pub enum Failure {
    SignedOut,
    Stale,
    Said(String),
}

impl From<String> for Failure {
    fn from(reason: String) -> Failure {
        Failure::Said(reason)
    }
}

pub struct BudgetKey {
    pub id: String,
    cipher: Aes256Gcm,
}

impl BudgetKey {
    fn derive(id: String, password: &str, salt: &str, iterations: u32) -> BudgetKey {
        let mut bytes = [0u8; KEY_LENGTH];
        pbkdf2::pbkdf2_hmac::<Sha512>(password.as_bytes(), salt.as_bytes(), iterations, &mut bytes);
        let key = Key::<Aes256Gcm>::try_from(bytes.as_slice()).expect("PBKDF2 fills a 32 byte key.");

        BudgetKey { id, cipher: Aes256Gcm::new(&key) }
    }

    fn open(&self, iv: &[u8], tag: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        let nonce = Nonce::<Aes256Gcm>::try_from(iv).ok()?;
        let sealed = [data, tag].concat();

        self.cipher.decrypt(&nonce, sealed.as_slice()).ok()
    }

    fn seal(&self, plain: &[u8]) -> EncryptedData {
        let nonce = Nonce::<Aes256Gcm>::generate();
        let mut sealed = self.cipher.encrypt(&nonce, plain).expect("AES-GCM encrypts any sync message.");
        let auth_tag = sealed.split_off(sealed.len() - TAG_LENGTH);

        EncryptedData { iv: nonce.to_vec(), auth_tag, data: sealed }
    }
}

pub struct Remote {
    pub file_id: String,
    pub group_id: String,
    pub key: Option<BudgetKey>,
}

fn base(address: &str) -> &str {
    address.trim_end_matches('/')
}

fn unreachable(address: &str) -> String {
    format!("Mycelium could not reach the Actual server at {address}. Check the address and that the server is running, then try again.")
}

pub async fn sign_in(http: &reqwest::Client, address: &str, password: &str) -> Result<String, String> {
    let request = http.post(format!("{}/account/login", base(address))).json(&json!({"loginMethod": "password", "password": password})).timeout(TIMEOUT);
    let response = crate::traces::send(request).await.map_err(|_| unreachable(address))?;
    let body: Value = response.json().await.map_err(|_| format!("{address} did not answer like an Actual server. Check the address, then try again."))?;

    match body["data"]["token"].as_str() {
        Some(token) => Ok(token.to_string()),
        None => Err("The Actual server did not accept this password. Enter the password you sign in to your Actual server with.".to_string()),
    }
}

async fn read(address: &str, token: &str, request: reqwest::RequestBuilder) -> Result<reqwest::Response, Failure> {
    let response = crate::traces::send(request.header(TOKEN_HEADER, token).timeout(TIMEOUT)).await.map_err(|_| Failure::Said(unreachable(address)))?;

    match response.status() {
        reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN => Err(Failure::SignedOut),
        status if status.is_success() => Ok(response),
        status => Err(Failure::Said(format!("The Actual server answered with status {}. Try again, and check the server's log if it keeps happening.", status.as_u16()))),
    }
}

pub async fn find(http: &reqwest::Client, address: &str, token: &str, sync_id: &str, password: Option<&str>) -> Result<Remote, Failure> {
    let listed: Value = read(address, token, http.get(format!("{}/sync/list-user-files", base(address)))).await?.json().await.map_err(|_| Failure::Said(format!("{address} did not answer like an Actual server. Check the address, then try again.")))?;
    let Some(file) = listed["data"].as_array().into_iter().flatten().find(|file| file["groupId"] == sync_id && file["deleted"] != 1) else {
        return Err(Failure::Said(format!(
            "There is no budget with sync id {sync_id} on this Actual server. Copy the sync id from Settings, Show advanced settings in Actual Budget. Turning on end-to-end encryption gives a budget a new sync id."
        )));
    };
    let file_id = file["fileId"].as_str().unwrap_or_default().to_string();
    let key = match file["encryptKeyId"].as_str().filter(|id| !id.is_empty()) {
        Some(_) => {
            let Some(password) = password else {
                return Err(Failure::Said("This budget is end-to-end encrypted. Enter its encryption password.".to_string()));
            };

            Some(budget_key(http, address, token, &file_id, password).await?)
        }
        None => None,
    };

    Ok(Remote { file_id, group_id: sync_id.to_string(), key })
}

async fn budget_key(http: &reqwest::Client, address: &str, token: &str, file_id: &str, password: &str) -> Result<BudgetKey, Failure> {
    let answer: Value = read(address, token, http.post(format!("{}/sync/user-get-key", base(address))).json(&json!({"token": token, "fileId": file_id}))).await?.json().await.unwrap_or(Value::Null);
    let wrong = || Failure::Said("The encryption password is not the one this budget was encrypted with. Enter the password you set when you turned on end-to-end encryption.".to_string());
    let (Some(id), Some(salt)) = (answer["data"]["id"].as_str(), answer["data"]["salt"].as_str()) else {
        return Err(Failure::Said("The Actual server has no encryption key for this budget. Open the budget in Actual Budget once, then try again.".to_string()));
    };
    let test: Value = answer["data"]["test"].as_str().and_then(|test| serde_json::from_str(test).ok()).unwrap_or(Value::Null);
    let iterations = match &test["kdf"] {
        Value::Null => LEGACY_ITERATIONS,
        kdf if kdf["algorithm"] == "pbkdf2-sha512" => kdf["iterations"].as_u64().and_then(|iterations| u32::try_from(iterations).ok()).filter(|iterations| (LEGACY_ITERATIONS..=MOST_ITERATIONS).contains(iterations)).ok_or_else(wrong)?,
        _ => return Err(Failure::Said("This budget's encryption key uses a method Mycelium does not support yet.".to_string())),
    };
    let key = BudgetKey::derive(id.to_string(), password, salt, iterations);
    let sealed = STANDARD.decode(test["value"].as_str().unwrap_or_default()).unwrap_or_default();
    let iv = STANDARD.decode(test["meta"]["iv"].as_str().unwrap_or_default()).unwrap_or_default();
    let tag = STANDARD.decode(test["meta"]["authTag"].as_str().unwrap_or_default()).unwrap_or_default();

    key.open(&iv, &tag, &sealed).map(|_| key).ok_or_else(wrong)
}

pub async fn download(http: &reqwest::Client, address: &str, token: &str, remote: &Remote) -> Result<Vec<u8>, Failure> {
    let info: Value = read(address, token, http.get(format!("{}/sync/get-user-file-info", base(address))).header(FILE_HEADER, &remote.file_id)).await?.json().await.unwrap_or(Value::Null);
    let file = read(address, token, http.get(format!("{}/sync/download-user-file", base(address))).header(FILE_HEADER, &remote.file_id)).await?.bytes().await.map_err(|_| Failure::Said(unreachable(address)))?;
    let meta = &info["data"]["encryptMeta"];

    if meta.is_null() {
        return Ok(file.to_vec());
    }

    let key = remote.key.as_ref().ok_or_else(|| Failure::Said("This budget is end-to-end encrypted. Enter its encryption password.".to_string()))?;
    let iv = STANDARD.decode(meta["iv"].as_str().unwrap_or_default()).unwrap_or_default();
    let tag = STANDARD.decode(meta["authTag"].as_str().unwrap_or_default()).unwrap_or_default();

    key.open(&iv, &tag, &file).ok_or(Failure::Stale)
}

pub async fn sync(http: &reqwest::Client, address: &str, token: &str, remote: &Remote, since: &str, outgoing: &[Stamped]) -> Result<Vec<Stamped>, Failure> {
    let messages = outgoing
        .iter()
        .map(|stamped| {
            let plain = stamped.message.encode_to_vec();

            match &remote.key {
                Some(key) => MessageEnvelope { timestamp: stamped.timestamp.clone(), is_encrypted: true, content: key.seal(&plain).encode_to_vec() },
                None => MessageEnvelope { timestamp: stamped.timestamp.clone(), is_encrypted: false, content: plain },
            }
        })
        .collect();
    let request = SyncRequest { messages, file_id: remote.file_id.clone(), group_id: remote.group_id.clone(), key_id: remote.key.as_ref().map(|key| key.id.clone()).unwrap_or_default(), since: since.to_string() };
    let sent = http.post(format!("{}/sync/sync", base(address))).header(TOKEN_HEADER, token).header(reqwest::header::CONTENT_TYPE, SYNC_CONTENT_TYPE).body(request.encode_to_vec()).timeout(TIMEOUT);
    let response = crate::traces::send(sent).await.map_err(|_| Failure::Said(unreachable(address)))?;
    let status = response.status();

    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(Failure::SignedOut);
    }

    if status == reqwest::StatusCode::BAD_REQUEST {
        return Err(Failure::Stale);
    }

    if !status.is_success() {
        return Err(Failure::Said(format!("The Actual server answered with status {}. Try again, and check the server's log if it keeps happening.", status.as_u16())));
    }

    let body = response.bytes().await.map_err(|_| Failure::Said(unreachable(address)))?;
    let answer = SyncResponse::decode(body.as_ref()).map_err(|_| Failure::Said("The Actual server sent changes Mycelium could not read.".to_string()))?;

    answer
        .messages
        .into_iter()
        .map(|envelope| {
            let plain = match (envelope.is_encrypted, &remote.key) {
                (false, _) => envelope.content,
                (true, Some(key)) => {
                    let sealed = EncryptedData::decode(envelope.content.as_slice()).map_err(|_| Failure::Stale)?;

                    key.open(&sealed.iv, &sealed.auth_tag, &sealed.data).ok_or(Failure::Stale)?
                }
                (true, None) => return Err(Failure::Stale),
            };
            let message = Message::decode(plain.as_slice()).map_err(|_| Failure::Said("The Actual server sent changes Mycelium could not read.".to_string()))?;

            Ok(Stamped { timestamp: envelope.timestamp, message })
        })
        .collect()
}
