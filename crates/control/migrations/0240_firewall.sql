create table firewall_rules (
    id uuid primary key default gen_random_uuid(),
    owner uuid not null references users(id) on delete cascade,
    kind text not null check (kind in ('mycelium_keys', 'agent_secrets', 'env_values', 'emails', 'custom')),
    name text not null check (length(name) between 1 and 80),
    way text not null check (way in ('outgoing', 'incoming')),
    network_action text not null check (network_action in ('block', 'redact', 'log')),
    mcp_action text not null check (mcp_action in ('block', 'redact', 'log')),
    patterns text[] not null default '{}',
    all_agents boolean not null default true,
    assistant_ids uuid[] not null default '{}',
    group_ids uuid[] not null default '{}',
    enabled boolean not null default true,
    created_at timestamptz not null default now(),
    check ((kind = 'custom') = (cardinality(patterns) > 0))
);

create unique index firewall_rules_one_of_each_kind on firewall_rules (owner, kind) where kind <> 'custom';
create index firewall_rules_owner on firewall_rules (owner, created_at);

create table firewall_events (
    id uuid primary key,
    owner uuid not null references users(id) on delete cascade,
    at timestamptz not null,
    way text not null check (way in ('outgoing', 'incoming')),
    conversation_id uuid not null,
    assistant_id uuid,
    destination text not null,
    kind text not null check (kind in ('network', 'mcp')),
    rule_id uuid not null,
    rule_name text not null,
    label text not null,
    variable text,
    action text not null check (action in ('block', 'redact', 'log')),
    request text not null,
    excerpt text not null
);

create index firewall_events_owner on firewall_events (owner, at desc, id desc);

create table firewall_allowances (
    id uuid primary key default gen_random_uuid(),
    owner uuid not null references users(id) on delete cascade,
    rule_id uuid not null references firewall_rules(id) on delete cascade,
    assistant_id uuid references assistants(id) on delete cascade,
    conversation_id uuid references conversations(id) on delete cascade,
    destination text,
    variable text,
    once boolean not null,
    automatic boolean not null default false,
    forge_id uuid references forges(id) on delete cascade,
    server_id uuid references chat_tool_servers(id) on delete cascade,
    created_at timestamptz not null default now(),
    used_at timestamptz,
    removed_at timestamptz,
    check (num_nonnulls(assistant_id, conversation_id) = 1 or (automatic and num_nonnulls(assistant_id, conversation_id) = 0)),
    check (not automatic or (not once and variable is not null and destination is not null))
);

create unique index firewall_allowances_automatic on firewall_allowances (owner, rule_id, assistant_id, conversation_id, variable, destination) nulls not distinct where automatic;

create index firewall_allowances_open on firewall_allowances (owner) where used_at is null and removed_at is null;
