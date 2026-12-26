alter table firewall_rules
    add column never_masked text[] not null default '{}',
    add column not_applied_to text[] not null default '{}';

alter table firewall_events add column exception text;

update firewall_rules set never_masked = array['noreply@anthropic.com', 'noreply@openai.com'] where kind = 'emails';
