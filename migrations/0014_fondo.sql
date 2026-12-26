-- La imagen de fondo de la web. Solo hay una.
CREATE TABLE wallpaper (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    version TEXT NOT NULL,
    type    TEXT NOT NULL,
    data    BLOB NOT NULL
) STRICT;
