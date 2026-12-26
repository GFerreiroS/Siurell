-- Festivos que se leen de fuera: los de toda España, los de las islas y los de Palma.
CREATE TABLE holidays (
    -- 2026-12-25
    day   TEXT NOT NULL,
    place TEXT NOT NULL,
    name  TEXT NOT NULL,
    PRIMARY KEY (day, place)
) STRICT, WITHOUT ROWID;

-- Quitado a mano de «Most used».
ALTER TABLE service_preferences ADD COLUMN off_home INTEGER NOT NULL DEFAULT 0 CHECK (off_home IN (0, 1));
