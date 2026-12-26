-- Imagen de cada servicio. La que sube la persona manda sobre la que envía el propio servicio.
CREATE TABLE service_images (
    host_id    TEXT NOT NULL,
    service_id TEXT NOT NULL,
    by_person  INTEGER NOT NULL CHECK (by_person IN (0, 1)),
    -- Cambia con el contenido: va en la dirección y el navegador puede guardar la imagen.
    version    TEXT NOT NULL,
    type       TEXT NOT NULL,
    data       BLOB NOT NULL,
    PRIMARY KEY (host_id, service_id),
    FOREIGN KEY (host_id, service_id) REFERENCES services (host_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT;
