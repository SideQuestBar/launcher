// SPDX-License-Identifier: GPL-3.0-or-later
//! Starting a game: what the launcher's screen, MQTT and a restart from the
//! in-game menu have in common.

use crate::config::RunnersConfig;
use crate::game_process::{GameProcessManager, LaunchRequest};
use crate::mqtt_state::SharedLauncherState;
use crate::types::{GameRestartFailedPayload, LauncherError, LauncherStatus};
use std::sync::Arc;
use tauri::{Emitter, Manager};

/// Starts `request`: the game's environment, its saves and memory cards, the
/// process, and the remote hooks. Blocks, for a few seconds at worst. The
/// published status is the caller's.
pub fn start(
    app: &tauri::AppHandle,
    game_process: &GameProcessManager,
    shared: &Arc<SharedLauncherState>,
    runners: &RunnersConfig,
    request: &LaunchRequest,
) -> Result<(), LauncherError> {
    run(app, game_process, shared, runners, request, false)
}

fn run(
    app: &tauri::AppHandle,
    game_process: &GameProcessManager,
    shared: &Arc<SharedLauncherState>,
    runners: &RunnersConfig,
    request: &LaunchRequest,
    again: bool,
) -> Result<(), LauncherError> {
    let LaunchRequest {
        game_id,
        option,
        launch_option,
        slot,
    } = request;
    let env = crate::remote::launch_env(app, game_id, *option, launch_option);
    let prepare = || crate::memory_cards::prepare_launch(app, game_id, launch_option, *slot);
    let launch = || game_process.launch(request, app.clone(), Arc::clone(shared), runners, &env);
    let failed = || crate::memory_cards::launch_failed(app);
    let launched = if again {
        game_process.relaunch_exclusive(prepare, launch, failed)
    } else {
        game_process.launch_exclusive(prepare, launch, failed)
    };
    match &launched {
        // Still the session of the first launch.
        Ok(()) if again => {}
        Ok(()) => crate::remote::on_launch(app, game_id, *option),
        Err(e) => {
            crate::remote::on_launch_failed(app, game_id, *option, e);
            if again {
                crate::remote::on_restart_failed(app, game_id);
            }
        }
    }
    launched
}

/// Starts a game again that was closed for it
/// ([`GameProcessManager::restart`]). Called by the thread that watched it.
/// When that fails the launcher is back on its menu, and told why.
pub fn restart(app: &tauri::AppHandle, shared: &Arc<SharedLauncherState>, request: &LaunchRequest) {
    let Some(state) = app.try_state::<crate::AppState>() else {
        return;
    };
    log::info!("restarting '{}'", request.game_id);
    if let Err(error) = run(
        app,
        &state.game_process,
        shared,
        &state.runners,
        request,
        true,
    ) {
        log::warn!("restarting '{}' failed: {error}", request.game_id);
        shared.set_status_and_game(LauncherStatus::Menu, None);
        let _ = app.emit(
            "game_restart_failed",
            GameRestartFailedPayload {
                game_id: request.game_id.clone(),
                error,
            },
        );
        crate::window_utils::focus_launcher(app);
    }
}
