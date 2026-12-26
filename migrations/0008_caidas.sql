-- Ratos en los que un servicio no ha funcionado, en segundos. Aparte de `events`: allí no se apunta un servicio
-- que calla porque su máquina está apagada.
CREATE TABLE downtime (
    host_id    TEXT NOT NULL,
    service_id TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at   INTEGER,
    PRIMARY KEY (host_id, service_id, started_at),
    FOREIGN KEY (host_id, service_id) REFERENCES services (host_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT;
CREATE UNIQUE INDEX downtime_open ON downtime (host_id, service_id) WHERE ended_at IS NULL;
