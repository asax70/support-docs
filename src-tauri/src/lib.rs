pub mod api;
pub mod assets;
pub mod gdocs;
pub mod index;
pub mod render;
pub mod sync;
pub mod tokenizer;

use serde_json::{json, Value};
use tauri::{Manager, State};

use crate::api::AppState;

#[tauri::command]
async fn api_request(
    state: State<'_, AppState>,
    method: String,
    path: String,
    body: Option<Value>,
) -> Result<Value, String> {
    let st = state.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || api::handle(&st, &method, &path, body)).await;
    match result {
        Ok(value) => Ok(value),
        Err(e) => Ok(json!({"ok": false, "error": format!("internal error: {e}")})),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let state = AppState::new(api::resolve_app_data_root(app.handle()));
            api::startup(&state);
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![api_request])
        .run(tauri::generate_context!())
        .expect("error while running Support Docs");
}