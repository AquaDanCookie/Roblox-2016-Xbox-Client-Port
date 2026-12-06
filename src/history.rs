use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::models::GameSummary;

const MAX_ENTRIES: usize = 60;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlayedGame {
    pub universe_id: u64,
    pub root_place_id: u64,
    pub name: String,
    #[serde(default)]
    pub creator_name: String,
    /// Unix seconds of the last confirmed join.
    pub last_played: u64,
    #[serde(default)]
    pub plays: u32,
}

#[derive(Default, Serialize, Deserialize)]
struct HistoryFile {
    #[serde(default)]
    user_id: u64,
    #[serde(default)]
    games: Vec<PlayedGame>,
}

/// Games joined through this shell, newest first, kept per account.
pub struct PlayHistory {
    dir: PathBuf,
    user_id: u64,
    loaded: bool,
    games: Vec<PlayedGame>,
}

impl PlayHistory {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            user_id: 0,
            loaded: false,
            games: Vec::new(),
        }
    }

    fn file(&self, user_id: u64) -> PathBuf {
        self.dir.join(format!("{user_id}.json"))
    }

    /// Switches to the history of `user_id`. Guests use ID 0.
    pub fn load_for(&mut self, user_id: u64) {
        if self.loaded && self.user_id == user_id {
            return;
        }
        self.loaded = true;
        self.user_id = user_id;
        let path = self.file(user_id);
        self.games = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<HistoryFile>(&text) {
                Ok(file) if file.user_id == user_id => file.games,
                Ok(_) => Vec::new(),
                Err(error) => {
                    log::warn!("Ignoring invalid play history {}: {error}", path.display());
                    Vec::new()
                }
            },
            Err(_) => Vec::new(),
        };
        self.games
            .sort_by_key(|entry| std::cmp::Reverse(entry.last_played));
    }

    pub fn games(&self) -> &[PlayedGame] {
        &self.games
    }

    pub fn record(&mut self, game: &GameSummary) {
        if game.universe_id == 0 || game.root_place_id == 0 {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let plays = match self
            .games
            .iter()
            .position(|entry| entry.universe_id == game.universe_id)
        {
            Some(index) => self.games.remove(index).plays,
            None => 0,
        };
        self.games.insert(
            0,
            PlayedGame {
                universe_id: game.universe_id,
                root_place_id: game.root_place_id,
                name: game.name.clone(),
                creator_name: game.creator_name.clone(),
                last_played: now,
                plays: plays.saturating_add(1),
            },
        );
        self.games.truncate(MAX_ENTRIES);
        self.save();
    }

    fn save(&self) {
        if let Err(error) = std::fs::create_dir_all(&self.dir) {
            log::warn!("Could not create {}: {error}", self.dir.display());
            return;
        }
        let file = HistoryFile {
            user_id: self.user_id,
            games: self.games.clone(),
        };
        let path = self.file(self.user_id);
        match serde_json::to_string_pretty(&file) {
            Ok(text) => {
                if let Err(error) = std::fs::write(&path, text) {
                    log::warn!("Could not write play history {}: {error}", path.display());
                }
            }
            Err(error) => log::warn!("Could not serialize play history: {error}"),
        }
    }
}

impl PlayedGame {
    pub fn summary(&self) -> GameSummary {
        GameSummary {
            universe_id: self.universe_id,
            root_place_id: self.root_place_id,
            name: self.name.clone(),
            player_count: 0,
            up_votes: 0,
            down_votes: 0,
            is_sponsored: false,
            creator_name: self.creator_name.clone(),
            genre_l1: String::new(),
            content_type: "Game".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(universe_id: u64, name: &str) -> GameSummary {
        PlayedGame {
            universe_id,
            root_place_id: universe_id * 10,
            name: name.to_owned(),
            creator_name: String::new(),
            last_played: 0,
            plays: 0,
        }
        .summary()
    }

    #[test]
    fn replaying_moves_a_game_to_the_front_and_counts_plays() {
        let dir = std::env::temp_dir().join(format!("rbx2016-history-{}", std::process::id()));
        let mut history = PlayHistory::new(dir.clone());
        history.load_for(7);
        history.record(&game(1, "One"));
        history.record(&game(2, "Two"));
        history.record(&game(1, "One"));
        let ids: Vec<u64> = history.games().iter().map(|g| g.universe_id).collect();
        assert_eq!(ids, vec![1, 2]);
        assert_eq!(history.games()[0].plays, 2);

        let mut reloaded = PlayHistory::new(dir.clone());
        reloaded.load_for(7);
        assert_eq!(reloaded.games().len(), 2);
        reloaded.load_for(8);
        assert!(reloaded.games().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}
