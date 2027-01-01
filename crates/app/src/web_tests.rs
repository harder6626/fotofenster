//! Alle Aktionen der Oberfläche gegen den Test-Server, der sie mit der API-Beschreibung vergleicht.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use immich_api::types::{Scope, Search};
use immich_api::{Auth, Client};
use immich_mock::{Mock, uuid};

use crate::backend::{Backend, Msg};
use crate::upload::Uploads;

async fn setup() -> (Arc<Mock>, Client) {
    let mock = Mock::new(600, None);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(mock.clone().serve(listener));
    let client = Client::new(&server, None).unwrap();
    let login = client.login(immich_mock::EMAIL, immich_mock::PASSWORD).await.unwrap();
    (mock, client.with_auth(Auth::Session(login.access_token)))
}

async fn count(c: &Client, scope: Scope) -> u32 {
    c.time_buckets(scope).await.unwrap().iter().map(|b| b.count).sum()
}

fn assert_valid(mock: &Mock) {
    let mut found = mock.violations.lock().unwrap().clone();
    found.sort();
    found.dedup();
    assert!(found.is_empty(), "passt nicht zur API-Beschreibung:\n{}", found.join("\n"));
}

#[tokio::test]
async fn pages_match_the_api() {
    let (mock, c) = setup().await;
    assert!(c.me().await.unwrap().is_admin);
    c.preferences().await.unwrap();
    c.rename_me("Neu").await.unwrap();
    c.storage().await.unwrap();
    c.about().await.unwrap();
    c.server_config().await.unwrap();
    c.ping().await.unwrap();
    assert!(!c.backup_configured().await.unwrap());
    let partner = c.partners().await.unwrap().remove(0);
    assert!(count(&c, Scope::Partner(partner.id)).await > 0);
    c.time_bucket(Scope::Partner(partner.id), &c.time_buckets(Scope::All).await.unwrap()[0].time_bucket)
        .await
        .unwrap();
    count(&c, Scope::Recent).await;
    c.people().await.unwrap();
    c.map_markers().await.unwrap();
    assert_eq!(c.explore().await.unwrap().len(), 2);
    for search in [
        Search::Smart("a".into()),
        Search::FileName("a".into()),
        Search::Description("a".into()),
        Search::City("Berlin".into()),
        Search::Large,
    ] {
        c.search(&search, 1).await.unwrap();
    }
    let ids: Vec<_> = c.notifications().await.unwrap().iter().map(|n| n.id).collect();
    c.read_notifications(&ids, &crate::dates::iso_utc(0)).await.unwrap();
    c.sessions().await.unwrap();
    c.my_counts().await.unwrap();
    c.server_stats().await.unwrap();
    let queue = c.queues().await.unwrap().remove(0);
    c.pause_queue(&queue.name, true).await.unwrap();
    assert_valid(&mock);
}

#[tokio::test]
async fn trash_archive_and_favorites() {
    let (mock, c) = setup().await;
    let ids = [uuid(1), uuid(2)];
    let all = count(&c, Scope::All).await;

    c.delete_assets(&ids, false).await.unwrap();
    assert_eq!((count(&c, Scope::All).await, count(&c, Scope::Trash).await), (all - 2, 2));
    c.restore_assets(&ids[..1]).await.unwrap();
    assert_eq!(count(&c, Scope::Trash).await, 1);
    c.restore_trash().await.unwrap();
    assert_eq!(count(&c, Scope::All).await, all);
    c.delete_assets(&ids, false).await.unwrap();
    c.empty_trash().await.unwrap();
    assert_eq!((count(&c, Scope::All).await, count(&c, Scope::Trash).await), (all - 2, 0));
    c.delete_assets(&[uuid(3)], true).await.unwrap();
    assert_eq!(count(&c, Scope::All).await, all - 3);

    let favorites = count(&c, Scope::Favorites).await;
    c.set_favorite(&[uuid(4)], true).await.unwrap();
    assert_eq!(count(&c, Scope::Favorites).await, favorites + 1);
    c.set_visibility(&[uuid(4)], "archive").await.unwrap();
    assert_eq!(count(&c, Scope::Archive).await, 1);
    assert_valid(&mock);
}

#[tokio::test]
async fn albums_and_locked_folder() {
    let (mock, c) = setup().await;
    let album = c.create_album("Test", &[uuid(1)]).await.unwrap();
    c.add_to_album(album.id, &[uuid(2), uuid(3)]).await.unwrap();
    c.remove_from_album(album.id, &[uuid(1)]).await.unwrap();
    c.rename_album(album.id, "Neu").await.unwrap();
    c.set_album_cover(album.id, uuid(3)).await.unwrap();
    assert_eq!(count(&c, Scope::Album(album.id)).await, 2);
    let found = c.albums().await.unwrap().into_iter().find(|a| a.id == album.id).unwrap();
    assert_eq!((found.album_name.as_str(), found.asset_count), ("Neu", 2));
    c.delete_album(album.id).await.unwrap();
    assert!(c.albums().await.unwrap().iter().all(|a| a.id != album.id));

    assert!(!c.lock_status().await.unwrap().pin_code);
    c.create_pin("123456").await.unwrap();
    assert!(c.unlock("000000").await.is_err());
    c.set_visibility(&[uuid(5)], "locked").await.unwrap();
    assert_eq!(count(&c, Scope::Locked).await, 0);
    c.unlock("123456").await.unwrap();
    assert!(c.lock_status().await.unwrap().is_elevated);
    assert_eq!(count(&c, Scope::Locked).await, 1);
    c.lock().await.unwrap();
    assert_eq!(count(&c, Scope::Locked).await, 0);
    assert_valid(&mock);
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_once_and_into_the_album() {
    let (mock, client) = setup().await;
    let dir = tempfile::tempdir().unwrap();
    let cache = immich_cache::Cache::open(&dir.path().join("cache")).unwrap();
    let (backend, inbox) = Backend::new(egui::Context::default(), cache.into());
    backend.activate(client.clone());
    let mut uploads = Uploads::new(backend);

    let files = dir.path().join("neu");
    std::fs::create_dir(&files).unwrap();
    std::fs::write(files.join("a.jpg"), vec![1; 700_000]).unwrap();
    std::fs::write(files.join("b.mov"), b"b").unwrap();
    std::fs::write(files.join("notiz.txt"), b"c").unwrap();
    let album = client.create_album("Ziel", &[]).await.unwrap();

    for _ in 0..2 {
        uploads.add(vec![files.clone()], Some(album.id));
        let end = Instant::now() + Duration::from_secs(10);
        while !matches!(inbox.try_recv(), Ok(Msg::Uploaded)) {
            assert!(Instant::now() < end, "Hochladen wird nicht fertig");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    let mut sent: Vec<_> = mock.uploads.lock().unwrap().iter().map(|u| (u.0.clone(), u.2)).collect();
    sent.sort();
    assert_eq!(sent, [("a.jpg".to_owned(), 700_000), ("b.mov".to_owned(), 1)]);
    assert!(count(&client, Scope::Album(album.id)).await > 0);

    let to = dir.path().join("original.jpg");
    client.download_original(uuid(1), &to).await.unwrap();
    client.download_zip(&[uuid(1), uuid(2)], &dir.path().join("fotos.zip")).await.unwrap();
    assert!(std::fs::metadata(to).unwrap().len() > 0);
    assert_valid(&mock);
}

/// Alles, was die Seiten der Verwaltung und der Sammlung abrufen und ändern.
#[tokio::test]
async fn management_pages_match_the_api() {
    use serde_json::json;
    let (mock, c) = setup().await;
    for path in [
        "admin/users?withDeleted=true",
        "libraries",
        "admin/config",
        "admin/config/defaults",
        "admin/config/fields",
        "admin/database-backups",
        "admin/integrity/summary",
        "api-keys",
        "duplicates",
        "memories?order=desc",
        "plugins/templates",
        "plugins/methods?trigger=AssetCreate",
        "server/features",
        "shared-links",
        "tags",
        "users",
        "users/me/preferences",
        "view/folder/unique-paths",
        "workflows",
    ] {
        c.call("GET", path, None).await.unwrap_or_else(|e| panic!("{path}: {e}"));
    }
    // Einstellungen unverändert zurückschreiben muss gültig sein.
    let config = c.call("GET", "admin/config", None).await.unwrap();
    assert_eq!(c.call("PUT", "admin/config", Some(&config)).await.unwrap(), config);

    let stack = json!({ "assetIds": [uuid(3), uuid(4)] });
    let stack = c.call("POST", "stacks", Some(&stack)).await.unwrap();
    let path = format!("stacks/{}", stack["id"].as_str().unwrap());
    c.call("PATCH", &path, Some(&json!({ "primaryAssetId": uuid(4) }))).await.unwrap();
    assert_eq!(c.call("GET", &path, None).await.unwrap()["primaryAssetId"], json!(uuid(4)));
    assert!(c.call("DELETE", &path, None).await.unwrap().is_null());

    let tags = c.call("PUT", "tags", Some(&json!({ "tags": ["Neu/Kind"] }))).await.unwrap();
    assert_eq!(tags[0]["name"], "Kind");
    let body = json!({ "type": "INDIVIDUAL", "assetIds": [uuid(3)] });
    let link = c.call("POST", "shared-links", Some(&body)).await.unwrap();
    c.call("DELETE", &format!("shared-links/{}", link["id"].as_str().unwrap()), None).await.unwrap();
    assert!(c.call("GET", "gibt-es-nicht", None).await.is_err());
    mock.violations.lock().unwrap().retain(|v| !v.contains("gibt-es-nicht"));
    assert_valid(&mock);
}
