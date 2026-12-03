alter table logins add column out_of_credits boolean;
alter table account_limits alter column limited_until drop not null;
alter table account_limits add column recorded_at timestamptz not null default now();
