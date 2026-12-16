//! HTTP API compatible with the PST Viewer frontend.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post};
use axum::{middleware, Router};
use pst_core::MessageRecord;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

mod archives;
#[cfg(test)]
mod samples_test;
mod cache;
mod engine;
mod export;
mod paths;
mod pdf;
mod preview;
mod query;
mod reader;
mod security;

use archives::{ArchiveError, ArchiveLease, ArchiveManager};
use export::{content_disposition, media_type, safe_filename, EmlPart};
use query::ListQuery;
use reader::ArchiveState;

const MAX_HTML_CHARS: usize = 4_000_000;
const MAX_PREVIEW_BYTES: usize = 50_000_000;
const MAX_OPEN_PATH_CHARS: usize = 32_768;

#[derive(Clone)]
pub struct AppState {
    pub manager: Arc<Mutex<ArchiveManager>>,
}

pub async fn run() {
    tracing_subscriber::fmt::init();
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(8000);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind loopback");
    println!("pst-server listening on http://127.0.0.1:{port}");
    run_with_listener(listener).await;
}

pub async fn run_with_listener(listener: tokio::net::TcpListener) {
    let state = AppState {
        manager: Arc::new(Mutex::new(ArchiveManager::new())),
    };
    if let Some(path) = paths::remembered_path() {
        let manager = Arc::clone(&state.manager).lock_owned().await;
        let _ = tokio::task::spawn_blocking(move || {
            let mut manager = manager;
            if let Err(err) = manager.open(&path) {
                manager.startup_error = Some(json!({"code": err.code, "message": err.message}));
            }
        })
        .await;
    }
    axum::serve(listener, router(state.clone()))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("server");
    let drained = {
        let mut manager = state.manager.lock().await;
        manager.close_all()
    };
    let _ = tokio::task::spawn_blocking(move || drop(drained)).await;
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/openapi.json", get(openapi_json))
        .route("/api/docs", get(api_docs))
        .route("/api/open", post(open_pst))
        .route("/api/status", get(status))
        .route("/api/overview", get(overview))
        .route("/api/folders", get(folders))
        .route("/api/messages", get(messages))
        .route("/api/messages/:id", get(message_detail))
        .route("/api/messages/:id/attachments/:aid/content", get(attachment_content))
        .route("/api/messages/:id/attachments/:aid/raw", get(attachment_raw))
        .route("/api/messages/:id/attachments/:aid/preview", get(attachment_preview))
        .route("/api/messages/:id/attachments.zip", get(attachments_zip))
        .route("/api/messages/:id/eml", get(message_eml))
        .route("/api/messages/:id/pdf", get(message_pdf))
        .route("/api/threads", get(threads))
        .route("/api/threads/:key", get(thread_detail))
        .route("/api/threads/:key/pdf", get(thread_pdf))
        .route("/api/search", get(search))
        .route("/api/export", get(export_view))
        .route("/api/pick", post(pick_file))
        .route("/api/archives", get(list_archives))
        .route("/api/archives/:id/activate", post(activate_archive))
        .route("/api/archives/:id", delete(delete_archive))
        .route("/api/close", post(close_pst))
        .fallback(spa_fallback)
        .layer(middleware::from_fn(security::guard))
        .with_state(state)
}

fn static_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for candidate in [dir.join("static"), dir.join("../Resources/static")] {
                if candidate.exists() {
                    return candidate;
                }
            }
        }
    }
    let cwd = std::env::current_dir().unwrap_or_default().join("static");
    if cwd.exists() {
        return cwd;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../static")
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    detail: Value,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({"detail": self.detail}))).into_response()
    }
}

fn api_error(err: ArchiveError) -> ApiError {
    ApiError {
        status: err.status,
        detail: json!({"code": err.code, "message": err.message}),
    }
}

fn plain_error(status: StatusCode, message: impl Into<String>) -> ApiError {
    ApiError {
        status,
        detail: Value::String(message.into()),
    }
}

async fn acquire_optional(
    state: &AppState,
    archive_id: Option<&str>,
) -> Result<Option<ArchiveLease>, ApiError> {
    let manager = state.manager.lock().await;
    manager.acquire(archive_id).map_err(api_error)
}

async fn blocking<F, T>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|err| plain_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?
}

async fn health() -> Json<Value> {
    Json(json!({"status": "ok"}))
}

async fn openapi_json() -> Json<Value> {
    Json(json!({
        "openapi": "3.1.0",
        "info": {
            "title": "PST Viewer",
            "version": "0.1.0"
        },
        "paths": {
            "/api/health": {"get": {"summary": "Health check"}},
            "/api/open": {"post": {"summary": "Open PST/OST archive"}},
            "/api/close": {"post": {"summary": "Close active or specified archive"}},
            "/api/status": {"get": {"summary": "Archive status"}},
            "/api/overview": {"get": {"summary": "Archive status and folder tree"}},
            "/api/folders": {"get": {"summary": "Folder tree"}},
            "/api/messages": {"get": {"summary": "List messages"}},
            "/api/messages/{id}": {"get": {"summary": "Message detail"}},
            "/api/messages/{id}/attachments/{aid}/content": {"get": {"summary": "Attachment content"}},
            "/api/messages/{id}/attachments/{aid}/raw": {"get": {"summary": "Download raw attachment"}},
            "/api/messages/{id}/attachments/{aid}/preview": {"get": {"summary": "Preview Office attachment text"}},
            "/api/messages/{id}/attachments.zip": {"get": {"summary": "Download all attachments as ZIP"}},
            "/api/messages/{id}/eml": {"get": {"summary": "Export message as EML"}},
            "/api/messages/{id}/pdf": {"get": {"summary": "Export message as PDF"}},
            "/api/threads": {"get": {"summary": "List conversation threads"}},
            "/api/threads/{key}": {"get": {"summary": "Conversation thread detail"}},
            "/api/threads/{key}/pdf": {"get": {"summary": "Export conversation thread as PDF"}},
            "/api/search": {"get": {"summary": "Search conversation threads"}},
            "/api/export": {"get": {"summary": "Export matching items"}},
            "/api/pick": {"post": {"summary": "Open native file picker"}},
            "/api/archives": {"get": {"summary": "List open archives and recent paths"}},
            "/api/archives/{id}/activate": {"post": {"summary": "Activate open archive"}},
            "/api/archives/{id}": {"delete": {"summary": "Close archive"}}
        }
    }))
}

async fn api_docs() -> Response {
    let html = r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<title>PST Viewer - API Docs</title>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui.css">
</head>
<body>
<div id="swagger-ui"></div>
<script src="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui-bundle.js"></script>
<script>
window.onload = () => {
  SwaggerUIBundle({ url: '/api/openapi.json', dom_id: '#swagger-ui' });
};
</script>
</body>
</html>"#;
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response()
}

fn body_validation_error(
    kind: &str,
    loc: Vec<Value>,
    message: impl Into<String>,
    input: Value,
    ctx: Option<Value>,
) -> ApiError {
    let mut item = json!({
        "type": kind,
        "loc": loc,
        "msg": message.into(),
        "input": input,
    });
    if let Some(ctx) = ctx {
        item["ctx"] = ctx;
    }
    ApiError {
        status: StatusCode::UNPROCESSABLE_ENTITY,
        detail: Value::Array(vec![item]),
    }
}

fn parse_open_path(body: &[u8]) -> Result<PathBuf, ApiError> {
    let payload: Value = serde_json::from_slice(body).map_err(|err| {
        body_validation_error(
            "json_invalid",
            vec![json!("body"), json!("path")],
            format!("JSON decode error: {err}"),
            Value::String(String::from_utf8_lossy(body).into_owned()),
            None,
        )
    })?;
    let Some(obj) = payload.as_object() else {
        return Err(body_validation_error(
            "model_attributes_type",
            vec![json!("body"), json!("path")],
            "Input should be a valid dictionary or object to extract fields from",
            payload,
            None,
        ));
    };
    let Some(path_value) = obj.get("path") else {
        return Err(body_validation_error(
            "missing",
            vec![json!("body"), json!("path")],
            "Field required",
            payload,
            None,
        ));
    };
    let Some(path_str) = path_value.as_str() else {
        return Err(body_validation_error(
            "string_type",
            vec![json!("body"), json!("path")],
            "Input should be a valid string",
            path_value.clone(),
            None,
        ));
    };
    if path_str.is_empty() {
        return Err(body_validation_error(
            "string_too_short",
            vec![json!("body"), json!("path")],
            "String should have at least 1 character",
            Value::String(String::new()),
            Some(json!({"min_length": 1})),
        ));
    }
    if path_str.chars().count() > MAX_OPEN_PATH_CHARS {
        return Err(body_validation_error(
            "string_too_long",
            vec![json!("body"), json!("path")],
            format!("String should have at most {MAX_OPEN_PATH_CHARS} characters"),
            Value::String(path_str.to_string()),
            Some(json!({"max_length": MAX_OPEN_PATH_CHARS})),
        ));
    }
    let raw = path_str.trim().to_string();
    if raw.is_empty() {
        return Err(plain_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter the path to a .pst or .ost file.",
        ));
    }
    let mut path = PathBuf::from(&raw);
    if !path.exists() && raw.len() >= 2 {
        let first = raw.chars().next().unwrap();
        let last = raw.chars().last().unwrap();
        if (first == '\'' || first == '"') && first == last {
            let unquoted = raw[1..raw.len() - 1].trim().to_string();
            if unquoted.is_empty() {
                return Err(plain_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Enter the path to a .pst or .ost file.",
                ));
            }
            path = PathBuf::from(&unquoted);
        }
    }
    Ok(path)
}

async fn open_pst(State(state): State<AppState>, body: Bytes) -> Result<Json<Value>, ApiError> {
    let path = parse_open_path(&body)?;
    let manager = Arc::clone(&state.manager).lock_owned().await;
    let status = blocking(move || {
        let mut manager = manager;
        manager.open(&path).map_err(api_error)
    })
    .await?;
    Ok(Json(status))
}

#[derive(Deserialize, Default)]
struct ViewQuery {
    archive_id: Option<String>,
    folder_id: Option<String>,
    kind: Option<String>,
    query: Option<String>,
    q: Option<String>,
    unread: Option<String>,
    has_attachments: Option<String>,
    date_from: Option<String>,
    date_to: Option<String>,
    sort: Option<String>,
    offset: Option<String>,
    limit: Option<String>,
    format: Option<String>,
}

fn list_query(params: &ViewQuery, default_limit: usize) -> Result<ListQuery, ApiError> {
    let limit = match params.limit.as_deref() {
        Some(raw) => {
            let value: i64 = raw.parse().map_err(|_| {
                validation_error(
                    "int_parsing",
                    "limit",
                    "Input should be a valid integer, unable to parse string as an integer",
                    raw,
                    None,
                )
            })?;
            if value < 1 {
                return Err(validation_error(
                    "greater_than_equal",
                    "limit",
                    "Input should be greater than or equal to 1",
                    raw,
                    Some(json!({"ge": 1})),
                ));
            }
            if value > 5000 {
                return Err(validation_error(
                    "less_than_equal",
                    "limit",
                    "Input should be less than or equal to 5000",
                    raw,
                    Some(json!({"le": 5000})),
                ));
            }
            value as usize
        }
        None => default_limit,
    };
    let offset = match params.offset.as_deref() {
        Some(raw) => {
            let value: i64 = raw.parse().map_err(|_| {
                validation_error(
                    "int_parsing",
                    "offset",
                    "Input should be a valid integer, unable to parse string as an integer",
                    raw,
                    None,
                )
            })?;
            if value < 0 {
                return Err(validation_error(
                    "greater_than_equal",
                    "offset",
                    "Input should be greater than or equal to 0",
                    raw,
                    Some(json!({"ge": 0})),
                ));
            }
            value as usize
        }
        None => 0,
    };
    let sort = params.sort.clone().unwrap_or_else(|| "newest".into());
    if !matches!(sort.as_str(), "newest" | "oldest" | "largest") {
        return Err(validation_error(
            "literal_error",
            "sort",
            "Input should be 'newest', 'oldest' or 'largest'",
            &sort,
            Some(json!({"expected": "'newest', 'oldest' or 'largest'"})),
        ));
    }
    let kinds = params
        .kind
        .as_deref()
        .map(|value| {
            value
                .split(',')
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect::<HashSet<_>>()
        })
        .filter(|set| !set.is_empty());
    Ok(ListQuery {
        folder_ids: None,
        kinds,
        query: params
            .query
            .clone()
            .or_else(|| params.q.clone())
            .unwrap_or_default(),
        unread: parse_bool_query(params.unread.as_deref(), "unread")?,
        has_attachments: parse_bool_query(params.has_attachments.as_deref(), "has_attachments")?,
        date_from: parse_optional_date(params.date_from.as_deref(), false)?,
        date_to: parse_optional_date(params.date_to.as_deref(), true)?,
        sort,
        offset,
        limit,
    })
}

fn validation_error(
    kind: &str,
    field: &str,
    message: &str,
    input: &str,
    ctx: Option<Value>,
) -> ApiError {
    let mut item = json!({"type": kind, "loc": ["query", field], "msg": message, "input": input});
    if let Some(ctx) = ctx {
        item["ctx"] = ctx;
    }
    ApiError {
        status: StatusCode::UNPROCESSABLE_ENTITY,
        detail: Value::Array(vec![item]),
    }
}

fn parse_bool_query(value: Option<&str>, field: &str) -> Result<Option<bool>, ApiError> {
    let Some(raw) = value else { return Ok(None) };
    match raw.to_ascii_lowercase().as_str() {
        "1" | "true" | "t" | "yes" | "y" | "on" => Ok(Some(true)),
        "0" | "false" | "f" | "no" | "n" | "off" => Ok(Some(false)),
        _ => Err(validation_error(
            "bool_parsing",
            field,
            "Input should be a valid boolean, unable to interpret input",
            raw,
            None,
        )),
    }
}

fn parse_optional_date(
    value: Option<&str>,
    end_of_day: bool,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, ApiError> {
    let Some(value) = value.filter(|text| !text.trim().is_empty()) else {
        return Ok(None);
    };
    query::parse_date(value, end_of_day)
        .map(Some)
        .map_err(|message| plain_error(StatusCode::UNPROCESSABLE_ENTITY, message))
}

async fn status(
    State(state): State<AppState>,
    Query(params): Query<ViewQuery>,
) -> Result<Json<Value>, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Ok(Json(closed_status()));
    };
    let value = blocking(move || Ok(lease.status())).await?;
    Ok(Json(value))
}

async fn overview(
    State(state): State<AppState>,
    Query(params): Query<ViewQuery>,
) -> Result<Json<Value>, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Ok(Json(json!({"status": closed_status(), "folders": []})));
    };
    let value = blocking(move || {
        Ok(json!({
            "status": lease.status(),
            "folders": Value::Array(lease.folder_tree()),
        }))
    })
    .await?;
    Ok(Json(value))
}

async fn folders(
    State(state): State<AppState>,
    Query(params): Query<ViewQuery>,
) -> Result<Json<Value>, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Ok(Json(Value::Array(Vec::new())));
    };
    let value = blocking(move || Ok(Value::Array(lease.folder_tree()))).await?;
    Ok(Json(value))
}

async fn messages(
    State(state): State<AppState>,
    Query(params): Query<ViewQuery>,
) -> Result<Json<Value>, ApiError> {
    let lease = acquire_optional(&state, params.archive_id.as_deref()).await?;
    let query = list_query(&params, 200)?;
    let Some(lease) = lease else {
        return Ok(Json(
            json!({"items": [], "total": 0, "offset": query.offset, "limit": query.limit}),
        ));
    };
    let folder_id = params.folder_id;
    let page = blocking(move || Ok(lease.messages_page(folder_id.as_deref(), &query))).await?;
    Ok(Json(page))
}

async fn threads(
    State(state): State<AppState>,
    Query(params): Query<ViewQuery>,
) -> Result<Json<Value>, ApiError> {
    let lease = acquire_optional(&state, params.archive_id.as_deref()).await?;
    let query = list_query(&params, 200)?;
    let Some(lease) = lease else {
        return Ok(Json(
            json!({"items": [], "total": 0, "message_total": 0, "offset": query.offset, "limit": query.limit}),
        ));
    };
    let folder_id = params.folder_id;
    let page = blocking(move || Ok(lease.threads_page(folder_id.as_deref(), &query))).await?;
    Ok(Json(page))
}

async fn search(
    State(state): State<AppState>,
    Query(mut params): Query<ViewQuery>,
) -> Result<Json<Value>, ApiError> {
    let lease = acquire_optional(&state, params.archive_id.as_deref()).await?;
    params.query = params.q.clone();
    params.sort = None;
    let query = list_query(&params, 100)?;
    let page = match lease {
        Some(lease) => {
            let folder_id = params.folder_id;
            let q = query.clone();
            blocking(move || Ok(lease.threads_page(folder_id.as_deref(), &q))).await?
        }
        None => json!({"items": [], "total": 0, "message_total": 0}),
    };
    Ok(Json(json!({
        "items": page["items"].clone(),
        "total": page["total"].clone(),
        "message_total": page["message_total"].clone(),
        "query": query.query,
    })))
}

async fn message_detail(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<ViewQuery>,
) -> Result<Json<Value>, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Err(plain_error(StatusCode::NOT_FOUND, "Message not found."));
    };
    let detail = blocking(move || load_detail(&lease, &id, false)).await?;
    Ok(Json(detail))
}

async fn thread_detail(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(params): Query<ViewQuery>,
) -> Result<Json<Value>, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Err(plain_error(StatusCode::NOT_FOUND, "Conversation not found."));
    };
    let payload = blocking(move || {
        let mut records = lease.thread_records(&key);
        if records.is_empty() {
            if let Some(id) = key.strip_prefix("solo:") {
                if let Some(record) = lease.record(id) {
                    records.push(record);
                }
            }
        }
        if records.is_empty() {
            return Err(plain_error(StatusCode::NOT_FOUND, "Conversation not found."));
        }
        let mut messages = Vec::with_capacity(records.len());
        for record in &records {
            messages.push(load_detail(&lease, &record.id, false)?);
        }
        let subject = messages
            .last()
            .and_then(|item| item.get("subject"))
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        Ok(json!({"key": key, "subject": subject, "messages": messages}))
    })
    .await?;
    Ok(Json(payload))
}

async fn attachment_content(
    State(state): State<AppState>,
    Path((id, aid)): Path<(String, String)>,
    Query(params): Query<ViewQuery>,
) -> Result<Response, ApiError> {
    attachment_response(&state, &params, id, aid, false).await
}

async fn attachment_raw(
    State(state): State<AppState>,
    Path((id, aid)): Path<(String, String)>,
    Query(params): Query<ViewQuery>,
) -> Result<Response, ApiError> {
    attachment_response(&state, &params, id, aid, true).await
}

async fn attachment_response(
    state: &AppState,
    params: &ViewQuery,
    id: String,
    aid: String,
    force_download: bool,
) -> Result<Response, ApiError> {
    let Some(lease) = acquire_optional(state, params.archive_id.as_deref()).await? else {
        return Err(plain_error(StatusCode::NOT_FOUND, "Attachment not found."));
    };
    blocking(move || {
        let record = lease
            .record(&id)
            .ok_or_else(|| plain_error(StatusCode::NOT_FOUND, "Attachment not found."))?;
        let summary = record
            .attachments
            .iter()
            .find(|item| item.id == aid)
            .ok_or_else(|| plain_error(StatusCode::NOT_FOUND, "Attachment not found."))?;
        let node = record.node;
        let index = aid
            .trim_start_matches('a')
            .parse::<usize>()
            .map_err(|_| plain_error(StatusCode::NOT_FOUND, "Attachment not found."))?;
        let data = lease
            .bytes(node, index)
            .map_err(|_| plain_error(StatusCode::NOT_FOUND, "Attachment not found."))?;
        let mime = if force_download {
            "application/octet-stream".to_string()
        } else {
            media_type(&summary.mime_type)
        };
        let disposition = if force_download || !is_inline_preview(&mime) {
            "attachment"
        } else {
            "inline"
        };
        let cache = if force_download {
            None
        } else {
            Some("private, max-age=600")
        };
        Ok(download(
            mime,
            content_disposition(disposition, &summary.name),
            data,
            cache,
        ))
    })
    .await
}

async fn attachment_preview(
    State(state): State<AppState>,
    Path((id, aid)): Path<(String, String)>,
    Query(params): Query<ViewQuery>,
) -> Result<Json<Value>, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Err(plain_error(StatusCode::NOT_FOUND, "Attachment not found."));
    };
    let payload = blocking(move || {
        let record = lease
            .record(&id)
            .ok_or_else(|| plain_error(StatusCode::NOT_FOUND, "Attachment not found."))?;
        let summary = record
            .attachments
            .iter()
            .find(|item| item.id == aid)
            .ok_or_else(|| plain_error(StatusCode::NOT_FOUND, "Attachment not found."))?;
        if summary.size > MAX_PREVIEW_BYTES as i64 {
            return Err(plain_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "This attachment is too large to preview.",
            ));
        }
        let node = record.node;
        let index = aid
            .trim_start_matches('a')
            .parse::<usize>()
            .map_err(|_| plain_error(StatusCode::NOT_FOUND, "Attachment not found."))?;
        let data = lease
            .bytes(node, index)
            .map_err(|_| plain_error(StatusCode::NOT_FOUND, "Attachment not found."))?;
        if data.len() > MAX_PREVIEW_BYTES {
            return Err(plain_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "This attachment is too large to preview.",
            ));
        }
        let text = preview::extract_text(&summary.name, &summary.mime_type, &data).ok_or_else(
            || {
                plain_error(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "This file type cannot be previewed as text.",
                )
            },
        )?;
        let truncated = text.chars().count() >= preview::MAX_CHARS;
        Ok(json!({"name": summary.name, "text": text, "truncated": truncated}))
    })
    .await?;
    Ok(Json(payload))
}

async fn attachments_zip(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<ViewQuery>,
) -> Result<Response, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Err(plain_error(StatusCode::NOT_FOUND, "Message not found."));
    };
    blocking(move || {
        let record = lease
            .record(&id)
            .ok_or_else(|| plain_error(StatusCode::NOT_FOUND, "Message not found."))?;
        let node = record.node;
        let mut cursor = std::io::Cursor::new(Vec::new());
        let mut used = HashSet::new();
        {
            let mut bundle = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for item in &record.attachments {
                let Ok(index) = item.id.trim_start_matches('a').parse::<usize>() else {
                    continue;
                };
                let Ok(data) = lease.bytes(node, index) else {
                    continue;
                };
                let base_name = safe_filename(&item.name, "attachment");
                let mut unique = base_name.clone();
                let mut counter = 2;
                while used.contains(&pst_core::casefold(&unique)) {
                    unique = format!("{counter}-{base_name}");
                    counter += 1;
                }
                used.insert(pst_core::casefold(&unique));
                bundle
                    .start_file(unique, options)
                    .map_err(|err| plain_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
                std::io::Write::write_all(&mut bundle, &data)
                    .map_err(|err| plain_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
            }
            bundle
                .finish()
                .map_err(|err| plain_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        }
        if used.is_empty() {
            return Err(plain_error(
                StatusCode::NOT_FOUND,
                "This item has no attachments.",
            ));
        }
        let filename = format!("{}.zip", safe_filename(&record.subject, "attachments"));
        Ok(download(
            "application/zip".into(),
            content_disposition("attachment", &filename),
            cursor.into_inner(),
            Some("no-store"),
        ))
    })
    .await
}

async fn message_eml(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<ViewQuery>,
) -> Result<Response, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Err(plain_error(StatusCode::NOT_FOUND, "Message not found."));
    };
    blocking(move || {
        let (record, detail) = export_message(&lease, &id)?;
        let eml = render_eml(&lease, &record, &detail)?;
        let filename = format!("{}.eml", safe_filename(&record.subject, "message"));
        Ok(download(
            "message/rfc822".into(),
            content_disposition("attachment", &filename),
            eml,
            Some("no-store"),
        ))
    })
    .await
}

async fn message_pdf(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<ViewQuery>,
) -> Result<Response, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Err(plain_error(
            StatusCode::NOT_FOUND,
            "No readable items match this PDF export.",
        ));
    };
    blocking(move || {
        let record = lease.record(&id);
        let title = record
            .as_ref()
            .map(|r| r.subject.clone())
            .unwrap_or_else(|| "Message".to_string());
        let records: Vec<MessageRecord> = record.into_iter().collect();
        pdf_response(&lease, &records, &title)
    })
    .await
}

async fn thread_pdf(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(params): Query<ViewQuery>,
) -> Result<Response, ApiError> {
    let Some(lease) = acquire_optional(&state, params.archive_id.as_deref()).await? else {
        return Err(plain_error(
            StatusCode::NOT_FOUND,
            "No readable items match this PDF export.",
        ));
    };
    blocking(move || {
        let mut records = lease.thread_records(&key);
        if records.is_empty() {
            if let Some(id) = key.strip_prefix("solo:") {
                if let Some(record) = lease.record(id) {
                    records.push(record);
                }
            }
        }
        let title = records
            .first()
            .map(|record| record.subject.clone())
            .unwrap_or_else(|| "Conversation".to_string());
        pdf_response(&lease, &records, &title)
    })
    .await
}

fn build_pdf_item(record: &MessageRecord, detail: &Value, status: &Value) -> pdf::PdfItem {
    let mut item = pdf::pdf_item_from_record(record);
    item.body_text = detail
        .get("body_text")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    item.quoted_text = detail
        .get("quoted_text")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    item.unavailable = detail
        .get("unavailable")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    item.body_oversized = detail
        .get("body_oversized")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    item.attachments = detail
        .get("attachments")
        .and_then(|value| value.as_array())
        .map(|arr| {
            arr.iter()
                .map(|att| pdf::PdfAttachment {
                    name: att
                        .get("name")
                        .and_then(|value| value.as_str())
                        .unwrap_or("")
                        .to_string(),
                    size: att.get("size").and_then(|value| value.as_i64()).unwrap_or(0),
                    inline: att
                        .get("inline")
                        .and_then(|value| value.as_bool())
                        .unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    let has_warnings = status
        .get("warnings")
        .and_then(|value| value.as_u64())
        .unwrap_or(0)
        > 0;
    let has_error = status
        .get("error")
        .and_then(|value| value.as_str())
        .is_some_and(|s| !s.is_empty());
    if has_warnings || has_error {
        item.source_notice =
            "This archive was only partially readable. Skipped or unindexed items are not included."
                .to_string();
    }
    item
}

fn pdf_response(
    archive: &ArchiveState,
    records: &[MessageRecord],
    title: &str,
) -> Result<Response, ApiError> {
    let state = archive.status();
    if state.get("indexing").and_then(|value| value.as_bool()) == Some(true) {
        return Err(plain_error(
            StatusCode::CONFLICT,
            "Wait for archive indexing to finish before exporting a PDF.",
        ));
    }
    if records.is_empty() {
        return Err(plain_error(
            StatusCode::NOT_FOUND,
            "No readable items match this PDF export.",
        ));
    }
    if records.len() > pdf::MAX_ITEMS {
        return Err(plain_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "PDF export is limited to {} items. Narrow the folder, search or date range.",
                pdf::MAX_ITEMS
            ),
        ));
    }
    let mut items = Vec::with_capacity(records.len());
    for record in records {
        let detail = match load_detail(archive, &record.id, true) {
            Ok(detail) => detail,
            Err(err) if err.status == StatusCode::NOT_FOUND => {
                return Err(plain_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "An item became unreadable. Refresh the archive and try again.",
                ));
            }
            Err(err) => return Err(err),
        };
        items.push(build_pdf_item(record, &detail, &state));
    }
    let archive_name = archive
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Archive");
    let bytes = pdf::write_pdf_items(&items, title, archive_name).map_err(|err| match err {
        pdf::PdfError::Limit(msg) => plain_error(StatusCode::PAYLOAD_TOO_LARGE, msg),
        pdf::PdfError::Empty(msg) => plain_error(StatusCode::NOT_FOUND, msg),
        pdf::PdfError::Render(msg) => plain_error(StatusCode::INTERNAL_SERVER_ERROR, msg),
    })?;
    let filename = format!("{}.pdf", safe_filename(title, "mail-export"));
    Ok(download(
        "application/pdf".into(),
        content_disposition("attachment", &filename),
        bytes,
        Some("no-store"),
    ))
}

async fn export_view(
    State(state): State<AppState>,
    Query(params): Query<ViewQuery>,
) -> Result<Response, ApiError> {
    let lease = acquire_optional(&state, params.archive_id.as_deref()).await?;
    let mut selected_format = params
        .format
        .clone()
        .unwrap_or_else(|| "csv".into())
        .trim()
        .to_lowercase();
    selected_format = match selected_format.as_str() {
        "ical" => "ics".into(),
        "vcard" => "vcf".into(),
        other => other.to_string(),
    };
    if !matches!(
        selected_format.as_str(),
        "csv" | "eml-zip" | "eml" | "zip" | "mbox" | "mbx" | "ics" | "vcf" | "pdf"
    ) {
        return Err(plain_error(StatusCode::BAD_REQUEST, "Unknown export format."));
    }
    let mut query = list_query(&params, 5000)?;
    query.offset = 0;
    let Some(lease) = lease else {
        return Err(plain_error(
            StatusCode::NOT_FOUND,
            if selected_format == "pdf" {
                "No readable items match this PDF export."
            } else {
                "Nothing matches this export."
            },
        ));
    };
    let folder_id = params.folder_id;
    blocking(move || {
        if selected_format == "ics" && query.kinds.is_none() {
            query.kinds = Some(HashSet::from(["appointment".into(), "meeting".into()]));
        } else if selected_format == "vcf" {
            query.kinds = Some(HashSet::from(["contact".into()]));
        } else if query.kinds.is_none() {
            query.kinds = Some(HashSet::from(["mail".into(), "meeting".into()]));
        }
        let records = lease.export_records(folder_id.as_deref(), &query);
        let mut basename = export_basename(&lease, folder_id.as_deref(), &query.query);
        if selected_format == "pdf" {
            if records.len() > query.limit {
                return Err(plain_error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "The matching view exceeds the export limit. Narrow the folder, search or date range.",
                ));
            }
            return pdf_response(&lease, &records, &basename);
        }
        let records: Vec<MessageRecord> = records.into_iter().take(query.limit).collect();
        if records.is_empty() {
            return Err(plain_error(
                StatusCode::NOT_FOUND,
                "Nothing matches this export.",
            ));
        }
        match selected_format.as_str() {
            "ics" => {
                if matches!(basename.as_str(), "all-mail" | "search-export") {
                    basename = "calendar-export".into();
                }
                let body = export::build_ics(&records);
                Ok(download(
                    "text/calendar; charset=utf-8".into(),
                    content_disposition("attachment", &format!("{basename}.ics")),
                    body.into_bytes(),
                    Some("no-store"),
                ))
            }
            "vcf" => {
                if matches!(basename.as_str(), "all-mail" | "search-export") {
                    basename = "contacts-export".into();
                }
                let body = export::build_vcf(&records);
                Ok(download(
                    "text/vcard; charset=utf-8".into(),
                    content_disposition("attachment", &format!("{basename}.vcf")),
                    body.into_bytes(),
                    Some("no-store"),
                ))
            }
            "csv" => Ok(download(
                "text/csv; charset=utf-8".into(),
                content_disposition("attachment", &format!("{basename}.csv")),
                export::build_csv(&records),
                Some("no-store"),
            )),
            "mbox" | "mbx" => {
                let rendered = pre_render_emls(&lease, &records)?;
                let body = export::write_mbox(&records, |record| {
                    rendered.get(&record.id).cloned().unwrap_or_default()
                });
                Ok(download(
                    "application/mbox".into(),
                    content_disposition("attachment", &format!("{basename}.mbox")),
                    body,
                    Some("no-store"),
                ))
            }
            _ => {
                let rendered = pre_render_emls(&lease, &records)?;
                let body = export::write_eml_zip(&records, |record| {
                    rendered.get(&record.id).cloned().unwrap_or_default()
                });
                Ok(download(
                    "application/zip".into(),
                    content_disposition("attachment", &format!("{basename}.zip")),
                    body,
                    Some("no-store"),
                ))
            }
        }
    })
    .await
}

fn pre_render_emls(
    archive: &ArchiveState,
    records: &[MessageRecord],
) -> Result<HashMap<String, Vec<u8>>, ApiError> {
    let mut rendered = HashMap::with_capacity(records.len());
    for record in records {
        let detail = match load_detail(archive, &record.id, true) {
            Ok(detail) => detail,
            Err(err) if err.status == StatusCode::NOT_FOUND => {
                return Err(plain_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "This item's source content is unavailable; export was stopped to avoid an incomplete mail file.",
                ));
            }
            Err(err) => return Err(err),
        };
        let eml = render_eml(archive, record, &detail)?;
        rendered.insert(record.id.clone(), eml);
    }
    Ok(rendered)
}

async fn list_archives(State(state): State<AppState>) -> Json<Value> {
    Json(state.manager.lock().await.snapshot())
}

async fn activate_archive(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let manager = Arc::clone(&state.manager).lock_owned().await;
    let status = blocking(move || {
        let mut manager = manager;
        manager.activate(&id).map_err(api_error)
    })
    .await?;
    Ok(Json(status))
}

async fn delete_archive(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let closed = {
        let mut manager = state.manager.lock().await;
        manager.close_active_or(Some(&id)).map_err(api_error)?
    };
    if let Some(archive) = closed {
        let _ = tokio::task::spawn_blocking(move || drop(archive)).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn close_pst(
    State(state): State<AppState>,
    Query(params): Query<ViewQuery>,
) -> Result<StatusCode, ApiError> {
    let closed = {
        let mut manager = state.manager.lock().await;
        manager
            .close_active_or(params.archive_id.as_deref())
            .map_err(api_error)?
    };
    if let Some(archive) = closed {
        let _ = tokio::task::spawn_blocking(move || drop(archive)).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn pick_file() -> Result<Json<Value>, ApiError> {
    let result = tokio::task::spawn_blocking(pick_file_native)
        .await
        .map_err(|err| plain_error(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    match result {
        Ok(path) => Ok(Json(json!({"path": path}))),
        Err(PickError::Unavailable) => Err(plain_error(
            StatusCode::NOT_IMPLEMENTED,
            "No native picker is available here. Type the file path instead.",
        )),
        Err(PickError::Failed(err)) => Err(plain_error(
            StatusCode::NOT_IMPLEMENTED,
            format!("The file picker could not open. Type the file path instead. ({err})"),
        )),
    }
}

async fn spa_fallback(uri: Uri) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return (StatusCode::NOT_FOUND, Json(json!({"detail": "Not found"}))).into_response();
    }
    let rel = path.trim_start_matches('/').to_string();
    let root = static_dir();
    let resolved = tokio::task::spawn_blocking(move || resolve_static_file(&root, &rel))
        .await
        .ok()
        .flatten();
    match resolved {
        Some((mime, bytes)) => {
            ([(header::CONTENT_TYPE, mime)], bytes).into_response()
        }
        None => (StatusCode::NOT_FOUND, Json(json!({"detail": "Not found"}))).into_response(),
    }
}

fn resolve_static_file(root: &std::path::Path, rel: &str) -> Option<(&'static str, Vec<u8>)> {
    let canon_root = root.canonicalize().ok()?;
    if !canon_root.is_dir() {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(rel).decode_utf8().ok()?;
    if !decoded.is_empty() && !decoded.contains('\0') {
        let candidate = canon_root.join(decoded.as_ref());
        if let Ok(canon) = candidate.canonicalize() {
            if canon.starts_with(&canon_root) && canon != canon_root && canon.is_file() {
                if let Ok(bytes) = std::fs::read(&canon) {
                    return Some((guess_mime(&canon), bytes));
                }
            }
        }
    }
    let index = canon_root.join("index.html");
    let bytes = std::fs::read(&index).ok()?;
    Some(("text/html; charset=utf-8", bytes))
}

fn guess_mime(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("json" | "map") => "application/json; charset=utf-8",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("txt") => "text/plain; charset=utf-8",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn closed_status() -> Value {
    json!({
        "open": false,
        "archive_id": null,
        "password_protected": false,
        "encryption": "none",
        "path": null,
        "name": null,
        "indexing": false,
        "indexed": 0,
        "total": 0,
        "progress": 1,
        "warnings": 0,
        "warning_samples": [],
        "error": null,
        "cached": false,
        "counts": {"mail": 0, "meeting": 0, "appointment": 0, "contact": 0, "task": 0, "note": 0, "other": 0, "all": 0, "unread": 0, "threads": 0}
    })
}

fn load_detail(archive: &ArchiveState, id: &str, for_export: bool) -> Result<Value, ApiError> {
    let record = archive
        .record(id)
        .ok_or_else(|| plain_error(StatusCode::NOT_FOUND, "Message not found."))?;
    let node = record.node;
    match archive.body(node) {
        Ok(body) => Ok(detail_json(&record, &body, archive.id.as_deref(), for_export)),
        Err(_) => Ok(unavailable(&record)),
    }
}

fn unavailable(record: &MessageRecord) -> Value {
    let mut value = record.summary();
    value["body_kind"] = json!("empty");
    value["body_html"] = json!("");
    value["quoted_html"] = json!("");
    value["body_text"] = json!("");
    value["quoted_text"] = json!("");
    value["headers"] = json!("");
    value["attachments"] = json!([]);
    value["body_oversized"] = json!(false);
    value["unavailable"] = json!(true);
    value
}

fn detail_json(
    record: &MessageRecord,
    body: &reader::RawBody,
    archive_id: Option<&str>,
    for_export: bool,
) -> Value {
    let mut value = record.summary();
    let attachments: Vec<Value> = record
        .attachments
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "name": item.name,
                "size": item.size,
                "mime_type": item.mime_type,
                "inline": item.inline
            })
        })
        .collect();
    value["attachments"] = json!(attachments);
    if for_export {
        let text = if body.html.is_empty() {
            body.text.clone()
        } else {
            pst_core::render::to_plain_text(&body.html)
        };
        value["body_kind"] = json!(body.kind);
        value["body_html"] = json!(body.html);
        value["body_text"] = json!(text);
        value["quoted_html"] = json!("");
        value["quoted_text"] = json!("");
        value["headers"] = json!(body.headers);
        value["body_oversized"] = json!(false);
        return value;
    }
    let mut kind = body.kind.clone();
    let mut html = body.html.clone();
    let mut text = body.text.clone();
    let mut quoted_html = String::new();
    let mut quoted_text = String::new();
    let oversized = !html.is_empty() && html.len() > MAX_HTML_CHARS;
    if oversized {
        text = pst_core::render::to_plain_text(&html);
        html.clear();
        kind = "text".into();
    } else if !html.is_empty() {
        let mut content_ids = HashMap::new();
        for item in &record.attachments {
            if !item.content_id.is_empty() {
                content_ids.insert(item.content_id.clone(), item.id.clone());
            }
            content_ids
                .entry(item.name.clone())
                .or_insert_with(|| item.id.clone());
        }
        let base = format!("/api/messages/{}/attachments", record.id);
        let (main, quoted) = pst_core::render::split_quoted_html(&html);
        html = if main.is_empty() {
            String::new()
        } else {
            pst_core::render::sanitize_html(&main, &content_ids, &base, archive_id)
        };
        if !quoted.is_empty() {
            quoted_html = pst_core::render::sanitize_html(&quoted, &content_ids, &base, archive_id);
        }
        text = pst_core::render::to_plain_text(&main);
        quoted_text = pst_core::render::to_plain_text(&quoted);
    } else if !text.is_empty() {
        let (main, quoted) = pst_core::render::split_quoted_text(&text);
        text = main;
        quoted_text = quoted;
    }
    let previewable: Vec<&str> = record
        .attachments
        .iter()
        .filter(|item| {
            ["image/", "text/", "application/pdf", "application/json"]
                .iter()
                .any(|prefix| item.mime_type.starts_with(prefix))
        })
        .map(|item| item.id.as_str())
        .collect();
    value["body_kind"] = json!(kind);
    value["body_html"] = json!(html);
    value["quoted_html"] = json!(quoted_html);
    value["body_text"] = json!(text);
    value["quoted_text"] = json!(quoted_text);
    value["headers"] = json!(body.headers);
    value["body_oversized"] = json!(oversized);
    value["previewable"] = json!(previewable);
    value
}

fn export_message(archive: &ArchiveState, id: &str) -> Result<(MessageRecord, Value), ApiError> {
    let record = archive
        .record(id)
        .ok_or_else(|| plain_error(StatusCode::NOT_FOUND, "Message not found."))?;
    let detail = load_detail(archive, id, true)?;
    Ok((record, detail))
}

fn render_eml(
    archive: &ArchiveState,
    record: &MessageRecord,
    detail: &Value,
) -> Result<Vec<u8>, ApiError> {
    if detail.get("unavailable").and_then(|value| value.as_bool()) == Some(true) {
        return Err(plain_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "This item's source content is unavailable; export was stopped to avoid an incomplete mail file.",
        ));
    }
    let node = record.node;
    let mut parts = Vec::with_capacity(record.attachments.len());
    for item in &record.attachments {
        let index = item.id.trim_start_matches('a').parse::<usize>().map_err(|_| {
            plain_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "An attachment could not be read; export was stopped to avoid dropping it silently.",
            )
        })?;
        let data = archive.bytes(node, index).map_err(|_| {
            plain_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "An attachment could not be read; export was stopped to avoid dropping it silently.",
            )
        })?;
        parts.push(EmlPart {
            name: item.name.clone(),
            mime: item.mime_type.clone(),
            data,
            content_id: item.content_id.clone(),
        });
    }
    let body_text = detail
        .get("body_text")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let quoted_text = detail
        .get("quoted_text")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let body_html = detail
        .get("body_html")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let quoted_html = detail
        .get("quoted_html")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let text = [body_text, quoted_text]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let html = [body_html, quoted_html]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Ok(export::build_eml(record, &text, &html, &parts))
}

fn export_basename(archive: &ArchiveState, folder_id: Option<&str>, query: &str) -> String {
    if let Some(folder_id) = folder_id.filter(|value| !value.is_empty()) {
        let tree = archive.folder_tree();
        if let Some(name) = find_folder_name(&tree, folder_id) {
            return safe_filename(&name, "mail-export");
        }
    }
    if !query.is_empty() {
        return "search-export".into();
    }
    "all-mail".into()
}

fn find_folder_name(nodes: &[Value], id: &str) -> Option<String> {
    for node in nodes {
        if node.get("id").and_then(|value| value.as_str()) == Some(id) {
            return node
                .get("name")
                .and_then(|value| value.as_str())
                .map(str::to_string);
        }
        if let Some(children) = node.get("children").and_then(|value| value.as_array()) {
            if let Some(name) = find_folder_name(children, id) {
                return Some(name);
            }
        }
    }
    None
}

fn is_inline_preview(mime: &str) -> bool {
    let base = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    base != "image/svg+xml"
        && (base.starts_with("image/")
            || base == "text/plain"
            || base == "application/pdf"
            || base == "application/json"
            || base == "text/csv")
}

fn download(
    content_type: String,
    disposition: String,
    body: Vec<u8>,
    cache: Option<&str>,
) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        content_type
            .parse()
            .unwrap_or(header::HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        disposition
            .parse()
            .unwrap_or(header::HeaderValue::from_static("attachment")),
    );
    if let Some(cache) = cache {
        headers.insert(
            header::CACHE_CONTROL,
            cache
                .parse()
                .unwrap_or(header::HeaderValue::from_static("no-store")),
        );
    }
    (headers, body).into_response()
}

#[derive(Debug, PartialEq, Eq)]
enum PickError {
    Unavailable,
    Failed(String),
}

#[cfg(any(target_os = "macos", test))]
fn parse_osascript_output(
    success: bool,
    code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<String, PickError> {
    if success {
        return Ok(String::from_utf8_lossy(stdout).trim().to_string());
    }
    let err = String::from_utf8_lossy(stderr).trim().to_string();
    if err.contains("-128") || err.to_ascii_lowercase().contains("user canceled") {
        return Ok(String::new());
    }
    let msg = if err.is_empty() {
        format!("osascript exited with status {}", code.unwrap_or(1))
    } else {
        err
    };
    Err(PickError::Failed(msg))
}

#[cfg(any(target_os = "linux", test))]
fn parse_dialog_output(
    success: bool,
    code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<String, PickError> {
    if success {
        return Ok(String::from_utf8_lossy(stdout).trim().to_string());
    }
    let err = String::from_utf8_lossy(stderr).trim().to_string();
    if code == Some(1) && err.is_empty() {
        return Ok(String::new());
    }
    let msg = if err.is_empty() {
        format!("File dialog exited with status {}", code.unwrap_or(1))
    } else {
        err
    };
    Err(PickError::Failed(msg))
}

fn pick_file_native() -> Result<String, PickError> {
    #[cfg(target_os = "macos")]
    {
        let script = r#"POSIX path of (choose file with prompt "Open an Outlook .pst or .ost file")"#;
        match std::process::Command::new("osascript")
            .args(["-e", "activate", "-e", script])
            .output()
        {
            Ok(out) => parse_osascript_output(
                out.status.success(),
                out.status.code(),
                &out.stdout,
                &out.stderr,
            ),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(PickError::Unavailable),
            Err(err) => Err(PickError::Failed(err.to_string())),
        }
    }
    #[cfg(target_os = "windows")]
    {
        let script = "Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.OpenFileDialog; $d.Filter='Outlook data file|*.pst;*.ost|All files|*.*'; $d.Title='Open Outlook data file'; if($d.ShowDialog() -eq 'OK'){$d.FileName}";
        match std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", script])
            .output()
        {
            Ok(out) if out.status.success() => {
                Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let msg = if err.is_empty() {
                    format!(
                        "PowerShell exited with status {}",
                        out.status.code().unwrap_or(1)
                    )
                } else {
                    err
                };
                Err(PickError::Failed(msg))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(PickError::Unavailable),
            Err(err) => Err(PickError::Failed(err.to_string())),
        }
    }
    #[cfg(target_os = "linux")]
    {
        match std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--title=Open Outlook data file",
                "--file-filter=Outlook data file | *.pst *.ost",
            ])
            .output()
        {
            Ok(out) => {
                return parse_dialog_output(
                    out.status.success(),
                    out.status.code(),
                    &out.stdout,
                    &out.stderr,
                );
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(PickError::Failed(err.to_string())),
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        match std::process::Command::new("kdialog")
            .args([
                "--getopenfilename",
                &home,
                "*.pst *.ost|Outlook data file",
            ])
            .output()
        {
            Ok(out) => parse_dialog_output(
                out.status.success(),
                out.status.code(),
                &out.stdout,
                &out.stderr,
            ),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(PickError::Unavailable),
            Err(err) => Err(PickError::Failed(err.to_string())),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err(PickError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tower::ServiceExt;

    fn unique_temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pst-server-lib-test-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_app(data_dir: &std::path::Path) -> Router {
        paths::set_data_dir_override(Some(data_dir.to_path_buf()));
        router(AppState {
            manager: Arc::new(Mutex::new(ArchiveManager::new())),
        })
    }

    fn sample_pst() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../samples/workplace-full.pst")
    }

    async fn send_req(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<&str>,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        let mut builder = Request::builder().method(method).uri(uri);
        if body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        let response = app
            .clone()
            .oneshot(builder.body(Body::from(body.unwrap_or("").to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, headers, bytes)
    }

    async fn wait_indexed(app: &Router, id: &str) {
        for _ in 0..400 {
            let (status, _, bytes) =
                send_req(app, "GET", &format!("/api/status?archive_id={id}"), None).await;
            assert_eq!(status, StatusCode::OK);
            let payload: Value = serde_json::from_slice(&bytes).unwrap();
            if payload["indexing"] == false {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("indexing timed out");
    }

    #[tokio::test]
    async fn empty_archive_id_and_no_archive_match_python_parity() {
        let _guard = paths::test_override_lock().lock().await;
        let dir = unique_temp_dir("empty-and-none");
        let app = test_app(&dir);

        // Empty archive_id == Some("") returns 404 archive_closed on ALL routes.
        for (method, path) in [
            ("GET", "/api/status?archive_id="),
            ("GET", "/api/overview?archive_id="),
            ("GET", "/api/folders?archive_id="),
            ("GET", "/api/messages?archive_id="),
            ("GET", "/api/threads?archive_id="),
            ("GET", "/api/search?archive_id="),
            ("POST", "/api/close?archive_id="),
            ("GET", "/api/messages/m1?archive_id="),
            ("GET", "/api/threads/t1?archive_id="),
            ("GET", "/api/messages/m1/attachments/a0/content?archive_id="),
            ("GET", "/api/messages/m1/attachments/a0/raw?archive_id="),
            ("GET", "/api/messages/m1/attachments/a0/preview?archive_id="),
            ("GET", "/api/messages/m1/attachments.zip?archive_id="),
            ("GET", "/api/messages/m1/eml?archive_id="),
            ("GET", "/api/messages/m1/pdf?archive_id="),
            ("GET", "/api/threads/t1/pdf?archive_id="),
            ("GET", "/api/export?archive_id="),
            ("GET", "/api/export?archive_id=&format=bad"),
        ] {
            let (status, _, bytes) = send_req(&app, method, path, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
            let v: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(v["detail"]["code"], "archive_closed", "{method} {path}");
        }

        // No archive open (archive_id == None): list/status/overview/folders/search return 200.
        let (st, _, bytes) = send_req(&app, "GET", "/api/overview", None).await;
        assert_eq!(st, StatusCode::OK);
        let ov: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(ov["status"]["open"], false);
        assert_eq!(ov["folders"], json!([]));
        assert!(ov.get("startup_error").is_none());

        for path in [
            "/api/status",
            "/api/folders",
            "/api/messages",
            "/api/threads",
            "/api/search",
        ] {
            let (st, _, _) = send_req(&app, "GET", path, None).await;
            assert_eq!(st, StatusCode::OK, "{path}");
        }

        let (st, _, _) = send_req(&app, "POST", "/api/close", None).await;
        assert_eq!(st, StatusCode::NO_CONTENT);

        // /export?format=bad checks format FIRST -> 400.
        let (st, _, bytes) = send_req(&app, "GET", "/api/export?format=bad", None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let err: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(err["detail"], "Unknown export format.");

        for path in [
            "/api/messages/m1",
            "/api/threads/t1",
            "/api/messages/m1/attachments/a0/content",
            "/api/messages/m1/attachments/a0/raw",
            "/api/messages/m1/attachments/a0/preview",
            "/api/messages/m1/attachments.zip",
            "/api/messages/m1/eml",
            "/api/messages/m1/pdf",
            "/api/threads/t1/pdf",
            "/api/export?format=csv",
            "/api/export?format=pdf",
        ] {
            let (st, _, _) = send_req(&app, "GET", path, None).await;
            assert_eq!(st, StatusCode::NOT_FOUND, "{path}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn open_validates_all_json_and_path_errors_as_json() {
        let _guard = paths::test_override_lock().lock().await;
        let dir = unique_temp_dir("open-validation");
        let app = test_app(&dir);

        // Malformed JSON
        let (st, headers, bytes) = send_req(&app, "POST", "/api/open", Some("{")).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("application/json"));
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(v["detail"].is_array());

        // Missing path
        let (st, _, bytes) = send_req(&app, "POST", "/api/open", Some("{}")).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["detail"][0]["type"], "missing");
        assert_eq!(v["detail"][0]["loc"], json!(["body", "path"]));

        // Non-string path
        let (st, _, bytes) = send_req(&app, "POST", "/api/open", Some(r#"{"path": 12}"#)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["detail"][0]["type"], "string_type");
        assert_eq!(v["detail"][0]["loc"], json!(["body", "path"]));

        // Empty string
        let (st, _, bytes) = send_req(&app, "POST", "/api/open", Some(r#"{"path": ""}"#)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["detail"][0]["type"], "string_too_short");
        assert_eq!(
            v["detail"][0]["msg"],
            "String should have at least 1 character"
        );
        assert_eq!(v["detail"][0]["input"], "");

        // Too long (> 32768 chars)
        let long_path = "a".repeat(32769);
        let long_body = json!({"path": long_path}).to_string();
        let (st, _, bytes) = send_req(&app, "POST", "/api/open", Some(&long_body)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["detail"][0]["type"], "string_too_long");

        // Whitespace-only
        let (st, _, bytes) = send_req(&app, "POST", "/api/open", Some(r#"{"path": "   "}"#)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["detail"], "Enter the path to a .pst or .ost file.");

        // Quoted and trimmed path works
        let quoted_body = json!({"path": format!("  \"{}\"  ", sample_pst().display())}).to_string();
        let (st, _, bytes) = send_req(&app, "POST", "/api/open", Some(&quoted_body)).await;
        assert_eq!(st, StatusCode::OK);
        let opened: Value = serde_json::from_slice(&bytes).unwrap();
        let id = opened["archive_id"].as_str().unwrap().to_string();
        wait_indexed(&app, &id).await;

        let (st, _, _) = send_req(&app, "POST", &format!("/api/close?archive_id={id}"), None).await;
        assert_eq!(st, StatusCode::NO_CONTENT);
        let (st, _, _) = send_req(&app, "POST", &format!("/api/close?archive_id={id}"), None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pdf_export_routes_search_and_raw_headers_work() {
        let _guard = paths::test_override_lock().lock().await;
        let dir = unique_temp_dir("pdf-and-export");
        let app = test_app(&dir);
        let open_body = json!({"path": sample_pst()}).to_string();
        let (st, _, bytes) = send_req(&app, "POST", "/api/open", Some(&open_body)).await;
        assert_eq!(st, StatusCode::OK);
        let opened: Value = serde_json::from_slice(&bytes).unwrap();
        let id = opened["archive_id"].as_str().unwrap().to_string();
        wait_indexed(&app, &id).await;

        // /api/search ignores sort=invalid and uses q over query, plus bool parsing variants.
        let (st, _, bytes) = send_req(
            &app,
            "GET",
            &format!("/api/search?archive_id={id}&q=Q4&query=zzzzzz&sort=invalid&has_attachments=t"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let search_res: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(search_res["query"], "Q4");
        assert!(search_res["total"].as_u64().unwrap() >= 1);

        let msgs_resp = send_req(
            &app,
            "GET",
            &format!("/api/messages?archive_id={id}&kind=mail&limit=100"),
            None,
        )
        .await;
        let msgs: Value = serde_json::from_slice(&msgs_resp.2).unwrap();
        let first_id = msgs["items"][0]["id"].as_str().unwrap();

        // Message PDF
        let (st, headers, bytes) = send_req(
            &app,
            "GET",
            &format!("/api/messages/{first_id}/pdf?archive_id={id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(bytes.starts_with(b"%PDF-"));
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
        assert!(headers
            .get(header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains(".pdf"));

        // Solo thread PDF fallback
        let (st, _, bytes) = send_req(
            &app,
            "GET",
            &format!("/api/threads/solo:{first_id}/pdf?archive_id={id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(bytes.starts_with(b"%PDF-"));

        // Export PDF respects limit and returns 413 when matching count > limit
        let (st, _, _) = send_req(
            &app,
            "GET",
            &format!("/api/export?archive_id={id}&format=pdf&limit=1"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);

        let (st, _, bytes) = send_req(
            &app,
            "GET",
            &format!("/api/export?archive_id={id}&format=pdf"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(bytes.starts_with(b"%PDF-"));

        // Attachment raw omits Cache-Control, content sets private, max-age=600
        let kit = msgs["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["subject"] == "Q4 Product Update & Launch Kit")
            .unwrap();
        let kit_id = kit["id"].as_str().unwrap();
        let (st, headers, _) = send_req(
            &app,
            "GET",
            &format!("/api/messages/{kit_id}/attachments/a1/raw?archive_id={id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(headers.get(header::CACHE_CONTROL).is_none());
        assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "application/octet-stream");

        let (st, headers, _) = send_req(
            &app,
            "GET",
            &format!("/api/messages/{kit_id}/attachments/a1/content?archive_id={id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            headers.get(header::CACHE_CONTROL).unwrap(),
            "private, max-age=600"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn docs_openapi_and_unknown_api_404_and_spa_fallback() {
        let _guard = paths::test_override_lock().lock().await;
        let dir = unique_temp_dir("spa-and-docs");
        let app = test_app(&dir);

        for path in ["/api", "/api/nonexistent-endpoint"] {
            let (st, headers, bytes) = send_req(&app, "GET", path, None).await;
            assert_eq!(st, StatusCode::NOT_FOUND, "{path}");
            assert!(headers
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("application/json"));
            let v: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(v["detail"], "Not found");
        }

        let (st, _, bytes) = send_req(&app, "GET", "/api/openapi.json", None).await;
        assert_eq!(st, StatusCode::OK);
        let spec: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(spec["info"]["title"], "PST Viewer");

        let (st, headers, bytes) = send_req(&app, "GET", "/api/docs", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/html"));
        assert!(String::from_utf8_lossy(&bytes).contains("/api/openapi.json"));

        // Traversal is blocked and falls back to index.html (or 404 if static doesn't exist)
        let (st, _, _) = send_req(&app, "GET", "/../../Cargo.toml", None).await;
        if static_dir().is_dir() {
            assert_eq!(st, StatusCode::OK);
        } else {
            assert_eq!(st, StatusCode::NOT_FOUND);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_bool_query_and_pick_output_match_python() {
        for truthy in ["1", "true", "TRUE", "t", "T", "yes", "Y", "on", "ON"] {
            assert_eq!(parse_bool_query(Some(truthy), "unread").unwrap(), Some(true));
        }
        for falsy in ["0", "false", "FALSE", "f", "F", "no", "N", "off", "OFF"] {
            assert_eq!(parse_bool_query(Some(falsy), "unread").unwrap(), Some(false));
        }
        assert!(parse_bool_query(Some("maybe"), "unread").is_err());

        assert_eq!(
            parse_osascript_output(true, Some(0), b"/tmp/mail.pst\n", b""),
            Ok("/tmp/mail.pst".to_string())
        );
        assert_eq!(
            parse_osascript_output(false, Some(1), b"", b"execution error: User canceled. (-128)"),
            Ok(String::new())
        );
        assert_eq!(
            parse_osascript_output(
                false,
                Some(1),
                b"",
                b"execution error: No user interaction allowed. (-1713)"
            ),
            Err(PickError::Failed(
                "execution error: No user interaction allowed. (-1713)".to_string()
            ))
        );
        assert_eq!(
            parse_dialog_output(false, Some(1), b"", b""),
            Ok(String::new())
        );
        assert_eq!(
            parse_dialog_output(false, Some(2), b"", b"display error"),
            Err(PickError::Failed("display error".to_string()))
        );
    }

    #[test]
    fn export_basename_eml_and_pdf_item_edge_cases() {
        let dir = unique_temp_dir("helpers");
        paths::with_test_data_dir(&dir, || {
            let mut manager = ArchiveManager::new();
            let opened = manager.open(&sample_pst()).unwrap();
            let id = opened["archive_id"].as_str().unwrap().to_string();
            loop {
                let lease = manager.acquire(Some(&id)).unwrap().unwrap();
                if lease.status()["indexing"] == false {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let lease = manager.acquire(Some(&id)).unwrap().unwrap();
            let tree = lease.folder_tree();
            let first_folder_id = tree[0]["id"].as_str().unwrap().to_string();
            let first_folder_name = tree[0]["name"].as_str().unwrap().to_string();

            // folder_id takes precedence over query!
            assert_eq!(
                export_basename(&lease, Some(&first_folder_id), "urgent"),
                safe_filename(&first_folder_name, "mail-export")
            );
            assert_eq!(export_basename(&lease, Some("missing-folder"), "urgent"), "search-export");
            assert_eq!(export_basename(&lease, None, ""), "all-mail");

            let mut record = MessageRecord::blank();
            record.id = "m1".into();
            record.subject = "Test".into();
            // Unavailable detail is rejected with 422 in render_eml.
            let err = render_eml(&lease, &record, &json!({"unavailable": true})).unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);

            // Missing attachment in render_eml is rejected with 422.
            record.attachments.push(pst_core::AttachmentSummary {
                id: "a999".into(),
                name: "missing.bin".into(),
                size: 10,
                mime_type: "application/octet-stream".into(),
                content_id: "cid-1".into(),
                inline: false,
            });
            let err = render_eml(&lease, &record, &json!({"body_text": "hi"})).unwrap_err();
            assert_eq!(err.status, StatusCode::UNPROCESSABLE_ENTITY);

            // build_pdf_item sets source_notice when warnings > 0 or error is present.
            let item = build_pdf_item(
                &record,
                &json!({
                    "body_text": "hello",
                    "quoted_text": "earlier",
                    "unavailable": false,
                    "body_oversized": true,
                    "attachments": [{"name": "a.txt", "size": 5, "inline": false}]
                }),
                &json!({"warnings": 1, "error": null}),
            );
            assert_eq!(item.body_text, "hello");
            assert_eq!(item.quoted_text, "earlier");
            assert!(item.body_oversized);
            assert!(!item.source_notice.is_empty());
            assert_eq!(item.attachments.len(), 1);

            drop(lease);
            drop(manager.close_all());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_with_listener_binds_and_serves_health() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            run_with_listener(listener).await;
        });

        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        stream
            .write_all(b"GET /api/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert!(response.contains(r#"{"status":"ok"}"#));
        handle.abort();
    }
}
