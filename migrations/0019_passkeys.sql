-- Claves de acceso (WebAuthn). Aquí solo está la parte pública: con ella se comprueba una firma, no se puede hacer.
CREATE TABLE passkeys (
    -- El identificador que da el gestor de contraseñas, en base64url.
    credential_id TEXT PRIMARY KEY,
    -- La parte pública, en DER (SubjectPublicKeyInfo).
    public_key    BLOB NOT NULL,
    -- El número de COSE: -7, -8 o -257.
    algorithm     INTEGER NOT NULL,
    -- El dominio para el que se creó: no vale en otro.
    site          TEXT NOT NULL,
    name          TEXT NOT NULL,
    -- Cuántas veces se ha usado, si el gestor lo cuenta. Si va hacia atrás, hay una copia.
    counter       INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    used_at       TEXT
) STRICT, WITHOUT ROWID;
