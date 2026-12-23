// SPDX-License-Identifier: GPL-3.0-or-later
//! Starting a game: what the launcher's screen, MQTT and a restart from the
//! in-game menu have in common.

use crate::config::RunnersConfig;
use crate::game_process::{GameProcessManager, LaunchRequest};
use crate::mqtt_state::SharedLauncherState;
use crate::types::{Game, GameRestartFailedPayload, LauncherError, LauncherStatus};
use std::cell::OnceCell;
use std::sync::Arc;
use tauri::{Emitter, Manager};

/// Starts `request`: the game's environment, its saves and memory cards, the
/// process, and the remote hooks. Blocks, a few seconds as a rule and little
/// more than a minute at worst, while the newest save is loaded
/// ([`LaunchLimits`](crate::remote::client::LaunchLimits)). The published
/// status is the caller's.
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
    let game_id = &request.game_id;
    // Looked up again, and only now, because the launch may have waited for an
    // update of the packages. Nothing updates them during a restart.
    let ready = OnceCell::new();
    let prepare = || {
        let request = match app.try_state::<crate::AppState>() {
            Some(state) if !again => up_to_date(request, &state.library.snapshot().games)?,
            _ => request.clone(),
        };
        let option = &request.launch_option;
        let env = crate::remote::launch_env(app, game_id, request.option, option);
        let prepared = crate::memory_cards::prepare_launch(app, game_id, option, request.slot);
        let _ = ready.set((request, env));
        prepared
    };
    let launch = || {
        let Some((request, env)) = ready.get() else {
            return Err(LauncherError::Other("the launch was not prepared".into()));
        };
        game_process.launch(request, app.clone(), Arc::clone(shared), runners, env)
    };
    let failed = || crate::memory_cards::launch_failed(app);
    let launched = if again {
        game_process.relaunch_exclusive(prepare, launch, failed)
    } else {
        game_process.launch_exclusive(prepare, launch, failed)
    };
    let option = ready.get().map_or(request.option, |(now, _)| now.option);
    match &launched {
        Ok(()) => {
            // `again`: still the session of the first launch.
            if !again {
                crate::remote::on_launch(app, game_id, option);
            }
            on_game_up(app);
        }
        Err(e) => {
            crate::remote::on_launch_failed(app, game_id, option, e);
            if again {
                crate::remote::on_restart_failed(app, game_id);
            }
        }
    }
    launched
}

/// `request` for the packages there are now: its launch option by its id, or by
/// its place when it has none.
fn up_to_date(request: &LaunchRequest, games: &[Game]) -> Result<LaunchRequest, LauncherError> {
    let game_id = &request.game_id;
    let game = games
        .iter()
        .find(|g| &g.id == game_id)
        .ok_or_else(|| LauncherError::GameNotFound(game_id.clone()))?;
    let options = &game.launch_options;
    let option = match &request.launch_option.id {
        Some(id) => options.iter().position(|o| o.id.as_ref() == Some(id)),
        None => Some(request.option.unwrap_or(0)),
    };
    let launch_option = option.and_then(|i| options.get(i)).ok_or_else(|| {
        LauncherError::LaunchOptionNotFound(format!("an update of '{game_id}' removed it"))
    })?;
    Ok(LaunchRequest {
        option,
        launch_option: launch_option.clone(),
        ..request.clone()
    })
}

/// To be called once the game's process is known, right after the launch or when
/// Steam or an emulator has brought it up.
pub fn on_game_up(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<crate::AppState>() else {
        return;
    };
    if crate::commands::freeze_started_game(
        &state.shared,
        &state.game_process,
        &state.paused_by_lock,
    ) {
        log::info!("the game came up behind the lock or the in-game menu: frozen");
        crate::window_utils::focus_launcher(app);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{sample_game, Launcher};

    /// A game with a Steam option per `(id, appId)`.
    fn game(options: &[(Option<&str>, u64)]) -> Vec<Game> {
        let launchers = options.iter().map(|(_, app_id)| Launcher::Steam {
            app_id: *app_id,
            args: vec![],
        });
        let mut game = sample_game("g", launchers.collect());
        for (option, (id, _)) in game.launch_options.iter_mut().zip(options) {
            option.id = id.map(str::to_string);
        }
        vec![game]
    }

    fn asked(games: &[Game], option: Option<usize>) -> LaunchRequest {
        LaunchRequest {
            game_id: "g".into(),
            option,
            launch_option: games[0].launch_option(option).unwrap().clone(),
            slot: None,
            asked_at: std::time::Instant::now(),
        }
    }

    /// Where the option is now, and the app it starts.
    fn found(request: &LaunchRequest, games: &[Game]) -> (Option<usize>, u64) {
        let now = up_to_date(request, games).unwrap();
        let Launcher::Steam { app_id, .. } = now.launch_option.launcher else {
            panic!("not a Steam option");
        };
        (now.option, app_id)
    }

    #[test]
    fn a_launch_that_waited_for_an_update_starts_the_option_it_has_now() {
        let before = game(&[(Some("story"), 1), (Some("versus"), 2)]);
        let after = game(&[
            (Some("extra"), 13),
            (Some("story"), 11),
            (Some("versus"), 12),
        ]);
        assert_eq!(found(&asked(&before, Some(1)), &after), (Some(2), 12));
        assert_eq!(found(&asked(&before, None), &after), (Some(1), 11));
        assert_eq!(found(&asked(&before, Some(1)), &before), (Some(1), 2));

        // Options without an id go by their place.
        let before = game(&[(None, 1), (None, 2)]);
        let after = game(&[(None, 11), (None, 12)]);
        assert_eq!(found(&asked(&before, Some(1)), &after), (Some(1), 12));
        assert_eq!(found(&asked(&before, None), &after), (Some(0), 11));
    }

    #[test]
    fn an_option_the_update_took_away_starts_nothing() {
        let gone = |before: &[Game], option, after: &[Game]| {
            up_to_date(&asked(before, option), after).unwrap_err()
        };
        let named = game(&[(Some("story"), 1), (Some("versus"), 2)]);
        let by_place = game(&[(None, 1), (None, 2)]);
        for (before, after) in [
            (&named, game(&[(Some("story"), 1), (Some("co-op"), 3)])),
            (&by_place, game(&[(None, 1)])),
        ] {
            assert!(matches!(
                gone(before, Some(1), &after),
                LauncherError::LaunchOptionNotFound(_)
            ));
        }
        assert!(matches!(
            gone(&named, None, &[]),
            LauncherError::GameNotFound(id) if id == "g"
        ));
    }
}
