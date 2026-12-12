use axum::response::Json;
use chrono::Utc;
use serde::Serialize;
use ts_rs::TS;
use utils::response::ApiResponse;

pub async fn health_check() -> Json<ApiResponse<String>> {
    Json(ApiResponse::success("OK".to_string()))
}

/// The server's clock, so the frontend can measure how far the browser's
/// clock is from it. Every timestamp the server hands out is on this clock,
/// and "5m ago" is only right if it is measured against the same one.
#[derive(Debug, Serialize, TS)]
pub struct ServerTime {
    /// Milliseconds since the Unix epoch.
    #[ts(type = "number")]
    pub now_ms: i64,
}

pub async fn server_time() -> Json<ApiResponse<ServerTime>> {
    Json(ApiResponse::success(ServerTime {
        now_ms: Utc::now().timestamp_millis(),
    }))
}
