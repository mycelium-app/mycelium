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
            "description": "Read what every swarm agent is using now: tokens over the last 5 minutes, hour and day, cost, how long its turn has run, its queue, its runner and its flags (a long turn without a commit, the same tool error again and again, high tokens with no changes, its machine offline and since when, messages waiting). Also the daily budgets and each account's usage windows.",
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
        {
            "name": "swarm_resume_agent",
            "description": "As the overseer, resume a swarm agent that has stalled: an idle one gets a message to carry on with the work named in its latest result, and a failed one restarts on its runner. A paused agent is not resumed: it waits until the person writes to it. Only agents in groups that are on in the Swarm, with messengers vetting as for any message. The board shows the resume with your reason.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "conversation": {"type": "string", "description": "The id of the agent's conversation, or its exact title."},
                    "message": {"type": "string", "description": "What to tell it. Defaults to carrying on with the work named in its latest result."},
                    "reason": {"type": "string", "description": "Why it is resumed, shown on the board."},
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
        "swarm_resume_agent" => {
            let (Some(target), Some(reason)) = (field("conversation"), field("reason")) else {
                return Ok(ToolReply::invalid("swarm_resume_agent needs conversation and reason, strings."));
            };
            let nothing = |message: &str| ToolReply::text(&format!("Nothing changed. {message}"), true);
            let overseer = match caller.conversation_id().await? {
                Some(conversation_id) if crate::swarm::is_overseer(state, conversation_id).await? => conversation_id,
                _ => return Ok(nothing("Only the overseer can resume swarm agents.")),
            };
            let target_id = match message_proposals::resolve(state, owner, target).await? {
                Ok(target_id) => target_id,
                Err(message) => return Ok(nothing(&message)),
            };
            let graph = crate::swarm::graph_of(state, owner).await?;
            let Some(agent) = graph.agents.into_iter().find(|agent| agent.conversation_id == Some(target_id)) else {
                let title = sqlx::query_scalar::<_, String>("select title from conversations where id = $1").bind(target_id).fetch_one(&state.pool).await?;

                return Ok(nothing(&format!("{title} is not in a group that is on in the Swarm.")));
            };
            let needs_node = sqlx::query_scalar::<_, Option<Uuid>>("select case when agent <> $2 then node_id end from conversations where id = $1").bind(target_id).bind(crate::chats::CHAT_AGENT).fetch_one(&state.pool).await?;

            if needs_node.is_some_and(|node_id| !state.hub.is_online(node_id)) {
                return Ok(nothing(crate::nodes::node_offline().message()));
            }

            let held = sqlx::query_scalar::<_, Option<chrono::DateTime<chrono::Utc>>>("select lifts_at from swarm_holds where conversation_id = $1 and holds_queue").bind(target_id).fetch_optional(&state.pool).await?;

            if let Some(lifts_at) = held {
                let until_reset = lifts_at.map(|at| format!(", or until the budget resets at {}", at.format("%-d %b %H:%M UTC"))).unwrap_or_default();

                return Ok(nothing(&format!("{} is paused. Its messages wait until the person writes to it{until_reset}.", agent.name)));
            }

            match agent.status {
                "working" => return Ok(nothing(&format!("{} is working.", agent.name))),
                "failed" => {
                    if let Err(error) = crate::continuation::switch_swarm_agent(state, owner, target_id, SwarmRunner { agent: None, account: None }, reason).await {
                        return Ok(nothing(error.message()));
                    }
                }
                _ => {
                    let already_waiting = sqlx::query_scalar::<_, bool>(
                        "select exists (
                             select 1 from message_proposals p join conversations sender on sender.id = p.conversation_id
                             where p.target_id = $2 and sender.assistant_id = (select assistant_id from conversations where id = $1)
                               and ((p.state = 'proposed' and p.messenger_id is not null)
                                 or (p.state = 'sent' and exists (select 1 from queued_prompts q where q.conversation_id = p.target_id and position(':\n\n' || p.message in q.text) > 0)))
                         )",
                    )
                    .bind(overseer)
                    .bind(target_id)
                    .fetch_one(&state.pool)
                    .await?;

                    if already_waiting {
                        return Ok(nothing(&format!("A message from you to {} is already waiting.", agent.name)));
                    }

                    let message = match (field("message"), agent.stall.latest_result.as_deref()) {
                        (Some(message), _) => message.to_string(),
                        (None, Some(latest)) => format!("Carry on with the work named in your latest result:\n\n{latest}"),
                        (None, None) => "Carry on with your open work.".to_string(),
                    };

                    if let Err(refusal) = message_proposals::propose(state, overseer, &target_id.to_string(), &message, reason).await? {
                        return Ok(ToolReply::text(&refusal, true));
                    }
                }
            }

            crate::swarm::post_as(state, owner, overseer, &format!("Resumed {}: {reason}", agent.name)).await?;

            ToolReply::text(&format!("Resumed {}. The resume is on the swarm board.", agent.name), false)
        }
        _ => ToolReply::invalid("Unknown swarm usage tool."),
    })
}
