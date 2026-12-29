use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::{AppHandle, Manager};

use crate::api;
use crate::config::Config;
use crate::db;
use crate::error::AppResult;
use crate::state::AppState;

async fn acquire_sync(app: &AppHandle) {
    let flag = &app.state::<AppState>().syncing;
    while flag
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        let _ = tauri::async_runtime::spawn_blocking(|| {
            std::thread::sleep(Duration::from_millis(8));
        })
        .await;
    }
}

fn release_sync(app: &AppHandle) {
    app.state::<AppState>()
        .syncing
        .store(false, Ordering::Release);
}

/// Post each unsynced local tally exactly once. Concurrent callers wait and
/// then drain whatever is still outstanding, so overlapping clicks cannot
/// POST the same row twice.
pub async fn sync_once(app: &AppHandle) -> AppResult<bool> {
    acquire_sync(app).await;
    let result = drain_unsynced(app).await;
    release_sync(app);
    result
}

async fn drain_unsynced(app: &AppHandle) -> AppResult<bool> {
    loop {
        let (base_url, queue) = {
            let state = app.state::<AppState>();
            let inner = state
                .inner
                .lock()
                .map_err(|_| "Internal state lock was poisoned.")?;
            let config = match inner.config.as_ref() {
                Some(config) if config.is_complete() => config.clone(),
                _ => return Ok(inner.online),
            };
            let Some(conn) = inner.db.as_ref() else {
                return Ok(inner.online);
            };
            (config.base_url.clone(), db::unsynced(conn)?)
        };

        if queue.is_empty() {
            return confirm_reachable(app, &base_url).await;
        }

        for item in queue {
            let computer_name = if item.computer_name.is_empty() {
                app.state::<AppState>().computer_name.clone()
            } else {
                item.computer_name
            };
            match api::post_tally(
                &base_url,
                item.desk_id,
                item.question_type_id,
                &computer_name,
                Some(&item.created),
            )
            .await
            {
                Ok(()) => {
                    if let Ok(state) = app.state::<AppState>().inner.lock() {
                        if let Some(conn) = state.db.as_ref() {
                            let _ = db::mark_synced(conn, item.id);
                        }
                    }
                }
                Err(err) => {
                    set_online(app, false, Some(err.to_string()));
                    return Ok(false);
                }
            }
        }
    }
}

fn apply_and_store_metadata(
    app: &AppHandle,
    fallback: &Config,
    metadata: Option<&crate::desk_setup::DeskMetadata>,
    desk_changed: bool,
) {
    let mut config = {
        let state = app.state::<AppState>();
        let Ok(inner) = state.inner.lock() else {
            return;
        };
        inner.config.clone().unwrap_or_else(|| fallback.clone())
    };
    if config.desk_id != fallback.desk_id || config.base_url != fallback.base_url {
        config = fallback.clone();
    }
    let installed = crate::commands::list_templates_in(&config.storage_directory)
        .into_iter()
        .map(|template| crate::desk_setup::InstalledTemplate {
            id: template.id,
            name: template.name,
        })
        .collect::<Vec<_>>();
    crate::desk_setup::apply_desk_metadata(&mut config, metadata, &installed, desk_changed);
    let _ = crate::config::save_config(app, &config);
    if let Ok(mut inner) = app.state::<AppState>().inner.lock() {
        inner.config = Some(config);
    }
}

/// An empty queue is not evidence the server is reachable. The idle sync
/// checks the base URL itself so a bad host stays offline without querying
/// desk or tally endpoints. File and network paths are treated as online.
async fn confirm_reachable(app: &AppHandle, base_url: &str) -> AppResult<bool> {
    match api::probe_base_url(base_url).await {
        Ok(()) => {
            set_online(app, true, None);
            Ok(true)
        }
        Err(err) => {
            set_online(app, false, Some(err.to_string()));
            Ok(false)
        }
    }
}

pub fn set_online(app: &AppHandle, online: bool, last_error: Option<String>) {
    if let Ok(mut inner) = app.state::<AppState>().inner.lock() {
        inner.online = online;
        inner.last_error = last_error.clone();
    }
    let _ = app.emit_all(
        "connectivity",
        ConnectivityEvent {
            online,
            last_error,
        },
    );
}

#[derive(Clone, serde::Serialize)]
pub struct ConnectivityEvent {
    pub online: bool,
    pub last_error: Option<String>,
}

pub async fn refresh_types(
    app: &AppHandle,
    config: &Config,
    desk_changed: bool,
) -> AppResult<Vec<db::QuestionType>> {
    match api::fetch_desk_setup(&config.base_url, config.desk_id).await {
        Ok(setup) => {
            let types = setup.question_types;
            if let Ok(mut inner) = app.state::<AppState>().inner.lock() {
                if let Some(conn) = inner.db.as_ref() {
                    let _ = db::replace_question_types(conn, &types);
                }
                inner.question_types = types.clone();
            }
            apply_and_store_metadata(app, config, setup.metadata.as_ref(), desk_changed);
            set_online(app, true, None);
            let _ = sync_once(app).await;
            Ok(types)
        }
        Err(err) => {
            let cached = {
                let state = app.state::<AppState>();
                let inner = state
                    .inner
                    .lock()
                    .map_err(|_| "Internal state lock was poisoned.")?;
                if let Some(conn) = inner.db.as_ref() {
                    db::list_question_types(conn).unwrap_or_default()
                } else {
                    Vec::new()
                }
            };
            set_online(app, false, Some(err.to_string()));
            if cached.is_empty() {
                Err(err)
            } else {
                if let Ok(mut inner) = app.state::<AppState>().inner.lock() {
                    inner.question_types = cached.clone();
                }
                Ok(cached)
            }
        }
    }
}
