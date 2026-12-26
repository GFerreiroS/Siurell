-- Cómo quiere ver la persona cada servicio en la portada.
ALTER TABLE service_preferences ADD COLUMN section TEXT;
-- Qué datos enseña la tarjeta y cuándo se ponen de color, en JSON. NULL: los primeros.
ALTER TABLE service_preferences ADD COLUMN card TEXT CHECK (json_valid(card));
