-- Estado de cada máquina: una muestra por minuto durante dos semanas. Lo más reciente está en la RAM.
CREATE TABLE machine_info (
    host_id TEXT NOT NULL REFERENCES hosts (id) ON UPDATE CASCADE ON DELETE CASCADE,
    -- Comienzo del minuto.
    at      TEXT NOT NULL,
    info    TEXT NOT NULL CHECK (json_valid(info)),
    PRIMARY KEY (host_id, at)
) STRICT;
CREATE INDEX machine_info_at ON machine_info (at);
