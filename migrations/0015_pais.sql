-- Los festivos dependen del país que se elija. Quien ya tenía los de aquí los conserva.
INSERT OR IGNORE INTO settings (key, value)
SELECT 'holidays', '{"country":"ES","region":"ES-IB","town":"Palma","calendar":null}'
WHERE EXISTS (SELECT 1 FROM holidays WHERE place = 'Palma');
UPDATE holidays SET place = 'country' WHERE place = 'Spain';
