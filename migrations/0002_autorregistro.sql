-- Claves con las que una máquina registra sus propios servicios.
CREATE TABLE tokens (
    id           INTEGER PRIMARY KEY,
    host_id      TEXT NOT NULL REFERENCES hosts (id) ON UPDATE CASCADE ON DELETE CASCADE,
    -- SHA-256 en hexadecimal: la clave solo se enseña al crearla.
    token_hash   TEXT NOT NULL UNIQUE,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    last_used_at TEXT
) STRICT;

-- Segundos que vale una señal. Sin él no se deduce el estado.
ALTER TABLE services ADD COLUMN ttl_seconds INTEGER CHECK (ttl_seconds BETWEEN 30 AND 86400);
