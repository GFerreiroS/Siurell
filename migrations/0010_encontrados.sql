-- Lo que la máquina ve en marcha (`docker/jellyfin`, `system/nginx`): de ahí sale el estado de un servicio que
-- no envía nada por su cuenta.
ALTER TABLE services ADD COLUMN found TEXT;
-- Lo que la persona no quiere que se le proponga más.
CREATE TABLE found_ignored (
    host_id TEXT NOT NULL REFERENCES hosts (id) ON UPDATE CASCADE ON DELETE CASCADE,
    key     TEXT NOT NULL,
    PRIMARY KEY (host_id, key)
) STRICT, WITHOUT ROWID;

-- Lo que tarda en responder cada servicio, medido por su máquina: una vez por minuto durante dos semanas.
CREATE TABLE latency (
    host_id    TEXT NOT NULL,
    service_id TEXT NOT NULL,
    at         INTEGER NOT NULL,
    ms         INTEGER NOT NULL,
    PRIMARY KEY (host_id, service_id, at),
    FOREIGN KEY (host_id, service_id) REFERENCES services (host_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
