// SPDX-License-Identifier: GPL-3.0-or-later
//! The SideQuest game API, from the launcher's side: a launch asks the
//! platform for a token scoped to the game and the signed-in player
//! (`POST /game-token`) and hands it to the game in `SIDEQUEST_*`
//! environment variables; games then call the platform themselves
//! (leaderboards, achievements, screenshots). Contract and developer docs
//! live in the web platform repository (`docs/station-protocol.md`,
//! `docs/developers/game-api.md`).

use serde::Deserialize;

/// `POST /game-token`'s answer. The token is a secret: never logged.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameToken {
    pub token: String,
    pub api_url: String,
    #[serde(default)]
    pub player: Option<TokenPlayer>,
    #[serde(default)]
    pub preview: bool,
}

impl std::fmt::Debug for GameToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GameToken")
            .field("api_url", &self.api_url)
            .field("player", &self.player)
            .field("preview", &self.preview)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TokenPlayer {
    pub id: String,
    pub name: String,
}

/// The leaderboard periods the platform knows, in display order.
pub const PERIODS: [&str; 4] = ["day", "month", "year", "all"];

/// The environment a game is started with. `option` is 0-based; the
/// variable carries it 1-based like the manifest. Without a token (remote
/// off, platform unreachable, hand-installed package) the game still learns
/// which package, option and leaderboard it was started as.
pub fn game_env(
    game_id: &str,
    option: usize,
    leaderboard: Option<&str>,
    token: Option<&GameToken>,
) -> Vec<(String, String)> {
    let mut env = vec![
        ("SIDEQUEST_GAME_ID".to_string(), game_id.to_string()),
        (
            "SIDEQUEST_LAUNCH_OPTION".to_string(),
            (option + 1).to_string(),
        ),
    ];
    if let Some(id) = leaderboard {
        env.push(("SIDEQUEST_LEADERBOARD".into(), id.to_string()));
    }
    if let Some(t) = token {
        env.push(("SIDEQUEST_API_URL".into(), t.api_url.clone()));
        env.push(("SIDEQUEST_TOKEN".into(), t.token.clone()));
        if let Some(p) = &t.player {
            env.push(("SIDEQUEST_USERNAME".into(), p.name.clone()));
            env.push(("SIDEQUEST_PLAYER_ID".into(), p.id.clone()));
        }
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(env: &'a [(String, String)], k: &str) -> Option<&'a str> {
        env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }

    #[test]
    fn without_a_token_the_game_still_learns_what_it_was_started_as() {
        let env = game_env("racer", 1, Some("lb-1"), None);
        assert_eq!(get(&env, "SIDEQUEST_GAME_ID"), Some("racer"));
        assert_eq!(get(&env, "SIDEQUEST_LAUNCH_OPTION"), Some("2"));
        assert_eq!(get(&env, "SIDEQUEST_LEADERBOARD"), Some("lb-1"));
        assert_eq!(get(&env, "SIDEQUEST_TOKEN"), None);
        assert_eq!(get(&env, "SIDEQUEST_API_URL"), None);
        assert!(get(&game_env("racer", 0, None, None), "SIDEQUEST_LEADERBOARD").is_none());
    }

    #[test]
    fn a_player_token_names_the_player() {
        let token: GameToken = serde_json::from_str(
            r#"{"token":"eyJ.x.y","expiresAt":"2026-01-01T00:00:00Z",
                "apiUrl":"https://p.example/api/game/v1",
                "player":{"id":"u1","name":"Alice"},"preview":false}"#,
        )
        .unwrap();
        let env = game_env("racer", 0, None, Some(&token));
        assert_eq!(get(&env, "SIDEQUEST_TOKEN"), Some("eyJ.x.y"));
        assert_eq!(
            get(&env, "SIDEQUEST_API_URL"),
            Some("https://p.example/api/game/v1")
        );
        assert_eq!(get(&env, "SIDEQUEST_USERNAME"), Some("Alice"));
        assert_eq!(get(&env, "SIDEQUEST_PLAYER_ID"), Some("u1"));
        assert!(!format!("{token:?}").contains("eyJ"), "never in a log line");
    }

    #[test]
    fn a_guest_token_has_no_player() {
        let token: GameToken =
            serde_json::from_str(r#"{"token":"t","apiUrl":"https://p/api/game/v1","player":null}"#)
                .unwrap();
        let env = game_env("racer", 0, None, Some(&token));
        assert_eq!(get(&env, "SIDEQUEST_TOKEN"), Some("t"));
        assert_eq!(get(&env, "SIDEQUEST_USERNAME"), None);
        assert_eq!(get(&env, "SIDEQUEST_PLAYER_ID"), None);
    }
}
