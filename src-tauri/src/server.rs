use crate::engine::DownloadManager;
use crate::models::AddDownloadRequest;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use tower_http::cors::{Any, CorsLayer};

#[derive(Clone)]
struct ServerState {
    manager: DownloadManager,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExtensionDownloadPayload {
    url: String,
    filename: Option<String>,
    cookies: Option<String>,
    referer: Option<String>,
    user_agent: Option<String>,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    ok: bool,
    app: &'static str,
    version: &'static str,
}

pub async fn start_bridge_server(manager: DownloadManager, port: u16) -> anyhow::Result<()> {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let state = ServerState { manager };
    let app = Router::new()
        .route("/health", get(health))
        .route("/api/downloads", post(add_from_extension))
        .layer(cors)
        .with_state(state);

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        ok: true,
        app: "Snabb",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn add_from_extension(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(payload): Json<ExtensionDownloadPayload>,
) -> impl IntoResponse {
    let expected = match state.manager.get_settings() {
        Ok(s) => s.bridge_token,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
            );
        }
    };

    let provided = headers
        .get("x-boltget-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    if !expected.is_empty() && provided != expected {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "Invalid bridge token" })),
        );
    }

    let req = AddDownloadRequest {
        url: payload.url,
        filename: payload.filename,
        save_dir: None,
        max_connections: None,
        cookies: payload.cookies,
        referer: payload.referer,
        user_agent: payload.user_agent,
        start_immediately: Some(true),
    };

    match state.manager.add_download(req).await {
        Ok(item) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ok": true, "id": item.id, "filename": item.filename })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}
