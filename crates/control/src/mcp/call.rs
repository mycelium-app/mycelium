use crate::error::{ApiError, ApiResult};
use crate::integration_access::Audience;
use crate::state::AppState;
use crate::store::{CONVERSATION_GROUP_SQL, parse_enum};
use axum::http::HeaderMap;
use mycelium_proto::api::ModelClass;
use serde_json::Value;
use uuid::Uuid;

#[derive(Clone, Copy)]
pub struct Caller<'a> {
    pub state: &'a AppState,
    pub node_id: Uuid,
    pub conversation_id: Option<Uuid>,
    pub user: Option<Uuid>,
    pub group: Option<Uuid>,
    pub headers: &'a HeaderMap,
}

pub struct ToolCall<'a> {
    pub caller: Caller<'a>,
    pub tool: &'a str,
    pub params: &'a Value,
    pub arguments: Value,
}

pub enum ToolReply {
    Text { text: String, is_error: bool },
    Image { data: String, media_type: String },
    Invalid(String),
}

pub fn data_block(tag: &str, attributes: &[(&str, Option<String>)], text: &str) -> String {
    let attributes: Vec<String> = attributes.iter().filter_map(|(name, value)| Some(format!("{name}=\"{}\"", value.as_ref()?.replace('"', "'").replace('<', "\u{2039}")))).collect();
    let closing = format!("</{tag}");
    let lowered = text.to_ascii_lowercase();
    let mut escaped = String::new();
    let mut copied = 0;

    for (at, _) in lowered.match_indices(&closing) {
        escaped.push_str(&text[copied..at]);
        escaped.push_str("<\\/");
        copied = at + 2;
    }

    escaped.push_str(&text[copied..]);

    format!("<{tag} {}>\n{escaped}\n</{tag}>", attributes.join(" "))
}

impl ToolReply {
    pub fn text(text: &str, is_error: bool) -> Self {
        ToolReply::Text { text: text.to_string(), is_error }
    }

    pub fn invalid(message: &str) -> Self {
        ToolReply::Invalid(message.to_string())
    }
}

impl Caller<'_> {
    pub async fn owner(&self) -> ApiResult<Uuid> {
        if let (None, Some(user)) = (self.conversation_id, self.user) {
            return Ok(user);
        }

        let conversation_id = self.conversation_id.ok_or_else(|| ApiError::bad_request("no_conversation", "This tool needs a conversation. Call it from inside a Mycelium conversation."))?;
        let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1 and node_id = $2").bind(conversation_id).bind(self.node_id).fetch_optional(&self.state.pool).await?;

        owner.ok_or_else(|| ApiError::not_found("conversation"))
    }

    pub async fn conversation(&self) -> ApiResult<Option<(Uuid, String)>> {
        match self.conversation_id {
            Some(conversation_id) => Ok(sqlx::query_as::<_, (Uuid, String)>("select id, title from conversations where id = $1 and node_id = $2").bind(conversation_id).bind(self.node_id).fetch_optional(&self.state.pool).await?),
            None => Ok(None),
        }
    }

    pub async fn conversation_id(&self) -> ApiResult<Option<Uuid>> {
        Ok(self.conversation().await?.map(|(conversation_id, _)| conversation_id))
    }

    pub async fn group(&self) -> ApiResult<Option<(Uuid, String)>> {
        let Some((conversation_id, _)) = self.conversation().await? else {
            return Ok(None);
        };

        Ok(sqlx::query_as::<_, (Uuid, String)>(sqlx::AssertSqlSafe(format!("select g.id, g.name from groups g where g.id = (select {CONVERSATION_GROUP_SQL} from conversations where id = $1)"))).bind(conversation_id).fetch_optional(&self.state.pool).await?)
    }

    pub async fn audience(&self) -> ApiResult<Audience> {
        match self.conversation().await? {
            Some((conversation_id, _)) => Audience::of_conversation(self.state, conversation_id).await,
            None => match (self.user, self.group) {
                (Some(user), Some(group)) => Audience::of_group(self.state, user, group, ModelClass::Cloud).await,
                _ => Ok(Audience::new(None, ModelClass::Cloud)),
            },
        }
    }

    pub async fn model_class(&self) -> ApiResult<ModelClass> {
        let Some((conversation_id, _)) = self.conversation().await? else {
            return Ok(ModelClass::Cloud);
        };
        let stored = sqlx::query_scalar::<_, String>("select p.model_class from conversations c join model_providers p on p.id = c.provider_id where c.id = $1").bind(conversation_id).fetch_optional(&self.state.pool).await?;

        match stored {
            Some(class) => parse_enum(&class),
            None => Ok(ModelClass::Cloud),
        }
    }
}
