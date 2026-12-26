-- La persona ha cambiado las etiquetas en la web: el autorregistro ya no las toca.
ALTER TABLE services ADD COLUMN own_tags INTEGER NOT NULL DEFAULT 0 CHECK (own_tags IN (0, 1));
