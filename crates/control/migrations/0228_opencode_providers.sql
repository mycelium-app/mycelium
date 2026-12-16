create table opencode_providers (
    provider_id uuid primary key references model_providers(id) on delete cascade,
    owner uuid not null references users(id) on delete cascade
);

create index opencode_providers_owner on opencode_providers (owner);

alter table user_settings add column default_mode_opencode text;
