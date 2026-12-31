// API models mirror the live responses; not every field is displayed yet.
#![allow(dead_code)]

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

fn string_or_empty<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

fn vec_or_default<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, Deserialize)]
pub struct GameSummary {
    #[serde(rename = "universeId")]
    pub universe_id: u64,
    #[serde(rename = "rootPlaceId")]
    pub root_place_id: u64,
    #[serde(default)]
    pub name: String,
    /// `None` when the source did not say. Several Roblox lists (favorites,
    /// the Continue row) leave it out, which must not read as "0 playing".
    #[serde(rename = "playerCount", default)]
    pub player_count: Option<u64>,
    #[serde(rename = "totalUpVotes", default)]
    pub up_votes: u64,
    #[serde(rename = "totalDownVotes", default)]
    pub down_votes: u64,
    #[serde(rename = "isSponsored", default)]
    pub is_sponsored: bool,
    #[serde(rename = "creatorName", default)]
    pub creator_name: String,
    #[serde(rename = "genreL1", default)]
    pub genre_l1: String,
    #[serde(rename = "contentType", default)]
    pub content_type: String,
}

impl GameSummary {
    pub fn is_game(&self) -> bool {
        self.universe_id > 0
            && self.root_place_id > 0
            && (self.content_type.is_empty() || self.content_type == "Game")
    }
}

#[derive(Clone, Debug)]
pub struct SortInfo {
    pub sort_id: String,
    pub display_name: String,
}

#[derive(Deserialize)]
pub struct SortsResponse {
    #[serde(default)]
    pub sorts: Vec<RawSort>,
}

#[derive(Deserialize)]
pub struct SortIdsResponse {
    #[serde(rename = "genreToSortId", default)]
    pub genre_to_sort_id: HashMap<String, String>,
}

#[derive(Deserialize)]
pub struct RawSort {
    #[serde(rename = "sortId")]
    pub sort_id: String,
    #[serde(rename = "sortDisplayName", default)]
    pub display_name: String,
    #[serde(rename = "contentType", default)]
    pub content_type: String,
    #[serde(rename = "treatmentType", default)]
    pub treatment_type: String,
}

#[derive(Deserialize)]
pub struct SortContentResponse {
    #[serde(default)]
    pub games: Vec<GameSummary>,
}

#[derive(Deserialize)]
pub struct SearchResponse {
    #[serde(rename = "searchResults", default)]
    pub search_results: Vec<SearchGroup>,
}

#[derive(Deserialize)]
pub struct SearchGroup {
    #[serde(default)]
    pub contents: Vec<GameSummary>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Creator {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub creator_type: String,
    #[serde(rename = "hasVerifiedBadge", default)]
    pub verified: bool,
}

impl Default for Creator {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            creator_type: String::new(),
            verified: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct GameDetails {
    pub id: u64,
    #[serde(rename = "rootPlaceId")]
    pub root_place_id: u64,
    #[serde(default)]
    pub name: String,
    /// Roblox sends `null` when the creator left it empty.
    #[serde(default, deserialize_with = "string_or_empty")]
    pub description: String,
    #[serde(default)]
    pub creator: Creator,
    #[serde(default)]
    pub playing: u64,
    #[serde(default)]
    pub visits: u64,
    #[serde(rename = "maxPlayers", default)]
    pub max_players: u64,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub updated: String,
    #[serde(rename = "favoritedCount", default)]
    pub favorited_count: u64,
    #[serde(rename = "genre_l1", default, deserialize_with = "string_or_empty")]
    pub genre_l1: String,
    #[serde(rename = "genre_l2", default, deserialize_with = "string_or_empty")]
    pub genre_l2: String,
    #[serde(rename = "isSponsored", default)]
    pub is_sponsored: bool,
    #[serde(rename = "createVipServersAllowed", default)]
    pub private_servers_allowed: bool,
}

#[derive(Deserialize)]
pub struct GamesResponse {
    #[serde(default)]
    pub data: Vec<GameDetails>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct Votes {
    #[serde(rename = "upVotes", default)]
    pub up_votes: u64,
    #[serde(rename = "downVotes", default)]
    pub down_votes: u64,
}

impl Votes {
    pub fn total(self) -> u64 {
        self.up_votes + self.down_votes
    }

    pub fn positive_ratio(self) -> f32 {
        let total = self.total();
        if total == 0 {
            0.0
        } else {
            self.up_votes as f32 / total as f32
        }
    }
}

#[derive(Deserialize)]
pub struct VotesResponse {
    #[serde(default)]
    pub data: Vec<VotesEntry>,
}

#[derive(Deserialize)]
pub struct VotesEntry {
    #[serde(rename = "upVotes", default)]
    pub up_votes: u64,
    #[serde(rename = "downVotes", default)]
    pub down_votes: u64,
}

#[derive(Deserialize)]
pub struct MediaResponse {
    #[serde(default)]
    pub data: Vec<MediaAsset>,
}

#[derive(Deserialize)]
pub struct MediaAsset {
    #[serde(rename = "assetType", default)]
    pub asset_type: String,
    #[serde(rename = "imageId", default)]
    pub image_id: u64,
    #[serde(rename = "altText", default)]
    pub alt_text: String,
}

#[derive(Clone, Debug)]
pub struct MediaItem {
    pub asset_id: u64,
    pub url: Option<String>,
    pub alt_text: String,
}

#[derive(Deserialize)]
pub struct AssetThumbnailsResponse {
    #[serde(default)]
    pub data: Vec<AssetThumbnail>,
}

#[derive(Deserialize)]
pub struct AssetThumbnail {
    #[serde(rename = "targetId", default)]
    pub target_id: u64,
    #[serde(rename = "state", default)]
    pub state: String,
    #[serde(rename = "imageUrl", default)]
    pub image_url: Option<String>,
}

#[derive(Deserialize)]
pub struct PlaceUniverseResponse {
    #[serde(rename = "universeId", default)]
    pub universe_id: u64,
}

#[derive(Deserialize)]
pub struct GamePassesResponse {
    #[serde(rename = "gamePasses", default)]
    pub game_passes: Vec<GamePassEntry>,
}

#[derive(Deserialize)]
pub struct GamePassEntry {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
    #[serde(default)]
    pub price: Option<u64>,
    #[serde(rename = "isForSale", default)]
    pub is_for_sale: bool,
    #[serde(
        rename = "displayDescription",
        default,
        deserialize_with = "string_or_empty"
    )]
    pub description: String,
    /// Only meaningful when the request carried the session cookie.
    #[serde(rename = "isOwned", default)]
    pub is_owned: bool,
}

/// A game pass from the experience's store, as shown under STORE.
#[derive(Clone, Debug)]
pub struct GamePass {
    pub id: u64,
    pub name: String,
    pub price: u64,
    pub icon_url: Option<String>,
    pub description: String,
    pub owned: bool,
}

/// Which server list the Servers popup shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerKind {
    Public,
    Friends,
    Private,
}

impl ServerKind {
    pub const ALL: [Self; 3] = [Self::Public, Self::Friends, Self::Private];

    pub fn index(self) -> usize {
        match self {
            Self::Public => 0,
            Self::Friends => 1,
            Self::Private => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Public => "Servers",
            Self::Friends => "Friends' Servers",
            Self::Private => "Private Servers",
        }
    }
}

#[derive(Deserialize)]
pub struct ServersResponse {
    #[serde(rename = "nextPageCursor", default)]
    pub next_page_cursor: Option<String>,
    #[serde(default, deserialize_with = "vec_or_default")]
    pub data: Vec<ServerEntry>,
}

#[derive(Deserialize)]
pub struct ServerEntry {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "maxPlayers", default)]
    pub max_players: u64,
    #[serde(default)]
    pub playing: u64,
    #[serde(default)]
    pub ping: Option<f64>,
    #[serde(default, deserialize_with = "vec_or_default")]
    pub players: Vec<ServerPlayer>,
    /// Anonymous tokens for everyone in the server. Roblox only sends them
    /// to a signed-in session; they resolve to avatar headshots.
    #[serde(rename = "playerTokens", default, deserialize_with = "vec_or_default")]
    pub player_tokens: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ServerPlayer {
    #[serde(default)]
    pub id: u64,
    #[serde(default, deserialize_with = "string_or_empty")]
    pub name: String,
    #[serde(rename = "displayName", default, deserialize_with = "string_or_empty")]
    pub display_name: String,
}

#[derive(Deserialize)]
pub struct PrivateServersResponse {
    #[serde(rename = "nextPageCursor", default)]
    pub next_page_cursor: Option<String>,
    #[serde(default, deserialize_with = "vec_or_default")]
    pub data: Vec<PrivateServerEntry>,
}

#[derive(Deserialize)]
pub struct PrivateServerEntry {
    #[serde(rename = "vipServerId", default)]
    pub vip_server_id: u64,
    #[serde(default, deserialize_with = "string_or_empty")]
    pub name: String,
    #[serde(rename = "accessCode", default)]
    pub access_code: Option<String>,
    #[serde(rename = "maxPlayers", default)]
    pub max_players: u64,
    #[serde(default)]
    pub playing: Option<u64>,
    #[serde(default, deserialize_with = "vec_or_default")]
    pub players: Vec<ServerPlayer>,
    #[serde(default)]
    pub owner: Option<ServerPlayer>,
}

/// How a server row is joined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerJoin {
    /// A public or friend's server, by its game instance ID.
    Instance(String),
    /// A private server the account has access to.
    AccessCode(String),
    /// Listed, but Roblox gave no way in (for example an expired
    /// subscription).
    Unavailable,
}

/// One row of the Servers popup, for any of the three lists.
#[derive(Clone, Debug)]
pub struct ServerRow {
    pub key: String,
    /// Private servers have a name and an owner; public ones do not.
    pub name: Option<String>,
    pub owner: Option<String>,
    /// The private server owner's user ID, for their picture.
    pub owner_id: u64,
    pub playing: u64,
    pub max_players: u64,
    pub ping: Option<u32>,
    /// (user ID, display name) of the people Roblox names in the server.
    pub players: Vec<(u64, String)>,
    /// Tokens for everyone in a public server, when Roblox sends them.
    pub player_tokens: Vec<String>,
    pub join: ServerJoin,
}

#[derive(Clone, Debug, Default)]
pub struct ServerPage {
    pub rows: Vec<ServerRow>,
    pub next_cursor: Option<String>,
    /// Headshot URLs by user ID.
    pub headshots: HashMap<u64, String>,
    /// Headshot URLs by player token.
    pub token_headshots: HashMap<String, String>,
}

#[derive(Deserialize)]
pub struct BatchThumbnailsResponse {
    #[serde(default, deserialize_with = "vec_or_default")]
    pub data: Vec<BatchThumbnail>,
}

#[derive(Deserialize)]
pub struct BatchThumbnail {
    #[serde(rename = "requestId", default, deserialize_with = "string_or_empty")]
    pub request_id: String,
    #[serde(default, deserialize_with = "string_or_empty")]
    pub state: String,
    #[serde(rename = "imageUrl", default)]
    pub image_url: Option<String>,
}

#[derive(Deserialize)]
pub struct GroupResponse {
    #[serde(default)]
    pub id: u64,
    #[serde(default, deserialize_with = "string_or_empty")]
    pub name: String,
    #[serde(default, deserialize_with = "string_or_empty")]
    pub description: String,
    #[serde(rename = "memberCount", default)]
    pub member_count: u64,
    #[serde(rename = "hasVerifiedBadge", default)]
    pub verified: bool,
    #[serde(default)]
    pub owner: Option<GroupOwner>,
}

#[derive(Deserialize)]
pub struct GroupOwner {
    #[serde(rename = "userId", default)]
    pub user_id: u64,
    #[serde(default, deserialize_with = "string_or_empty")]
    pub username: String,
    #[serde(rename = "displayName", default, deserialize_with = "string_or_empty")]
    pub display_name: String,
}

/// Experiences made by a group or a person.
#[derive(Deserialize)]
pub struct GroupGamesResponse {
    #[serde(rename = "nextPageCursor", default)]
    pub next_page_cursor: Option<String>,
    #[serde(default, deserialize_with = "vec_or_default")]
    pub data: Vec<GroupGameEntry>,
}

#[derive(Deserialize)]
pub struct GroupGameEntry {
    pub id: u64,
    #[serde(default, deserialize_with = "string_or_empty")]
    pub name: String,
    #[serde(rename = "rootPlace", default)]
    pub root_place: Option<GroupGamePlace>,
    #[serde(rename = "placeVisits", default)]
    pub visits: u64,
}

#[derive(Deserialize)]
pub struct GroupGamePlace {
    #[serde(default)]
    pub id: u64,
}

/// The developer popup for an experience made by a group (community).
#[derive(Clone, Debug)]
pub struct GroupBundle {
    pub id: u64,
    pub name: String,
    pub description: String,
    pub member_count: u64,
    pub verified: bool,
    pub owner_id: u64,
    pub owner_name: String,
    pub icon_url: Option<String>,
    /// The group's public experiences, with visit counts.
    pub games: Vec<(GameSummary, u64)>,
}

#[derive(Deserialize)]
pub struct SocialLinksResponse {
    #[serde(default)]
    pub data: Vec<SocialLink>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SocialLink {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(rename = "type", default)]
    pub kind: String,
}

impl SocialLink {
    /// The caption under the link's tile: the network name, the way the
    /// Roblox site labels these links.
    pub fn label(&self) -> String {
        match self.kind.as_str() {
            "Discord" => "Discord".to_owned(),
            "YouTube" => "YouTube".to_owned(),
            "Twitter" => "X".to_owned(),
            "Twitch" => "Twitch".to_owned(),
            "Facebook" => "Facebook".to_owned(),
            "Guilded" => "Guilded".to_owned(),
            "RobloxGroup" => "Community".to_owned(),
            "" => self.title.clone(),
            other => other.to_owned(),
        }
    }
}

#[derive(Deserialize)]
pub struct VoiceSettingsResponse {
    #[serde(rename = "isUniverseEnabledForVoice", default)]
    pub voice: bool,
    #[serde(rename = "isUniverseEnabledForAvatarVideo", default)]
    pub camera: bool,
}

#[derive(Clone, Debug)]
pub struct DetailsBundle {
    pub details: GameDetails,
    pub votes: Option<Votes>,
    pub thumbnail_url: Option<String>,
    pub media: Vec<MediaItem>,
    pub warnings: Vec<String>,
    /// Game passes that are for sale, in the order Roblox returns them.
    pub passes: Vec<GamePass>,
    pub social_links: Vec<SocialLink>,
    /// "Minimal", "Mild", ... `None` when Roblox did not say.
    pub maturity: Option<String>,
    /// The content descriptors behind the label ("Mild Violence", ...).
    /// Only filled for a signed-in session.
    pub maturity_descriptors: Vec<String>,
    /// Voice chat and camera support. These need a signed-in session.
    pub voice: Option<bool>,
    pub camera: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AuthenticatedUser {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
    #[serde(default)]
    pub created: String,
}

impl AuthenticatedUser {
    pub fn display(&self) -> &str {
        if self.display_name.is_empty() {
            &self.name
        } else {
            &self.display_name
        }
    }
}

/// Roblox lists deleted accounts with the ID -1. Read those as 0 so one of
/// them does not make the whole list unreadable.
fn id_or_zero<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(u64::try_from(i64::deserialize(deserializer)?).unwrap_or(0))
}

#[derive(Clone, Debug, Deserialize)]
pub struct Friend {
    /// 0 for a deleted account.
    #[serde(deserialize_with = "id_or_zero")]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
}

impl Friend {
    pub fn display(&self) -> &str {
        if self.display_name.is_empty() {
            &self.name
        } else {
            &self.display_name
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Presence {
    pub presence_type: u8,
    pub last_location: String,
    pub place_id: u64,
    pub universe_id: u64,
    /// Server instance the friend is in. Roblox only reports it when the
    /// friend's privacy settings allow joining them.
    pub game_id: Option<String>,
}

impl Presence {
    pub fn is_online(&self) -> bool {
        self.presence_type > 0
    }

    pub fn label(&self) -> &str {
        // Roblox reports "Website" as the last location for offline users.
        // The 2016 shell showed that state as Offline.
        if self.presence_type == 0 {
            return "Offline";
        }
        if self.last_location.trim().eq_ignore_ascii_case("website") {
            return "Online";
        }
        if !self.last_location.is_empty() {
            &self.last_location
        } else {
            match self.presence_type {
                2 => "In game",
                1 => "Online",
                3 => "In Studio",
                _ => "Offline",
            }
        }
    }
}

#[derive(Deserialize)]
pub struct FriendsResponse {
    #[serde(default)]
    pub data: Vec<Friend>,
}

#[derive(Deserialize)]
pub struct UsersResponse {
    #[serde(default)]
    pub data: Vec<AuthenticatedUser>,
}

#[derive(Deserialize)]
pub struct PresenceResponse {
    #[serde(rename = "userPresences", default)]
    pub entries: Vec<PresenceEntry>,
}

#[derive(Deserialize)]
pub struct PresenceEntry {
    #[serde(rename = "userId")]
    pub user_id: u64,
    #[serde(rename = "userPresenceType", default)]
    pub presence_type: Option<u8>,
    #[serde(rename = "lastLocation", default)]
    pub last_location: Option<String>,
    #[serde(rename = "placeId", default)]
    pub place_id: Option<u64>,
    #[serde(rename = "universeId", default)]
    pub universe_id: Option<u64>,
    #[serde(rename = "gameId", default)]
    pub game_id: Option<String>,
}

#[derive(Deserialize)]
pub struct CurrencyResponse {
    #[serde(default)]
    pub robux: u64,
}

#[derive(Clone, Debug)]
pub enum Load<T> {
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Default for Load<T> {
    fn default() -> Self {
        Self::Idle
    }
}

impl<T> Load<T> {
    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Failed(message) => Some(message),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_website_location_reads_as_offline() {
        let presence = Presence {
            presence_type: 0,
            last_location: "Website".to_owned(),
            ..Presence::default()
        };
        assert_eq!(presence.label(), "Offline");
        assert!(!presence.is_online());
    }

    #[test]
    fn online_website_location_reads_as_online() {
        let presence = Presence {
            presence_type: 1,
            last_location: "Website".to_owned(),
            ..Presence::default()
        };
        assert_eq!(presence.label(), "Online");
        assert!(presence.is_online());
    }

    #[test]
    fn missing_player_count_is_unknown_not_zero() {
        let game: GameSummary =
            serde_json::from_str(r#"{ "universeId": 1, "rootPlaceId": 2 }"#).unwrap();
        assert_eq!(game.player_count, None);
        let game: GameSummary =
            serde_json::from_str(r#"{ "universeId": 1, "rootPlaceId": 2, "playerCount": 0 }"#)
                .unwrap();
        assert_eq!(game.player_count, Some(0));
    }

    #[test]
    fn a_game_without_a_description_does_not_break_the_batch() {
        let response: GamesResponse = serde_json::from_str(
            r#"{ "data": [
                { "id": 1, "rootPlaceId": 10, "name": "A", "description": null, "playing": 3 },
                { "id": 2, "rootPlaceId": 20, "name": "B", "description": "Hi", "playing": 15000 }
            ] }"#,
        )
        .unwrap();
        assert_eq!(response.data.len(), 2);
        assert_eq!(response.data[0].description, "");
        assert_eq!(response.data[1].playing, 15000);
    }

    #[test]
    fn a_deleted_friend_does_not_break_the_list() {
        let response: FriendsResponse = serde_json::from_str(
            r#"{ "data": [{ "id": 5 }, { "id": -1 }, { "id": 6191391921 }] }"#,
        )
        .unwrap();
        let ids: Vec<u64> = response.data.iter().map(|friend| friend.id).collect();
        assert_eq!(ids, [5, 0, 6_191_391_921]);
    }

    #[test]
    fn community_roles_are_read() {
        let response: GroupRolesResponse = serde_json::from_str(
            r#"{ "data": [{
                "group": { "id": 7, "name": "Builders", "description": null, "owner": null,
                           "memberCount": 42, "hasVerifiedBadge": true },
                "role": { "id": 1, "name": "Owner", "rank": 255 }
            }] }"#,
        )
        .unwrap();
        let entry = &response.data[0];
        assert_eq!(entry.group.name, "Builders");
        assert_eq!(entry.group.member_count, 42);
        assert_eq!(entry.role.name, "Owner");
    }

    #[test]
    fn online_location_is_kept() {
        let presence = Presence {
            presence_type: 2,
            last_location: "Natural Disaster Survival".to_owned(),
            ..Presence::default()
        };
        assert_eq!(presence.label(), "Natural Disaster Survival");
        assert!(presence.is_online());
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct PublicProfile {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
    #[serde(default, deserialize_with = "string_or_empty")]
    pub description: String,
    #[serde(default)]
    pub created: String,
    #[serde(rename = "hasVerifiedBadge", default)]
    pub verified: bool,
}

/// A change to how the account and another person are connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    Unfriend,
    Block,
    Unblock,
}

/// A reason on Roblox's report form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportReason {
    pub label: String,
    /// What the form sends for this reason.
    pub category: &'static str,
}

/// The account's recently played games.
#[derive(Clone, Debug, Default)]
pub struct RecentGames {
    /// In the order they were last played.
    pub ranked: Vec<GameSummary>,
    /// Older games, in the order of Roblox's Continue row.
    pub rest: Vec<GameSummary>,
}

#[derive(Deserialize)]
pub struct SearchLandingResponse {
    #[serde(default, deserialize_with = "vec_or_default")]
    pub sorts: Vec<SearchLandingSort>,
}

#[derive(Deserialize)]
pub struct SearchLandingSort {
    #[serde(rename = "sortId", default, deserialize_with = "string_or_empty")]
    pub sort_id: String,
    #[serde(default, deserialize_with = "vec_or_default")]
    pub games: Vec<GameSummary>,
}

/// Part of a profile, or `None` when the person hides it.
pub type Shared<T> = Option<T>;

/// The parts of a profile below the header. They come from separate Roblox
/// services, so each one loads and fails on its own.
#[derive(Clone, Debug, Default)]
pub struct ProfileSections {
    pub about: Load<Shared<String>>,
    pub friends: Load<Shared<Vec<ProfileFriend>>>,
    pub communities: Load<Shared<Vec<Community>>>,
    pub experiences: Load<Shared<CreatedGames>>,
    pub favorites: Load<Shared<Vec<GameSummary>>>,
    pub badges: Load<Shared<Vec<PlayerBadge>>>,
}

/// One loaded part of a profile.
#[derive(Clone, Debug)]
pub enum ProfilePart {
    Headshot(String),
    Presence(Presence),
    About(Load<Shared<String>>),
    Friends(Load<Shared<Vec<ProfileFriend>>>),
    Communities(Load<Shared<Vec<Community>>>),
    Experiences(Load<Shared<CreatedGames>>),
    Favorites(Load<Shared<Vec<GameSummary>>>),
    Badges(Load<Shared<Vec<PlayerBadge>>>),
}

#[derive(Clone, Debug)]
pub struct ProfileFriend {
    pub friend: Friend,
    pub headshot_url: Option<String>,
}

/// A community (group) someone belongs to, with their role in it.
#[derive(Clone, Debug)]
pub struct Community {
    pub id: u64,
    pub name: String,
    pub role: String,
    pub member_count: u64,
    pub verified: bool,
    pub icon_url: Option<String>,
}

/// Someone's public experiences with their visit counts, most visited first.
#[derive(Clone, Debug, Default)]
pub struct CreatedGames {
    pub games: Vec<(GameSummary, u64)>,
    /// False when there were more pages than the shell loads, so the visit
    /// total would be too low.
    pub complete: bool,
}

#[derive(Clone, Debug)]
pub struct PlayerBadge {
    pub name: String,
    pub description: String,
    pub icon_url: Option<String>,
}

#[derive(Deserialize)]
pub struct GroupRolesResponse {
    #[serde(default, deserialize_with = "vec_or_default")]
    pub data: Vec<GroupRoleEntry>,
}

#[derive(Deserialize)]
pub struct GroupRoleEntry {
    pub group: GroupResponse,
    pub role: GroupRole,
}

#[derive(Deserialize)]
pub struct GroupRole {
    #[serde(default, deserialize_with = "string_or_empty")]
    pub name: String,
}

#[derive(Deserialize)]
pub struct BadgesResponse {
    #[serde(default, deserialize_with = "vec_or_default")]
    pub data: Vec<BadgeEntry>,
}

#[derive(Deserialize)]
pub struct BadgeEntry {
    pub id: u64,
    #[serde(default, deserialize_with = "string_or_empty")]
    pub name: String,
    #[serde(rename = "displayName", default, deserialize_with = "string_or_empty")]
    pub display_name: String,
    #[serde(
        rename = "displayDescription",
        default,
        deserialize_with = "string_or_empty"
    )]
    pub description: String,
}

#[derive(Deserialize)]
pub struct CountResponse {
    #[serde(default)]
    pub count: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AvatarAsset {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "assetType")]
    pub asset_type: AvatarAssetType,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AvatarAssetType {
    pub id: u64,
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FavoriteCreator {
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FavoriteRootPlace {
    #[serde(default)]
    pub id: u64,
}

#[derive(Deserialize)]
pub struct FavoriteGameEntry {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub creator: Option<FavoriteCreator>,
    #[serde(rename = "rootPlace", default)]
    pub root_place: Option<FavoriteRootPlace>,
}

#[derive(Deserialize)]
pub struct FavoritesResponse {
    #[serde(default)]
    pub data: Vec<FavoriteGameEntry>,
    #[serde(rename = "nextPageCursor", default)]
    pub next_page_cursor: Option<String>,
}

#[derive(Deserialize)]
pub struct GameFavoriteResponse {
    #[serde(rename = "isFavorited", default)]
    pub is_favorited: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AvatarDetails {
    #[serde(default)]
    pub assets: Vec<AvatarAsset>,
    #[serde(default)]
    pub emotes: Vec<EquippedEmote>,
    #[serde(rename = "bodyColors", default)]
    pub body_colors: Option<BodyColors>,
    #[serde(default)]
    pub scales: Option<AvatarScales>,
    #[serde(rename = "playerAvatarType", default)]
    pub player_avatar_type: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct BodyColors {
    #[serde(rename = "headColorId", default)]
    pub head: u64,
    #[serde(rename = "torsoColorId", default)]
    pub torso: u64,
    #[serde(rename = "rightArmColorId", default)]
    pub right_arm: u64,
    #[serde(rename = "leftArmColorId", default)]
    pub left_arm: u64,
    #[serde(rename = "rightLegColorId", default)]
    pub right_leg: u64,
    #[serde(rename = "leftLegColorId", default)]
    pub left_leg: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AvatarScales {
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub head: f64,
    #[serde(default)]
    pub depth: f64,
    #[serde(default)]
    pub proportion: f64,
    #[serde(rename = "bodyType", default)]
    pub body_type: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AvatarBundle {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "bundleType", default)]
    pub bundle_type: String,
}

#[derive(Clone, Debug)]
pub struct AvatarBundlesBundle {
    pub bundles: Vec<AvatarBundle>,
    pub urls: HashMap<u64, String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PlatformOutfit {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "isEditable", default)]
    pub is_editable: bool,
    #[serde(rename = "outfitType", default)]
    pub outfit_type: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PlatformOutfitsBundle {
    pub outfits: Vec<PlatformOutfit>,
    pub urls: HashMap<u64, String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct EquippedEmote {
    #[serde(rename = "assetId", default)]
    pub asset_id: u64,
    #[serde(rename = "assetName", default)]
    pub asset_name: String,
    #[serde(default)]
    pub position: u64,
}

#[derive(Clone, Debug)]
pub struct ProfileBundle {
    pub profile: PublicProfile,
    pub friends: u64,
    pub followers: u64,
    pub following: u64,
    pub avatar_url: Option<String>,
    pub assets: Vec<AvatarAsset>,
    pub emotes: Vec<EquippedEmote>,
    pub body_colors: Option<BodyColors>,
    pub scales: Option<AvatarScales>,
    pub player_avatar_type: Option<String>,
    pub asset_urls: HashMap<u64, String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ChatUserData {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "displayName", alias = "display_name", default)]
    pub display_name: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ChatConversation {
    #[serde(default, deserialize_with = "string_or_empty")]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(
        rename = "participant_user_ids",
        default,
        deserialize_with = "vec_or_default"
    )]
    pub participant_user_ids: Vec<u64>,
    #[serde(rename = "user_data", default)]
    pub user_data: HashMap<String, ChatUserData>,
    #[serde(default, deserialize_with = "vec_or_default")]
    pub messages: Vec<ChatMessage>,
    #[serde(rename = "updated_at", default, deserialize_with = "string_or_empty")]
    pub updated_at: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ChatMessage {
    #[serde(default, deserialize_with = "string_or_empty")]
    pub id: String,
    #[serde(rename = "sender_user_id", alias = "senderTargetId", default)]
    pub sender_user_id: u64,
    #[serde(default)]
    pub content: String,
    #[serde(rename = "created_at", alias = "created", default)]
    pub created_at: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct InventoryEntry {
    #[serde(rename = "assetId", alias = "id", default)]
    pub asset_id: u64,
    #[serde(default, alias = "assetName", alias = "displayName")]
    pub name: String,
}

#[derive(Deserialize)]
pub struct InventoryResponse {
    #[serde(default)]
    pub data: Vec<InventoryEntry>,
}

#[derive(Clone, Debug)]
pub struct InventoryItem {
    pub asset_id: u64,
    pub name: String,
    pub asset_type: u64,
}

#[derive(Clone, Debug)]
pub struct InventoryBundle {
    pub items: Vec<InventoryItem>,
    pub urls: HashMap<u64, String>,
}
