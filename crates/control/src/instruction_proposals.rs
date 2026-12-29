use crate::artefacts_app;
use crate::artefacts_live;
use crate::artefacts_tools::{self, Signer};
use crate::assistants;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::idempotency;
use crate::instructions::{self, find_layer};
use crate::knowledge;
use crate::prompts;
use crate::state::AppState;
use crate::store::CONVERSATION_GROUP_SQL;
use crate::swarm;
use axum::Json;
use axum::extract::{Path, State};
use mycelium_proto::api::{DeclineInstructionProposalRequest, InstructionProposal, InstructionProposalState, KnowledgePage, KnowledgeProposal};
use mycelium_proto::stream::StreamMessage;
use serde_json::json;
use uuid::Uuid;

const LISTED: i64 = 100;
pub const NO_REVISION: &str = "none";
const PAGE_PREFIX: &str = "page:";

const PROPOSAL_COLUMNS: &str = "p.id, p.conversation_id, c.title as conversation_title, p.layer, p.layer_name, p.base_revision, p.base_text, p.text, p.reason, p.state, p.note, p.created_at, p.decided_at,
    coalesce((select a.name from assistants a where a.id = c.assistant_id), nullif(trim(c.title), ''), 'An agent') as author_name,
    coalesce((select k.body from knowledge_pages k where k.id = case when p.layer like 'page:%' then substr(p.layer, 6)::uuid end), (select v.text from instruction_versions v where v.layer = p.layer order by v.seq desc limit 1), '') as current_text";

pub fn page_layer(id: Uuid) -> String {
    format!("{PAGE_PREFIX}{id}")
}

fn page_of_layer(layer: &str) -> Option<Uuid> {
    layer.strip_prefix(PAGE_PREFIX)?.parse().ok()
}

#[derive(sqlx::FromRow)]
struct ProposalRow {
    id: Uuid,
    conversation_id: Option<Uuid>,
    conversation_title: Option<String>,
    layer: String,
    layer_name: String,
    base_revision: String,
    base_text: String,
    text: String,
    reason: String,
    state: String,
    note: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    decided_at: Option<chrono::DateTime<chrono::Utc>>,
    current_text: String,
    author_name: String,
}

impl ProposalRow {
    fn to_proto(self) -> InstructionProposal {
        let state = match self.state.as_str() {
            "approved" => InstructionProposalState::Approved,
            "declined" => InstructionProposalState::Declined,
            "superseded" => InstructionProposalState::Superseded,
            _ => InstructionProposalState::Proposed,
        };

        InstructionProposal {
            id: self.id,
            conversation_id: self.conversation_id,
            conversation_title: self.conversation_title,
            layer: self.layer,
            layer_name: self.layer_name,
            out_of_date: state == InstructionProposalState::Proposed && instructions::rebase(&self.base_text, &self.current_text, &self.text).is_none(),
            base_revision: self.base_revision,
            base_text: self.base_text,
            text: self.text,
            reason: self.reason,
            state,
            note: self.note,
            created_at: self.created_at,
            decided_at: self.decided_at,
        }
    }
}

fn quoted(reason: &str) -> Option<String> {
    [('“', '”'), ('"', '"')].into_iter().find_map(|(open, close)| {
        let (_, rest) = reason.split_once(open)?;
        let (quote, _) = rest.split_once(close)?;

        Some(quote.trim().to_string()).filter(|quote| !quote.is_empty())
    })
}

pub struct LayerText {
    pub key: String,
    pub name: String,
    pub revision: String,
    pub text: String,
}

async fn find_owned(state: &AppState, id: Uuid, owner: Uuid) -> ApiResult<ProposalRow> {
    let row = sqlx::query_as::<_, ProposalRow>(sqlx::AssertSqlSafe(format!("select {PROPOSAL_COLUMNS} from instruction_proposals p left join conversations c on c.id = p.conversation_id where p.id = $1 and p.owner = $2")))
        .bind(id)
        .bind(owner)
        .fetch_optional(&state.pool)
        .await?;

    row.ok_or_else(|| ApiError::not_found("That proposal"))
}

pub async fn waiting_on(state: &AppState, owner: Uuid, layer: &str, current: &str) -> ApiResult<Vec<KnowledgeProposal>> {
    let rows = sqlx::query_as::<_, ProposalRow>(sqlx::AssertSqlSafe(format!(
        "select {PROPOSAL_COLUMNS} from instruction_proposals p left join conversations c on c.id = p.conversation_id where p.owner = $1 and p.layer = $2 and p.state = 'proposed' order by p.created_at",
    )))
    .bind(owner)
    .bind(layer)
    .fetch_all(&state.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| {
            let merged = instructions::rebase(&row.base_text, current, &row.text);
            let out_of_date = merged.is_none();
            let (old_text, new_text) = match merged {
                Some(merged) => (current.to_string(), merged),
                None => (row.base_text, row.text),
            };

            KnowledgeProposal { id: row.id, author_name: row.author_name, created_at: row.created_at, quote: quoted(&row.reason), reason: row.reason, old_text, new_text, out_of_date }
        })
        .collect())
}

pub async fn check_layer(state: &AppState, id: Uuid, owner: Uuid, layer: &str) -> ApiResult<()> {
    if find_owned(state, id, owner).await?.layer != layer {
        return Err(ApiError::not_found("That proposal"));
    }

    Ok(())
}

fn publish(state: &AppState, owner: Uuid, row: ProposalRow) -> InstructionProposal {
    let proposal = row.to_proto();
    state.publish(Some(owner), StreamMessage::InstructionProposal(proposal.clone()));
    knowledge::announce_instructions(state, owner, &proposal.layer);

    proposal
}

pub async fn republish_layer(state: &AppState, layer: &str) -> ApiResult<()> {
    let proposals = sqlx::query_as::<_, (Uuid, Uuid)>("select id, owner from instruction_proposals where layer = $1 and state = 'proposed'").bind(layer).fetch_all(&state.pool).await?;

    for (id, owner) in proposals {
        publish(state, owner, find_owned(state, id, owner).await?);
    }

    Ok(())
}

pub async fn layer_text(state: &AppState, conversation_id: Uuid, requested: Option<&str>) -> ApiResult<Result<LayerText, String>> {
    let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await?;
    let (key, name) = match requested.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) if name.eq_ignore_ascii_case("global") => ("global".to_string(), "Global".to_string()),
        Some(name) => {
            let group = sqlx::query_as::<_, (Uuid, String)>("select id, name from groups where owner = $1 and lower(name) = lower($2)").bind(owner).bind(name).fetch_optional(&state.pool).await?;

            match group {
                Some((id, name)) => (id.to_string(), name),
                None => return Ok(Err(format!("No instructions layer is called {name}. Use global, or the name of a group."))),
            }
        }
        None => {
            let group = sqlx::query_as::<_, (Uuid, String)>(sqlx::AssertSqlSafe(format!("select g.id, g.name from groups g where g.id = (select {CONVERSATION_GROUP_SQL} from conversations where id = $1)"))).bind(conversation_id).fetch_optional(&state.pool).await?;

            match group {
                Some((id, name)) => (id.to_string(), name),
                None => ("global".to_string(), "Global".to_string()),
            }
        }
    };
    let (revision, text) = instructions::current(state, owner, &key).await?.map(|version| (version.id, version.text)).unwrap_or_default();

    Ok(Ok(LayerText { key, name, revision: if revision.is_empty() { NO_REVISION.to_string() } else { revision }, text }))
}

async fn record(state: &AppState, owner: Uuid, conversation_id: Option<Uuid>, layer: LayerText, text: &str, reason: &str, superseded: Vec<Uuid>) -> ApiResult<InstructionProposal> {
    let base_revision = if layer.revision == NO_REVISION { "" } else { layer.revision.as_str() };
    let id = sqlx::query_scalar::<_, Uuid>("insert into instruction_proposals (owner, conversation_id, layer, layer_name, base_revision, base_text, text, reason) values ($1, $2, $3, $4, $5, $6, $7, $8) returning id")
        .bind(owner)
        .bind(conversation_id)
        .bind(&layer.key)
        .bind(&layer.name)
        .bind(base_revision)
        .bind(&layer.text)
        .bind(text)
        .bind(reason)
        .fetch_one(&state.pool)
        .await?;

    for earlier in superseded {
        publish(state, owner, find_owned(state, earlier, owner).await?);
    }

    Ok(publish(state, owner, find_owned(state, id, owner).await?))
}

async fn supersede_from(state: &AppState, conversation_id: Uuid, layer: &str) -> ApiResult<Vec<Uuid>> {
    let superseded = sqlx::query_scalar::<_, Uuid>("update instruction_proposals set state = 'superseded', decided_at = now() where conversation_id = $1 and layer = $2 and state = 'proposed' returning id")
        .bind(conversation_id)
        .bind(layer)
        .fetch_all(&state.pool)
        .await?;

    Ok(superseded)
}

async fn suggest_in_artefacts(state: &AppState, owner: Uuid, conversation_id: Uuid, layer: &str, name: &str, text: &str, reason: &str) -> ApiResult<Result<String, String>> {
    let stored = artefacts_app::in_use(state, owner).await?;
    let copy = artefacts_live::copy_in_use(state, owner).await?;
    let entry = copy.as_ref().and_then(|copy| copy.entry(layer));
    let (Some(stored), Some(entry)) = (stored, entry) else {
        return Ok(Err(format!("Nothing was proposed. The {name} instructions have no page in Artefacts yet. Try again in a minute.")));
    };
    let author = swarm::author_of(state, conversation_id).await?;
    let signer = Signer { chat: conversation_id, group: author.group_id, agent: author.name };
    let arguments = json!({"page": entry.id, "title": entry.title, "body": text, "base_version": entry.version, "reason": reason});
    let answered = artefacts_tools::send(state, &stored, owner, &signer, "knowledge_write", &arguments).await;
    let answer = match answered {
        Ok(answer) => answer,
        Err(error) => return Ok(Err(error.message().to_string())),
    };

    if answer.is_error {
        return Ok(Err(answer.text));
    }

    let Some(suggestion) = artefacts_tools::suggestion_in(&answer.text) else {
        return Ok(Ok(format!("Changed the {name} instructions in Artefacts.")));
    };

    artefacts_live::expect_decision(state, suggestion, owner, conversation_id, name, false).await?;

    Ok(Ok(format!("Proposed for the {name} instructions. It waits for the person to accept it in Artefacts. If they decline it, the reason arrives here as a message.")))
}

pub async fn propose(state: &AppState, conversation_id: Uuid, requested: Option<&str>, base_revision: &str, text: &str, reason: &str) -> ApiResult<Result<String, String>> {
    let layer = match layer_text(state, conversation_id, requested).await? {
        Ok(layer) => layer,
        Err(message) => return Ok(Err(format!("Nothing was proposed. {message}"))),
    };

    if base_revision.trim() != layer.revision {
        return Ok(Err(format!(
            "Nothing was proposed. The {} instructions are at revision {}, not {}. Read the current text with get_instructions, make your edit on it and propose again with that revision.",
            layer.name,
            layer.revision,
            base_revision.trim()
        )));
    }

    if text == layer.text {
        return Ok(Err(format!("Nothing was proposed. The new text is the same as the current {} instructions.", layer.name)));
    }

    let owner = sqlx::query_scalar::<_, Uuid>("select owner from conversations where id = $1").bind(conversation_id).fetch_one(&state.pool).await?;

    if artefacts_app::in_use(state, owner).await?.is_some() {
        return suggest_in_artefacts(state, owner, conversation_id, &layer.key, &layer.name, text, reason).await;
    }

    let superseded = supersede_from(state, conversation_id, &layer.key).await?;
    let proposal = record(state, owner, Some(conversation_id), layer, text, reason, superseded).await?;

    Ok(Ok(format!("Proposal {} made for the {} instructions. It waits for the person to approve it in Settings, Instructions. If they decline it, the reason arrives here as a message.", proposal.id, proposal.layer_name)))
}

pub async fn propose_for_assistant(state: &AppState, owner: Uuid, assistant_id: Uuid, conversation_id: Option<Uuid>, text: &str, reason: &str) -> ApiResult<Result<String, String>> {
    let assistant = assistants::find_owned(state, assistant_id, owner).await?;
    let current = assistants::instructions_of(state, assistant_id).await?;

    if text == current {
        return Ok(Err(format!("Nothing was proposed. The new text is the same as the current instructions of {}.", assistant.name)));
    }

    let key = instructions::assistant_layer(assistant_id);

    if artefacts_app::in_use(state, owner).await?.is_some() {
        let Some(conversation_id) = conversation_id else {
            return Ok(Err("Nothing was proposed. A proposal belongs to a conversation, and this call did not come from one.".to_string()));
        };

        return suggest_in_artefacts(state, owner, conversation_id, &key, &assistant.name, text, reason).await;
    }

    instructions::record_assistant_version(state, assistant_id, &current).await?;

    let revision = sqlx::query_scalar::<_, String>("select id from instruction_versions where layer = $1 order by seq desc limit 1").bind(&key).fetch_one(&state.pool).await?;
    let superseded = sqlx::query_scalar::<_, Uuid>("update instruction_proposals set state = 'superseded', decided_at = now() where layer = $1 and state = 'proposed' returning id").bind(&key).fetch_all(&state.pool).await?;
    let layer = LayerText { key, name: assistant.name, revision, text: current };

    record(state, owner, conversation_id, layer, text, reason, superseded).await?;

    Ok(Ok("The instructions change waits for the person to approve it.".to_string()))
}

pub async fn propose_for_page(state: &AppState, owner: Uuid, conversation_id: Uuid, page: KnowledgePage, text: &str, reason: &str) -> ApiResult<InstructionProposal> {
    let key = format!("{PAGE_PREFIX}{}", page.id);
    let superseded = supersede_from(state, conversation_id, &key).await?;
    let revision = page.edited_at.map(|time| time.to_rfc3339()).unwrap_or_default();
    let layer = LayerText { key, name: format!("{} role", page.title), revision, text: page.body };

    record(state, owner, Some(conversation_id), layer, text, reason, superseded).await
}

pub async fn list(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<InstructionProposal>>> {
    let rows = sqlx::query_as::<_, ProposalRow>(sqlx::AssertSqlSafe(format!(
        "select {PROPOSAL_COLUMNS} from instruction_proposals p left join conversations c on c.id = p.conversation_id where p.owner = $1 order by (p.state = 'proposed') desc, p.created_at desc limit {LISTED}",
    )))
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;

    Ok(Json(rows.into_iter().map(ProposalRow::to_proto).collect()))
}

fn with_note(text: String, note: Option<&str>) -> String {
    match note {
        Some(note) => format!("{text} My note: {note}"),
        None => text,
    }
}

pub(crate) fn declined(layer_name: &str, role: bool, note: Option<&str>) -> String {
    let forbidden = if role { "Do not change the role another way." } else { "Do not edit the instruction files another way." };

    with_note(format!("I declined the edit you proposed to the {layer_name} instructions. {forbidden}"), note)
}

fn already_decided() -> ApiError {
    ApiError::conflict("proposal_not_proposed", "This proposal has already been decided.")
}

pub async fn approve(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<InstructionProposal>> {
    let found = find_owned(&state, id, user.id).await?;

    if found.state != "proposed" {
        return Err(already_decided());
    }

    let page = page_of_layer(&found.layer);
    let claim = match idempotency::enter(&state, id, Some(id)).await? {
        idempotency::Entry::Repeat(_) => return Err(already_decided()),
        idempotency::Entry::InFlight => return Err(idempotency::in_flight()),
        idempotency::Entry::Fresh(claim) => claim,
    };
    let outcome = async {
        if find_owned(&state, id, user.id).await?.state != "proposed" {
            return Err(already_decided());
        }

        match page {
            Some(page) => knowledge::apply_proposal(&state, &user, page, &found.base_text, &found.text).await?,
            None => instructions::apply(&state, &user, &find_layer(&state, &user, &found.layer).await?, &found.base_text, &found.text).await?,
        }

        sqlx::query("update instruction_proposals set state = 'approved', decided_at = now() where id = $1").bind(id).execute(&state.pool).await?;

        Ok(())
    }
    .await;
    idempotency::settle(claim, outcome, |_| None).await?;

    Ok(Json(publish(&state, user.id, find_owned(&state, id, user.id).await?)))
}

pub async fn decline(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>, request: Option<Json<DeclineInstructionProposalRequest>>) -> ApiResult<Json<InstructionProposal>> {
    let request = request.map(|Json(request)| request).unwrap_or_default();
    let found = find_owned(&state, id, user.id).await?;

    if found.state != "proposed" {
        return Err(already_decided());
    }

    let note = request.note.as_deref().map(str::trim).filter(|note| !note.is_empty());

    sqlx::query("update instruction_proposals set state = 'declined', note = $2, decided_at = now() where id = $1").bind(id).bind(note).execute(&state.pool).await?;

    if let Some(conversation_id) = found.conversation_id.filter(|_| request.notify) {
        let role = page_of_layer(&found.layer).is_some();
        let text = if request.redo {
            let read_with = if role { "knowledge_read" } else { "get_instructions" };
            let mut text = format!("The {} instructions changed after you proposed your edit to them. Read them again with {read_with} and, if your edit still applies, propose it again on the current text.", found.layer_name);

            if let Some(overlap) = instructions::overlap(&found.base_text, &found.current_text, &found.text) {
                text.push_str(&format!(" Your edit and the newer change touch the same lines; between the markers, the first part is the current text and the second is your edit:\n\n```text\n{overlap}\n```\n\nPropose one wording that settles both, and say in the reason what you changed."));
            }

            with_note(text, note)
        } else {
            declined(&found.layer_name, role, note)
        };

        prompts::tell_agent(&state, user.id, conversation_id, text).await;
    }

    Ok(Json(publish(&state, user.id, find_owned(&state, id, user.id).await?)))
}
