-- Servicios borrados en la web que su máquina sigue enviando: se ignoran hasta que la persona diga lo contrario.
CREATE TABLE forgotten (
    host_id    TEXT NOT NULL REFERENCES hosts (id) ON UPDATE CASCADE ON DELETE CASCADE,
    id         TEXT NOT NULL,
    name       TEXT NOT NULL,
    deleted_at INTEGER NOT NULL DEFAULT (unixepoch()),
    -- Última vez que lo ha enviado después de borrarlo.
    last_seen  INTEGER,
    PRIMARY KEY (host_id, id)
) STRICT, WITHOUT ROWID;
-- Quien lo vuelve a añadir a mano lo quiere.
CREATE TRIGGER forgotten_back AFTER INSERT ON services BEGIN
    DELETE FROM forgotten WHERE host_id = NEW.host_id AND id = NEW.id;
END;
