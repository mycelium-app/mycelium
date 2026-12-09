create table user_identities (
    issuer text not null,
    subject text not null,
    user_id uuid not null references users(id) on delete cascade,
    created_at timestamptz not null default now(),
    primary key (issuer, subject)
);
