//! One-time transfer from a stopped VM's SQLite backup to an empty PostgreSQL database.
use super::*;
use sea_orm::{ActiveModelTrait, ConnectionTrait, EntityTrait, IntoActiveModel};

impl StudioStore {
    /// Import all server state, including sessions and pending uploads, atomically.
    /// The source must be an offline copy or a SQLite backup, never the running VM's file.
    pub async fn import_sqlite(&self, path: PathBuf) -> Result<(), String> {
        if !matches!(self.inner.location, DatabaseLocation::Postgres(_)) {
            return Err("The import destination must be PostgreSQL".into());
        }
        if !path.is_file() {
            return Err("The SQLite backup does not exist".into());
        }
        let source = Self::at(path);
        let source = source
            .connection()
            .await?
            .begin()
            .await
            .map_err(|e| e.to_string())?;
        let target = self
            .connection()
            .await?
            .begin()
            .await
            .map_err(|e| e.to_string())?;
        let import = DatabaseImport {
            source: &source,
            target: &target,
        };
        import.copy::<workspaces::Entity>().await?;
        import.copy::<sessions::Entity>().await?;
        import.copy::<curations::Entity>().await?;
        import.copy::<dataset_robots::Entity>().await?;
        import.copy::<dataset_joint_roles::Entity>().await?;
        import.copy::<training_runs::Entity>().await?;
        import.copy::<curated_views::Entity>().await?;
        import.copy::<published_models::Entity>().await?;
        import.copy::<robot_connector_tokens::Entity>().await?;
        import.copy::<staged_episodes::Entity>().await?;
        import.copy::<staged_episode_parts::Entity>().await?;
        target.commit().await.map_err(|e| e.to_string())
    }
}

struct DatabaseImport<'a> {
    source: &'a sea_orm::DatabaseTransaction,
    target: &'a sea_orm::DatabaseTransaction,
}

impl DatabaseImport<'_> {
    async fn copy<E>(&self) -> Result<(), String>
    where
        E: EntityTrait,
        E::Model: IntoActiveModel<E::ActiveModel>,
        E::ActiveModel: ActiveModelTrait<Entity = E> + Send,
    {
        // Exclusive access is required during the cutover. Refuse a destination
        // that already contains state; a failed import rolls back every table.
        let table = E::default().table_name().to_owned();
        self.target
            .execute_unprepared(&format!("LOCK TABLE {table} IN ACCESS EXCLUSIVE MODE"))
            .await
            .map_err(|e| e.to_string())?;
        if E::find()
            .one(self.target)
            .await
            .map_err(|e| e.to_string())?
            .is_some()
        {
            return Err(format!(
                "Import requires an empty destination: {table} contains records"
            ));
        }
        for row in E::find()
            .all(self.source)
            .await
            .map_err(|e| e.to_string())?
        {
            row.into_active_model()
                .insert(self.target)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorkspaceStore;
    use crate::curations::CurationPersistence;
    use crate::studio::transfer::StudioSnapshot;
    use sea_orm::{ColumnTrait, QueryFilter};
    use spiral_robotics_common::workspace::Workspace;

    #[tokio::test]
    #[ignore = "requires an empty PostgreSQL database in ROBOTICS_TEST_POSTGRES_URL"]
    async fn postgres_import_preserves_state_and_portable_snapshots() {
        let target =
            StudioStore::postgres(std::env::var("ROBOTICS_TEST_POSTGRES_URL").unwrap()).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let source_path = directory.path().join("source.sqlite3");
        let source = StudioStore::at(source_path.clone());
        let database = source.connection().await.unwrap();
        database.execute_unprepared(r#"
            INSERT INTO workspaces VALUES ('https://api.spiraldb.dev', 'source', 'Source', 1);
            INSERT INTO workspaces VALUES ('https://api.spiraldb.dev', 'other', 'Other', 1);
            INSERT INTO workspaces VALUES ('https://api.spiraldb.dev', 'later', 'Later', 2);
            INSERT INTO sessions VALUES ('browser', 'access-secret', 'refresh-secret', 'source');
            INSERT INTO robot_connector_tokens VALUES ('https://api.spiraldb.dev', 'source', zeroblob(32));
            INSERT INTO staged_episodes VALUES ('https://api.spiraldb.dev', 'source', 'dataset', 'episode', 3, 3);
            INSERT INTO staged_episode_parts VALUES ('https://api.spiraldb.dev', 'source', 'dataset', 'episode', 0, X'010203');
        "#).await.unwrap();
        let endpoint = "https://api.spiraldb.dev";
        assert_eq!(
            WorkspaceStore::new(source.clone(), endpoint)
                .all()
                .await
                .unwrap()[0],
            Workspace::new("source", "Source")
        );
        let project = source.project_at(endpoint, "source");
        let document =
            spiral_robotics_common::curation::CurationDocument::new("curation", "Saved", 1, "{}");
        assert!(
            CurationPersistence::new(&project)
                .save(&document)
                .await
                .unwrap()
        );
        project
            .save_dataset_robot(("dataset", "v1"), None)
            .await
            .unwrap();
        let run = spiral_robotics_common::training::TrainingRunIdentity::new(
            "run",
            Default::default(),
            spiral_robotics_common::training::TrainingInputSummary::new(1, 1, 2.0),
            10,
        );
        crate::training::TrainingRunPersistence::new(&project)
            .insert(&run)
            .await
            .unwrap();
        let published = spiral_robotics_common::training::PublishedModel::new(
            spiral_robotics_common::training::ModelPublication::new("run", 3, "Example"),
            "models/example",
            "/camera",
        );
        assert!(
            crate::training::PublishedModels::new(&project)
                .insert(&published)
                .await
                .unwrap()
        );
        // Close the source before importing the offline file, including its WAL.
        database.clone().close().await.unwrap();
        target.import_sqlite(source_path.clone()).await.unwrap();
        let workspaces = WorkspaceStore::new(target.clone(), endpoint);
        assert_eq!(
            workspaces.all().await.unwrap(),
            [
                Workspace::new("other", "Other"),
                Workspace::new("source", "Source"),
                Workspace::new("later", "Later"),
            ]
        );
        let db = target.connection().await.unwrap();
        assert_eq!(
            sessions::Entity::find_by_id("browser")
                .one(db)
                .await
                .unwrap()
                .unwrap()
                .refresh_token,
            "refresh-secret"
        );
        assert_eq!(
            staged_episode_parts::Entity::find()
                .one(db)
                .await
                .unwrap()
                .unwrap()
                .bytes,
            vec![1, 2, 3]
        );
        assert_eq!(
            robot_connector_tokens::Entity::find()
                .one(db)
                .await
                .unwrap()
                .unwrap()
                .token_sha256,
            vec![0; 32]
        );
        assert!(
            target
                .import_sqlite(source_path)
                .await
                .unwrap_err()
                .contains("empty destination")
        );

        let project = target.project_at("https://api.spiraldb.dev", "source");
        let stored_run = training_runs::Entity::find()
            .one(db)
            .await
            .unwrap()
            .unwrap();
        crate::training::TrainingRunPersistence::validate_record(
            &stored_run.id,
            stored_run.document,
        )
        .unwrap();
        assert!(
            dataset_robots::Entity::find()
                .one(db)
                .await
                .unwrap()
                .unwrap()
                .document
                .is_null()
        );
        let duplicate = spiral_robotics_common::training::PublishedModel::new(
            spiral_robotics_common::training::ModelPublication::new("run", 3, "example"),
            "models/example",
            "/camera",
        );
        assert!(
            !crate::training::PublishedModels::new(&project)
                .insert(&duplicate)
                .await
                .unwrap()
        );
        let snapshot = StudioSnapshot::capture(&project).await.unwrap();
        let bytes = snapshot.bytes().unwrap();
        assert!(
            !bytes
                .windows(b"refresh-secret".len())
                .any(|window| window == b"refresh-secret")
        );
        let restored = target.project_at("https://api.spiraldb.dev", "restored");
        let snapshot = StudioSnapshot::open(&bytes, &restored).await.unwrap();
        snapshot
            .stage(&restored)
            .await
            .unwrap()
            .commit()
            .await
            .unwrap();
        let stored =
            curations::Entity::find_by_id((restored.key().to_owned(), "curation".to_owned()))
                .one(db)
                .await
                .unwrap()
                .unwrap();
        assert_eq!(stored.name, "Saved");
        // Conditional updates still reject stale writers on PostgreSQL.
        assert!(
            !CurationPersistence::new(&restored)
                .save(&document)
                .await
                .unwrap()
        );

        // Portable snapshots can also be restored into a local SQLite store.
        let local = StudioStore::at(directory.path().join("restored.sqlite3"));
        let local_project = local.project_at("https://api.spiraldb.dev", "local");
        let snapshot = StudioSnapshot::open(&bytes, &local_project).await.unwrap();
        snapshot
            .stage(&local_project)
            .await
            .unwrap()
            .commit()
            .await
            .unwrap();
        assert_eq!(
            curations::Entity::find()
                .one(local.connection().await.unwrap())
                .await
                .unwrap()
                .unwrap()
                .name,
            "Saved"
        );

        // Names retain case-insensitive uniqueness, and workspace deletion cascades.
        db.execute_unprepared("INSERT INTO curated_views VALUES ('p', 'Example', 'SELECT 1')")
            .await
            .unwrap();
        assert!(
            db.execute_unprepared("INSERT INTO curated_views VALUES ('p', 'example', 'SELECT 2')")
                .await
                .is_err()
        );
        workspaces::Entity::delete_many()
            .filter(workspaces::Column::ProjectId.eq("source"))
            .exec(db)
            .await
            .unwrap();
        assert!(
            staged_episode_parts::Entity::find()
                .one(db)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            robot_connector_tokens::Entity::find()
                .one(db)
                .await
                .unwrap()
                .is_none()
        );
    }
}
