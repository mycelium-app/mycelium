alter table conversation_usage_samples add column output_tokens bigint not null default 0 check (output_tokens >= 0);
