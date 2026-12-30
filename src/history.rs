use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::models::GameSummary;
use crate::util;

const MAX_ENTRIES: usize = 60;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlayedGame {
    pub universe_id: u64,
    pub root_place_id: u64,
    pub name: String,
    #[serde(default)]
    pub creator_name: String,
    /// Unix seconds of the last known join.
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

    /// Adds joins found outside the shell, such as in the runtime's logs.
    /// Older times than the ones already known are ignored.
    pub fn note_joins(&mut self, games: &[GameSummary], joins: &HashMap<u64, u64>) {
        let mut changed = false;
        for game in games {
            let Some(time) = joins.get(&game.universe_id).copied() else {
                continue;
            };
            let known = self
                .games
                .iter_mut()
                .find(|entry| entry.universe_id == game.universe_id);
            match known {
                Some(entry) if entry.last_played >= time => continue,
                Some(entry) => entry.last_played = time,
                None => self.games.push(PlayedGame {
                    universe_id: game.universe_id,
                    root_place_id: game.root_place_id,
                    name: game.name.clone(),
                    creator_name: game.creator_name.clone(),
                    last_played: time,
                    plays: 0,
                }),
            }
            changed = true;
        }
        if changed {
            self.games
                .sort_by_key(|entry| std::cmp::Reverse(entry.last_played));
            self.games.truncate(MAX_ENTRIES);
            self.save();
        }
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
            player_count: None,
            up_votes: 0,
            down_votes: 0,
            is_sponsored: false,
            creator_name: self.creator_name.clone(),
            genre_l1: String::new(),
            content_type: "Game".to_owned(),
        }
    }
}

/// What is known about when a game was last played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Played {
    At(u64),
    /// Roblox lists recent games in order but without times, so a game played
    /// elsewhere is only known to sit between its neighbours.
    Between {
        after: Option<u64>,
        before: Option<u64>,
    },
}

impl Played {
    /// "Played 2 hours ago", or `None` when nothing is known.
    pub fn caption(self) -> Option<String> {
        let ago = util::format_ago;
        match self {
            Self::At(time) => Some(format!("Played {}", ago(time))),
            Self::Between {
                after: Some(after),
                before: Some(before),
            } if ago(after) == ago(before) => Some(format!("Played {}", ago(before))),
            Self::Between {
                before: Some(before),
                ..
            } if ago(before) != "just now" => Some(format!("Played over {}", ago(before))),
            Self::Between {
                after: Some(after), ..
            } => {
                let ago = ago(after);
                let span = ago.trim_end_matches(" ago");
                Some(match span.strip_prefix("1 ") {
                    _ if span == "just now" => "Played just now".to_owned(),
                    Some(unit) => format!("Played in the last {unit}"),
                    None => format!("Played in the last {span}"),
                })
            }
            Self::Between { .. } => None,
        }
    }
}

/// Orders recently played games, newest first. `ranked` is Roblox's list in
/// the order the games were last played, `rest` are older games in no useful
/// order, and `times` are the joins known on this computer.
pub fn order_by_last_played(
    ranked: &[u64],
    rest: &[u64],
    times: &HashMap<u64, u64>,
    now: u64,
) -> Vec<(u64, Played)> {
    /// Roblox's list can lag behind a game that was only just joined.
    const LAG: u64 = 15 * 60;

    let mut local: Vec<(u64, u64)> = times.iter().map(|(id, time)| (*id, *time)).collect();
    local.sort_by_key(|(id, time)| (std::cmp::Reverse(*time), *id));
    let (just_joined, local): (Vec<_>, Vec<_>) = local
        .into_iter()
        .partition(|(_, time)| time.saturating_add(LAG) >= now);
    let mut placed: HashSet<u64> = just_joined.iter().map(|(id, _)| *id).collect();

    // A game listed ahead of one with a newer join was played again somewhere
    // else, so its own time is out of date.
    let mut order: Vec<(u64, Option<u64>)> = Vec::new();
    let mut newest_behind = 0;
    for id in ranked.iter().rev() {
        if !placed.insert(*id) {
            continue;
        }
        let time = times.get(id).copied().filter(|time| *time >= newest_behind);
        newest_behind = time.unwrap_or(newest_behind);
        order.push((*id, time));
    }
    order.extend(
        just_joined
            .iter()
            .rev()
            .map(|(id, time)| (*id, Some(*time))),
    );
    order.reverse();

    for (id, time) in local {
        if placed.insert(id) {
            let index = order
                .iter()
                .position(|(_, other)| other.is_some_and(|other| other < time))
                .unwrap_or(order.len());
            order.insert(index, (id, Some(time)));
        }
    }
    let listed = order.len();
    order.extend(
        rest.iter()
            .filter(|id| placed.insert(**id))
            .map(|id| (*id, None)),
    );

    let mut result = Vec::with_capacity(order.len());
    let mut after = None;
    for (index, (id, time)) in order.iter().enumerate().rev() {
        let played = match time {
            Some(time) => {
                after = Some(*time);
                Played::At(*time)
            }
            None => Played::Between {
                after: after.filter(|_| index < listed),
                before: None,
            },
        };
        result.push((*id, played));
    }
    result.reverse();
    // Without Roblox's ranked list the order proves nothing.
    let mut newer = None;
    for (_, played) in &mut result {
        match played {
            Played::At(time) => newer = Some(*time),
            Played::Between { before, .. } if !ranked.is_empty() => *before = newer,
            Played::Between { .. } => {}
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600;
    const DAY: u64 = 24 * HOUR;

    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    fn captions(ranked: &[u64], rest: &[u64], times: &[(u64, u64)]) -> Vec<(u64, String)> {
        let times = times.iter().copied().collect();
        order_by_last_played(ranked, rest, &times, now())
            .into_iter()
            .map(|(id, played)| (id, played.caption().unwrap_or_default()))
            .collect()
    }

    fn row(id: u64, caption: &str) -> (u64, String) {
        (id, caption.to_owned())
    }

    #[test]
    fn games_played_elsewhere_are_dated_by_their_neighbours() {
        let now = now();
        assert_eq!(
            captions(
                &[1, 2, 3, 4, 5],
                &[6, 2],
                &[(2, now - 2 * HOUR), (4, now - 12 * DAY)]
            ),
            [
                row(1, "Played in the last 2 hours"),
                row(2, "Played 2 hours ago"),
                row(3, "Played over 2 hours ago"),
                row(4, "Played 12 days ago"),
                row(5, "Played over 12 days ago"),
                row(6, "Played over 12 days ago"),
            ]
        );
    }

    #[test]
    fn neighbours_on_the_same_day_give_the_day() {
        let now = now();
        let rows = captions(
            &[1, 2, 3],
            &[],
            &[(1, now - 3 * DAY - HOUR), (3, now - 3 * DAY - 5 * HOUR)],
        );
        assert_eq!(rows[1], row(2, "Played 3 days ago"));
    }

    #[test]
    fn a_time_older_than_the_game_behind_it_is_out_of_date() {
        let now = now();
        let rows = captions(
            &[1, 2, 3],
            &[],
            &[(1, now - 5 * DAY), (2, now - 20 * DAY), (3, now - 9 * DAY)],
        );
        assert_eq!(rows[1], row(2, "Played over 5 days ago"));
        assert_eq!(rows[2], row(3, "Played 9 days ago"));
    }

    #[test]
    fn a_game_joined_a_minute_ago_leads_even_if_roblox_lags() {
        let now = now();
        let rows = captions(&[1, 2], &[], &[(1, now - HOUR), (2, now - 120)]);
        assert_eq!(rows[0], row(2, "Played 2 minutes ago"));
        assert_eq!(rows[1], row(1, "Played 1 hour ago"));
    }

    #[test]
    fn without_a_ranked_list_nothing_is_guessed() {
        let now = now();
        assert_eq!(
            captions(&[], &[1, 2, 3], &[(2, now - HOUR)]),
            [row(2, "Played 1 hour ago"), row(1, ""), row(3, "")]
        );
    }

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
