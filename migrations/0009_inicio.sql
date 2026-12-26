-- Calendarios de la pestaña de inicio. La dirección da acceso a todo el calendario: no se enseña nunca.
CREATE TABLE calendars (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    url  TEXT NOT NULL UNIQUE
) STRICT;
