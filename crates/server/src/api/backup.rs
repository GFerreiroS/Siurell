//! Copia de todo en un archivo, y volver a una copia.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process,
    str::FromStr,
    time::Duration,
};

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use http_body_util::BodyExt;
use sqlx::{
    Connection, SqliteConnection,
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
};
use tokio::{sync::Mutex, time::timeout};
use tower_http::services::ServeFile;

use crate::{
    app::AppState,
    auth::Admin,
    db::{self, Db},
    error::{ApiError, ApiResult, too_slow},
};

pub const DATABASE: &str = "dashboard.db";
/// Copia ya comprobada que se pone en su sitio al arrancar.
const RESTORE: &str = "restore.db";
/// Lo que había antes de volver a una copia.
const PREVIOUS: &str = "before-restore.db";
const SENDING: &str = "copy.tmp";
const RECEIVING: &str = "upload.tmp";
/// Con dos semanas de historial de varias máquinas no llega a la décima parte.
const MAX_SIZE: u64 = 2 << 30;
/// Sin que llegue nada.
const STALLED: Duration = Duration::from_secs(30);
/// SQLite reparte cada base en tres archivos.
const PARTS: [&str; 3] = ["-wal", "-shm", ""];

/// Una copia cada vez, en un sentido o en otro.
static BUSY: Mutex<()> = Mutex::const_new(());

pub fn routes() -> Router<AppState> {
    Router::new().route("/backup", get(download).put(restore))
}

async fn download(_: Admin, State(state): State<AppState>) -> ApiResult<Response> {
    let _busy = BUSY.try_lock().map_err(|_| busy())?;
    let path = state.sampler.data_dir().join(SENDING);
    let sent = async {
        copy(&state.db, &path).await?;
        // Queda abierto: se puede borrar ya y se envía entero igualmente.
        ServeFile::new(&path).try_call(Request::new(Body::empty())).await.map_err(ApiError::internal)
    };
    let sent = sent.await;
    remove(&path);
    let date: String = sqlx::query_scalar("SELECT date('now')").fetch_one(&state.db).await?;
    let name = format!("attachment; filename=\"dashboard-{date}.db\"");
    let headers = [
        (header::CONTENT_TYPE, HeaderValue::from_static("application/vnd.sqlite3")),
        (header::CONTENT_DISPOSITION, HeaderValue::try_from(name).map_err(ApiError::internal)?),
    ];
    Ok((headers, sent?.map(Body::new)).into_response())
}

/// Todo menos las sesiones abiertas.
async fn copy(db: &Db, path: &Path) -> ApiResult<()> {
    remove(path);
    // Lleva la contraseña cifrada y claves de fuera. SQLite acepta que ya exista si está vacío.
    create(path).map_err(ApiError::internal)?;
    let text = path.to_str().ok_or_else(|| ApiError::internal("the data folder isn't UTF-8"))?;
    sqlx::query("VACUUM INTO ?").bind(text).execute(db).await?;
    let mut conn = plain(path).await?;
    sqlx::query("DELETE FROM sessions").execute(&mut conn).await?;
    Ok(conn.close().await?)
}

/// En un solo archivo, sin `-wal`.
async fn plain(path: &Path) -> Result<SqliteConnection, sqlx::Error> {
    let options = SqliteConnectOptions::from_str("sqlite:")?.filename(path);
    SqliteConnection::connect_with(&options.journal_mode(SqliteJournalMode::Delete)).await
}

/// El cuerpo es el archivo. Si vale, el servidor se reinicia con él.
async fn restore(_: Admin, State(state): State<AppState>, req: Request) -> ApiResult<StatusCode> {
    let _busy = BUSY.try_lock().map_err(|_| busy())?;
    let folder = state.sampler.data_dir();
    let path = folder.join(RECEIVING);
    let result = async {
        receive(req.into_body(), &path).await?;
        check(&path).await?;
        fs::rename(&path, folder.join(RESTORE)).map_err(ApiError::internal)
    };
    let result = result.await;
    remove(&path);
    result?;
    println!("restarting with a backup");
    tokio::spawn(async {
        // Lo que tarda en salir la respuesta. Después lo vuelve a arrancar su supervisor.
        tokio::time::sleep(Duration::from_secs(1)).await;
        process::exit(0);
    });
    Ok(StatusCode::NO_CONTENT)
}

async fn receive(mut body: Body, path: &Path) -> ApiResult<()> {
    remove(path);
    let mut file = create(path).map_err(ApiError::internal)?;
    let mut size = 0;
    while let Some(frame) = timeout(STALLED, body.frame()).await.map_err(|_| too_slow())? {
        let frame = frame.map_err(|_| ApiError::bad_request("The file didn't arrive in full."))?;
        let Ok(data) = frame.into_data() else { continue };
        size += data.len() as u64;
        if size > MAX_SIZE {
            return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "The file is over 2 GB."));
        }
        // La SD puede tardar: no se bloquea a quien esté usando la web.
        file = tokio::task::spawn_blocking(move || file.write_all(&data).map(|()| file))
            .await
            .map_err(ApiError::internal)?
            .map_err(ApiError::internal)?;
    }
    tokio::task::spawn_blocking(move || file.sync_all())
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)
}

/// Comprueba que es una copia sana y la deja lista para esta versión.
async fn check(path: &Path) -> ApiResult<()> {
    let foreign = || ApiError::validation("That file isn't a copy of this dashboard.");
    let healthy = async {
        let mut conn = plain(path).await?;
        let state: String = sqlx::query_scalar("PRAGMA quick_check(1)").fetch_one(&mut conn).await?;
        let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(&mut conn).await?;
        let versions: i64 =
            sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations").fetch_one(&mut conn).await?;
        conn.close().await?;
        Ok::<_, sqlx::Error>(state == "ok" && users == 1 && versions > 0)
    };
    if !healthy.await.unwrap_or(false) {
        return Err(foreign());
    }
    let db = db::open(path).await.map_err(|err| {
        eprintln!("can't use the backup: {err}");
        ApiError::validation("That copy is from a newer version of the dashboard. Update this one first.")
    })?;
    sqlx::query("DELETE FROM sessions").execute(&db).await?;
    db.close().await;
    // Sin `-wal` cabe en un solo archivo.
    Ok(plain(path).await?.close().await?)
}

/// Al arrancar, antes de abrir la base: pone en su sitio la copia que se haya subido.
pub fn swap(folder: &Path) -> io::Result<()> {
    let new = folder.join(RESTORE);
    if !new.exists() {
        return Ok(());
    }
    let part = |name: &str, part: &str| folder.join(format!("{name}{part}"));
    if folder.join(DATABASE).exists() {
        for suffix in PARTS {
            remove(&part(PREVIOUS, suffix));
        }
    }
    // La base va la última: si se corta la luz a medias, al volver se sigue por donde iba.
    for suffix in PARTS {
        match fs::rename(part(DATABASE, suffix), part(PREVIOUS, suffix)) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
    }
    fs::rename(new, folder.join(DATABASE))?;
    File::open(folder)?.sync_all()
}

fn create(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// Con lo que SQLite haya dejado al lado.
fn remove(path: &Path) {
    for suffix in PARTS.into_iter().chain(["-journal"]) {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let _ = fs::remove_file(PathBuf::from(name));
    }
}

fn busy() -> ApiError {
    ApiError::conflict("Another copy is being made. Wait a moment.")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("dashboard-{name}-{}", process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    async fn sql(db: &Db, sql: &'static str) {
        sqlx::query(sql).execute(db).await.unwrap();
    }

    #[tokio::test]
    async fn va_y_vuelve() {
        let folder = Folder::new("copia");
        let db = db::open(&folder.0.join(DATABASE)).await.unwrap();
        sql(&db, "INSERT INTO users (id, password_hash) VALUES (1, 'x')").await;
        sql(&db, "INSERT INTO hosts (id, name) VALUES ('orion', 'Orion')").await;
        sql(&db, "INSERT INTO sessions (token_hash, csrf_token, created_at, expires_at) VALUES ('a', 'b', 'c', 'd')").await;
        let copied = folder.0.join("copia.db");
        copy(&db, &copied).await.unwrap();
        // Lo que pasa después de la copia no vuelve.
        sql(&db, "UPDATE hosts SET name = 'Otra'").await;
        check(&copied).await.unwrap();
        db.close().await;
        fs::rename(&copied, folder.0.join(RESTORE)).unwrap();
        swap(&folder.0).unwrap();
        swap(&folder.0).unwrap();

        let name = |file: &str| {
            let path = folder.0.join(file);
            async move {
                let db = db::open(&path).await.unwrap();
                let name: String = sqlx::query_scalar("SELECT name FROM hosts").fetch_one(&db).await.unwrap();
                let sessions: i64 =
                    sqlx::query_scalar("SELECT count(*) FROM sessions").fetch_one(&db).await.unwrap();
                (name, sessions)
            }
        };
        assert_eq!(name(DATABASE).await, ("Orion".into(), 0));
        assert_eq!(name(PREVIOUS).await, ("Otra".into(), 1));
    }

    #[tokio::test]
    async fn no_se_traga_cualquier_cosa() {
        let folder = Folder::new("raro");
        let path = folder.0.join("x.db");
        for data in [&b""[..], b"hola", b"SQLite format 3\0 pero no"] {
            fs::write(&path, data).unwrap();
            assert!(check(&path).await.is_err());
        }
        // De una versión posterior.
        remove(&path);
        let db = db::open(&path).await.unwrap();
        sql(&db, "INSERT INTO users (id, password_hash) VALUES (1, 'x')").await;
        sql(&db, "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (9999, 'x', 1, x'00', 0)").await;
        db.close().await;
        assert!(check(&path).await.unwrap_err().to_string().contains("newer version"));
    }
}
