//! Conexión a SQLite y migraciones.
use std::{
    fs::{OpenOptions, Permissions, set_permissions},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    time::Duration,
};

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

pub type Db = sqlx::SqlitePool;

/// Conexiones para lo que cambia la persona y para leer.
pub async fn open(path: &Path) -> Result<Db, sqlx::Error> {
    // Un corte de luz no puede perder un alta ya confirmada.
    open_with(path, SqliteSynchronous::Full, 3).await
}

/// Conexión para los avisos de los servicios. Se escriben en la RAM y el sistema los pasa a la SD agrupados,
/// en menos de un minuto. Un corte de luz puede perder los últimos, pero no estropea la base.
pub async fn open_signals(path: &Path) -> Result<Db, sqlx::Error> {
    open_with(path, SqliteSynchronous::Normal, 1).await
}

/// Lo que puede crecer la copia de un visitante de la demo, en páginas de 4 KiB.
const COPY_GROWTH: i64 = 4096;

/// Una copia de `db` para un visitante de la demo. Se borra con él: no hace falta que resista un corte de luz.
pub async fn open_copy(db: &Db, path: &Path) -> Result<Db, sqlx::Error> {
    let target = path.to_str().unwrap_or_default();
    sqlx::query("VACUUM INTO ?").bind(target).execute(db).await?;
    let pages: i64 = sqlx::query_scalar("PRAGMA page_count").fetch_one(db).await?;
    let options = SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Memory)
        .synchronous(SqliteSynchronous::Off)
        .busy_timeout(Duration::from_secs(5))
        .pragma("max_page_count", (pages + COPY_GROWTH).to_string());
    connect(options, 1).await
}

async fn open_with(path: &Path, synchronous: SqliteSynchronous, connections: u32) -> Result<Db, sqlx::Error> {
    // Contiene la contraseña cifrada y las sesiones. SQLite da a -wal y -shm los permisos de este archivo.
    OpenOptions::new().append(true).create(true).mode(0o600).open(path)?;
    set_permissions(path, Permissions::from_mode(0o600))?;
    let options = SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(synchronous)
        .busy_timeout(Duration::from_secs(5));
    connect(options, connections).await
}

/// Base de datos en memoria, con el esquema aplicado.
#[cfg(test)]
pub async fn memory() -> Db {
    let options = SqliteConnectOptions::new().in_memory(true).foreign_keys(true);
    connect(options, 1).await.unwrap()
}

async fn connect(options: SqliteConnectOptions, connections: u32) -> Result<Db, sqlx::Error> {
    let db = SqlitePoolOptions::new()
        .max_connections(connections)
        // Con una base en memoria, cerrar la conexión la borraría.
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await?;
    sqlx::migrate!("../../migrations").run(&db).await?;
    Ok(db)
}

/// ¿El error es una clave repetida?
pub fn is_unique_violation(err: &sqlx::Error) -> bool {
    err.as_database_error().is_some_and(|e| e.is_unique_violation())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn no_se_borra_una_maquina_con_servicios() {
        let db = memory().await;
        sqlx::query("INSERT INTO hosts (id, name) VALUES ('orion', 'Orion')").execute(&db).await.unwrap();
        sqlx::query("INSERT INTO services (host_id, id, name) VALUES ('orion', 'x', 'X')")
            .execute(&db)
            .await
            .unwrap();
        let deleted = sqlx::query("DELETE FROM hosts WHERE id = 'orion'").execute(&db).await;
        assert!(deleted.unwrap_err().as_database_error().unwrap().is_foreign_key_violation());
    }
}
