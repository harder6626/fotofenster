//! Alles, was über Fotos, Alben und Personen hinausgeht: Tags, Stapel, Links, Verwaltung, Sicherung.
//! Die Listen liegen als JSON vor und werden einfach verändert, ohne Regeln wie beim echten Server.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Json, Router};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::{Mock, Shared, check, uuid};

const TIME: &str = "2026-12-01T10:00:00.000Z";

/// Listen nach Pfad, z. B. `tags`, und die Server-Einstellungen unter `config`.
pub type Lists = BTreeMap<&'static str, Vec<Value>>;

fn next_id() -> Uuid {
    static LAST: AtomicU32 = AtomicU32::new(60_000_000);
    uuid(LAST.fetch_add(1, Ordering::Relaxed))
}

fn tag(n: u32, value: &str, parent: Option<u32>) -> Value {
    let name = value.rsplit('/').next();
    let mut tag = json!({ "id": uuid(70_000_000 + n), "name": name, "value": value, "createdAt": TIME,
        "updatedAt": TIME });
    if let Some(parent) = parent {
        tag["parentId"] = json!(uuid(70_000_000 + parent));
    }
    tag
}

fn admin_user(id: Uuid, name: &str, email: &str, admin: bool) -> Value {
    json!({ "id": id, "name": name, "email": email, "profileImagePath": "", "avatarColor": "green",
        "profileChangedAt": TIME, "storageLabel": null, "shouldChangePassword": false, "isAdmin": admin,
        "createdAt": TIME, "updatedAt": TIME, "deletedAt": null, "oauthId": null, "status": "active",
        "quotaSizeInBytes": null, "quotaUsageInBytes": 36_000_000_000_u64, "license": null })
}

pub fn examples() -> Lists {
    let mut gone = admin_user(uuid(3), "Kim", "kim@example.com", false);
    gone["deletedAt"] = json!(TIME);
    gone["status"] = json!("deleted");
    BTreeMap::from([
        ("tags", vec![tag(0, "Reise", None), tag(1, "Reise/Italien", Some(0)), tag(2, "Garten", None)]),
        (
            "admin/users",
            vec![
                admin_user(uuid(1), "Test Person", crate::EMAIL, true),
                admin_user(uuid(2), "Robin", "partner@example.com", false),
                gone,
            ],
        ),
        (
            "libraries",
            vec![
                json!({ "id": uuid(71_000_000), "ownerId": uuid(1), "name": "Alte Fotos", "assetCount": 1200,
                "importPaths": ["/mnt/alt"], "exclusionPatterns": ["**/Thumbs/**"], "createdAt": TIME,
                "updatedAt": TIME, "refreshedAt": TIME }),
            ],
        ),
        (
            "api-keys",
            vec![json!({ "id": uuid(72_000_000), "name": "Skript", "createdAt": TIME, "updatedAt": TIME,
                "permissions": ["asset.read", "album.read"] })],
        ),
        (
            "workflows",
            vec![
                json!({ "id": uuid(73_000_000), "trigger": "AssetCreate", "name": "Bildschirmfotos archivieren",
                "description": null, "createdAt": TIME, "updatedAt": TIME, "enabled": true, "logging": true,
                "steps": [{ "method": "core#filter-name", "config": { "pattern": "Screenshot" }, "enabled": true }] }),
            ],
        ),
        ("activities", vec![comment("Schönes Bild!", "comment", None)]),
        ("shared-links", vec![]),
        ("stacks", vec![]),
        ("memories", vec![]),
        ("partners", vec![]),
        ("done", vec![]),
    ])
}

fn comment(text: &str, kind: &str, asset: Option<&Value>) -> Value {
    let mut user = crate::partner();
    if asset.is_some() {
        user = crate::owner();
    }
    json!({ "id": next_id(), "createdAt": TIME, "user": user, "assetId": asset, "type": kind,
        "comment": (kind == "comment").then_some(text) })
}

/// Setzt alle Felder aus `change`, die es im Eintrag geben darf.
fn apply(entry: &mut Value, change: &Value) {
    for (key, value) in change.as_object().into_iter().flatten() {
        if !["password", "notify", "pinCode", "ids", "assetIds", "changeExpiryTime"].contains(&key.as_str()) {
            entry[key] = value.clone();
        }
    }
}

pub fn routes() -> Router<Arc<Mock>> {
    let mut router = Router::new();
    for list in [
        "tags",
        "admin/users",
        "libraries",
        "api-keys",
        "workflows",
        "activities",
        "shared-links",
        "stacks",
        "memories",
    ] {
        let all = move |State(mock): Shared,
                        method: Method,
                        Query(q): Query<HashMap<String, String>>,
                        body: Bytes| async move {
            mock.list(list, &method, &q, &serde_json::from_slice(&body).unwrap_or_default())
        };
        let one = move |State(mock): Shared, method: Method, Path(id): Path<Uuid>, body: Bytes| async move {
            mock.entry(list, &method, id, &serde_json::from_slice(&body).unwrap_or_default())
        };
        router = router.route(&format!("/{list}"), any(all)).route(&format!("/{list}/{{id}}"), any(one));
    }
    let paths = [
        "/tags/assets",
        "/stacks/{id}/assets/{asset}",
        "/admin/users/{id}/restore",
        "/libraries/{id}/scan",
        "/libraries/{id}/validate",
        "/libraries/{id}/statistics",
        "/workflows/{id}/logs",
        "/plugins/methods",
        "/plugins/templates",
        "/assets/{id}/edits",
        "/albums/{id}/users",
        "/albums/{id}/user/{user}",
        "/auth/change-password",
        "/jobs",
        "/jobs/{name}",
        "/admin/config",
        "/admin/config/fields",
        "/admin/config/defaults",
        "/admin/config/storage-template/preview",
        "/admin/notifications/test-email",
        "/admin/database-backups",
        "/admin/database-backups/{name}",
        "/admin/integrity/summary",
        "/admin/integrity/report",
        "/search/places",
        "/map/reverse-geocode",
        "/duplicates",
        "/duplicates/resolve",
        "/view/folder",
        "/view/folder/unique-paths",
        "/users",
        "/server/features",
        "/partners",
        "/partners/{id}",
    ];
    for path in paths {
        router = router.route(path, any(other));
    }
    router.route("/futo-backups/{*path}", any(backups)).route("/futo-backups/onboarding", get(onboarding))
}

fn ok(value: impl Into<Value>) -> Response {
    Json(value.into()).into_response()
}

fn created(value: Value) -> Response {
    (StatusCode::CREATED, Json(value)).into_response()
}

fn empty() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

impl Mock {
    fn stacked(&self, mut stack: Value) -> Value {
        let list = stack["assets"].as_array().into_iter().flatten();
        let list: Vec<Value> = list.filter_map(Value::as_str).filter_map(|id| self.number(id)).collect();
        stack["assets"] = json!(list);
        stack
    }

    fn number(&self, id: &str) -> Option<Value> {
        Some(self.asset_json(*self.numbers.get(&id.parse().ok()?)?))
    }

    fn memories(&self) -> Vec<Value> {
        let memory = |(i, year): (u32, u32)| {
            let assets: Vec<Value> = (0..8).map(|n| self.asset_json(i * 20 + n)).collect();
            json!({ "id": uuid(74_000_000 + i), "createdAt": TIME, "updatedAt": TIME, "ownerId": uuid(1),
                "memoryAt": format!("{year}-01-01T00:00:00.000Z"), "type": "on_this_day", "data": { "year": year },
                "isSaved": i == 1, "assets": assets })
        };
        (0..).zip([2025, 2024, 2022, 2019]).map(memory).collect()
    }

    fn list(
        &self,
        list: &'static str,
        method: &Method,
        q: &HashMap<String, String>,
        body: &Value,
    ) -> Response {
        let mut lists = self.lists.lock().unwrap();
        if list == "memories" && lists[list].is_empty() && lists["done"].is_empty() {
            lists.insert(list, self.memories());
        }
        let entries = lists.get_mut(list).unwrap();
        if method == Method::GET {
            let mut found: Vec<Value> = entries.clone();
            if let Some(asset) = q.get("assetId") {
                found.retain(|e| e["assetId"] == **asset);
            }
            if let Some(album) = q.get("albumId").filter(|_| list == "shared-links") {
                found.retain(|e| e["album"]["id"] == **album);
            }
            if q.get("isSaved").is_some_and(|v| v == "true") {
                found.retain(|e| e["isSaved"] == true);
            }
            return ok(found);
        }
        let mut entry = json!({ "id": next_id(), "createdAt": TIME, "updatedAt": TIME });
        match list {
            "tags" => {
                // PUT: legt alle Pfade an und gibt sie zurück.
                let mut out = Vec::new();
                for value in body["tags"].as_array().into_iter().flatten() {
                    if !entries.iter().any(|t| t["value"] == *value) {
                        let text = value.as_str().unwrap();
                        let mut new = tag(0, text, None);
                        new["id"] = json!(next_id());
                        let parent =
                            text.rsplit_once('/').and_then(|(p, _)| entries.iter().find(|t| t["value"] == p));
                        if let Some(parent) = parent {
                            new["parentId"] = parent["id"].clone();
                        }
                        entries.push(new);
                    }
                    out.extend(entries.iter().find(|t| t["value"] == *value).cloned());
                }
                return ok(out);
            }
            "admin/users" => entry = admin_user(next_id(), "", "", false),
            "libraries" => entry["refreshedAt"] = Value::Null,
            "stacks" => {
                let ids = body["assetIds"].clone();
                let stack = json!({ "id": next_id(), "primaryAssetId": ids[0], "assets": ids });
                entries.push(stack.clone());
                return created(self.stacked(stack));
            }
            "api-keys" => {
                apply(&mut entry, body);
                entries.push(entry.clone());
                let mut made = entry.clone();
                made["secret"] = json!("nur-ein-beispiel");
                made["apiKey"] = entry;
                return created(made);
            }
            "activities" => {
                let asset = body.get("assetId").unwrap_or(&Value::Null);
                let made = comment(
                    body["comment"].as_str().unwrap_or_default(),
                    body["type"].as_str().unwrap(),
                    Some(asset),
                );
                entries.push(made.clone());
                return created(made);
            }
            "shared-links" => {
                entry = json!({ "id": next_id(), "createdAt": TIME, "userId": uuid(1), "key": "abcdef123456",
                    "description": null, "password": null, "expiresAt": null, "slug": null, "assets": [],
                    "allowUpload": false, "allowDownload": true, "showMetadata": true });
                apply(&mut entry, body);
                let album = entry.as_object_mut().unwrap().remove("albumId");
                if let Some(album) = album {
                    let albums = self.albums.lock().unwrap();
                    entry["album"] = albums.iter().find(|a| json!(a.id) == album).unwrap().json();
                }
                for id in body["assetIds"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    entry["assets"].as_array_mut().unwrap().extend(self.number(id));
                }
                entries.push(entry.clone());
                return created(entry);
            }
            _ => {}
        }
        if list == "libraries" {
            entry["assetCount"] = json!(0);
        }
        apply(&mut entry, body);
        entries.push(entry.clone());
        created(entry)
    }

    fn entry(&self, list: &'static str, method: &Method, id: Uuid, body: &Value) -> Response {
        let mut lists = self.lists.lock().unwrap();
        let entries = lists.get_mut(list).unwrap();
        // Jedes 23. Foto hat von Anfang an einen Stapel.
        if list == "stacks"
            && !entries.iter().any(|e| e["id"] == json!(id))
            && let Some(n) =
                (0..self.numbers.len() as u32).find(|n| n % 23 == 1 && uuid(n + 80_000_000) == id)
        {
            entries.push(
                json!({ "id": id, "primaryAssetId": uuid(n), "assets": [uuid(n), uuid(n + 1), uuid(n + 2)] }),
            );
        }
        let Some(at) = entries.iter().position(|e| e["id"] == json!(id)) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if method == Method::DELETE {
            if list == "admin/users" {
                entries[at]["deletedAt"] = json!(TIME);
                return ok(entries[at].clone());
            }
            entries.remove(at);
            lists.get_mut("done").unwrap().push(json!(list));
            return empty();
        }
        if method == Method::PATCH {
            apply(&mut entries[at], body);
            if list == "tags" {
                let parent =
                    entries[at]["value"].as_str().and_then(|v| v.rsplit_once('/')).map(|p| p.0.to_owned());
                let name = entries[at]["name"].as_str().unwrap().to_owned();
                entries[at]["value"] = json!(parent.map_or(name.clone(), |p| format!("{p}/{name}")));
            }
        }
        ok(if list == "stacks" { self.stacked(entries[at].clone()) } else { entries[at].clone() })
    }
}

async fn other(
    State(mock): Shared,
    method: Method,
    uri: Uri,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    let path: Vec<&str> = uri.path().trim_start_matches("/api").trim_matches('/').split('/').collect();
    let mut lists = mock.lists.lock().unwrap();
    let read = method == Method::GET;
    match path[..] {
        ["tags", "assets"] => ok(json!({ "count": 1 })),
        ["stacks", id, "assets", asset] => {
            for stack in lists.get_mut("stacks").unwrap().iter_mut().filter(|s| s["id"] == id) {
                stack["assets"].as_array_mut().unwrap().retain(|a| a != asset);
            }
            empty()
        }
        ["admin", "users", id, "restore"] => {
            let user = lists.get_mut("admin/users").unwrap().iter_mut().find(|u| u["id"] == id).unwrap();
            user["deletedAt"] = Value::Null;
            ok(user.clone())
        }
        ["libraries", _, "validate"] => {
            let check =
                |p: &Value| json!({ "importPath": p, "isValid": p == "/mnt/alt", "message": "Ordner fehlt" });
            ok(
                json!({ "importPaths": body["importPaths"].as_array().unwrap().iter().map(check).collect::<Vec<_>>() }),
            )
        }
        ["libraries", _, "statistics"] => {
            ok(json!({ "photos": 1100, "videos": 100, "total": 1200, "usage": 9_000_000_000_u64 }))
        }
        ["workflows", _, "logs"] => ok(json!([])),
        ["plugins", "methods"] => {
            ok(json!([{ "key": "core#filter-name", "name": "filter-name", "title": "Nach Dateiname filtern",
            "description": "Lässt nur passende Dateinamen durch.", "types": ["AssetV1"], "uiHints": ["Filter"], "hostFunctions": false,
            "schema": { "type": "object", "properties": {
                "pattern": { "type": "string", "title": "Suchtext", "description": "" },
                "strict": { "type": "boolean", "title": "Genau gleich", "description": "", "default": false },
                "albums": { "type": "string", "array": true, "title": "Alben", "description": "", "uiHint": { "type": "AlbumId" } } } } }]))
        }
        ["plugins", "templates"] => ok(
            json!([{ "key": "core#shots", "title": "Bildschirmfotos", "description": "Verschiebt sie ins Archiv.",
            "trigger": "AssetCreate", "uiHints": [], "steps": [{ "method": "core#filter-name", "config": { "pattern": "Screenshot" } }] }]),
        ),
        ["assets", id, "edits"] => {
            if method == Method::DELETE {
                mock.edits.lock().unwrap().remove(id);
                return empty();
            }
            if !read {
                let mut list = body["edits"].clone();
                list.as_array_mut().unwrap().iter_mut().for_each(|e| e["id"] = json!(next_id()));
                mock.edits.lock().unwrap().insert(id.to_owned(), list);
            }
            let list = mock.edits.lock().unwrap().get(id).cloned().unwrap_or(json!([]));
            ok(json!({ "assetId": id, "edits": list }))
        }
        ["albums", id, "users"] => {
            let mut albums = mock.albums.lock().unwrap();
            let album = albums.iter_mut().find(|a| a.id.to_string() == id).unwrap();
            album.shared = true;
            ok(album.json())
        }
        ["albums", id, "user", _] => {
            if method == Method::DELETE {
                mock.albums
                    .lock()
                    .unwrap()
                    .iter_mut()
                    .filter(|a| a.id.to_string() == id)
                    .for_each(|a| a.shared = false);
            }
            empty()
        }
        ["auth", "change-password"] => ok(lists["admin/users"][0].clone()),
        ["jobs"] => empty(),
        ["jobs", _] => ok(
            json!({ "jobCounts": { "active": 0, "completed": 0, "failed": 0, "delayed": 0, "waiting": 0, "paused": 0 },
            "queueStatus": { "isActive": false, "isPaused": false } }),
        ),
        ["admin", "config"] => {
            let mut config = mock.config.lock().unwrap();
            if !read {
                *config = body;
            }
            ok(config.clone())
        }
        ["admin", "config", "defaults"] => ok(check::sample("AdminConfigDto")),
        ["admin", "config", "fields"] => ok(json!([])),
        ["admin", "config", "storage-template", "preview"] => {
            ok(json!({ "preview": "2026/2026-12-24/IMG_0001.jpg" }))
        }
        ["admin", "notifications", "test-email"] => ok(json!({ "messageId": "1" })),
        ["admin", "database-backups"] if !read => StatusCode::OK.into_response(),
        ["admin", "database-backups"] => {
            let file = |day| json!({ "filename": format!("immich-db-backup-202612{day}T020000.sql.gz"), "filesize": 84_000_000, "timezone": "UTC" });
            ok(json!({ "backups": [file(29), file(30), file(31)] }))
        }
        ["admin", "database-backups", _] => b"Sicherung".to_vec().into_response(),
        ["admin", "integrity", "summary"] => {
            ok(json!({ "checksum_mismatch": 0, "missing_file": 2, "untracked_file": 0 }))
        }
        ["admin", "integrity", "report"] => ok(
            json!({ "items": [{ "id": uuid(5), "type": q["type"], "path": "/data/library/admin/2020/IMG_1.jpg" }] }),
        ),
        ["search", "places"] => {
            ok(json!([{ "name": "Rom", "latitude": 41.9, "longitude": 12.5, "admin1name": "Latium" }]))
        }
        ["map", "reverse-geocode"] => ok(json!([{ "city": "Rom", "state": "Latium", "country": "Italien" }])),
        ["duplicates"] if !read => empty(),
        ["duplicates", "resolve"] => {
            lists.get_mut("done").unwrap().push(json!("duplicates"));
            ok(json!([]))
        }
        ["duplicates"] => {
            let group = |i: u32| {
                json!({ "duplicateId": uuid(75_000_000 + i), "suggestedKeepAssetIds": [uuid(i * 9)],
                "assets": [mock.asset_json(i * 9), mock.asset_json(i * 9 + 1)] })
            };
            let skip = lists["done"].iter().filter(|d| *d == "duplicates").count() as u32;
            ok((skip..4).map(group).collect::<Vec<_>>())
        }
        ["view", "folder", "unique-paths"] => {
            ok(json!(["/data/library/admin/2025", "/data/library/admin/2026", "/mnt/alt"]))
        }
        ["view", "folder"] => ok((0..30).map(|n| mock.asset_json(n)).collect::<Vec<_>>()),
        ["users"] => ok(
            json!([crate::owner(), crate::partner(), { "id": uuid(4), "email": "luca@example.com", "name": "Luca",
            "profileImagePath": "", "avatarColor": "pink", "profileChangedAt": TIME }]),
        ),
        ["server", "features"] => {
            let mut all = check::sample("ServerFeaturesDto");
            all.as_object_mut().unwrap().values_mut().for_each(|v| *v = json!(true));
            ok(all)
        }
        ["partners"] if method == Method::POST => {
            lists.get_mut("partners").unwrap().push(body["sharedWithId"].clone());
            created(crate::partner())
        }
        ["partners"] => ok(json!([crate::partner()])),
        ["partners", _] if method == Method::PUT => ok(crate::partner()),
        _ => empty(),
    }
}

#[derive(Default)]
pub struct Backup {
    done: Map<String, Value>,
}

async fn onboarding(State(mock): Shared) -> Response {
    let b = mock.backup.lock().unwrap();
    let has = |k: &str| b.done.contains_key(k);
    ok(json!({ "status": "ready", "hasTelemetry": if has("telemetry") { "full" } else { "none" },
        "requiresAuthentication": false, "isAuthenticated": true, "hasOnboardedKey": has("key"),
        "hasBackend": has("backend"), "hasBackup": has("backup"), "hasSchedule": has("backup") }))
}

async fn backups(
    State(mock): Shared,
    method: Method,
    Path(path): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut b = mock.backup.lock().unwrap();
    let parts: Vec<&str> = path.split('/').collect();
    let read = method == Method::GET;
    let (ready, paused) = (b.done.contains_key("backup"), b.done.contains_key("paused"));
    let mut set = |key: &str| {
        b.done.insert(key.into(), json!(true));
        ok(json!({}))
    };
    match parts[..] {
        ["onboarding", "telemetry"] => set("telemetry"),
        ["onboarding", "recovery-key"] if read => {
            ok(json!({ "recoveryKey": "abcd1234efgh5678ijkl9012mnop3456" }))
        }
        ["onboarding", "recovery-key"] => set("key"),
        ["backend", "local"] => set("backend"),
        ["auth", "oidc", "device", "authorize"] => ok(json!({ "deviceCode": "d", "userCode": "ABCD-EFGH",
            "verificationUri": "https://example.com/geraet", "expiresIn": 600, "interval": 2 })),
        ["auth", "oidc", "device", "token"] => ok(json!({ "status": "PENDING" })),
        ["fs"] => {
            let at = q["path"].trim_end_matches('/');
            ok(json!({ "parent": "/", "path": q["path"], "items": [
                { "path": format!("{at}/mnt"), "isDirectory": true }, { "path": format!("{at}/data"), "isDirectory": true },
                { "path": format!("{at}/datei.txt"), "isDirectory": false }] }))
        }
        ["integrations"] => ok(
            json!({ "immichState": { "dataPath": "/data", "dataFolders": ["library", "upload"], "libraries": [] } }),
        ),
        ["integrations", "immich"] => {
            set("backup");
            ok(json!({ "repositoryId": "r1" }))
        }
        ["integrations", "immich", "status"] if ready => {
            let schedule = json!({ "id": "s1", "paused": paused, "cron": "@daily" });
            ok(json!({ "resticAvailable": true, "schedule": schedule,
                "repository": { "id": "r1", "name": "Immich", "metrics": { "sizeBytes": 220_000_000_000_u64, "lastBackup": TIME } } }))
        }
        ["integrations", "immich", "status"] => ok(json!({ "resticAvailable": true })),
        ["jobs"] => ok(
            json!({ "jobs": [{ "id": "j1", "status": "running", "progress": { "percentDone": 0.42, "scanning": false, "currentFiles": [] } }] }),
        ),
        ["repository", _, "snapshots"] => ok(
            json!({ "snapshots": [{ "id": "a", "time": TIME, "summary": { "totalBytes": 220_000_000_000_u64 } }] }),
        ),
        ["schedule", _] => set("paused"),
        _ => ok(json!({})),
    }
}
