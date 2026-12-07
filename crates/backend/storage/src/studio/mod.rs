//! SQLite or PostgreSQL owns Studio state. Spiral connections never participate in local CRUD.

// SeaORM's derives require public fields/types; entities stay private to storage.
#[allow(unreachable_pub)]
pub(crate) mod curated_views;
#[allow(unreachable_pub)]
pub(crate) mod curations;
mod import;
mod migrations;
#[allow(unreachable_pub)]
pub(crate) mod published_models;
#[allow(unreachable_pub)]
pub(crate) mod robot_connector_tokens;
#[allow(unreachable_pub)]
pub(crate) mod sessions;
#[allow(unreachable_pub)]
pub(crate) mod staged_episode_parts;
#[allow(unreachable_pub)]
pub(crate) mod staged_episodes;
#[allow(unreachable_pub)]
pub(crate) mod training_runs;
mod transfer;
#[allow(unreachable_pub)]
pub(crate) mod workspaces;
pub(crate) use transfer::StudioSnapshot;
#[allow(unreachable_pub)]
mod dataset_joint_roles;
#[allow(unreachable_pub)]
mod dataset_robots;

use sea_orm::{ConnectOptions, Database, DatabaseConnection, TransactionTrait};
use sea_orm_migration::MigratorTrait;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::OnceCell;

#[derive(Clone)]
pub struct StudioStore {
    inner: Arc<StudioDatabase>,
}

struct StudioDatabase {
    location: DatabaseLocation,
    connection: OnceCell<DatabaseConnection>,
}

enum DatabaseLocation {
    Sqlite(Option<PathBuf>),
    Postgres(String),
}

impl StudioStore {
    pub fn at(path: PathBuf) -> Self {
        Self {
            inner: Arc::new(StudioDatabase {
                location: DatabaseLocation::Sqlite(Some(path)),
                connection: OnceCell::new(),
            }),
        }
    }

    pub fn postgres(url: String) -> Result<Self, String> {
        let parsed = url::Url::parse(&url).map_err(|_| "Invalid Studio PostgreSQL URL")?;
        if !matches!(parsed.scheme(), "postgres" | "postgresql") {
            return Err("Studio database URL must use postgres or postgresql".into());
        }
        Ok(Self {
            inner: Arc::new(StudioDatabase {
                location: DatabaseLocation::Postgres(url),
                connection: OnceCell::new(),
            }),
        })
    }

    pub fn open_default() -> Result<Self, String> {
        if let Ok(url) = std::env::var("SPIRAL_ROBOTICS_DATABASE_URL") {
            tracing::info!("Studio PostgreSQL database");
            return Self::postgres(url);
        }
        let path = match std::env::var_os("SPIRAL_ROBOTICS_STUDIO_DB") {
            Some(path) => PathBuf::from(path),
            // Resolve against the source repository, independent of the launch
            // directory used by Cargo, Dioxus, or the backend executable.
            None => Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(3)
                .ok_or("could not determine the backend repository directory")?
                .join(".studio")
                .join("studio.sqlite3"),
        };
        let path = std::path::absolute(path).map_err(|error| error.to_string())?;
        tracing::info!(path = %path.display(), "Studio SQLite database");
        Ok(Self::at(path))
    }

    pub fn path(&self) -> Option<&Path> {
        match &self.inner.location {
            DatabaseLocation::Sqlite(path) => path.as_deref(),
            DatabaseLocation::Postgres(_) => None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn in_memory() -> Self {
        Self::in_memory_schema()
    }

    fn in_memory_schema() -> Self {
        Self {
            inner: Arc::new(StudioDatabase {
                location: DatabaseLocation::Sqlite(None),
                connection: OnceCell::new(),
            }),
        }
    }

    pub async fn check_connection(&self) -> Result<(), String> {
        self.connection()
            .await?
            .ping()
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn initialize(&self) -> Result<(), String> {
        self.connection().await.map(|_| ())
    }

    pub(crate) async fn connection(&self) -> Result<&DatabaseConnection, String> {
        self.inner
            .connection
            .get_or_try_init(|| async {
                let mut options = match &self.inner.location {
                    DatabaseLocation::Sqlite(Some(path)) => {
                        let path = std::path::absolute(path).map_err(|error| error.to_string())?;
                        let parent = path.parent().ok_or("Studio database path has no parent")?;
                        let mut directory = std::fs::DirBuilder::new();
                        directory.recursive(true);
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::DirBuilderExt;
                            directory.mode(0o700);
                        }
                        directory
                            .create(parent)
                            .map_err(|error| error.to_string())?;
                        let mut file = std::fs::OpenOptions::new();
                        file.write(true).create(true).truncate(false);
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::OpenOptionsExt;
                            file.mode(0o600);
                        }
                        file.open(&path)
                            .map_err(|error| format!("opening {}: {error}", path.display()))?;
                        let url = url::Url::from_file_path(&path)
                            .map_err(|_| "invalid Studio database path")?;
                        ConnectOptions::new(format!("sqlite://{}?mode=rwc", &url.as_str()[7..]))
                    }
                    DatabaseLocation::Sqlite(None) => {
                        let mut options = ConnectOptions::new("sqlite::memory:");
                        // An in-memory test database belongs to exactly one connection.
                        options.max_connections(1);
                        options
                    }
                    DatabaseLocation::Postgres(url) => ConnectOptions::new(url.clone()),
                };
                options.sqlx_logging(false).map_sqlx_sqlite_opts(|options| {
                    options
                        .foreign_keys(true)
                        .pragma("journal_mode", "WAL")
                        .pragma("synchronous", "FULL")
                        .busy_timeout(std::time::Duration::from_secs(5))
                });
                let database = Database::connect(options)
                    .await
                    .map_err(|error| error.to_string())?;
                // SQLite migrations and their journal are committed together. SeaORM
                // otherwise only automatically wraps PostgreSQL migrations.
                let transaction = database.begin().await.map_err(|error| error.to_string())?;
                if matches!(self.inner.location, DatabaseLocation::Postgres(_)) {
                    use sea_orm::ConnectionTrait as _;
                    transaction
                        .execute_unprepared(
                            "SELECT pg_advisory_xact_lock(hashtext('spiral_robotics_schema'))",
                        )
                        .await
                        .map_err(|error| error.to_string())?;
                }
                // A database from an older schema chain is refused here, naming
                // the migrations this build no longer has.
                let migration = match self.inner.location {
                    DatabaseLocation::Sqlite(_) => {
                        migrations::Migrator::up(&transaction, None).await
                    }
                    DatabaseLocation::Postgres(_) => {
                        migrations::PostgresMigrator::up(&transaction, None).await
                    }
                };
                migration.map_err(|error| match &self.inner.location {
                    DatabaseLocation::Sqlite(Some(path)) => {
                        format!("Studio database {}: {error}", path.display())
                    }
                    DatabaseLocation::Sqlite(None) => format!("Studio in-memory database: {error}"),
                    DatabaseLocation::Postgres(_) => format!("Studio PostgreSQL database: {error}"),
                })?;
                transaction
                    .commit()
                    .await
                    .map_err(|error| error.to_string())?;
                Ok(database)
            })
            .await
    }

    pub fn project(&self, connection: &crate::SpiralConnectionSettings) -> StudioProject {
        self.project_at(
            connection.endpoint(),
            connection.project_id().unwrap_or_default(),
        )
    }

    pub(crate) fn project_at(&self, endpoint: &str, project_id: &str) -> StudioProject {
        // Credentials and ephemeral session UUIDs are deliberately absent.
        let key = serde_json::to_string(&(endpoint, project_id)).expect("strings serialize");
        StudioProject {
            store: self.clone(),
            key,
        }
    }
}

/// Local records belonging to one stable Spiral destination.
#[derive(Clone)]
pub struct StudioProject {
    store: StudioStore,
    key: String,
}

impl StudioProject {
    /// Tables whose rows belong to one project, under its key in their
    /// `project` column. Published views are not among them: a project
    /// bundle carries none.
    pub(crate) const RECORD_TABLES: [&str; 5] = [
        "dataset_robots",
        "dataset_joint_roles",
        "curations",
        "training_runs",
        "published_models",
    ];

    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    /// Delete every record this project holds, its published views too, as
    /// part of `transaction`.
    pub(crate) async fn delete_records(
        &self,
        transaction: &sea_orm::DatabaseTransaction,
    ) -> Result<(), String> {
        use sea_orm::{
            ConnectionTrait as _, ExprTrait as _,
            sea_query::{Alias, Expr, Query},
        };
        for table in Self::RECORD_TABLES.into_iter().chain(["curated_views"]) {
            transaction
                .execute_raw(
                    transaction.get_database_backend().build(
                        Query::delete()
                            .from_table(Alias::new(table))
                            .and_where(Expr::col(Alias::new("project")).eq(self.key())),
                    ),
                )
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
    pub(crate) async fn connection(&self) -> Result<&DatabaseConnection, String> {
        self.store.connection().await
    }
}

#[cfg(test)]
mod tests;
