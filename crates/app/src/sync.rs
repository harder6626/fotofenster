//! Abgleich zwischen Server und lokalem Cache.

use std::collections::{BTreeMap, HashMap};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use immich_api::types::{Asset, Scope, SyncAsset, TimeBucketAssets};
use immich_api::{Auth, Client};
use immich_cache::{Cache, Month, Photo};
use uuid::Uuid;

use crate::dates;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Api(#[from] immich_api::Error),
    #[error(transparent)]
    Cache(#[from] immich_cache::Error),
}

fn decode_hash(hash: Option<&str>) -> Vec<u8> {
    hash.and_then(|h| BASE64_STANDARD.decode(h).ok()).unwrap_or_default()
}

/// Wandelt die spaltenweise Server-Antwort in einzelne Fotos um.
pub fn photos_from(b: TimeBucketAssets) -> Vec<Photo> {
    let opt = |v: Option<&String>| v.and_then(|t| dates::parse(t)).unwrap_or(0);
    b.id.iter()
        .enumerate()
        .map(|(i, &id)| {
            let offset = b.local_offset_hours.get(i).copied().unwrap_or(0.0);
            let ratio = b.ratio.get(i).copied().unwrap_or(1.0) as f32;
            Photo {
                id,
                ratio: if ratio.is_finite() && ratio > 0.0 { ratio.clamp(0.2, 8.0) } else { 1.0 },
                local_time: opt(b.file_created_at.get(i)) + (offset * 3600.0) as i64,
                duration_ms: b.duration.get(i).copied().flatten().unwrap_or(0),
                stack_count: b.stack.get(i).and_then(|s| s.as_ref()?.1.parse().ok()).unwrap_or(0),
                is_video: !b.is_image.get(i).copied().unwrap_or(true),
                is_favorite: b.is_favorite.get(i).copied().unwrap_or(false),
                is_panorama: b.projection_type.get(i).is_some_and(Option::is_some),
                live_video: b.live_photo_video_id.get(i).copied().flatten(),
                thumbhash: decode_hash(b.thumbhash.get(i).and_then(|h| h.as_deref())),
                private: false,
            }
        })
        .collect()
}

pub fn photos_for(scope: Scope, bucket: TimeBucketAssets) -> Vec<Photo> {
    let mut photos = photos_from(bucket);
    if scope == Scope::Locked {
        photos.iter_mut().for_each(|p| p.private = true);
    }
    photos
}

/// Ein einzelnes Foto aus Suche oder „Erkunden“.
pub fn photo_from(a: &Asset) -> Photo {
    let ratio = match (a.width, a.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => w as f32 / h as f32,
        _ => 1.0,
    };
    Photo {
        id: a.id,
        ratio: ratio.clamp(0.2, 8.0),
        local_time: dates::parse(&a.local_date_time).unwrap_or(0),
        duration_ms: a.duration.unwrap_or(0),
        stack_count: a.stack.as_ref().map_or(0, |s| s.asset_count),
        is_video: a.kind == "VIDEO",
        is_favorite: a.is_favorite,
        is_panorama: false,
        live_video: a.live_photo_video_id,
        thumbhash: decode_hash(a.thumbhash.as_deref()),
        private: a.visibility == "locked",
    }
}

/// Lädt einen Monat und speichert ihn. `true` = inzwischen schon wieder veraltet.
pub async fn fetch_month(
    client: &Client,
    cache: &Cache,
    key: &str,
    seen: u32,
) -> Result<(Vec<Photo>, bool), Error> {
    let photos = photos_from(client.time_bucket(Scope::All, key).await?);
    let stale = cache.put_month(key, &photos, seen)?;
    Ok((photos, stale))
}

/// Ein kompletter Abgleich. Gibt die aktuelle Monatsliste zurück.
pub async fn run(client: &Client, cache: &Cache) -> Result<Vec<Month>, Error> {
    let buckets: Vec<_> =
        client.time_buckets(Scope::All).await?.into_iter().map(|b| (b.time_bucket, b.count)).collect();
    cache.set_months(&buckets)?;
    // Der Server erlaubt den Änderungs-Strom nur mit Sitzung, nicht mit API-Schlüssel.
    if matches!(client.auth(), Some(Auth::Session(_))) {
        delta(client, cache).await?;
    }
    Ok(cache.months()?)
}

/// Fragt nach Änderungen seit dem letzten Mal und markiert betroffene Monate als veraltet.
/// Gelöschte Fotos fallen schon über die Anzahl in der Monatsliste auf.
async fn delta(client: &Client, cache: &Cache) -> Result<(), Error> {
    for _attempt in 0..2 {
        let mut changes: BTreeMap<String, Vec<SyncAsset>> = BTreeMap::new();
        let mut acks: BTreeMap<String, String> = BTreeMap::new();
        let mut reset = false;
        client
            .sync_stream(&["AssetsV2"], |line| {
                reset |= line.kind == "SyncResetV1";
                if line.kind == "AssetV2"
                    && let Ok(asset) = serde_json::from_value::<SyncAsset>(line.data)
                    && let Some(month) = asset.local_date_time.as_deref().and_then(|d| d.get(..7))
                {
                    changes.entry(format!("{month}-01")).or_default().push(asset);
                }
                acks.insert(line.kind, line.ack);
            })
            .await?;
        if reset {
            cache.mark_all_stale()?;
        } else {
            let mut stale = Vec::new();
            for (key, assets) in &changes {
                // Nicht geladene Monate kommen ohnehin frisch vom Server.
                if let Some(photos) = cache.month(key)?
                    && differs(&photos, assets)
                {
                    stale.push(key.as_str());
                }
            }
            cache.mark_stale(stale)?;
        }
        // Erst bestätigen, wenn alles gespeichert ist.
        client.sync_ack(&acks.into_values().collect::<Vec<_>>()).await?;
        if !reset {
            break;
        }
    }
    Ok(())
}

fn differs(photos: &[Photo], changed: &[SyncAsset]) -> bool {
    let known: HashMap<Uuid, &Photo> = photos.iter().map(|p| (p.id, p)).collect();
    changed.iter().any(|a| {
        let visible = a.deleted_at.is_none() && a.visibility == "timeline";
        match known.get(&a.id) {
            Some(p) => {
                !visible
                    || p.is_favorite != a.is_favorite
                    || p.thumbhash != decode_hash(a.thumbhash.as_deref())
            }
            // Fotos in Stapeln sind absichtlich nicht einzeln in der Zeitleiste.
            None => visible && a.stack_id.is_none(),
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    use immich_mock::Mock;

    use super::*;

    struct Setup {
        mock: Arc<Mock>,
        client: Client,
        cache: Cache,
        _dir: tempfile::TempDir,
    }

    async fn setup(auth: Option<Auth>) -> Setup {
        let mock = Mock::new(600, None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(mock.clone().serve(listener));
        let client = Client::new(&server, None).unwrap();
        let auth = match auth {
            Some(a) => a,
            None => {
                let res = client.login(immich_mock::EMAIL, immich_mock::PASSWORD).await.unwrap();
                Auth::Session(res.access_token)
            }
        };
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path()).unwrap();
        Setup { mock, client: client.with_auth(auth), cache, _dir: dir }
    }

    /// Lädt die ersten Monate wie die Zeitleiste beim Scrollen.
    async fn load(s: &Setup, months: &[Month]) {
        for m in months.iter().take(3) {
            fetch_month(&s.client, &s.cache, &m.key, m.stale).await.unwrap();
        }
    }

    #[tokio::test]
    async fn only_changed_months_become_stale() {
        let s = setup(None).await;
        let months = run(&s.client, &s.cache).await.unwrap();
        assert_eq!(months.iter().map(|m| m.count).sum::<u32>(), 600);
        assert!(months.iter().all(|m| !m.cached));
        load(&s, &months).await;
        assert_eq!(s.mock.bucket_requests.load(Ordering::Relaxed), 3);
        assert!(run(&s.client, &s.cache).await.unwrap().iter().all(|m| m.stale == 0));

        // Favorit im zweiten Monat geändert: gleiche Anzahl, nur der Änderungs-Strom verrät es.
        let index = months[0].count as usize;
        let was = s.cache.month(&months[1].key).unwrap().unwrap()[0].is_favorite;
        s.mock.set_favorite(index, !was);
        let after = run(&s.client, &s.cache).await.unwrap();
        assert_eq!(after.iter().filter(|m| m.stale > 0).count(), 1);
        assert!(after[1].stale > 0);
        let (photos, stale) = fetch_month(&s.client, &s.cache, &after[1].key, after[1].stale).await.unwrap();
        assert_eq!(photos[0].is_favorite, !was);
        assert!(!stale);
        // Bestätigt, also kommt dieselbe Änderung nicht noch einmal.
        assert!(run(&s.client, &s.cache).await.unwrap().iter().all(|m| m.stale == 0));
    }

    #[tokio::test]
    async fn deleted_photos_are_noticed() {
        let s = setup(None).await;
        let months = run(&s.client, &s.cache).await.unwrap();
        load(&s, &months).await;
        let id = s.mock.remove(0);
        let after = run(&s.client, &s.cache).await.unwrap();
        assert!(after[0].stale > 0 && after[1].stale == 0);
        let (photos, _) = fetch_month(&s.client, &s.cache, &after[0].key, after[0].stale).await.unwrap();
        assert!(photos.iter().all(|p| p.id != id));
    }

    #[tokio::test]
    async fn reset_marks_everything_stale() {
        let s = setup(None).await;
        let months = run(&s.client, &s.cache).await.unwrap();
        load(&s, &months).await;
        s.mock.changes.lock().unwrap().reset = true;
        assert!(run(&s.client, &s.cache).await.unwrap().iter().all(|m| m.stale > 0));
        assert!(s.mock.changes.lock().unwrap().acked.contains(&"SyncResetV1|reset".to_owned()));
    }

    #[tokio::test]
    async fn people_can_be_named_merged_and_assigned() {
        use immich_api::types::PersonChange;
        let s = setup(None).await;
        let count = async |scope| -> u32 {
            s.client.time_buckets(scope).await.unwrap().iter().map(|b| b.count).sum()
        };
        let people = s.client.people().await.unwrap();
        let (anna, unnamed) = (people[0].id, people[3].id);
        assert!(people[3].name.is_none());

        let change =
            PersonChange { name: Some("Anna".into()), birth_date: Some("2001-02-03".into()), hidden: None };
        let person = s.client.update_person(unnamed, &change).await.unwrap();
        assert_eq!(
            (person.name.as_deref(), person.birth_date.as_deref()),
            (Some("Anna"), Some("2001-02-03"))
        );
        // Nur der Geburtstag wird entfernt, der Name bleibt.
        let change = PersonChange { birth_date: Some(String::new()), ..PersonChange::default() };
        let person = s.client.update_person(unnamed, &change).await.unwrap();
        assert_eq!((person.name.as_deref(), person.birth_date), (Some("Anna"), None));

        let before = count(Scope::Person(anna)).await + count(Scope::Person(unnamed)).await;
        s.client.merge_people(anna, &[unnamed]).await.unwrap();
        assert_eq!(count(Scope::Person(anna)).await, before);
        assert_eq!(s.client.people().await.unwrap().len(), people.len() - 1);

        // Gesicht ohne Person (Foto 4) einer neuen Person geben.
        let photo = s.mock.assets.lock().unwrap()[4].id();
        let face = s.client.faces(photo).await.unwrap().remove(0);
        assert!(face.person.is_none());
        let new = s.client.create_person("Gustav").await.unwrap();
        s.client.assign_face(face.id, new.id).await.unwrap();
        assert_eq!(s.client.faces(photo).await.unwrap()[0].person.as_ref().unwrap().id, new.id);
        assert_eq!(count(Scope::Person(new.id)).await, 1);
    }

    #[tokio::test]
    async fn area_shows_only_photos_inside() {
        let s = setup(None).await;
        let markers = s.client.map_markers().await.unwrap();
        let berlin = markers.iter().filter(|m| m.city.as_deref() == Some("Berlin")).count();
        let area = Scope::Area([13.3, 52.4, 13.5, 52.6]);
        let months = s.client.time_buckets(area).await.unwrap();
        assert_eq!(months.iter().map(|b| b.count as usize).sum::<usize>(), berlin);
    }

    #[tokio::test]
    async fn api_key_works_without_sync_stream() {
        let s = setup(Some(Auth::ApiKey(immich_mock::API_KEY.into()))).await;
        assert!(!run(&s.client, &s.cache).await.unwrap().is_empty());
        let wrong = s.client.with_auth(Auth::ApiKey("falsch".into()));
        let err = run(&wrong, &s.cache).await.unwrap_err();
        assert!(matches!(err, Error::Api(immich_api::Error::Unauthorized)));
    }
}
