// Windows canonicalization produces a verbatim path containing a literal `?`.
// Exercise both production connection paths on the OS that creates these paths.
#[cfg(windows)]
#[tokio::test]
async fn canonical_windows_database_opens_and_reopens_for_inspection() {
    use std::time::{SystemTime, UNIX_EPOCH};
    use tinytop_store::SqliteHistoryStore;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time follows epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "tinytop-canonical-sqlite-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).expect("fixture directory");
    let dir = std::fs::canonicalize(dir).expect("canonical Windows directory");
    let path = dir.join("history.sqlite");
    assert!(path.to_string_lossy().starts_with(r"\\?\"));
    let url = format!("sqlite://{}", path.display());
    let store = SqliteHistoryStore::connect(&url)
        .await
        .expect("canonical path should connect, migrate, and open the read pool");
    assert_eq!(store.database_path(), path);
    store.close().await.expect("close writer and read pool");

    let inspected = SqliteHistoryStore::connect_for_inspection(&format!("{url}?mode=ro"))
        .await
        .expect("canonical path should reopen for read-only inspection");
    assert_eq!(inspected.database_path(), path);
    inspected.close().await.expect("close inspection pool");
    std::fs::remove_dir_all(dir).expect("remove this test's disposable fixture");
}
