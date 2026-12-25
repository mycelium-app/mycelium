use super::call::{ToolCall, ToolReply};
use crate::error::{ApiError, ApiResult};
use crate::message_proposals;
use crate::swarm_usage::{self, SwarmRunner};
use mycelium_proto::conversation::AgentId;
use serde_json::{Value, json};
use uuid::Uuid;

const SORTS: [&str; 7] = ["tokens_5m", "tokens_1h", "tokens_24h", "turn", "commits_1h", "name", "state"];

pub fn definitions() -> Value {
    json!([
        {
            "name": "swarm_usage",
            "description": "Read what every swarm agent is using now: tokens over the last 5 minutes, hour and day, cost, how long its turn has run, its queue, its runner and its flags (a long turn without a commit, the same tool error again and again, high tokens with no changes, messages waiting). Also the daily budgets and each account's usage windows.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "group": {"type": "string", "description": "The name or id of a group, to list only its agents."},
                    "sort": {"type": "string", "enum": SORTS, "description": "Defaults to tokens_1h."},
                    "descending": {"type": "boolean", "description": "Defaults to true."},
                },
            },
        },
        {
            "name": "swarm_move_agent",
            "description": "As the overseer, move a swarm agent to another signed-in account or agent on its node. During a turn the move waits for the turn to end. The board shows the move with your reason.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "conversation": {"type": "string", "description": "The id of the agent's conversation, or its exact title."},
                    "agent": {"type": "string", "enum": AgentId::ALL.map(AgentId::as_str), "description": "Defaults to the agent it runs on now."},
                    "account": {"type": "string", "description": "A signed-in account, as swarm_usage lists it. Leave it out to let Mycelium pick the account with the most left."},
                    "reason": {"type": "string", "description": "Why it moves, shown on the board."},
                },
                "required": ["conversation", "reason"],
            },
        },
        {
            "name": "swarm_pause_agent",
            "description": "As the overseer, pause a swarm agent: its turn is interrupted and its queue waits until the person writes to it. A team agent's duty is paused until the person resumes it. The board shows the pause with your reason.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "conversation": {"type": "string", "description": "The id of the agent's conversation, or its exact title."},
                    "reason": {"type": "string", "description": "Why it is paused, shown on the board."},
                },
                "required": ["conversation", "reason"],
            },
        },
    ])
}

pub async fn call(call: ToolCall<'_>) -> ApiResult<ToolReply> {
    let ToolCall { caller, tool, arguments, .. } = call;
    let state = caller.state;
    let field = |name: &str| arguments.get(name).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty());
    let owner = caller.owner().await?;

    Ok(match tool {
        "swarm_usage" => {
            let group = match field("group") {
                Some(group) => match sqlx::query_scalar::<_, Uuid>("select id from groups where owner = $1 and (id::text = lower($2) or name = $2)").bind(owner).bind(group).fetch_optional(&state.pool).await? {
                    Some(group) => Some(group),
                    None => return Ok(ToolReply::text(&format!("Nothing was read. None of the person's groups is {group}."), true)),
                },
                None => None,
            };
            let mut usage = swarm_usage::usage_for(state, owner, group).await?;
            let descending = arguments.get("descending").and_then(Value::as_bool).unwrap_or(true);

            if !usage.sort(field("sort").unwrap_or("tokens_1h"), descending) {
                return Ok(ToolReply::invalid(&format!("sort is one of {}.", SORTS.join(", "))));
            }

            let json = serde_json::to_string(&usage).map_err(ApiError::internal)?;

            ToolReply::text(&format!("{}\n\nAs JSON:\n{json}", usage.summary(usize::MAX)), false)
        }
        "swarm_move_agent" | "swarm_pause_agent" => {
            let (Some(target), Some(reason)) = (field("conversation"), field("reason")) else {
                return Ok(ToolReply::invalid(&format!("{tool} needs conversation and reason, strings.")));
            };
            let nothing = |message: &str| ToolReply::text(&format!("Nothing changed. {message}"), true);
            let is_overseer = match caller.conversation_id().await? {
                Some(conversation_id) => crate::swarm::is_overseer(state, conversation_id).await?,
                None => false,
            };

            if !is_overseer {
                return Ok(nothing("Only the overseer can move or pause swarm agents."));
            }

            let target_id = match message_proposals::resolve(state, owner, target).await? {
                Ok(target_id) => target_id,
                Err(message) => return Ok(nothing(&message)),
            };

            if tool == "swarm_pause_agent" {
                return Ok(match swarm_usage::pause_agent(state, owner, target_id, reason, None).await {
                    Ok(name) => ToolReply::text(&format!("Paused {name}. The pause is on the swarm board."), false),
                    Err(error) => nothing(error.message()),
                });
            }

            let agent = match field("agent").map(crate::store::parse_enum::<AgentId>).transpose() {
                Ok(agent) => agent,
                Err(_) => return Ok(nothing("The agent is claude, codex, vibe or opencode.")),
            };

            match swarm_usage::move_agent(state, owner, target_id, SwarmRunner { agent, account: field("account").map(str::to_string) }, reason).await {
                Ok(moved) if moved.pending => ToolReply::text(&format!("{} moves when its turn ends. The board shows the move then.", moved.name), false),
                Ok(moved) if moved.switched => ToolReply::text(&format!("Moved {} to {}. The move is on the swarm board.", moved.name, moved.label), false),
                Ok(moved) => nothing(&format!("{} already runs on {}.", moved.name, moved.label)),
                Err(error) => nothing(error.message()),
            }
        }
        _ => ToolReply::invalid("Unknown swarm usage tool."),
    })
}
