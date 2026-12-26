-- Lo último que ha enviado cada servicio sobre sí mismo: un objeto JSON con los campos que quiera.
ALTER TABLE services ADD COLUMN info TEXT CHECK (json_valid(info));
ALTER TABLE services ADD COLUMN info_at TEXT;

-- Historial: una muestra cada 5 minutos como mucho, durante dos semanas.
CREATE TABLE service_info (
    host_id    TEXT NOT NULL,
    service_id TEXT NOT NULL,
    -- Comienzo del tramo de 5 minutos. Dentro de un tramo vale lo último que llega.
    at         TEXT NOT NULL,
    info       TEXT NOT NULL CHECK (json_valid(info)),
    PRIMARY KEY (host_id, service_id, at),
    FOREIGN KEY (host_id, service_id) REFERENCES services (host_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT;
CREATE INDEX service_info_at ON service_info (at);
