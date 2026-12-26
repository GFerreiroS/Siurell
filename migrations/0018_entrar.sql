-- Verificación en dos pasos. El secreto hace falta entero para calcular los códigos: no se puede guardar su hash.
ALTER TABLE users ADD COLUMN totp_secret TEXT;
-- El último periodo de 30 segundos cuyo código se ha usado: cada código vale una vez.
ALTER TABLE users ADD COLUMN totp_step INTEGER NOT NULL DEFAULT 0;
-- Para cuando se pierde el móvil. Cada uno vale una vez.
CREATE TABLE recovery_codes (
    code_hash TEXT PRIMARY KEY
) STRICT, WITHOUT ROWID;

-- Desde dónde se ha entrado, para reconocer una sesión que no es de uno.
ALTER TABLE sessions ADD COLUMN address TEXT;
ALTER TABLE sessions ADD COLUMN agent TEXT;
ALTER TABLE sessions ADD COLUMN seen_at TEXT;

-- Navegadores en los que ya se ha entrado bien alguna vez. No dan acceso: tienen sus propios intentos, para que
-- alguien probando contraseñas no deje fuera a la persona.
CREATE TABLE devices (
    token_hash TEXT PRIMARY KEY,
    seen_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
) STRICT, WITHOUT ROWID;
