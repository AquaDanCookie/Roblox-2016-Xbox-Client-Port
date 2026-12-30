#[cfg(unix)]
mod sober;
#[cfg(unix)]
pub use sober::*;

#[cfg(windows)]
mod roblox;
#[cfg(windows)]
pub use roblox::*;

use std::collections::HashMap;
use std::path::PathBuf;

/// Where the runtime writes its logs.
#[cfg(unix)]
pub fn join_log_dirs(paths: &crate::config::Paths) -> Vec<PathBuf> {
    vec![paths.sober_log_dir()]
}

#[cfg(windows)]
pub fn join_log_dirs(_paths: &crate::config::Paths) -> Vec<PathBuf> {
    log_dirs()
}

/// When `user_id` last joined each experience, by universe ID, from the logs
/// the runtime still has. Covers games that were not started from the shell.
pub fn read_joins(dirs: &[PathBuf], user_id: u64) -> HashMap<u64, u64> {
    let mut joins = HashMap::new();
    let files = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "log"));
    for path in files {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        for line in String::from_utf8_lossy(&bytes).lines() {
            if let Some((user, universe, time)) = parse_join(line)
                && user == user_id
            {
                let last = joins.entry(universe).or_insert(time);
                *last = time.max(*last);
            }
        }
    }
    joins
}

/// The account, universe ID and Unix time of a join report line.
fn parse_join(line: &str) -> Option<(u64, u64, u64)> {
    let (_, report) = line.split_once("Report game_join_loadtime:")?;
    let field = |name: &str| {
        report
            .split(',')
            .filter_map(|part| part.trim().split_once(':'))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.trim())
    };
    let user = field("userid")?.parse().ok()?;
    let universe = field("universeid")?.parse().ok().filter(|id| *id > 0)?;
    let time = field("clienttime")?.parse::<f64>().ok()? as u64;
    (time > 0).then_some((user, universe, time))
}

/// The program that runs the games, as shown to the player.
pub const RUNTIME: &str = if cfg!(windows) { "Roblox" } else { "Sober" };

pub struct RuntimeStatus {
    pub installed: bool,
    pub version: String,
    pub detail: String,
    #[cfg(unix)]
    pub cordial_installed: bool,
}

impl RuntimeStatus {
    pub fn can_launch(&self) -> bool {
        #[cfg(unix)]
        return self.installed || self.cordial_installed;
        #[cfg(windows)]
        return self.installed;
    }
}

/// Where to join: a specific server, a private server, or any server of
/// the place.
#[derive(Clone, Copy, Debug, Default)]
pub struct JoinTarget<'a> {
    pub game_instance: Option<&'a str>,
    pub access_code: Option<&'a str>,
}

pub fn uri_for_place(place_id: u64, target: JoinTarget<'_>) -> String {
    // A private server's access code wins: its game instance is not
    // joinable on its own.
    if let Some(code) = target.access_code.filter(|code| is_instance_id(code)) {
        return format!("roblox://experiences/start?placeId={place_id}&accessCode={code}");
    }
    match target.game_instance.filter(|id| is_instance_id(id)) {
        Some(id) => format!("roblox://experiences/start?placeId={place_id}&gameInstanceId={id}"),
        None => format!("roblox://experiences/start?placeId={place_id}"),
    }
}

/// Server IDs and private server access codes are GUIDs; anything else is
/// dropped rather than pasted into the URI.
fn is_instance_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|character| character.is_ascii_hexdigit() || character == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_uses_the_verified_form() {
        let instance = |id| JoinTarget {
            game_instance: Some(id),
            access_code: None,
        };
        assert_eq!(
            uri_for_place(189707, JoinTarget::default()),
            "roblox://experiences/start?placeId=189707"
        );
        assert_eq!(
            uri_for_place(189707, instance("0b6a7c1e-1111-2222-3333-444455556666")),
            "roblox://experiences/start?placeId=189707&gameInstanceId=0b6a7c1e-1111-2222-3333-444455556666"
        );
        assert_eq!(
            uri_for_place(189707, instance("x&evil=1")),
            "roblox://experiences/start?placeId=189707"
        );
    }

    #[test]
    fn join_reports_give_the_account_game_and_time() {
        let line = "info: Roblox: 2026-12-18T20:53:45.151Z,130.151031,8dd56c0,6 \
            [FLog::GameJoinLoadTime] Report game_join_loadtime: sid:4969a761, \
            clienttime:1797627224.8150000572, join_time:0.44, referral_page:SearchPage, \
            placeid:16825633506, userid:42, universeid:5782268341, ";
        assert_eq!(parse_join(line), Some((42, 5782268341, 1797627224)));
        assert_eq!(parse_join("onGameLoaded() placeId:16825633506"), None);
        assert_eq!(
            parse_join("Report game_join_loadtime: userid:42, universeid:7"),
            None
        );
    }

    #[test]
    fn private_servers_join_by_access_code() {
        let code = "9f1c2d3e-aaaa-bbbb-cccc-0123456789ab";
        assert_eq!(
            uri_for_place(
                189707,
                JoinTarget {
                    game_instance: Some("0b6a7c1e-1111-2222-3333-444455556666"),
                    access_code: Some(code),
                }
            ),
            format!("roblox://experiences/start?placeId=189707&accessCode={code}")
        );
        assert_eq!(
            uri_for_place(
                189707,
                JoinTarget {
                    game_instance: None,
                    access_code: Some("bad&code"),
                }
            ),
            "roblox://experiences/start?placeId=189707"
        );
    }
}
