//! Vergleicht Anfragen und Antworten mit der offiziellen API-Beschreibung.

use std::sync::{Arc, OnceLock};

use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::middleware::Next;
use axum::response::Response;
use serde_json::Value;

use crate::Mock;

fn spec() -> &'static Value {
    static SPEC: OnceLock<Value> = OnceLock::new();
    SPEC.get_or_init(|| {
        serde_json::from_str(include_str!("../../../spec/immich-v4.0.1.json")).expect("API-Beschreibung")
    })
}

/// Kleinstes gültiges Beispiel für einen benannten Typ.
pub fn sample(name: &str) -> Value {
    example(&spec()["components"]["schemas"][name])
}

fn example(schema: &Value) -> Value {
    if let Some(name) = schema["$ref"].as_str() {
        return sample(name.rsplit('/').next().unwrap_or_default());
    }
    if let Some(value) = schema.get("default").or_else(|| schema["enum"].get(0)) {
        return value.clone();
    }
    for key in ["allOf", "anyOf", "oneOf"] {
        if let Some(first) = schema[key].get(0) {
            return example(first);
        }
    }
    if let Some(properties) = schema["properties"].as_object() {
        return properties.iter().map(|(k, v)| (k.clone(), example(v))).collect();
    }
    let kind = schema["type"].as_str().or_else(|| schema["type"][0].as_str());
    match kind {
        Some("boolean") => false.into(),
        Some("integer" | "number") => schema.get("minimum").cloned().unwrap_or(1.into()),
        Some("string") => "".into(),
        Some("array") => Value::Array(Vec::new()),
        _ => Value::Object(serde_json::Map::new()),
    }
}

/// Der Pfad aus der Beschreibung; feste Teile gehen vor Platzhaltern.
fn operation(method: &str, path: &str) -> Option<&'static Value> {
    let parts: Vec<&str> = path.split('/').collect();
    let fits = |known: &str| {
        let known: Vec<&str> = known.split('/').collect();
        known.len() == parts.len() && known.iter().zip(&parts).all(|(k, p)| k == p || k.starts_with('{'))
    };
    let paths = spec()["paths"].as_object()?;
    let found = paths.iter().filter(|(k, v)| fits(k) && v.get(method).is_some());
    found.min_by_key(|(k, _)| k.matches('{').count()).map(|(_, v)| &v[method])
}

pub async fn against_spec(State(mock): State<Arc<Mock>>, req: Request, next: Next) -> Response {
    let (method, path) = (req.method().as_str().to_lowercase(), req.uri().path().to_owned());
    // Kommt aus einem eigenen Paket und fehlt in der Beschreibung.
    if path.starts_with("/futo-backups") {
        return next.run(req).await;
    }
    let name = format!("{method} {path}");
    let mut errors = Vec::new();
    let Some(op) = operation(&method, &path) else {
        eprintln!("UNBEKANNT {name}");
        mock.violations.lock().unwrap().push(format!("{name}: unbekannt"));
        return next.run(req).await;
    };
    let query = req.uri().query().unwrap_or_default().to_owned();
    for (key, _) in query.split('&').filter_map(|q| q.split_once('=')) {
        let known = op["parameters"].as_array().is_some_and(|l| l.iter().any(|p| p["name"] == key));
        if !known {
            errors.push(format!("Parameter {key} unbekannt"));
        }
    }
    let (parts, body) = req.into_parts();
    let json = |h: &axum::http::HeaderMap| {
        h.get(CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"application/json"))
    };
    let body = if json(&parts.headers) {
        let bytes = to_bytes(body, usize::MAX).await.expect("Anfrage");
        let schema = &op["requestBody"]["content"]["application/json"]["schema"];
        let value = serde_json::from_slice(&bytes).unwrap_or_default();
        compare(schema, &value, "Anfrage", true, &mut errors);
        Body::from(bytes)
    } else {
        body
    };
    let response = next.run(Request::from_parts(parts, body)).await;
    let (parts, body) = response.into_parts();
    let body = if parts.status.is_success() && json(&parts.headers) {
        let bytes = to_bytes(body, usize::MAX).await.expect("Antwort");
        let schema = &op["responses"][parts.status.as_str()]["content"]["application/json"]["schema"];
        let value = serde_json::from_slice(&bytes).unwrap_or_default();
        compare(schema, &value, "Antwort", false, &mut errors);
        Body::from(bytes)
    } else {
        body
    };
    let errors: Vec<String> = errors.into_iter().map(|e| format!("{name}: {e}")).collect();
    // Auch im Fenster des Test-Servers zeigen.
    errors.iter().for_each(|e| eprintln!("PASST NICHT {e}"));
    if method != "get" {
        eprintln!("{} {name}", parts.status.as_u16());
    } else if !parts.status.is_success() {
        eprintln!("{} {name}", parts.status);
    }
    mock.violations.lock().unwrap().extend(errors);
    Response::from_parts(parts, body)
}

fn compare(schema: &Value, value: &Value, at: &str, strict: bool, errors: &mut Vec<String>) {
    if let Some(name) = schema["$ref"].as_str() {
        let target = &spec()["components"]["schemas"][name.rsplit('/').next().unwrap_or_default()];
        return compare(target, value, at, strict, errors);
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema[key].as_array() {
            let tries = options.iter().map(|o| {
                let mut errors = Vec::new();
                compare(o, value, at, strict, &mut errors);
                errors
            });
            errors.extend(tries.min_by_key(Vec::len).unwrap_or_default());
            return;
        }
    }
    for part in schema["allOf"].as_array().into_iter().flatten() {
        compare(part, value, at, strict, errors);
    }
    let fits = |kind: &str| match kind {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        _ => value.is_object(),
    };
    let ok = match &schema["type"] {
        Value::String(kind) => fits(kind) || value.is_null() && schema["nullable"] == true,
        Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).any(fits),
        _ => true,
    };
    if !ok {
        return errors.push(format!("{at}: {value} hat den falschen Typ"));
    }
    if let Some(allowed) = schema["enum"].as_array()
        && !allowed.contains(value)
    {
        errors.push(format!("{at}: {value} ist nicht erlaubt"));
    }
    if let (Some(known), Some(object)) = (schema["properties"].as_object(), value.as_object())
        // Ohne Felder ist alles erlaubt.
        && !known.is_empty()
    {
        for (key, value) in object {
            match known.get(key) {
                Some(schema) => compare(schema, value, &format!("{at}.{key}"), strict, errors),
                None => errors.push(format!("{at}.{key} unbekannt")),
            }
        }
        let required = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str);
        for key in required.filter(|k| strict && !object.contains_key(*k)) {
            errors.push(format!("{at}.{key} fehlt"));
        }
    }
    for value in value.as_array().into_iter().flatten() {
        compare(&schema["items"], value, at, strict, errors);
    }
}
