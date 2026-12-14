use crate::db::Database;
use crate::services::dsh_sync::{self, DshSyncApplyInput, DshSyncResult, DshSyncStatus};
use std::sync::{Arc, Mutex};
use tauri::State;

#[tauri::command]
pub fn dsh_sync_status() -> Result<DshSyncStatus, String> {
    dsh_sync::dsh_sync_status()
}

#[tauri::command]
pub fn dsh_sync_apply(
    db: State<'_, Arc<Mutex<Database>>>,
    input: DshSyncApplyInput,
) -> Result<DshSyncResult, String> {
    let db = db.lock().map_err(|e| e.to_string())?;
    dsh_sync::dsh_sync_apply(&db, input.gateway_tokens, input.profile_names)
}

#[tauri::command]
pub fn dsh_sync_remove(profile_names: Option<Vec<String>>) -> Result<DshSyncResult, String> {
    dsh_sync::dsh_sync_remove(profile_names)
}
