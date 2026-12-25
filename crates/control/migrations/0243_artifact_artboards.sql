create table artifact_artboards (
    artifact_id uuid not null references artifacts(id) on delete cascade,
    sha256 text not null check (sha256 ~ '^[0-9a-f]{64}$'),
    primary key (artifact_id, sha256)
);

create index artifact_artboards_sha256 on artifact_artboards (sha256);
