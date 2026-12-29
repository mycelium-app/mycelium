use crate::error::ApiError;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
pub(crate) const CLIENT_ID: &str = "mycelium";

pub(crate) struct ArtefactsClient {
    pub http: reqwest::Client,
    pub origin: String,
    pub person_token: String,
}

pub(crate) enum ArtefactsError {
    Unreachable(String),
    Disconnected(String),
    Refused { status: u16, code: String, message: String },
}

#[derive(Deserialize)]
pub(crate) struct ArtefactsTokens {
    pub access_token: String,
    pub network_token: String,
}

#[derive(Deserialize)]
pub(crate) struct ListedConnection {
    pub id: Uuid,
    pub network: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct NamedItem {
    pub id: Uuid,
    pub name: String,
}

#[derive(Deserialize)]
pub(crate) struct ImportStatus {
    pub state: String,
    pub error: Option<String>,
    pub kinds: Option<ImportKinds>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ImportKinds {
    pub artefacts: KindProgress,
    pub pages: KindProgress,
    pub instructions: KindProgress,
    #[serde(rename = "publicLinks")]
    pub public_links: KindProgress,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct KindProgress {
    pub total: i64,
    pub done: i64,
    pub problems: Vec<ItemProblem>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ItemProblem {
    pub title: String,
    pub reason: String,
}

pub(crate) fn host_of(origin: &str) -> String {
    url::Url::parse(origin).ok().and_then(|url| url.host_str().map(str::to_string)).unwrap_or_default()
}

impl From<ArtefactsError> for ApiError {
    fn from(error: ArtefactsError) -> ApiError {
        match error {
            ArtefactsError::Unreachable(host) => ApiError::new(StatusCode::BAD_GATEWAY, "artefacts_unreachable", format!("Artefacts at {host} cannot be reached. Try again in a minute.")),
            ArtefactsError::Disconnected(host) => ApiError::conflict("artefacts_disconnected", format!("Artefacts at {host} no longer accepts Mycelium. Connect it again in Settings, Mycelium Next Migration.")),
            ArtefactsError::Refused { status, code, message } => {
                tracing::warn!("Artefacts refused a request with status {status} and code {code}");

                ApiError::new(StatusCode::BAD_GATEWAY, "artefacts_refused", message)
            }
        }
    }
}

impl ArtefactsClient {
    pub async fn is_artefacts(&self) -> Result<bool, ArtefactsError> {
        let request = self.http.get(format!("{}/.well-known/oauth-authorization-server", self.origin)).timeout(REQUEST_TIMEOUT).header("accept", "application/json");
        let response = crate::traces::send(request).await.map_err(|_| ArtefactsError::Unreachable(host_of(&self.origin)))?;

        if !response.status().is_success() {
            return Ok(false);
        }

        let metadata: Value = response.json().await.unwrap_or(Value::Null);
        let authorize = format!("{}/oauth/authorize", self.origin);

        Ok(metadata["issuer"].as_str() == Some(self.origin.as_str()) && metadata["authorization_endpoint"].as_str() == Some(authorize.as_str()))
    }

    pub async fn tokens(&self, code: &str, verifier: &str, redirect_uri: &str) -> Result<ArtefactsTokens, ArtefactsError> {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs([("grant_type", "authorization_code"), ("code", code), ("client_id", CLIENT_ID), ("redirect_uri", redirect_uri), ("code_verifier", verifier)])
            .finish();
        let request = self.http.post(format!("{}/oauth/token", self.origin)).header("content-type", "application/x-www-form-urlencoded").header("accept", "application/json").body(body);
        let response = self.send(request).await?;

        self.read(response).await
    }

    pub async fn connections(&self) -> Result<Vec<ListedConnection>, ArtefactsError> {
        let request = self.http.get(format!("{}/api/connections", self.origin)).bearer_auth(&self.person_token);
        let response = self.send(request).await?;

        self.read(response).await
    }

    pub async fn replace_groups(&self, network_token: &str, groups: &[NamedItem], assistants: &[NamedItem]) -> Result<(), ArtefactsError> {
        let request = self.http.put(format!("{}/api/connected-app/groups", self.origin)).bearer_auth(network_token).json(&json!({"groups": groups, "assistants": assistants}));
        self.send(request).await?;

        Ok(())
    }

    pub async fn delete_connection(&self, id: Uuid) -> Result<(), ArtefactsError> {
        let request = self.http.delete(format!("{}/api/connections/{id}", self.origin)).bearer_auth(&self.person_token);
        self.send(request).await?;

        Ok(())
    }

    pub async fn start_import(&self, export_token: &str) -> Result<(), ArtefactsError> {
        let request = self.http.post(format!("{}/api/import/mycelium", self.origin)).bearer_auth(&self.person_token).json(&json!({"token": export_token}));
        self.send(request).await?;

        Ok(())
    }

    pub async fn import_status(&self) -> Result<ImportStatus, ArtefactsError> {
        let request = self.http.get(format!("{}/api/import", self.origin)).bearer_auth(&self.person_token);
        let response = self.send(request).await?;

        self.read(response).await
    }

    pub async fn stop_import(&self) -> Result<(), ArtefactsError> {
        let request = self.http.delete(format!("{}/api/import", self.origin)).bearer_auth(&self.person_token);
        self.send(request).await?;

        Ok(())
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response, ArtefactsError> {
        let response = crate::traces::send(request.timeout(REQUEST_TIMEOUT)).await.map_err(|_| ArtefactsError::Unreachable(host_of(&self.origin)))?;
        let status = response.status();

        if status == StatusCode::UNAUTHORIZED {
            return Err(ArtefactsError::Disconnected(host_of(&self.origin)));
        }

        if !status.is_success() {
            let body: Value = response.json().await.unwrap_or(Value::Null);
            let code = body["code"].as_str().or(body["error"].as_str()).unwrap_or_default().to_string();
            let message = body["message"].as_str().or(body["error_description"].as_str()).map_or_else(|| format!("Artefacts at {} answered with status {}.", host_of(&self.origin), status.as_u16()), str::to_string);

            return Err(ArtefactsError::Refused { status: status.as_u16(), code, message });
        }

        Ok(response)
    }

    async fn read<T: serde::de::DeserializeOwned>(&self, response: reqwest::Response) -> Result<T, ArtefactsError> {
        let status = response.status().as_u16();

        response.json().await.map_err(|_| ArtefactsError::Refused { status, code: "unreadable".to_string(), message: format!("Artefacts at {} sent an answer Mycelium cannot read.", host_of(&self.origin)) })
    }
}
