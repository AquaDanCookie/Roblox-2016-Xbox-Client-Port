#[cfg(unix)]
mod sober;
#[cfg(unix)]
pub use sober::*;

#[cfg(windows)]
mod roblox;
#[cfg(windows)]
pub use roblox::*;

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
