use crate::engine::DownloadManager;
use crate::models::{AddDownloadRequest, AppSettings, BridgeStatus, DownloadItem, ProbeResult};
use tauri::State;

#[tauri::command]
pub fn list_downloads(manager: State<'_, DownloadManager>) -> Result<Vec<DownloadItem>, String> {
    manager.list_downloads().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn probe_url(
    manager: State<'_, DownloadManager>,
    url: String,
    cookies: Option<String>,
    referer: Option<String>,
    user_agent: Option<String>,
) -> Result<ProbeResult, String> {
    manager
        .probe(&url, cookies.as_deref(), referer.as_deref(), user_agent.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn add_download(
    manager: State<'_, DownloadManager>,
    request: AddDownloadRequest,
) -> Result<DownloadItem, String> {
    manager.add_download(request).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pause_download(manager: State<'_, DownloadManager>, id: String) -> Result<(), String> {
    manager.pause_download(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn resume_download(
    manager: State<'_, DownloadManager>,
    id: String,
) -> Result<(), String> {
    manager.resume_download(&id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pause_all_downloads(manager: State<'_, DownloadManager>) -> Result<(), String> {
    manager.pause_all();
    Ok(())
}

#[tauri::command]
pub fn delete_download(
    manager: State<'_, DownloadManager>,
    id: String,
    remove_file: bool,
) -> Result<(), String> {
    manager
        .delete_download(&id, remove_file)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_settings(manager: State<'_, DownloadManager>) -> Result<AppSettings, String> {
    manager.get_settings().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_settings(
    manager: State<'_, DownloadManager>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    manager.update_settings(settings).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_bridge_status(manager: State<'_, DownloadManager>) -> Result<BridgeStatus, String> {
    let settings = manager.get_settings().map_err(|e| e.to_string())?;
    Ok(BridgeStatus {
        running: true,
        port: settings.bridge_port,
        token: settings.bridge_token,
    })
}
