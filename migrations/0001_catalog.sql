-- Fechas: texto RFC 3339 en UTC ('2026-12-23T12:00:00Z'), se ordenan como texto.
CREATE TABLE hosts (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    address    TEXT,
    tags       TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(tags)),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
) STRICT;

-- Lo que describe el servicio. Un registro por API podrá sobrescribirlo.
CREATE TABLE services (
    host_id       TEXT NOT NULL REFERENCES hosts (id),
    id            TEXT NOT NULL,
    name          TEXT NOT NULL,
    url           TEXT,
    description   TEXT,
    icon          TEXT,
    version       TEXT,
    repository    TEXT,
    docs_url      TEXT,
    tags          TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(tags)),
    via_tailscale INTEGER NOT NULL DEFAULT 0 CHECK (via_tailscale IN (0, 1)),
    source        TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual', 'api')),
    status        TEXT NOT NULL DEFAULT 'unknown'
                  CHECK (status IN ('unknown', 'online', 'offline', 'degraded', 'stale')),
    last_seen     TEXT,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    PRIMARY KEY (host_id, id)
) STRICT, WITHOUT ROWID;

-- Lo que decide el administrador. Un registro por API nunca lo toca.
CREATE TABLE service_preferences (
    host_id     TEXT NOT NULL,
    service_id  TEXT NOT NULL,
    alias       TEXT,
    favorite    INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0, 1)),
    archived    INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    maintenance INTEGER NOT NULL DEFAULT 0 CHECK (maintenance IN (0, 1)),
    sort_order  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (host_id, service_id),
    FOREIGN KEY (host_id, service_id) REFERENCES services (host_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- Un único administrador.
CREATE TABLE users (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    password_hash TEXT NOT NULL,
    updated_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
) STRICT;

-- token_hash: SHA-256 en hexadecimal; el token solo lo tiene el navegador.
CREATE TABLE sessions (
    token_hash TEXT PRIMARY KEY,
    csrf_token TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    expires_at TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX sessions_expires ON sessions (expires_at);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT, WITHOUT ROWID;
