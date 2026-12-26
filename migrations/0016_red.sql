-- Por qué red se llega a cada servicio, con el nombre que se quiera: antes solo podía ser Tailscale.
ALTER TABLE services ADD COLUMN network TEXT;
UPDATE services SET network = 'Tailscale' WHERE via_tailscale = 1;
ALTER TABLE services DROP COLUMN via_tailscale;
