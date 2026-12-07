-- Hosted Studio state. Portable project bundles continue to use SQLite.
CREATE COLLATION studio_nocase (provider = icu, locale = 'und-u-ks-level2', deterministic = false);

CREATE TABLE workspaces (
    endpoint TEXT NOT NULL,
    project_id TEXT NOT NULL CHECK (project_id <> ''),
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    created_ms BIGINT NOT NULL,
    PRIMARY KEY (endpoint, project_id)
);

CREATE TABLE sessions (
    id TEXT PRIMARY KEY NOT NULL,
    access_token TEXT NOT NULL,
    refresh_token TEXT NOT NULL,
    project_id TEXT NOT NULL
);

CREATE TABLE curations (
    project TEXT NOT NULL,
    id TEXT NOT NULL,
    name TEXT NOT NULL,
    revision BIGINT NOT NULL CHECK (revision > 0),
    encoding INTEGER NOT NULL CHECK (encoding > 0),
    payload TEXT NOT NULL,
    updated_ms BIGINT NOT NULL,
    PRIMARY KEY (project, id)
);

CREATE TABLE dataset_robots (
    project TEXT NOT NULL,
    dataset TEXT NOT NULL,
    version TEXT NOT NULL,
    document JSONB NOT NULL,
    PRIMARY KEY (project, dataset)
);

CREATE TABLE dataset_joint_roles (
    project TEXT NOT NULL,
    dataset TEXT NOT NULL,
    version TEXT NOT NULL,
    document JSONB NOT NULL,
    PRIMARY KEY (project, dataset)
);

CREATE TABLE training_runs (
    project TEXT NOT NULL,
    id TEXT NOT NULL,
    document JSONB NOT NULL,
    PRIMARY KEY (project, id)
);

CREATE TABLE curated_views (
    project TEXT NOT NULL,
    name TEXT NOT NULL COLLATE studio_nocase,
    statement TEXT NOT NULL,
    PRIMARY KEY (project, name)
);

CREATE TABLE published_models (
    project TEXT NOT NULL,
    name TEXT NOT NULL COLLATE studio_nocase,
    model TEXT NOT NULL,
    camera TEXT NOT NULL,
    run_id TEXT NOT NULL,
    step BIGINT NOT NULL,
    created_ms BIGINT NOT NULL,
    PRIMARY KEY (project, name)
);

CREATE TABLE robot_connector_tokens (
    endpoint TEXT NOT NULL,
    project_id TEXT NOT NULL,
    token_sha256 BYTEA NOT NULL UNIQUE CHECK (length(token_sha256) = 32),
    PRIMARY KEY (endpoint, project_id),
    FOREIGN KEY (endpoint, project_id)
        REFERENCES workspaces (endpoint, project_id) ON DELETE CASCADE
);

CREATE TABLE staged_episodes (
    endpoint TEXT NOT NULL,
    project_id TEXT NOT NULL,
    dataset TEXT NOT NULL,
    episode TEXT NOT NULL,
    size BIGINT NOT NULL CHECK (size > 0),
    received BIGINT NOT NULL CHECK (received BETWEEN 0 AND size),
    PRIMARY KEY (endpoint, project_id, dataset, episode),
    FOREIGN KEY (endpoint, project_id)
        REFERENCES workspaces (endpoint, project_id) ON DELETE CASCADE
);

CREATE TABLE staged_episode_parts (
    endpoint TEXT NOT NULL,
    project_id TEXT NOT NULL,
    dataset TEXT NOT NULL,
    episode TEXT NOT NULL,
    start BIGINT NOT NULL CHECK (start >= 0),
    bytes BYTEA NOT NULL CHECK (length(bytes) > 0),
    PRIMARY KEY (endpoint, project_id, dataset, episode, start),
    FOREIGN KEY (endpoint, project_id, dataset, episode)
        REFERENCES staged_episodes (endpoint, project_id, dataset, episode) ON DELETE CASCADE
);

CREATE INDEX curations_recency ON curations(project, updated_ms DESC, id);
