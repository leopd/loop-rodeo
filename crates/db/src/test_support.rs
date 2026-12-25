//! In-memory databases for tests in this and other crates (enable the
//! `test-support` feature from `[dev-dependencies]`).

use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

/// An empty in-memory database. One connection, so every query sees the same
/// database (each `:memory:` connection would otherwise get its own).
pub async fn empty_pool() -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .filename(":memory:")
        .create_if_missing(true);
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("in-memory sqlite")
}

/// An in-memory database with every migration applied.
pub async fn migrated_pool() -> SqlitePool {
    let pool = empty_pool().await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");
    pool
}
