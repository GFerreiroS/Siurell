-- El calendario es propio: ya no se leen los de fuera.
DROP TABLE calendars;
CREATE TABLE calendar_events (
    id   INTEGER PRIMARY KEY,
    uid  TEXT NOT NULL UNIQUE,
    -- Uno o varios bloques VEVENT (RFC 5545): el evento y los días sueltos de la serie que se han cambiado.
    -- Se guarda tal cual para no perder al exportar lo que aquí no se enseña.
    ics  TEXT NOT NULL,
    -- De dónde son las horas que no lo dicen.
    zone TEXT NOT NULL
) STRICT;

-- Veces que se abre cada servicio, por días: de ahí salen los más usados.
CREATE TABLE service_opens (
    host_id    TEXT NOT NULL,
    service_id TEXT NOT NULL,
    -- Días desde 1970.
    day        INTEGER NOT NULL,
    count      INTEGER NOT NULL,
    PRIMARY KEY (host_id, service_id, day),
    FOREIGN KEY (host_id, service_id) REFERENCES services (host_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
