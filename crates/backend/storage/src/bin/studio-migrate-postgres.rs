//! Import an offline SQLite backup into the PostgreSQL database selected by the environment.
use spiral_robotics_storage::StudioStore;
use std::{path::PathBuf, process::ExitCode};

struct StudioMigration;

impl StudioMigration {
    async fn run() -> Result<(), String> {
        let mut arguments = std::env::args_os().skip(1);
        let source = arguments
            .next()
            .ok_or("Usage: studio-migrate-postgres <sqlite-backup>")?;
        if arguments.next().is_some() {
            return Err("Usage: studio-migrate-postgres <sqlite-backup>".into());
        }
        let url = std::env::var("SPIRAL_ROBOTICS_DATABASE_URL")
            .map_err(|_| "Set SPIRAL_ROBOTICS_DATABASE_URL to the destination PostgreSQL URL")?;
        StudioStore::postgres(url)?
            .import_sqlite(PathBuf::from(source))
            .await
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match StudioMigration::run().await {
        Ok(()) => {
            println!("Studio state imported successfully.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Studio import failed: {error}");
            ExitCode::FAILURE
        }
    }
}
