use crate::coordinator::Coordinator;
use crate::paths::dashboard_dir;
use crate::progress;
use crate::storage::StorageController;
use crate::update::UpdateController;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::fs;
use std::net::SocketAddr;
use std::sync::Arc;

#[derive(Clone)]
struct AppState {
    coordinator: Coordinator,
    updater: UpdateController,
    storage: StorageController,
}

pub async fn serve(coordinator: Coordinator, host: &str, port: u16) -> anyhow::Result<()> {
    let updater = UpdateController::new(coordinator.data_dir(), coordinator.clone());
    serve_with_updater(coordinator, updater, host, port).await
}

pub async fn serve_with_updater(
    coordinator: Coordinator,
    updater: UpdateController,
    host: &str,
    port: u16,
) -> anyhow::Result<()> {
    let storage = StorageController::new(coordinator.data_dir(), coordinator.clone());
    let state = AppState {
        coordinator,
        updater,
        storage,
    };
    let app = Router::new()
        .route("/api/status", get(status).options(preflight))
        .route("/api/units", get(units_page).options(preflight))
        .route("/api/progress", get(live_progress).options(preflight))
        .route(
            "/api/research-cause",
            post(research_cause).options(preflight),
        )
        .route("/api/pause", post(pause).options(preflight))
        .route("/api/resume", post(resume).options(preflight))
        .route(
            "/api/device-benchmark",
            get(device_benchmark_status).options(preflight),
        )
        .route(
            "/api/device-benchmark/start",
            post(device_benchmark_start).options(preflight),
        )
        .route(
            "/api/device-benchmark/cancel",
            post(device_benchmark_cancel).options(preflight),
        )
        .route("/api/queue", post(queue).options(preflight))
        .route("/api/continuous", post(continuous).options(preflight))
        .route("/api/compute-lane", post(compute_lane).options(preflight))
        .route(
            "/api/power-settings",
            post(power_settings).options(preflight),
        )
        .route(
            "/api/activity-override",
            post(activity_override).options(preflight),
        )
        .route("/api/limits", post(limits).options(preflight))
        .route("/api/update", get(update_status).options(preflight))
        .route("/api/update/check", post(update_check).options(preflight))
        .route("/api/update/apply", post(update_apply).options(preflight))
        .route("/api/update/cancel", post(update_cancel).options(preflight))
        .route("/api/update/auto", post(update_auto).options(preflight))
        .route("/api/storage", get(storage_status).options(preflight))
        .route(
            "/api/storage/validate",
            post(storage_validate).options(preflight),
        )
        .route(
            "/api/storage/change",
            post(storage_change).options(preflight),
        )
        .route("/api/ledger", get(ledger).options(preflight))
        .route("/api/export.json", get(export_json))
        .route("/api/export.csv", get(export_csv))
        .route("/api/results/:id", get(result))
        .route("/api/boinc/shaders/:id", get(shader))
        .route("/api/webgpu/hello", post(webgpu_hello).options(preflight))
        .fallback(static_file)
        .with_state(Arc::new(state));
    let addr: SocketAddr = format!("{host}:{port}").parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

fn cors(headers: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if allowed_origin(origin) {
            out.insert(
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_str(origin).unwrap(),
            );
            out.insert(header::VARY, HeaderValue::from_static("Origin"));
            out.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, OPTIONS"),
            );
            out.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("Content-Type"),
            );
            out.insert(
                "Access-Control-Allow-Private-Network",
                HeaderValue::from_static("true"),
            );
        }
    }
    out
}

fn allowed_origin(origin: &str) -> bool {
    origin == "https://pale-blue-dot.apps.grok.bot"
        || origin == "https://pfaustino.github.io"
        || origin.ends_with(".apps.grok.bot")
        || origin.starts_with("http://localhost")
        || origin.starts_with("http://127.0.0.1")
}

#[cfg(test)]
mod tests {
    use super::allowed_origin;

    #[test]
    fn github_pages_origin_is_allowed() {
        assert!(allowed_origin("https://pfaustino.github.io"));
        assert!(allowed_origin("https://pale-blue-dot.apps.grok.bot"));
        assert!(allowed_origin("http://localhost:4173"));
        assert!(!allowed_origin("https://evil.example"));
        assert!(!allowed_origin("https://pfaustino.github.io.evil.example"));
    }
}

async fn preflight(headers: HeaderMap) -> Response {
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut().extend(cors(&headers));
    res
}

fn json_ok(headers: &HeaderMap, body: Value) -> Response {
    let mut res = Json(body).into_response();
    res.headers_mut().extend(cors(headers));
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn attach_dashboard_fields(state: &AppState, mut body: Value) -> Value {
    if let Some(map) = body.as_object_mut() {
        map.insert("update".into(), state.updater.status());
        map.insert("storage".into(), state.storage.status());
        map.insert("liveProgress".into(), progress::snapshot());
    }
    body
}

async fn status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let coordinator = state.coordinator.clone();
    let updater = state.updater.clone();
    let storage = state.storage.clone();
    let body = tokio::task::spawn_blocking(move || {
        let mut body = coordinator.status();
        if let Some(map) = body.as_object_mut() {
            map.insert("update".into(), updater.status());
            map.insert("storage".into(), storage.status());
            map.insert("liveProgress".into(), progress::snapshot());
        }
        body
    })
    .await
    .unwrap_or_else(|_| json!({"error": "status unavailable"}));
    json_ok(&headers, body)
}

async fn live_progress(headers: HeaderMap) -> Response {
    json_ok(&headers, progress::snapshot())
}

async fn units_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Response {
    let offset = query
        .get("offset")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let limit = query
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 200);
    let coordinator = state.coordinator.clone();
    let body = tokio::task::spawn_blocking(move || coordinator.units_page(offset, limit))
        .await
        .unwrap_or_else(|_| json!({"error": "units unavailable"}));
    json_ok(&headers, body)
}

async fn update_status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    json_ok(&headers, state.updater.status())
}

async fn update_check(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let updater = state.updater.clone();
    let body = tokio::task::spawn_blocking(move || updater.check())
        .await
        .unwrap_or_else(|_| json!({"error": "update check unavailable"}));
    json_ok(&headers, body)
}

async fn update_apply(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    json_ok(&headers, state.updater.request_apply())
}

async fn update_cancel(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    json_ok(&headers, state.updater.cancel())
}

async fn storage_status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    json_ok(&headers, state.storage.status())
}

async fn storage_validate(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let path = body
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let storage = state.storage.clone();
    let body = tokio::task::spawn_blocking(move || storage.validate(&path))
        .await
        .unwrap_or_else(|_| json!({"ok": false, "error": "folder check unavailable"}));
    json_ok(&headers, body)
}

async fn storage_change(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let path = body
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mode = body
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("move")
        .to_string();
    json_ok(&headers, state.storage.request_change(&path, &mode))
}

async fn update_auto(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let enabled = body
        .get("enabled")
        .or_else(|| body.get("autoUpdate"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    json_ok(&headers, state.updater.set_auto_update(enabled))
}

async fn research_cause(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let cause = body
        .get("causeId")
        .or_else(|| body.get("researchCause"))
        .or_else(|| body.get("cause"))
        .or_else(|| body.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    match state.coordinator.set_research_cause(cause) {
        Ok(status) => json_ok(&headers, status),
        Err(err) => json_ok(&headers, json!({"error": err.to_string()})),
    }
}

async fn device_benchmark_status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    json_ok(&headers, state.coordinator.device_benchmark_status())
}

async fn device_benchmark_start(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let coordinator = state.coordinator.clone();
    let body = tokio::task::spawn_blocking(move || match coordinator.start_device_benchmark() {
        Ok(status) => status,
        Err(err) => json!({"error": err.to_string()}),
    })
    .await
    .unwrap_or_else(|_| json!({"error": "device test unavailable"}));
    json_ok(&headers, body)
}

async fn device_benchmark_cancel(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    json_ok(&headers, state.coordinator.cancel_device_benchmark())
}

async fn pause(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let worker = state.clone();
    let body = tokio::task::spawn_blocking(move || {
        attach_dashboard_fields(&worker, worker.coordinator.pause())
    })
    .await
    .unwrap_or_else(|_| json!({"error": "pause unavailable"}));
    json_ok(&headers, body)
}

async fn resume(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let worker = state.clone();
    let body = tokio::task::spawn_blocking(move || {
        attach_dashboard_fields(&worker, worker.coordinator.resume())
    })
    .await
    .unwrap_or_else(|_| json!({"error": "resume unavailable"}));
    json_ok(&headers, body)
}

async fn queue(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let count = body.get("count").and_then(|v| v.as_u64()).unwrap_or(3) as usize;
    match state.coordinator.queue_units(count) {
        Ok(v) => json_ok(&headers, v),
        Err(err) => json_ok(&headers, json!({"error": err.to_string()})),
    }
}

async fn continuous(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let enabled = body
        .get("continuous")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    match state.coordinator.set_continuous(enabled) {
        Ok(v) => json_ok(&headers, v),
        Err(err) => json_ok(&headers, json!({"error": err.to_string()})),
    }
}

async fn compute_lane(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let pref = body
        .get("preference")
        .or_else(|| body.get("lane"))
        .and_then(|v| v.as_str())
        .unwrap_or("auto");
    match state.coordinator.set_preference(pref) {
        Ok(v) => json_ok(&headers, v),
        Err(err) => json_ok(&headers, json!({"error": err.to_string()})),
    }
}

async fn power_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    match state.coordinator.set_power_settings(&body) {
        Ok(v) => json_ok(&headers, v),
        Err(err) => json_ok(&headers, json!({"error": err.to_string()})),
    }
}

async fn activity_override(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let mode = body
        .get("override")
        .or_else(|| body.get("mode"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let worker = state.clone();
    let mode = mode.to_string();
    let body = tokio::task::spawn_blocking(move || match worker.coordinator.set_activity_override(&mode)
    {
        Ok(v) => attach_dashboard_fields(&worker, v),
        Err(err) => json!({"error": err.to_string()}),
    })
    .await
    .unwrap_or_else(|_| json!({"error": "pause control unavailable"}));
    json_ok(&headers, body)
}

async fn limits(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    json_ok(&headers, state.coordinator.status())
}

async fn ledger(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    json_ok(&headers, state.coordinator.ledger_json())
}

async fn export_json(State(state): State<Arc<AppState>>) -> Response {
    Json(state.coordinator.ledger_json()).into_response()
}

async fn export_csv(State(state): State<Arc<AppState>>) -> Response {
    (
        [(header::CONTENT_TYPE, "text/csv; charset=utf-8")],
        state.coordinator.ledger_csv(),
    )
        .into_response()
}

async fn result(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match state.coordinator.read_result(&id) {
        Some(v) => Json(v).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "result not found"})),
        )
            .into_response(),
    }
}

async fn shader(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match state.coordinator.read_shader_source(&id) {
        Some(src) => ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], src).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "shader not found"})),
        )
            .into_response(),
    }
}

async fn webgpu_hello(headers: HeaderMap) -> Response {
    json_ok(&headers, json!({"ok": true, "webgpu": false, "wgpu": true}))
}

async fn static_file(method: Method, uri: axum::http::Uri) -> Response {
    if method != Method::GET {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response();
    }
    let Some(dir) = dashboard_dir() else {
        if uri.path() == "/" {
            return (
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                "<html><body><h1>Pale Blue Dot Runner (Rust)</h1><p>Dashboard files were not found. Set PBD_DASHBOARD_DIR.</p></body></html>",
            )
                .into_response();
        }
        return (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response();
    };
    let rel = if uri.path() == "/" {
        "index.html"
    } else {
        uri.path().trim_start_matches('/')
    };
    if rel.contains("..") {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response();
    }
    let path = dir.join(rel);
    match fs::read(&path) {
        Ok(bytes) => {
            let ctype = if rel.ends_with(".html") {
                "text/html; charset=utf-8"
            } else if rel.ends_with(".js") {
                "text/javascript; charset=utf-8"
            } else if rel.ends_with(".css") {
                "text/css; charset=utf-8"
            } else if rel.ends_with(".svg") {
                "image/svg+xml"
            } else {
                "application/octet-stream"
            };
            let body = if rel.ends_with(".html") {
                Body::from(inject_pilot_disclaimer(
                    String::from_utf8_lossy(&bytes).into_owned(),
                ))
            } else {
                Body::from(bytes)
            };
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, ctype)
                .body(body)
                .unwrap()
        }
        Err(_) => (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response(),
    }
}

fn inject_pilot_disclaimer(html: String) -> String {
    if html.contains("Volunteer Open-Science Pilot — No Real Payouts Yet") {
        return html;
    }
    html.replace(
        "<body>",
        "<body>\n    <div class=\"pilot-disclaimer\" role=\"status\"><strong>Volunteer Open-Science Pilot — No Real Payouts Yet</strong> <span>Phase 1 Simulated Credits are estimates only. Real payouts are $0.00 in this pilot. Real payouts are planned for Phase 2.</span></div>",
    )
}
