alter table project_checkouts add column remotes_read_at timestamptz default now();

update project_checkouts set remotes_read_at = null;
