-- Lo que pasa: problemas con principio y fin, y novedades (que empiezan y acaban a la vez).
CREATE TABLE events (
    id         INTEGER PRIMARY KEY,
    kind       TEXT NOT NULL,
    host_id    TEXT REFERENCES hosts (id) ON UPDATE CASCADE ON DELETE CASCADE,
    service_id TEXT,
    -- El disco o el repositorio. Vacío en lo demás.
    subject    TEXT NOT NULL DEFAULT '',
    title      TEXT NOT NULL,
    detail     TEXT NOT NULL,
    url        TEXT,
    started_at TEXT NOT NULL,
    ended_at   TEXT,
    -- ¿Se ha avisado ya por Discord del principio y del fin?
    told_start INTEGER NOT NULL DEFAULT 0 CHECK (told_start IN (0, 1)),
    told_end   INTEGER NOT NULL DEFAULT 0 CHECK (told_end IN (0, 1)),
    FOREIGN KEY (host_id, service_id) REFERENCES services (host_id, id) ON UPDATE CASCADE ON DELETE CASCADE
) STRICT;
CREATE INDEX events_started ON events (started_at);
CREATE INDEX events_service ON events (host_id, service_id);
-- Un solo problema abierto de cada cosa.
CREATE UNIQUE INDEX events_open ON events (kind, ifnull(host_id, ''), ifnull(service_id, ''), subject)
    WHERE ended_at IS NULL;

-- Repositorios de GitHub que se siguen.
CREATE TABLE repositories (
    full_name  TEXT PRIMARY KEY COLLATE NOCASE,
    -- Lo último que se sabe, en JSON.
    data       TEXT NOT NULL CHECK (json_valid(data)),
    synced_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    -- Por qué falló el último intento.
    error      TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
) STRICT;

-- Sus números: una muestra por hora durante dos semanas.
CREATE TABLE repository_info (
    full_name TEXT NOT NULL COLLATE NOCASE REFERENCES repositories (full_name) ON DELETE CASCADE,
    at        TEXT NOT NULL,
    info      TEXT NOT NULL CHECK (json_valid(info)),
    PRIMARY KEY (full_name, at)
) STRICT;
