use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::runtime::{Handle, Runtime};

use crate::models::{
    AssetThumbnail, AssetThumbnailsResponse, AuthenticatedUser, AvatarBundle, AvatarBundlesBundle,
    AvatarDetails, BadgesResponse, BatchThumbnailsResponse, BodyColors, ChatConversation,
    ChatMessage, Community, CountResponse, CreatedGames, CurrencyResponse, DetailsBundle,
    FavoriteGameEntry, FavoritesResponse, Friend, FriendsResponse, GameDetails,
    GameFavoriteResponse, GamePass, GamePassEntry, GamePassesResponse, GameSummary, GamesResponse,
    GroupBundle, GroupGameEntry, GroupGamesResponse, GroupResponse, GroupRolesResponse,
    InventoryBundle, InventoryItem, InventoryResponse, Load, MediaItem, MediaResponse,
    PlaceUniverseResponse, PlatformOutfit, PlatformOutfitsBundle, PlayerBadge, Presence,
    PresenceResponse, PrivateServersResponse, ProfileBundle, ProfileFriend, ProfilePart,
    PublicProfile, RawSort, RecentGames, Relation, ReportReason, SearchLandingResponse,
    SearchResponse, ServerJoin, ServerKind, ServerPage, ServerPlayer, ServerRow, ServersResponse,
    Shared, SocialLink, SocialLinksResponse, SortContentResponse, SortIdsResponse, SortInfo,
    SortsResponse, UsersResponse, VoiceSettingsResponse, Votes, VotesResponse,
};

const USER_AGENT: &str = if cfg!(windows) {
    "rbx2016/0.1 (Windows; local fan build)"
} else {
    "rbx2016/0.1 (Linux; Wayland; local fan build)"
};

#[derive(Debug, Clone, thiserror::Error)]
pub enum ApiError {
    #[error("network error: {0}")]
    Network(String),
    #[error("HTTP {status}: {detail}")]
    Http { status: u16, detail: String },
    #[error("invalid response: {0}")]
    Decode(String),
    #[error("no data: {0}")]
    Empty(String),
}

impl ApiError {
    pub fn user_message(&self) -> String {
        match self {
            Self::Network(_) => "Could not reach Roblox. Check your connection.".to_owned(),
            Self::Http { status: 429, .. } => {
                "Roblox is rate-limiting requests. Try again shortly.".to_owned()
            }
            Self::Http { status, .. } => format!("Roblox returned HTTP {status}."),
            Self::Decode(_) => "Roblox returned an unexpected response.".to_owned(),
            Self::Empty(_) => "Roblox returned no data.".to_owned(),
        }
    }

    pub fn detail(&self) -> String {
        self.to_string()
    }
}

#[derive(Clone)]
pub struct Api {
    client: Client,
    runtime: Arc<Runtime>,
    session_id: Arc<str>,
    /// The visitor cookie Roblox gives every browser. Blocking and reporting
    /// refuse requests without it.
    visitor: Arc<tokio::sync::OnceCell<String>>,
}

pub enum ApiEvent {
    Sorts(Result<Vec<SortInfo>, ApiError>),
    SortContent {
        sort_id: String,
        result: Result<Vec<GameSummary>, ApiError>,
    },
    Thumbnails {
        ids: Vec<u64>,
        result: Result<HashMap<u64, String>, ApiError>,
    },
    /// Live player counts by universe ID.
    PlayerCounts(Result<HashMap<u64, u64>, ApiError>),
    Search {
        query: String,
        result: Result<Vec<GameSummary>, ApiError>,
    },
    Details {
        universe_id: u64,
        result: Result<DetailsBundle, ApiError>,
    },
    PlaceGame {
        place_id: u64,
        result: Result<GameSummary, ApiError>,
    },
    RecentlyPlayed {
        user_id: u64,
        result: Result<RecentGames, ApiError>,
        /// Joins found in the runtime's logs, by universe ID.
        joins: HashMap<u64, u64>,
    },
    Authenticated {
        token: String,
        result: Result<AuthenticatedUser, ApiError>,
    },
    Friends {
        user_id: u64,
        result: Result<Vec<Friend>, ApiError>,
    },
    Presence {
        user_id: u64,
        result: Result<HashMap<u64, Presence>, ApiError>,
    },
    Robux {
        user_id: u64,
        result: Result<u64, ApiError>,
    },
    UserHeadshots {
        result: Result<HashMap<u64, String>, ApiError>,
    },
    UserAvatar {
        user_id: u64,
        result: Result<String, ApiError>,
    },
    Profile {
        user_id: u64,
        result: Result<ProfileBundle, ApiError>,
    },
    ProfilePart {
        user_id: u64,
        part: ProfilePart,
    },
    UsernameResolved {
        query: String,
        result: Result<AuthenticatedUser, ApiError>,
    },
    FriendRequest {
        user_id: u64,
        result: Result<(), ApiError>,
    },
    RelationChanged {
        user_id: u64,
        name: String,
        relation: Relation,
        result: Result<(), ApiError>,
    },
    BlockState {
        user_id: u64,
        blocked: bool,
    },
    ReportReasons(Result<Vec<ReportReason>, ApiError>),
    ReportSent {
        user_id: u64,
        result: Result<(), ApiError>,
    },
    ChatConversations(Result<Vec<ChatConversation>, ApiError>),
    ChatMessages {
        conversation_id: String,
        result: Result<Vec<ChatMessage>, ApiError>,
    },
    ChatSent {
        conversation_id: String,
        result: Result<(), ApiError>,
    },
    ChatStarted {
        user_id: u64,
        result: Result<String, ApiError>,
    },
    Inventory {
        user_id: u64,
        asset_type: u64,
        result: Result<InventoryBundle, ApiError>,
    },
    AvatarUpdated(Result<(), ApiError>),
    BodyColorsUpdated(Result<(), ApiError>),
    AvatarTypeUpdated(Result<(), ApiError>),
    ScalesUpdated(Result<(), ApiError>),
    EmotesUpdated(Result<(), ApiError>),
    AvatarBundles {
        user_id: u64,
        result: Result<AvatarBundlesBundle, ApiError>,
    },
    PlatformOutfits {
        user_id: u64,
        result: Result<PlatformOutfitsBundle, ApiError>,
    },
    OutfitEquipped(Result<(), ApiError>),
    BundleEquipped(Result<(), ApiError>),
    Favorites {
        user_id: u64,
        result: Result<Vec<GameSummary>, ApiError>,
    },
    FavoriteStatus {
        universe_id: u64,
        result: Result<bool, ApiError>,
    },
    FavoriteUpdated {
        universe_id: u64,
        is_favorited: bool,
        result: Result<(), ApiError>,
    },
    #[cfg(unix)]
    SoberAccount {
        result: Result<AuthenticatedUser, ApiError>,
    },
    Servers {
        place_id: u64,
        kind: ServerKind,
        /// Set for "Load more": the page extends the list instead of
        /// replacing it.
        append: bool,
        result: Result<ServerPage, ApiError>,
    },
    Group {
        group_id: u64,
        result: Result<GroupBundle, ApiError>,
    },
}

impl Api {
    pub fn new() -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| format!("could not start network runtime: {error}"))?;
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|error| format!("could not create HTTP client: {error}"))?;
        Ok(Self {
            client,
            runtime: Arc::new(runtime),
            session_id: Arc::from(uuid::Uuid::new_v4().to_string()),
            visitor: Arc::new(tokio::sync::OnceCell::new()),
        })
    }

    pub fn runtime_handle(&self) -> Handle {
        self.runtime.handle().clone()
    }

    pub fn spawn<F>(&self, future: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        self.runtime.spawn(future);
    }

    pub fn load_sorts(&self, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        let session = self.session_id.to_string();
        self.spawn(async move {
            let result = fetch_sorts(&client, &session).await;
            let _ = tx.send(ApiEvent::Sorts(result));
        });
    }

    pub fn load_sort_content(&self, sort_id: String, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        let session = self.session_id.to_string();
        self.spawn(async move {
            let result = fetch_sort_content(&client, &session, &sort_id).await;
            let _ = tx.send(ApiEvent::SortContent { sort_id, result });
        });
    }

    pub fn load_thumbnails(&self, ids: Vec<u64>, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_icons(&client, &ids).await;
            let _ = tx.send(ApiEvent::Thumbnails { ids, result });
        });
    }

    pub fn load_player_counts(&self, ids: Vec<u64>, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_game_summaries(&client, &ids).await.map(|games| {
                games
                    .into_iter()
                    .filter_map(|game| Some((game.universe_id, game.player_count?)))
                    .collect()
            });
            let _ = tx.send(ApiEvent::PlayerCounts(result));
        });
    }

    pub fn search(&self, query: String, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        let session = self.session_id.to_string();
        self.spawn(async move {
            let result = fetch_search(&client, &session, &query).await;
            let _ = tx.send(ApiEvent::Search { query, result });
        });
    }

    /// `token` is optional: content maturity, voice/camera support and social
    /// links need a signed-in session; everything else is public.
    pub fn load_details(
        &self,
        universe_id: u64,
        token: Option<String>,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        let session = self.session_id.to_string();
        self.spawn(async move {
            let result = fetch_details(&client, &session, universe_id, token.as_deref()).await;
            let _ = tx.send(ApiEvent::Details {
                universe_id,
                result,
            });
        });
    }

    pub fn load_servers(
        &self,
        place_id: u64,
        kind: ServerKind,
        cursor: Option<String>,
        token: Option<String>,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let append = cursor.is_some();
            let result =
                fetch_servers(&client, place_id, kind, cursor.as_deref(), token.as_deref()).await;
            let _ = tx.send(ApiEvent::Servers {
                place_id,
                kind,
                append,
                result,
            });
        });
    }

    pub fn load_group(&self, group_id: u64, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_group(&client, group_id).await;
            let _ = tx.send(ApiEvent::Group { group_id, result });
        });
    }

    /// Looks up the experience behind a place ID, for joins where only the
    /// place is known (a friend's server).
    pub fn resolve_place_game(&self, place_id: u64, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_place_game(&client, place_id).await;
            let _ = tx.send(ApiEvent::PlaceGame { place_id, result });
        });
    }

    pub fn load_recently_played(
        &self,
        token: String,
        user_id: u64,
        log_dirs: Vec<std::path::PathBuf>,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        let session = self.session_id.to_string();
        self.spawn(async move {
            let logs =
                tokio::task::spawn_blocking(move || crate::launch::read_joins(&log_dirs, user_id));
            let result = fetch_recently_played(&client, &token, &session).await;
            let _ = tx.send(ApiEvent::RecentlyPlayed {
                user_id,
                result,
                joins: logs.await.unwrap_or_default(),
            });
        });
    }

    pub fn load_account(&self, token: String, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_account(&client, &token).await;
            let _ = tx.send(ApiEvent::Authenticated { token, result });
        });
    }

    #[cfg(unix)]
    pub fn check_account(&self, token: String, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_account(&client, &token).await;
            let _ = tx.send(ApiEvent::SoberAccount { result });
        });
    }

    pub fn load_friends(&self, token: String, user_id: u64, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_friends(&client, &token, user_id).await;
            let _ = tx.send(ApiEvent::Friends { user_id, result });
        });
    }

    pub fn load_presence(
        &self,
        token: String,
        user_id: u64,
        friend_ids: Vec<u64>,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_presence(&client, &token, &friend_ids).await;
            let _ = tx.send(ApiEvent::Presence { user_id, result });
        });
    }

    pub fn load_robux(&self, token: String, user_id: u64, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_robux(&client, &token, user_id).await;
            let _ = tx.send(ApiEvent::Robux { user_id, result });
        });
    }

    pub fn load_user_headshots(&self, ids: Vec<u64>, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_user_headshots(&client, &ids).await;
            let _ = tx.send(ApiEvent::UserHeadshots { result });
        });
    }

    pub fn load_user_avatar(&self, user_id: u64, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_user_avatar(&client, user_id).await;
            let _ = tx.send(ApiEvent::UserAvatar { user_id, result });
        });
    }

    pub fn load_profile(&self, user_id: u64, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_profile(&client, user_id).await;
            let _ = tx.send(ApiEvent::Profile { user_id, result });
        });
    }

    /// The parts of a profile anyone can see. Each arrives as its own event.
    pub fn load_public_profile_parts(&self, user_id: u64, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let send = |part| {
                let _ = tx.send(ApiEvent::ProfilePart { user_id, part });
            };
            tokio::join!(
                async {
                    match fetch_user_headshots(&client, &[user_id]).await {
                        Ok(mut urls) => {
                            if let Some(url) = urls.remove(&user_id) {
                                send(ProfilePart::Headshot(url));
                            }
                        }
                        Err(error) => log::warn!("profile headshot: {}", error.detail()),
                    }
                },
                async {
                    let result = fetch_communities(&client, user_id).await;
                    send(ProfilePart::Communities(shared_state(result)));
                },
                async {
                    let result = fetch_user_games(&client, user_id).await;
                    send(ProfilePart::Experiences(shared_state(result)));
                },
                async {
                    let result = fetch_favorites(&client, user_id).await;
                    send(ProfilePart::Favorites(shared_state(result)));
                },
            );
        });
    }

    /// The parts of a profile Roblox only serves to a signed-in session.
    pub fn load_signed_in_profile_parts(
        &self,
        token: String,
        user_id: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let send = |part| {
                let _ = tx.send(ApiEvent::ProfilePart { user_id, part });
            };
            tokio::join!(
                async {
                    match fetch_presence(&client, &token, &[user_id]).await {
                        Ok(mut presence) => {
                            if let Some(presence) = presence.remove(&user_id) {
                                send(ProfilePart::Presence(presence));
                            }
                        }
                        Err(error) => log::warn!("profile presence: {}", error.detail()),
                    }
                },
                async {
                    let result = fetch_about(&client, &token, user_id).await;
                    send(ProfilePart::About(shared_state(result)));
                },
                async {
                    let result = fetch_profile_friends(&client, &token, user_id).await;
                    send(ProfilePart::Friends(shared_state(result)));
                },
                async {
                    let result = fetch_player_badges(&client, &token, user_id).await;
                    send(ProfilePart::Badges(shared_state(result)));
                },
            );
        });
    }

    pub fn resolve_username(&self, query: String, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_username(&client, &query).await;
            let _ = tx.send(ApiEvent::UsernameResolved { query, result });
        });
    }

    pub fn send_friend_request(
        &self,
        token: String,
        user_id: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = post_friend_request(&client, &token, user_id).await;
            let _ = tx.send(ApiEvent::FriendRequest { user_id, result });
        });
    }

    pub fn change_relation(
        &self,
        token: String,
        user_id: u64,
        name: String,
        relation: Relation,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let api = self.clone();
        self.spawn(async move {
            let result = post_relation(&api, &token, user_id, relation).await;
            if let Err(error) = &result {
                log::warn!("{relation:?}: {}", error.detail());
            }
            let _ = tx.send(ApiEvent::RelationChanged {
                user_id,
                name,
                relation,
                result,
            });
        });
    }

    pub fn load_block_state(
        &self,
        token: String,
        user_id: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let api = self.clone();
        self.spawn(async move {
            match fetch_blocked(&api, &token, user_id).await {
                Ok(blocked) => {
                    let _ = tx.send(ApiEvent::BlockState { user_id, blocked });
                }
                Err(error) => log::warn!("block state: {}", error.detail()),
            }
        });
    }

    pub fn load_report_reasons(&self, token: String, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_report_reasons(&client, &token).await;
            let _ = tx.send(ApiEvent::ReportReasons(result));
        });
    }

    pub fn send_report(
        &self,
        token: String,
        submitter_id: u64,
        user_id: u64,
        category: &'static str,
        comment: String,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let api = self.clone();
        self.spawn(async move {
            let body = report_body(submitter_id, user_id, category, &comment);
            let result = post_report(&api, &token, user_id, &body).await;
            if let Err(error) = &result {
                log::warn!("report: {}", error.detail());
            }
            let _ = tx.send(ApiEvent::ReportSent { user_id, result });
        });
    }

    pub fn load_chat_conversations(&self, token: String, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_chat_conversations(&client, &token).await;
            let _ = tx.send(ApiEvent::ChatConversations(result));
        });
    }

    pub fn load_chat_messages(
        &self,
        token: String,
        conversation_id: String,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_chat_messages(&client, &token, &conversation_id).await;
            let _ = tx.send(ApiEvent::ChatMessages {
                conversation_id,
                result,
            });
        });
    }

    pub fn send_chat_message(
        &self,
        token: String,
        conversation_id: String,
        message: String,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = post_chat_message(&client, &token, &conversation_id, &message).await;
            let _ = tx.send(ApiEvent::ChatSent {
                conversation_id,
                result,
            });
        });
    }

    pub fn start_chat(
        &self,
        token: String,
        owner_id: u64,
        user_id: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = post_start_chat(&client, &token, owner_id, user_id).await;
            let _ = tx.send(ApiEvent::ChatStarted { user_id, result });
        });
    }

    pub fn load_inventory(
        &self,
        token: String,
        user_id: u64,
        asset_type: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_inventory(&client, &token, user_id, asset_type).await;
            let _ = tx.send(ApiEvent::Inventory {
                user_id,
                asset_type,
                result,
            });
        });
    }

    pub fn set_avatar(
        &self,
        token: String,
        assets: Vec<crate::models::AvatarAsset>,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = post_avatar(&client, &token, &assets).await;
            let _ = tx.send(ApiEvent::AvatarUpdated(result));
        });
    }

    pub fn set_body_colors(
        &self,
        token: String,
        colors: BodyColors,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = post_body_colors(&client, &token, &colors).await;
            let _ = tx.send(ApiEvent::BodyColorsUpdated(result));
        });
    }

    pub fn set_avatar_type(
        &self,
        token: String,
        avatar_type: String,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = post_avatar_type(&client, &token, &avatar_type).await;
            let _ = tx.send(ApiEvent::AvatarTypeUpdated(result));
        });
    }

    pub fn set_scales(
        &self,
        token: String,
        height: f64,
        width: f64,
        head: f64,
        depth: f64,
        proportion: f64,
        body_type: f64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = post_scales(
                &client, &token, height, width, head, depth, proportion, body_type,
            )
            .await;
            let _ = tx.send(ApiEvent::ScalesUpdated(result));
        });
    }

    pub fn load_avatar_bundles(&self, user_id: u64, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_avatar_bundles(&client, user_id).await;
            let _ = tx.send(ApiEvent::AvatarBundles { user_id, result });
        });
    }

    pub fn load_platform_outfits(
        &self,
        token: String,
        user_id: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_platform_outfits(&client, &token, user_id).await;
            let _ = tx.send(ApiEvent::PlatformOutfits { user_id, result });
        });
    }

    pub fn equip_outfit(
        &self,
        token: String,
        outfit_id: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = equip_platform_outfit(&client, &token, outfit_id).await;
            let _ = tx.send(ApiEvent::OutfitEquipped(result));
        });
    }

    pub fn equip_bundle(
        &self,
        token: String,
        bundle_id: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = equip_avatar_bundle(&client, &token, bundle_id).await;
            let _ = tx.send(ApiEvent::BundleEquipped(result));
        });
    }

    pub fn set_emote(
        &self,
        token: String,
        asset_id: u64,
        position: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = post_emote(&client, &token, asset_id, position).await;
            let _ = tx.send(ApiEvent::EmotesUpdated(result));
        });
    }

    pub fn remove_emote(
        &self,
        token: String,
        position: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = delete_emote(&client, &token, position).await;
            let _ = tx.send(ApiEvent::EmotesUpdated(result));
        });
    }

    pub fn load_favorites(&self, user_id: u64, tx: std::sync::mpsc::Sender<ApiEvent>) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_favorites(&client, user_id).await;
            let _ = tx.send(ApiEvent::Favorites { user_id, result });
        });
    }

    pub fn load_favorite_status(
        &self,
        token: String,
        universe_id: u64,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = fetch_favorite_status(&client, &token, universe_id).await;
            let _ = tx.send(ApiEvent::FavoriteStatus {
                universe_id,
                result,
            });
        });
    }

    pub fn set_favorite(
        &self,
        token: String,
        universe_id: u64,
        is_favorited: bool,
        tx: std::sync::mpsc::Sender<ApiEvent>,
    ) {
        let client = self.client.clone();
        self.spawn(async move {
            let result = post_favorite(&client, &token, universe_id, is_favorited).await;
            let _ = tx.send(ApiEvent::FavoriteUpdated {
                universe_id,
                is_favorited,
                result,
            });
        });
    }
}

async fn fetch_sorts(client: &Client, session: &str) -> Result<Vec<SortInfo>, ApiError> {
    let response: SortsResponse = get_json(
        client,
        "https://apis.roblox.com/explore-api/v1/get-sorts",
        &[
            ("sessionId", session.to_owned()),
            ("device", "console".to_owned()),
            ("country", "all".to_owned()),
        ],
    )
    .await?;

    let mut sorts: Vec<SortInfo> = response
        .sorts
        .into_iter()
        .filter(|sort: &RawSort| sort.content_type == "Games" && sort.treatment_type == "Carousel")
        .map(|sort| SortInfo {
            display_name: if sort.display_name.is_empty() {
                sort.sort_id.clone()
            } else {
                sort.display_name
            },
            sort_id: sort.sort_id,
        })
        .collect();

    // The five carousel rows above are the front-page charts. The genre
    // sorts are a separate endpoint; the old shell exposed them alongside
    // the main rows, so add them after the carousels instead of silently
    // dropping every other browsing category.
    if let Ok(genre_ids) = fetch_sort_ids(client).await {
        const GENRES: &[(&str, &str)] = &[
            ("action", "Action"),
            ("adventure", "Adventure"),
            ("entertainment", "Entertainment"),
            ("obby_and_platformer", "Obby & Platformer"),
            ("party_and_casual", "Party & Casual"),
            ("puzzle", "Puzzle"),
            ("rpg", "RPG"),
            ("roleplay_and_avatar_sim", "Roleplay & Avatar Sim"),
            ("shooter", "Shooter"),
            ("shopping", "Shopping"),
            ("simulation", "Simulation"),
            ("sports_and_racing", "Sports & Racing"),
            ("strategy", "Strategy"),
            ("survival", "Survival"),
        ];
        for (key, label) in GENRES {
            if let Some(sort_id) = genre_ids.genre_to_sort_id.get(*key) {
                sorts.push(SortInfo {
                    sort_id: sort_id.clone(),
                    display_name: (*label).to_owned(),
                });
            }
        }
    }

    if sorts.is_empty() {
        return Err(ApiError::Empty("no game sorts returned".to_owned()));
    }
    Ok(sorts)
}

async fn fetch_sort_ids(client: &Client) -> Result<SortIdsResponse, ApiError> {
    get_json(
        client,
        "https://apis.roblox.com/explore-api/v1/get-sort-ids",
        &[],
    )
    .await
}

async fn fetch_sort_content(
    client: &Client,
    session: &str,
    sort_id: &str,
) -> Result<Vec<GameSummary>, ApiError> {
    let response: SortContentResponse = get_json(
        client,
        "https://apis.roblox.com/explore-api/v1/get-sort-content",
        &[
            ("sessionId", session.to_owned()),
            ("sortId", sort_id.to_owned()),
            ("device", "console".to_owned()),
        ],
    )
    .await?;
    Ok(response
        .games
        .into_iter()
        .filter(GameSummary::is_game)
        .collect())
}

async fn fetch_search(
    client: &Client,
    session: &str,
    query: &str,
) -> Result<Vec<GameSummary>, ApiError> {
    let response: SearchResponse = get_json(
        client,
        "https://apis.roblox.com/search-api/omni-search",
        &[
            ("searchQuery", query.to_owned()),
            ("sessionId", session.to_owned()),
            ("pageToken", String::new()),
            ("pageType", "all".to_owned()),
        ],
    )
    .await?;

    let mut seen = HashSet::new();
    let mut games = Vec::new();
    for group in response.search_results {
        for game in group.contents {
            if game.is_game() && seen.insert(game.universe_id) {
                games.push(game);
            }
        }
    }
    Ok(games)
}

async fn fetch_icons(client: &Client, ids: &[u64]) -> Result<HashMap<u64, String>, ApiError> {
    let mut result = HashMap::new();
    for chunk in ids.chunks(50) {
        let id_list = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let response: AssetThumbnailsResponse = get_json(
            client,
            "https://thumbnails.roblox.com/v1/games/icons",
            &[
                ("universeIds", id_list),
                ("size", "512x512".to_owned()),
                ("format", "Png".to_owned()),
                ("isCircular", "false".to_owned()),
            ],
        )
        .await?;
        for entry in response.data {
            if entry.state == "Completed"
                && let Some(url) = entry.image_url
            {
                result.insert(entry.target_id, url);
            }
        }
    }
    Ok(result)
}

async fn fetch_asset_icon_urls(client: &Client, ids: &[u64]) -> HashMap<u64, String> {
    let mut result = HashMap::new();
    for chunk in ids.chunks(50) {
        let id_list = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let response: AssetThumbnailsResponse = match get_json(
            client,
            "https://thumbnails.roblox.com/v1/assets",
            &[
                ("assetIds", id_list),
                ("size", "420x420".to_owned()),
                ("format", "Png".to_owned()),
            ],
        )
        .await
        {
            Ok(response) => response,
            Err(_) => continue,
        };
        for entry in response.data {
            if entry.state == "Completed"
                && let Some(url) = entry.image_url
            {
                result.insert(entry.target_id, url);
            }
        }
    }
    result
}

async fn fetch_details(
    client: &Client,
    session: &str,
    universe_id: u64,
    token: Option<&str>,
) -> Result<DetailsBundle, ApiError> {
    let id = universe_id.to_string();
    let details_query = [("universeIds", id.clone())];
    let votes_query = [("universeIds", id.clone())];
    let media_url = format!("https://games.roblox.com/v2/games/{universe_id}/media");
    let empty_query: [(&str, String); 0] = [];
    let icon_ids = [universe_id];
    let (details_res, votes_res, media_res, icons_res, passes, extras) = tokio::join!(
        get_json::<GamesResponse>(client, "https://games.roblox.com/v1/games", &details_query,),
        get_json::<VotesResponse>(
            client,
            "https://games.roblox.com/v1/games/votes",
            &votes_query,
        ),
        get_json::<MediaResponse>(client, &media_url, &empty_query),
        fetch_icons(client, &icon_ids),
        fetch_game_passes(client, universe_id, token),
        fetch_signed_in_extras(client, universe_id, token),
    );

    let details: GameDetails =
        details_res?.data.into_iter().next().ok_or_else(|| {
            ApiError::Empty(format!("no game details for universe {universe_id}"))
        })?;

    let mut warnings = Vec::new();
    let votes = match votes_res {
        Ok(response) => response.data.first().map(|entry| Votes {
            up_votes: entry.up_votes,
            down_votes: entry.down_votes,
        }),
        Err(error) => {
            warnings.push(format!("Votes unavailable: {}", error.user_message()));
            None
        }
    };

    let media_assets = match media_res {
        Ok(response) => response
            .data
            .into_iter()
            .filter(|asset| asset.asset_type == "Image" && asset.image_id > 0)
            .take(6)
            .collect::<Vec<_>>(),
        Err(error) => {
            warnings.push(format!("Media unavailable: {}", error.user_message()));
            Vec::new()
        }
    };

    let media_urls = if media_assets.is_empty() {
        HashMap::new()
    } else {
        match fetch_asset_thumbnails(
            client,
            &media_assets
                .iter()
                .map(|asset| asset.image_id)
                .collect::<Vec<_>>(),
        )
        .await
        {
            Ok(urls) => urls,
            Err(error) => {
                warnings.push(format!(
                    "Media thumbnails unavailable: {}",
                    error.user_message()
                ));
                HashMap::new()
            }
        }
    };

    let media = media_assets
        .into_iter()
        .map(|asset| MediaItem {
            asset_id: asset.image_id,
            url: media_urls.get(&asset.image_id).cloned(),
            alt_text: asset.alt_text,
        })
        .collect();

    let thumbnail_url = match icons_res {
        Ok(icons) => icons.get(&universe_id).cloned(),
        Err(error) => {
            warnings.push(format!("Game icon unavailable: {}", error.user_message()));
            None
        }
    };

    let passes = passes.unwrap_or_else(|error| {
        warnings.push(format!("Store unavailable: {}", error.user_message()));
        Vec::new()
    });

    // Signed out (or if the guidelines service fails), the search index
    // still carries the maturity label for the experience.
    let maturity = match extras.maturity {
        Some(maturity) => Some(maturity),
        None => fetch_search_maturity(client, session, &details.name, universe_id).await,
    };

    Ok(DetailsBundle {
        details,
        votes,
        thumbnail_url,
        media,
        warnings,
        passes,
        social_links: extras.social_links,
        maturity,
        maturity_descriptors: extras.maturity_descriptors,
        voice: extras.voice,
        camera: extras.camera,
    })
}

/// For-sale game passes with their icons. With the session cookie Roblox
/// also says which passes the account owns.
async fn fetch_game_passes(
    client: &Client,
    universe_id: u64,
    token: Option<&str>,
) -> Result<Vec<GamePass>, ApiError> {
    let url = format!("https://apis.roblox.com/game-passes/v1/universes/{universe_id}/game-passes");
    let response: GamePassesResponse = get_json_inner(
        client,
        &url,
        &[
            ("passView", "Full".to_owned()),
            ("pageSize", "50".to_owned()),
        ],
        token,
    )
    .await?;
    let signed_in = token.is_some();
    let passes: Vec<GamePassEntry> = response
        .game_passes
        .into_iter()
        .filter(|pass| pass.is_for_sale && pass.price.is_some())
        .collect();
    if passes.is_empty() {
        return Ok(Vec::new());
    }

    let id_list = passes
        .iter()
        .map(|pass| pass.id.to_string())
        .collect::<Vec<_>>()
        .join(",");
    // Icons are cosmetic: a failed lookup leaves the placeholder ticket.
    let icons: HashMap<u64, String> = match get_json::<AssetThumbnailsResponse>(
        client,
        "https://thumbnails.roblox.com/v1/game-passes",
        &[
            ("gamePassIds", id_list),
            ("size", "150x150".to_owned()),
            ("format", "Png".to_owned()),
        ],
    )
    .await
    {
        Ok(response) => response
            .data
            .into_iter()
            .filter(|thumb| thumb.state == "Completed")
            .filter_map(|thumb| thumb.image_url.map(|url| (thumb.target_id, url)))
            .collect(),
        Err(error) => {
            log::warn!("game pass icons: {}", error.detail());
            HashMap::new()
        }
    };

    Ok(passes
        .into_iter()
        .map(|pass| GamePass {
            id: pass.id,
            name: if pass.display_name.trim().is_empty() {
                pass.name
            } else {
                pass.display_name
            },
            price: pass.price.unwrap_or(0),
            icon_url: icons.get(&pass.id).cloned(),
            description: pass.description.trim().to_owned(),
            owned: signed_in && pass.is_owned,
        })
        .collect())
}

#[derive(Default)]
struct SignedInExtras {
    maturity: Option<String>,
    maturity_descriptors: Vec<String>,
    voice: Option<bool>,
    camera: Option<bool>,
    social_links: Vec<SocialLink>,
}

/// Details Roblox only serves to a signed-in session. Each part is optional;
/// a failure just leaves that row blank.
async fn fetch_signed_in_extras(
    client: &Client,
    universe_id: u64,
    token: Option<&str>,
) -> SignedInExtras {
    let Some(token) = token else {
        return SignedInExtras::default();
    };
    let social_url = format!("https://games.roblox.com/v1/games/{universe_id}/social-links/list");
    let voice_url = format!("https://voice.roblox.com/v1/settings/universe/{universe_id}");
    let guidelines_body = serde_json::json!({ "universeId": universe_id });
    let (social, voice, guidelines) = tokio::join!(
        get_json_cookie::<SocialLinksResponse>(client, &social_url, token, &[]),
        get_json_cookie::<VoiceSettingsResponse>(client, &voice_url, token, &[]),
        post_json_cookie_csrf::<serde_json::Value>(
            client,
            "https://apis.roblox.com/experience-guidelines-service/v1beta1/detailed-guidelines",
            token,
            &guidelines_body,
        ),
    );

    let social_links = match social {
        Ok(response) => response
            .data
            .into_iter()
            .filter(|link| link.url.starts_with("https://"))
            .collect(),
        Err(error) => {
            log::warn!("social links: {}", error.detail());
            Vec::new()
        }
    };
    let (voice, camera) = match voice {
        Ok(settings) => (Some(settings.voice), Some(settings.camera)),
        Err(error) => {
            log::warn!("voice settings: {}", error.detail());
            (None, None)
        }
    };
    let (maturity, maturity_descriptors) = match guidelines {
        Ok(value) => (
            maturity_from_guidelines(&value),
            descriptors_from_guidelines(&value),
        ),
        Err(error) => {
            log::warn!("experience guidelines: {}", error.detail());
            (None, Vec::new())
        }
    };
    SignedInExtras {
        maturity,
        maturity_descriptors,
        voice,
        camera,
        social_links,
    }
}

/// Pulls the short maturity label ("Minimal", "Mild", ...) out of the
/// experience guidelines response. The label sits on the
/// `ageRecommendation` object; `contentMaturity` is the fallback.
fn maturity_from_guidelines(value: &serde_json::Value) -> Option<String> {
    fn find<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
        match value {
            serde_json::Value::Object(map) => map
                .get(key)
                .or_else(|| map.values().find_map(|child| find(child, key))),
            serde_json::Value::Array(items) => items.iter().find_map(|child| find(child, key)),
            _ => None,
        }
    }
    if let Some(name) = find(value, "ageRecommendation")
        .and_then(|recommendation| recommendation.get("displayName"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return Some(strip_maturity_prefix(name));
    }
    find(value, "contentMaturity")
        .and_then(serde_json::Value::as_str)
        .and_then(capitalize_maturity)
}

/// The content descriptors listed under the maturity label ("Violence",
/// "Blood", ...). Roblox nests them as `descriptorUsages`; descriptors
/// marked as not present are skipped.
fn descriptors_from_guidelines(value: &serde_json::Value) -> Vec<String> {
    fn find_usages(value: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
        match value {
            serde_json::Value::Object(map) => map
                .get("descriptorUsages")
                .and_then(serde_json::Value::as_array)
                .or_else(|| map.values().find_map(find_usages)),
            serde_json::Value::Array(items) => items.iter().find_map(find_usages),
            _ => None,
        }
    }
    let text = |value: Option<&serde_json::Value>| {
        value
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let mut descriptors: Vec<String> = Vec::new();
    for usage in find_usages(value).into_iter().flatten() {
        if usage.get("contains").and_then(serde_json::Value::as_bool) == Some(false) {
            continue;
        }
        let name = text(usage.get("descriptor").and_then(|d| d.get("displayName")))
            .or_else(|| text(usage.get("displayName")))
            .or_else(|| text(usage.get("descriptorDisplayName")))
            .or_else(|| text(usage.get("name")).and_then(|name| capitalize_maturity(&name)));
        if let Some(name) = name
            && !descriptors.contains(&name)
        {
            descriptors.push(name);
        }
    }
    descriptors
}

fn strip_maturity_prefix(label: &str) -> String {
    label
        .strip_prefix("Maturity:")
        .unwrap_or(label)
        .trim()
        .to_owned()
}

fn capitalize_maturity(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let mut chars = raw.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

/// Looks the experience up in public search to read its maturity label.
async fn fetch_search_maturity(
    client: &Client,
    session: &str,
    name: &str,
    universe_id: u64,
) -> Option<String> {
    if name.trim().is_empty() {
        return None;
    }
    let response: serde_json::Value = get_json(
        client,
        "https://apis.roblox.com/search-api/omni-search",
        &[
            ("searchQuery", name.to_owned()),
            ("sessionId", session.to_owned()),
            ("pageToken", String::new()),
            ("pageType", "all".to_owned()),
        ],
    )
    .await
    .map_err(|error| log::warn!("maturity search: {}", error.detail()))
    .ok()?;
    let entry = response
        .get("searchResults")?
        .as_array()?
        .iter()
        .filter_map(|group| group.get("contents")?.as_array())
        .flatten()
        .find(|game| {
            game.get("universeId").and_then(serde_json::Value::as_u64) == Some(universe_id)
        })?;
    if let Some(label) = entry
        .get("ageRecommendationDisplayName")
        .and_then(serde_json::Value::as_str)
        .filter(|label| !label.trim().is_empty())
    {
        return Some(strip_maturity_prefix(label));
    }
    entry
        .get("contentMaturity")
        .and_then(serde_json::Value::as_str)
        .and_then(capitalize_maturity)
}

/// One page of a server list for the Servers popup. Friends' and private
/// servers need the session; public servers are open to anyone.
async fn fetch_servers(
    client: &Client,
    place_id: u64,
    kind: ServerKind,
    cursor: Option<&str>,
    token: Option<&str>,
) -> Result<ServerPage, ApiError> {
    let mut query = vec![("limit", "25".to_owned())];
    if let Some(cursor) = cursor {
        query.push(("cursor", cursor.to_owned()));
    }
    let player = |player: ServerPlayer| {
        let name = if player.display_name.trim().is_empty() {
            player.name
        } else {
            player.display_name
        };
        (player.id, name)
    };
    let (rows, next_cursor) = match kind {
        ServerKind::Public | ServerKind::Friends => {
            let path = if kind == ServerKind::Public {
                query.push(("sortOrder", "Desc".to_owned()));
                query.push(("excludeFullGames", "false".to_owned()));
                "Public"
            } else {
                "Friend"
            };
            let url = format!("https://games.roblox.com/v1/games/{place_id}/servers/{path}");
            let response: ServersResponse = get_json_inner(client, &url, &query, token).await?;
            let rows = response
                .data
                .into_iter()
                .filter(|server| !server.id.is_empty())
                .map(|server| ServerRow {
                    key: server.id.clone(),
                    name: None,
                    owner: None,
                    owner_id: 0,
                    playing: server.playing.max(server.players.len() as u64),
                    max_players: server.max_players,
                    ping: server
                        .ping
                        .filter(|ping| ping.is_finite() && *ping >= 0.0)
                        .map(|ping| ping.round() as u32),
                    players: server.players.into_iter().map(player).collect(),
                    player_tokens: server.player_tokens,
                    join: ServerJoin::Instance(server.id),
                })
                .collect::<Vec<_>>();
            (rows, response.next_page_cursor)
        }
        ServerKind::Private => {
            let url = format!("https://games.roblox.com/v1/games/{place_id}/private-servers");
            let response: PrivateServersResponse =
                get_json_inner(client, &url, &query, token).await?;
            let rows = response
                .data
                .into_iter()
                .map(|server| {
                    let players: Vec<(u64, String)> =
                        server.players.into_iter().map(player).collect();
                    let owner = server.owner.map(player);
                    ServerRow {
                        key: server.vip_server_id.to_string(),
                        name: Some(server.name).filter(|name| !name.trim().is_empty()),
                        owner_id: owner.as_ref().map(|(id, _)| *id).unwrap_or(0),
                        owner: owner.map(|(_, name)| name),
                        playing: server.playing.unwrap_or(players.len() as u64),
                        max_players: server.max_players,
                        ping: None,
                        players,
                        player_tokens: Vec::new(),
                        join: match server.access_code {
                            Some(code) if !code.trim().is_empty() => ServerJoin::AccessCode(code),
                            _ => ServerJoin::Unavailable,
                        },
                    }
                })
                .collect::<Vec<_>>();
            (rows, response.next_page_cursor)
        }
    };

    let ids: Vec<u64> = rows
        .iter()
        .flat_map(|row| {
            row.players
                .iter()
                .map(|(id, _)| *id)
                .chain(std::iter::once(row.owner_id))
        })
        .filter(|id| *id > 0)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let tokens: Vec<String> = rows
        .iter()
        .flat_map(|row| row.player_tokens.iter().cloned())
        .filter(|token| !token.is_empty())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    log::debug!(
        "servers ({kind:?}): {} rows, {} named players, {} player tokens",
        rows.len(),
        ids.len(),
        tokens.len()
    );
    // Faces are cosmetic: a failed lookup leaves the default picture.
    let (headshots, token_headshots) = tokio::join!(
        async {
            if ids.is_empty() {
                return HashMap::new();
            }
            fetch_user_headshots(client, &ids)
                .await
                .unwrap_or_else(|error| {
                    log::warn!("server headshots: {}", error.detail());
                    HashMap::new()
                })
        },
        fetch_token_headshots(client, &tokens),
    );
    Ok(ServerPage {
        rows,
        next_cursor: next_cursor.filter(|cursor| !cursor.is_empty()),
        headshots,
        token_headshots,
    })
}

/// Resolves public-server player tokens to headshot URLs through the
/// thumbnails batch endpoint, the way the Roblox website does.
async fn fetch_token_headshots(client: &Client, tokens: &[String]) -> HashMap<String, String> {
    let mut result = HashMap::new();
    // The batch endpoint takes up to 100 requests at a time.
    for chunk in tokens.chunks(100) {
        let body = serde_json::Value::Array(
            chunk
                .iter()
                .map(|token| {
                    serde_json::json!({
                        "requestId": token,
                        "token": token,
                        "type": "AvatarHeadShot",
                        "size": "150x150",
                        "format": "png",
                        "isCircular": false,
                    })
                })
                .collect(),
        );
        match post_json_public::<BatchThumbnailsResponse>(
            client,
            "https://thumbnails.roblox.com/v1/batch",
            &body,
        )
        .await
        {
            Ok(response) => result.extend(response.data.into_iter().filter_map(|thumb| {
                (thumb.state == "Completed")
                    .then_some(thumb.image_url)
                    .flatten()
                    .map(|url| (thumb.request_id, url))
            })),
            Err(error) => log::warn!("server player headshots: {}", error.detail()),
        }
    }
    result
}

/// A community's page for the developer popup: its info, icon and public
/// experiences.
async fn fetch_group(client: &Client, group_id: u64) -> Result<GroupBundle, ApiError> {
    let group_url = format!("https://groups.roblox.com/v1/groups/{group_id}");
    let games_url = format!("https://games.roblox.com/v2/groups/{group_id}/games");
    let empty: [(&str, String); 0] = [];
    let games_query = [
        ("accessFilter", "Public".to_owned()),
        ("limit", "50".to_owned()),
        ("sortOrder", "Desc".to_owned()),
    ];
    let icon_query = [
        ("groupIds", group_id.to_string()),
        ("size", "150x150".to_owned()),
        ("format", "Png".to_owned()),
    ];
    let (group, games, icon) = tokio::join!(
        get_json::<GroupResponse>(client, &group_url, &empty),
        get_json::<GroupGamesResponse>(client, &games_url, &games_query),
        get_json::<AssetThumbnailsResponse>(
            client,
            "https://thumbnails.roblox.com/v1/groups/icons",
            &icon_query,
        ),
    );
    let group = group?;
    let games = games.map(|response| response.data).unwrap_or_else(|error| {
        log::warn!("group games: {}", error.detail());
        Vec::new()
    });
    let icon_url = icon.ok().and_then(|response| {
        response
            .data
            .into_iter()
            .find(|thumb| thumb.state == "Completed")
            .and_then(|thumb| thumb.image_url)
    });
    let owner = group.owner;
    let games = created_games(games, &group.name);
    Ok(GroupBundle {
        id: group.id.max(group_id),
        name: group.name,
        description: group.description.trim().to_owned(),
        member_count: group.member_count,
        verified: group.verified,
        owner_id: owner.as_ref().map(|owner| owner.user_id).unwrap_or(0),
        owner_name: owner
            .map(|owner| {
                if owner.display_name.trim().is_empty() {
                    owner.username
                } else {
                    owner.display_name
                }
            })
            .unwrap_or_default(),
        icon_url,
        games,
    })
}

/// Experiences with their visit counts, most visited first.
fn created_games(entries: Vec<GroupGameEntry>, creator: &str) -> Vec<(GameSummary, u64)> {
    let mut games: Vec<(GameSummary, u64)> = entries
        .into_iter()
        .filter_map(|game| {
            let place = game.root_place.map(|place| place.id).filter(|id| *id > 0)?;
            Some((
                GameSummary {
                    universe_id: game.id,
                    root_place_id: place,
                    name: game.name,
                    player_count: None,
                    up_votes: 0,
                    down_votes: 0,
                    is_sponsored: false,
                    creator_name: creator.to_owned(),
                    genre_l1: String::new(),
                    content_type: String::new(),
                },
                game.visits,
            ))
        })
        .collect();
    games.sort_by_key(|game| std::cmp::Reverse(game.1));
    games
}

/// The public experiences a person made, up to 200.
async fn fetch_user_games(client: &Client, user_id: u64) -> Result<CreatedGames, ApiError> {
    let url = format!("https://games.roblox.com/v2/users/{user_id}/games");
    let mut entries = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..4 {
        let mut query = vec![
            ("accessFilter", "Public".to_owned()),
            ("limit", "50".to_owned()),
            ("sortOrder", "Desc".to_owned()),
        ];
        if let Some(cursor) = &cursor {
            query.push(("cursor", cursor.clone()));
        }
        let response: GroupGamesResponse = get_json(client, &url, &query).await?;
        entries.extend(response.data);
        cursor = response.next_page_cursor.filter(|next| !next.is_empty());
        if cursor.is_none() {
            break;
        }
    }
    Ok(CreatedGames {
        games: created_games(entries, ""),
        complete: cursor.is_none(),
    })
}

/// The communities a person is in, in the order Roblox lists them.
async fn fetch_communities(client: &Client, user_id: u64) -> Result<Vec<Community>, ApiError> {
    let response: GroupRolesResponse = get_json(
        client,
        &format!("https://groups.roblox.com/v1/users/{user_id}/groups/roles"),
        &[],
    )
    .await?;
    let ids: Vec<u64> = response.data.iter().map(|entry| entry.group.id).collect();
    let icons = fetch_icon_urls(
        client,
        "https://thumbnails.roblox.com/v1/groups/icons",
        "groupIds",
        &ids,
    )
    .await;
    Ok(response
        .data
        .into_iter()
        .map(|entry| Community {
            id: entry.group.id,
            icon_url: icons.get(&entry.group.id).cloned(),
            name: entry.group.name,
            role: entry.role.name,
            member_count: entry.group.member_count,
            verified: entry.group.verified,
        })
        .collect())
}

/// The bio on someone's profile. The public users endpoint no longer
/// returns it, so it comes from the service behind the profile page.
async fn fetch_about(client: &Client, token: &str, user_id: u64) -> Result<String, ApiError> {
    let value: serde_json::Value = post_json_cookie_csrf(
        client,
        "https://apis.roblox.com/profile-platform-api/v1/profiles/get",
        token,
        &serde_json::json!({
            "profileId": user_id.to_string(),
            "profileType": "User",
            "components": [{ "component": "About" }],
        }),
    )
    .await?;
    Ok(about_text(&value))
}

fn about_text(value: &serde_json::Value) -> String {
    value
        .pointer("/components/About/description")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

async fn fetch_profile_friends(
    client: &Client,
    token: &str,
    user_id: u64,
) -> Result<Vec<ProfileFriend>, ApiError> {
    let friends = fetch_friends(client, token, user_id).await?;
    let ids: Vec<u64> = friends.iter().map(|friend| friend.id).collect();
    // Faces are cosmetic: a failed lookup leaves the default picture.
    let headshots = fetch_user_headshots(client, &ids)
        .await
        .unwrap_or_else(|error| {
            log::warn!("profile friend headshots: {}", error.detail());
            HashMap::new()
        });
    Ok(friends
        .into_iter()
        .map(|friend| ProfileFriend {
            headshot_url: headshots.get(&friend.id).cloned(),
            friend,
        })
        .collect())
}

/// The latest badges a person earned in experiences.
async fn fetch_player_badges(
    client: &Client,
    token: &str,
    user_id: u64,
) -> Result<Vec<PlayerBadge>, ApiError> {
    let response: BadgesResponse = get_json_cookie(
        client,
        &format!("https://badges.roblox.com/v1/users/{user_id}/badges"),
        token,
        &[("limit", "50".to_owned()), ("sortOrder", "Desc".to_owned())],
    )
    .await?;
    let ids: Vec<u64> = response.data.iter().map(|badge| badge.id).collect();
    let icons = fetch_icon_urls(
        client,
        "https://thumbnails.roblox.com/v1/badges/icons",
        "badgeIds",
        &ids,
    )
    .await;
    Ok(response
        .data
        .into_iter()
        .map(|badge| PlayerBadge {
            icon_url: icons.get(&badge.id).cloned(),
            name: if badge.display_name.trim().is_empty() {
                badge.name
            } else {
                badge.display_name
            },
            description: badge.description.trim().to_owned(),
        })
        .collect())
}

/// 150x150 icons from one of the thumbnail endpoints. Icons are cosmetic, so
/// a failed batch is only logged.
async fn fetch_icon_urls(
    client: &Client,
    url: &str,
    id_parameter: &str,
    ids: &[u64],
) -> HashMap<u64, String> {
    let mut result = HashMap::new();
    for chunk in ids.chunks(50) {
        let id_list = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        match get_json::<AssetThumbnailsResponse>(
            client,
            url,
            &[
                (id_parameter, id_list),
                ("size", "150x150".to_owned()),
                ("format", "Png".to_owned()),
            ],
        )
        .await
        {
            Ok(response) => result.extend(
                response
                    .data
                    .into_iter()
                    .filter(|thumb| thumb.state == "Completed")
                    .filter_map(|thumb| Some((thumb.target_id, thumb.image_url?))),
            ),
            Err(error) => log::warn!("{url}: {}", error.detail()),
        }
    }
    result
}

async fn fetch_asset_thumbnails(
    client: &Client,
    ids: &[u64],
) -> Result<HashMap<u64, String>, ApiError> {
    let id_list = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    let response: AssetThumbnailsResponse = get_json(
        client,
        "https://thumbnails.roblox.com/v1/assets",
        &[
            ("assetIds", id_list),
            ("size", "768x432".to_owned()),
            ("format", "Png".to_owned()),
        ],
    )
    .await?;
    Ok(response
        .data
        .into_iter()
        .filter_map(|thumb: AssetThumbnail| {
            if thumb.state == "Completed" {
                thumb.image_url.map(|url| (thumb.target_id, url))
            } else {
                None
            }
        })
        .collect())
}

async fn fetch_place_universe(client: &Client, place_id: u64) -> Result<u64, ApiError> {
    let response: PlaceUniverseResponse = get_json(
        client,
        &format!("https://apis.roblox.com/universes/v1/places/{place_id}/universe"),
        &[],
    )
    .await?;
    if response.universe_id == 0 {
        return Err(ApiError::Empty(format!("no universe for place {place_id}")));
    }
    Ok(response.universe_id)
}

async fn fetch_place_game(client: &Client, place_id: u64) -> Result<GameSummary, ApiError> {
    let universe_id = fetch_place_universe(client, place_id).await?;
    fetch_game_summaries(client, &[universe_id])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::Empty(format!("no game details for universe {universe_id}")))
}

async fn fetch_game_summaries(
    client: &Client,
    universe_ids: &[u64],
) -> Result<Vec<GameSummary>, ApiError> {
    let mut games = Vec::new();
    for chunk in universe_ids.chunks(50) {
        let ids = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let response: GamesResponse = get_json(
            client,
            "https://games.roblox.com/v1/games",
            &[("universeIds", ids)],
        )
        .await?;
        games.extend(response.data.into_iter().map(|details| GameSummary {
            universe_id: details.id,
            root_place_id: details.root_place_id,
            name: details.name,
            player_count: Some(details.playing),
            up_votes: 0,
            down_votes: 0,
            is_sponsored: false,
            creator_name: details.creator.name,
            genre_l1: String::new(),
            content_type: "Game".to_owned(),
        }));
    }
    Ok(games)
}

/// Topic ID of the "Continue" row on the Roblox home page.
const CONTINUE_TOPIC_ID: u64 = 100000003;

/// The games the account played last, in order, then the rest of its Continue
/// row. Roblox sorts that row by its own ranking, not by when games were
/// played.
async fn fetch_recently_played(
    client: &Client,
    token: &str,
    session: &str,
) -> Result<RecentGames, ApiError> {
    let (ranked, continue_row) = tokio::join!(
        fetch_recently_visited(client, token, session),
        fetch_continue_row(client, token, session),
    );
    let ranked = match ranked {
        Ok(ranked) => ranked,
        Err(error) => {
            log::warn!("recently visited games: {}", error.detail());
            Vec::new()
        }
    };
    let rest = match continue_row {
        Err(error) if !ranked.is_empty() => {
            log::warn!("continue row: {}", error.detail());
            Vec::new()
        }
        result => result?,
    };
    Ok(RecentGames { ranked, rest })
}

/// The "Recently Visited" list of Roblox's search page.
async fn fetch_recently_visited(
    client: &Client,
    token: &str,
    session: &str,
) -> Result<Vec<GameSummary>, ApiError> {
    let response: SearchLandingResponse = get_json_cookie(
        client,
        "https://apis.roblox.com/search-landing-page-api/v1",
        token,
        &[("sessionId", session.to_owned())],
    )
    .await?;
    Ok(response
        .sorts
        .into_iter()
        .filter(|sort| sort.sort_id == "RecentlyVisited")
        .flat_map(|sort| sort.games)
        .filter(GameSummary::is_game)
        .collect())
}

/// The account's "Continue" row from the Roblox home page recommendations.
async fn fetch_continue_row(
    client: &Client,
    token: &str,
    session: &str,
) -> Result<Vec<GameSummary>, ApiError> {
    let value: serde_json::Value = post_json_cookie_csrf(
        client,
        "https://apis.roblox.com/discovery-api/omni-recommendation",
        token,
        &serde_json::json!({
            "pageType": "Home",
            "sessionId": session,
            "supportedTreatmentTypes": ["SortlessGrid"],
        }),
    )
    .await?;
    let (ids, mut games) = parse_continue_sort(&value);
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let missing: Vec<u64> = ids
        .iter()
        .copied()
        .filter(|id| !games.contains_key(id))
        .collect();
    if !missing.is_empty() {
        match fetch_game_summaries(client, &missing).await {
            Ok(found) => {
                games.extend(found.into_iter().map(|game| (game.universe_id, game)));
            }
            Err(error) => log::warn!(
                "Could not load names for recently played games: {}",
                error.detail()
            ),
        }
    }
    Ok(ids
        .into_iter()
        .filter_map(|id| games.remove(&id))
        .filter(GameSummary::is_game)
        .collect())
}

/// Returns the universe IDs of the Continue row in display order, plus any
/// game metadata the response already carried.
fn parse_continue_sort(value: &serde_json::Value) -> (Vec<u64>, HashMap<u64, GameSummary>) {
    let as_u64 = |value: &serde_json::Value| {
        value
            .as_u64()
            .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
    };
    let sorts = value
        .get("sorts")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let sort = sorts.iter().find(|sort| {
        sort.get("topicId").and_then(as_u64) == Some(CONTINUE_TOPIC_ID)
            || sort
                .get("topic")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|topic| topic.eq_ignore_ascii_case("continue"))
    });
    let mut ids = Vec::new();
    if let Some(list) = sort
        .and_then(|sort| sort.get("recommendationList"))
        .and_then(serde_json::Value::as_array)
    {
        for entry in list {
            let is_game = entry
                .get("contentType")
                .and_then(serde_json::Value::as_str)
                .is_none_or(|kind| kind.eq_ignore_ascii_case("game"));
            if let Some(id) = entry.get("contentId").and_then(as_u64)
                && is_game
                && id > 0
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
    }

    let mut games = HashMap::new();
    if let Some(metadata) = value
        .get("contentMetadata")
        .and_then(|metadata| metadata.get("Game"))
        .and_then(serde_json::Value::as_object)
    {
        for id in &ids {
            if let Some(entry) = metadata.get(&id.to_string())
                && let Ok(game) = serde_json::from_value::<GameSummary>(entry.clone())
                && game.root_place_id > 0
            {
                games.insert(*id, game);
            }
        }
    }
    (ids, games)
}

async fn fetch_account(client: &Client, token: &str) -> Result<AuthenticatedUser, ApiError> {
    get_json_cookie(
        client,
        "https://users.roblox.com/v1/users/authenticated",
        token,
        &[],
    )
    .await
}

async fn fetch_friends(
    client: &Client,
    token: &str,
    user_id: u64,
) -> Result<Vec<Friend>, ApiError> {
    let response: FriendsResponse = get_json_cookie(
        client,
        &format!("https://friends.roblox.com/v1/users/{user_id}/friends"),
        token,
        &[],
    )
    .await?;
    let mut friends = response.data;
    // Deleted accounts.
    friends.retain(|friend| friend.id > 0);
    let ids: Vec<u64> = friends.iter().map(|friend| friend.id).collect();
    let mut profiles: HashMap<u64, AuthenticatedUser> = HashMap::new();
    for chunk in ids.chunks(100) {
        let body = serde_json::json!({
            "userIds": chunk,
            "excludeBannedUsers": true,
        });
        match post_json_public::<UsersResponse>(client, "https://users.roblox.com/v1/users", &body)
            .await
        {
            Ok(response) => {
                profiles.extend(
                    response
                        .data
                        .into_iter()
                        .map(|profile| (profile.id, profile)),
                );
            }
            Err(error) => {
                log::warn!("Could not resolve friend names: {}", error.user_message());
                break;
            }
        }
    }
    for friend in &mut friends {
        if let Some(profile) = profiles.get(&friend.id) {
            friend.name = profile.name.clone();
            friend.display_name = profile.display_name.clone();
        }
    }
    Ok(friends)
}

async fn fetch_presence(
    client: &Client,
    token: &str,
    friend_ids: &[u64],
) -> Result<HashMap<u64, Presence>, ApiError> {
    let mut map = HashMap::new();
    // The presence endpoint rejects large batches, so ask 50 users at a time.
    for chunk in friend_ids.chunks(50) {
        let body = serde_json::json!({ "userIds": chunk });
        let response: PresenceResponse = post_json_cookie(
            client,
            "https://presence.roblox.com/v1/presence/users",
            token,
            &body,
        )
        .await?;
        for entry in response.entries {
            map.insert(
                entry.user_id,
                Presence {
                    presence_type: entry.presence_type.unwrap_or(0),
                    last_location: entry.last_location.unwrap_or_default(),
                    place_id: entry.place_id.unwrap_or(0),
                    universe_id: entry.universe_id.unwrap_or(0),
                    game_id: entry.game_id.filter(|id| !id.is_empty()),
                },
            );
        }
    }
    Ok(map)
}

async fn fetch_robux(client: &Client, token: &str, user_id: u64) -> Result<u64, ApiError> {
    let response: CurrencyResponse = get_json_cookie(
        client,
        &format!("https://economy.roblox.com/v1/users/{user_id}/currency"),
        token,
        &[],
    )
    .await?;
    Ok(response.robux)
}

async fn fetch_user_headshots(
    client: &Client,
    ids: &[u64],
) -> Result<HashMap<u64, String>, ApiError> {
    let mut result = HashMap::new();
    // The thumbnails API caps each batch at 100 users.
    for chunk in ids.chunks(100) {
        let id_list = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let response: AssetThumbnailsResponse = get_json(
            client,
            "https://thumbnails.roblox.com/v1/users/avatar-headshot",
            &[
                ("userIds", id_list),
                ("size", "420x420".to_owned()),
                ("format", "Png".to_owned()),
                ("isCircular", "false".to_owned()),
                (
                    "v",
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis()
                        .to_string(),
                ),
            ],
        )
        .await?;
        result.extend(
            response
                .data
                .into_iter()
                .filter_map(|thumb: AssetThumbnail| {
                    if thumb.state == "Completed" {
                        thumb.image_url.map(|url| (thumb.target_id, url))
                    } else {
                        None
                    }
                }),
        );
    }
    Ok(result)
}

async fn fetch_user_avatar(client: &Client, user_id: u64) -> Result<String, ApiError> {
    let response: AssetThumbnailsResponse = get_json(
        client,
        "https://thumbnails.roblox.com/v1/users/avatar",
        &[
            ("userIds", user_id.to_string()),
            ("size", "420x420".to_owned()),
            ("format", "Png".to_owned()),
            ("isCircular", "false".to_owned()),
        ],
    )
    .await?;
    response
        .data
        .into_iter()
        .find_map(|thumb| {
            if thumb.state == "Completed" && thumb.target_id == user_id {
                thumb.image_url
            } else {
                None
            }
        })
        .ok_or_else(|| ApiError::Empty("no full-body avatar render".to_owned()))
}

async fn fetch_profile(client: &Client, user_id: u64) -> Result<ProfileBundle, ApiError> {
    let profile: PublicProfile = get_json(
        client,
        &format!("https://users.roblox.com/v1/users/{user_id}"),
        &[],
    )
    .await?;
    let friends: CountResponse = get_json(
        client,
        &format!("https://friends.roblox.com/v1/users/{user_id}/friends/count"),
        &[],
    )
    .await
    .unwrap_or(CountResponse { count: 0 });
    let followers: CountResponse = get_json(
        client,
        &format!("https://friends.roblox.com/v1/users/{user_id}/followers/count"),
        &[],
    )
    .await
    .unwrap_or(CountResponse { count: 0 });
    let following: CountResponse = get_json(
        client,
        &format!("https://friends.roblox.com/v1/users/{user_id}/followings/count"),
        &[],
    )
    .await
    .unwrap_or(CountResponse { count: 0 });
    let avatar: AvatarDetails = get_json(
        client,
        &format!("https://avatar.roblox.com/v1/users/{user_id}/avatar"),
        &[],
    )
    .await
    .unwrap_or_default();
    let avatar_url = fetch_user_avatar(client, user_id).await.ok();
    let asset_ids: Vec<u64> = avatar.assets.iter().map(|asset| asset.id).collect();
    let asset_urls = fetch_asset_icon_urls(client, &asset_ids).await;
    Ok(ProfileBundle {
        profile,
        friends: friends.count,
        followers: followers.count,
        following: following.count,
        avatar_url,
        assets: avatar.assets,
        emotes: avatar.emotes,
        body_colors: avatar.body_colors,
        scales: avatar.scales,
        player_avatar_type: avatar.player_avatar_type,
        asset_urls,
    })
}

#[derive(Deserialize)]
struct BundlesResponse {
    #[serde(default)]
    data: Vec<AvatarBundle>,
}

#[derive(Deserialize)]
struct BundleDetails {
    #[serde(default)]
    items: Vec<BundleItem>,
}

#[derive(Deserialize)]
struct BundleItem {
    #[serde(default)]
    id: u64,
    #[serde(rename = "assetType", default)]
    asset_type: u64,
}

#[derive(Deserialize)]
struct PlatformOutfitsResponse {
    #[serde(default)]
    data: Vec<PlatformOutfit>,
}

#[derive(Deserialize)]
struct OutfitDetails {
    #[serde(default)]
    assets: Vec<crate::models::AvatarAsset>,
}

async fn fetch_avatar_bundles(
    client: &Client,
    user_id: u64,
) -> Result<AvatarBundlesBundle, ApiError> {
    let response: BundlesResponse = get_json(
        client,
        &format!("https://catalog.roblox.com/v1/users/{user_id}/bundles"),
        &[("limit", "100".to_owned())],
    )
    .await?;
    let ids: Vec<u64> = response.data.iter().map(|bundle| bundle.id).collect();
    let urls = fetch_bundle_icon_urls(client, &ids).await;
    Ok(AvatarBundlesBundle {
        bundles: response.data,
        urls,
    })
}

async fn fetch_platform_outfits(
    client: &Client,
    token: &str,
    user_id: u64,
) -> Result<PlatformOutfitsBundle, ApiError> {
    let response: PlatformOutfitsResponse = get_json_cookie(
        client,
        &format!("https://avatar.roblox.com/v2/avatar/users/{user_id}/outfits"),
        token,
        &[("page", "1".to_owned()), ("itemsPerPage", "100".to_owned())],
    )
    .await?;
    let ids: Vec<u64> = response.data.iter().map(|outfit| outfit.id).collect();
    let urls = fetch_outfit_icon_urls(client, &ids).await;
    Ok(PlatformOutfitsBundle {
        outfits: response.data,
        urls,
    })
}

async fn fetch_bundle_icon_urls(client: &Client, ids: &[u64]) -> HashMap<u64, String> {
    let mut result = HashMap::new();
    for chunk in ids.chunks(50) {
        let id_list = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let response: AssetThumbnailsResponse = match get_json(
            client,
            "https://thumbnails.roblox.com/v1/bundles/thumbnails",
            &[
                ("bundleIds", id_list),
                ("size", "420x420".to_owned()),
                ("format", "Png".to_owned()),
            ],
        )
        .await
        {
            Ok(response) => response,
            Err(_) => continue,
        };
        for entry in response.data {
            if entry.state == "Completed"
                && let Some(url) = entry.image_url
            {
                result.insert(entry.target_id, url);
            }
        }
    }
    result
}

async fn fetch_outfit_icon_urls(client: &Client, ids: &[u64]) -> HashMap<u64, String> {
    let mut result = HashMap::new();
    for chunk in ids.chunks(50) {
        let id_list = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let response: AssetThumbnailsResponse = match get_json(
            client,
            "https://thumbnails.roblox.com/v1/users/outfits",
            &[
                ("userOutfitIds", id_list),
                ("size", "420x420".to_owned()),
                ("format", "Png".to_owned()),
            ],
        )
        .await
        {
            Ok(response) => response,
            Err(_) => continue,
        };
        for entry in response.data {
            if entry.state == "Completed"
                && let Some(url) = entry.image_url
            {
                result.insert(entry.target_id, url);
            }
        }
    }
    result
}

async fn equip_avatar_bundle(client: &Client, token: &str, bundle_id: u64) -> Result<(), ApiError> {
    let details: BundleDetails = get_json(
        client,
        &format!("https://catalog.roblox.com/v1/bundles/{bundle_id}/details"),
        &[],
    )
    .await?;
    let current: AvatarDetails =
        get_json_cookie(client, "https://avatar.roblox.com/v1/avatar", token, &[])
            .await
            .unwrap_or_default();
    let replaced: HashSet<u64> = details
        .items
        .iter()
        .filter(|item| item.asset_type > 0)
        .map(|item| item.asset_type)
        .collect();
    let mut ids: Vec<u64> = current
        .assets
        .into_iter()
        .filter(|asset| !replaced.contains(&asset.asset_type.id))
        .map(|asset| asset.id)
        .collect();
    ids.extend(
        details
            .items
            .into_iter()
            .filter(|item| item.id > 0 && item.asset_type > 0)
            .map(|item| item.id),
    );
    ids.sort_unstable();
    ids.dedup();
    post_wearing_ids(client, token, &ids).await
}

async fn equip_platform_outfit(
    client: &Client,
    token: &str,
    outfit_id: u64,
) -> Result<(), ApiError> {
    let details: OutfitDetails = get_json_cookie(
        client,
        &format!("https://avatar.roblox.com/v3/outfits/{outfit_id}/details"),
        token,
        &[],
    )
    .await?;
    let ids: Vec<u64> = details.assets.iter().map(|asset| asset.id).collect();
    post_wearing_ids(client, token, &ids).await
}

async fn post_wearing_ids(client: &Client, token: &str, ids: &[u64]) -> Result<(), ApiError> {
    let assets: Vec<serde_json::Value> = ids
        .iter()
        .map(|id| serde_json::json!({ "id": id }))
        .collect();
    post_empty_cookie_csrf(
        client,
        "https://avatar.roblox.com/v2/avatar/set-wearing-assets",
        token,
        &serde_json::json!({ "assets": assets }),
    )
    .await
}

async fn fetch_inventory(
    client: &Client,
    token: &str,
    user_id: u64,
    asset_type: u64,
) -> Result<InventoryBundle, ApiError> {
    let response: InventoryResponse = get_json_cookie(
        client,
        &format!("https://inventory.roblox.com/v2/users/{user_id}/inventory/{asset_type}"),
        token,
        &[("limit", "100".to_owned()), ("sortOrder", "Asc".to_owned())],
    )
    .await?;
    let items: Vec<InventoryItem> = response
        .data
        .into_iter()
        .filter(|entry| entry.asset_id > 0)
        .map(|entry| InventoryItem {
            asset_id: entry.asset_id,
            name: entry.name,
            asset_type,
        })
        .collect();
    let ids: Vec<u64> = items.iter().map(|item| item.asset_id).collect();
    let urls = fetch_asset_icon_urls(client, &ids).await;
    Ok(InventoryBundle { items, urls })
}

async fn post_avatar(
    client: &Client,
    token: &str,
    assets: &[crate::models::AvatarAsset],
) -> Result<(), ApiError> {
    // The v3 route no longer exists on the live site (it returns a bare
    // 404). The current web avatar editor uses v2; the request only needs
    // the asset ids, not the asset type metadata.
    let assets: Vec<serde_json::Value> = assets
        .iter()
        .map(|asset| serde_json::json!({ "id": asset.id }))
        .collect();
    post_empty_cookie_csrf(
        client,
        "https://avatar.roblox.com/v2/avatar/set-wearing-assets",
        token,
        &serde_json::json!({ "assets": assets }),
    )
    .await
}

async fn post_body_colors(
    client: &Client,
    token: &str,
    colors: &BodyColors,
) -> Result<(), ApiError> {
    post_empty_cookie_csrf(
        client,
        "https://avatar.roblox.com/v1/avatar/set-body-colors",
        token,
        &serde_json::json!({
            "headColorId": colors.head,
            "torsoColorId": colors.torso,
            "rightArmColorId": colors.right_arm,
            "leftArmColorId": colors.left_arm,
            "rightLegColorId": colors.right_leg,
            "leftLegColorId": colors.left_leg,
        }),
    )
    .await
}

async fn post_avatar_type(client: &Client, token: &str, avatar_type: &str) -> Result<(), ApiError> {
    post_empty_cookie_csrf(
        client,
        "https://avatar.roblox.com/v1/avatar/set-player-avatar-type",
        token,
        &serde_json::json!({ "playerAvatarType": avatar_type }),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn post_emote(
    client: &Client,
    token: &str,
    asset_id: u64,
    position: u64,
) -> Result<(), ApiError> {
    post_empty_cookie_csrf(
        client,
        &format!("https://avatar.roblox.com/v1/emotes/{asset_id}/{position}"),
        token,
        &serde_json::json!({}),
    )
    .await
}

async fn delete_emote(client: &Client, token: &str, position: u64) -> Result<(), ApiError> {
    let csrf = csrf_token(client, token).await?;
    let response = client
        .delete(format!("https://avatar.roblox.com/v1/emotes/{position}"))
        .header("Accept", "application/json")
        .header("Cookie", format!(".ROBLOSECURITY={token}"))
        .header("X-CSRF-TOKEN", csrf)
        .send()
        .await
        .map_err(|error| ApiError::Network(error.to_string()))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let detail = response
        .text()
        .await
        .unwrap_or_default()
        .replace(['\n', '\r'], " ");
    Err(ApiError::Http {
        status: status.as_u16(),
        detail: detail.chars().take(160).collect(),
    })
}

async fn post_scales(
    client: &Client,
    token: &str,
    height: f64,
    width: f64,
    head: f64,
    depth: f64,
    proportion: f64,
    body_type: f64,
) -> Result<(), ApiError> {
    post_empty_cookie_csrf(
        client,
        "https://avatar.roblox.com/v1/avatar/set-scales",
        token,
        &serde_json::json!({
            "height": height,
            "width": width,
            "head": head,
            "depth": depth,
            "proportion": proportion,
            "bodyType": body_type,
        }),
    )
    .await
}

async fn fetch_favorites(client: &Client, user_id: u64) -> Result<Vec<GameSummary>, ApiError> {
    let url = format!("https://games.roblox.com/v2/users/{user_id}/favorite/games");
    let mut games = Vec::new();
    let mut cursor = String::new();
    // Page through up to 200 favorites; one page is 50.
    for _ in 0..4 {
        let mut query = vec![("limit", "50".to_owned()), ("sortOrder", "Desc".to_owned())];
        if !cursor.is_empty() {
            query.push(("cursor", cursor.clone()));
        }
        let response: FavoritesResponse = get_json(client, &url, &query).await?;
        games.extend(response.data.into_iter().filter_map(favorite_to_summary));
        match response.next_page_cursor.filter(|next| !next.is_empty()) {
            Some(next) => cursor = next,
            None => break,
        }
    }
    Ok(games)
}

async fn fetch_favorite_status(
    client: &Client,
    token: &str,
    universe_id: u64,
) -> Result<bool, ApiError> {
    let response: GameFavoriteResponse = get_json_cookie(
        client,
        &format!("https://games.roblox.com/v1/games/{universe_id}/favorites"),
        token,
        &[],
    )
    .await?;
    Ok(response.is_favorited)
}

async fn post_favorite(
    client: &Client,
    token: &str,
    universe_id: u64,
    is_favorited: bool,
) -> Result<(), ApiError> {
    post_empty_cookie_csrf(
        client,
        &format!("https://games.roblox.com/v1/games/{universe_id}/favorites"),
        token,
        &serde_json::json!({ "isFavorited": is_favorited }),
    )
    .await
}

fn favorite_to_summary(entry: FavoriteGameEntry) -> Option<GameSummary> {
    let root_place_id = entry.root_place.map(|place| place.id).unwrap_or_default();
    if entry.id == 0 || root_place_id == 0 {
        return None;
    }
    Some(GameSummary {
        universe_id: entry.id,
        root_place_id,
        name: entry.name,
        player_count: None,
        up_votes: 0,
        down_votes: 0,
        is_sponsored: false,
        creator_name: entry
            .creator
            .map(|creator| creator.name)
            .unwrap_or_default(),
        genre_l1: String::new(),
        content_type: "Game".to_owned(),
    })
}

async fn fetch_chat_conversations(
    client: &Client,
    token: &str,
) -> Result<Vec<ChatConversation>, ApiError> {
    let value: serde_json::Value = get_json_cookie(
        client,
        "https://apis.roblox.com/platform-chat-api/v1/get-user-conversations",
        token,
        &[
            ("include_user_data", "true".to_owned()),
            ("pageSize", "100".to_owned()),
        ],
    )
    .await?;
    let entries = value
        .get("conversations")
        .and_then(serde_json::Value::as_array)
        .or_else(|| value.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect())
}

async fn fetch_chat_messages(
    client: &Client,
    token: &str,
    conversation_id: &str,
) -> Result<Vec<ChatMessage>, ApiError> {
    let value: serde_json::Value = get_json_cookie(
        client,
        "https://apis.roblox.com/platform-chat-api/v1/get-conversation-messages",
        token,
        &[
            ("conversation_id", conversation_id.to_owned()),
            ("pageSize", "100".to_owned()),
        ],
    )
    .await?;
    let entries = value
        .get("messages")
        .and_then(serde_json::Value::as_array)
        .or_else(|| {
            value
                .get("conversation")
                .and_then(|conversation| conversation.get("messages"))
                .and_then(serde_json::Value::as_array)
        })
        .or_else(|| value.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect())
}

async fn post_chat_message(
    client: &Client,
    token: &str,
    conversation_id: &str,
    message: &str,
) -> Result<(), ApiError> {
    post_empty_cookie_csrf(
        client,
        "https://apis.roblox.com/platform-chat-api/v1/send-messages",
        token,
        &serde_json::json!({
            "conversation_id": conversation_id,
            "messages": [{ "content": message }]
        }),
    )
    .await
}

async fn post_start_chat(
    client: &Client,
    token: &str,
    owner_id: u64,
    user_id: u64,
) -> Result<String, ApiError> {
    let csrf = csrf_token(client, token).await?;
    let mut last_detail = String::new();
    let mut last_status = 400;
    // The current platform API is inconsistent about whether a direct
    // conversation is a one-to-one or a two-person group. Try the direct
    // form first, then the old web form, then a group containing both
    // participants. Rejected requests do not create anything, so the
    // fallbacks are safe.
    let mut candidates: Vec<(&str, Vec<u64>)> =
        vec![("one_to_one", vec![user_id]), ("group", vec![user_id])];
    if owner_id != user_id {
        candidates.push(("group", vec![owner_id, user_id]));
    }
    for (kind, participants) in candidates {
        let mut conversation = serde_json::json!({
            "type": kind,
            "participant_user_ids": participants
        });
        if kind == "group" {
            conversation["name"] = serde_json::json!("");
        }
        let response = client
            .post("https://apis.roblox.com/platform-chat-api/v1/create-conversations")
            .header("Accept", "application/json")
            .header("Cookie", format!(".ROBLOSECURITY={token}"))
            .header("X-CSRF-TOKEN", csrf.clone())
            .json(&serde_json::json!({
                "conversations": [conversation],
                "include_user_data": false
            }))
            .send()
            .await
            .map_err(|error| ApiError::Network(error.to_string()))?;
        let status = response.status();
        if status.is_success() {
            let value: serde_json::Value = response
                .json()
                .await
                .map_err(|error| ApiError::Decode(error.to_string()))?;
            if let Some(id) = value
                .get("conversations")
                .and_then(serde_json::Value::as_array)
                .and_then(|conversations| conversations.first())
                .and_then(|conversation| conversation.get("id"))
                .and_then(|id| {
                    id.as_str()
                        .map(str::to_owned)
                        .or_else(|| id.as_u64().map(|id| id.to_string()))
                })
            {
                return Ok(id);
            }
            return Err(ApiError::Empty("no conversation id".to_owned()));
        }
        last_status = status.as_u16();
        last_detail = response
            .text()
            .await
            .unwrap_or_default()
            .replace(['\n', '\r'], " ");
        log::warn!(
            "create-conversations type={kind} participants={participants:?} failed: HTTP {last_status}: {}",
            last_detail.chars().take(300).collect::<String>()
        );
        if last_status != 400 {
            break;
        }
    }
    Err(ApiError::Http {
        status: last_status,
        detail: last_detail.chars().take(300).collect(),
    })
}

async fn fetch_username(client: &Client, query: &str) -> Result<AuthenticatedUser, ApiError> {
    let body = serde_json::json!({
        "usernames": [query],
        "excludeBannedUsers": true
    });
    let response: UsersResponse =
        post_json_public(client, "https://users.roblox.com/v1/usernames/users", &body).await?;
    response
        .data
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::Empty(format!("no user named {query}")))
}

async fn post_friend_request(client: &Client, token: &str, user_id: u64) -> Result<(), ApiError> {
    post_empty_cookie_csrf(
        client,
        &format!("https://friends.roblox.com/v1/users/{user_id}/request-friendship"),
        token,
        &serde_json::json!({}),
    )
    .await
}

const BLOCKING_URL: &str = "https://apis.roblox.com/user-blocking-api/v1/users";

fn relation_url(user_id: u64, relation: Relation) -> String {
    match relation {
        Relation::Unfriend => format!("https://friends.roblox.com/v1/users/{user_id}/unfriend"),
        Relation::Block => format!("{BLOCKING_URL}/{user_id}/block-user"),
        Relation::Unblock => format!("{BLOCKING_URL}/{user_id}/unblock-user"),
    }
}

async fn post_relation(
    api: &Api,
    token: &str,
    user_id: u64,
    relation: Relation,
) -> Result<(), ApiError> {
    let cookies = session_with_visitor(api, token, user_id).await?;
    let result = post_empty_cookie_csrf(
        &api.client,
        &relation_url(user_id, relation),
        &cookies,
        &serde_json::json!({}),
    )
    .await;
    // Roblox refuses to block someone twice, for example after they were
    // blocked on another device. That is the state that was asked for.
    if let Err(ApiError::Http { status: 400, .. }) = &result
        && relation != Relation::Unfriend
        && fetch_blocked(api, token, user_id).await.ok() == Some(relation == Relation::Block)
    {
        return Ok(());
    }
    result
}

async fn fetch_blocked(api: &Api, token: &str, user_id: u64) -> Result<bool, ApiError> {
    let cookies = session_with_visitor(api, token, user_id).await?;
    get_json_cookie(
        &api.client,
        &format!("{BLOCKING_URL}/{user_id}/is-blocked"),
        &cookies,
        &[],
    )
    .await
}

/// The session token followed by the visitor cookie, for the request helpers
/// that put the token at the end of the Cookie header.
async fn session_with_visitor(api: &Api, token: &str, user_id: u64) -> Result<String, ApiError> {
    let visitor = api
        .visitor
        .get_or_try_init(|| fetch_visitor_cookie(&api.client, user_id))
        .await?;
    Ok(format!("{token}; {visitor}"))
}

/// Any page of the website sets the cookie, but one of them can be down
/// while the rest work.
async fn fetch_visitor_cookie(client: &Client, user_id: u64) -> Result<String, ApiError> {
    let mut last_error = ApiError::Empty("no visitor cookie".to_owned());
    for url in [
        format!("https://www.roblox.com/users/{user_id}/profile"),
        "https://www.roblox.com/".to_owned(),
    ] {
        let response = match client.get(&url).send().await {
            Ok(response) => response,
            Err(error) => {
                last_error = ApiError::Network(error.to_string());
                continue;
            }
        };
        let cookies = response.headers().get_all("set-cookie").iter();
        if let Some(cookie) = visitor_cookie(cookies.filter_map(|value| value.to_str().ok())) {
            return Ok(cookie);
        }
        if !response.status().is_success() {
            last_error = ApiError::Http {
                status: response.status().as_u16(),
                detail: format!("no visitor cookie from {url}"),
            };
        }
    }
    Err(last_error)
}

fn visitor_cookie<'a>(set_cookies: impl Iterator<Item = &'a str>) -> Option<String> {
    set_cookies
        .filter_map(|cookie| cookie.split(';').next())
        .find(|cookie| cookie.starts_with("RBXEventTrackerV2="))
        .map(str::to_owned)
}

/// What Roblox's report form sends for each of its numbered reasons.
const REPORT_CATEGORIES: [(&str, &str); 10] = [
    ("1", "inappropriate language - profanity & adult content"),
    ("2", "asking for or giving private information"),
    ("3", "bullying, harassment, hate speech"),
    ("4", "dating"),
    ("5", "exploiting, cheating, scamming"),
    ("6", "account theft - phishing, hacking, trading"),
    ("7", "inappropriate content - place, image, model"),
    ("8", "real life threats & suicide threats"),
    ("9", "other rule violation"),
    ("12", "inaccurate age guidelines - blood, violence"),
];

async fn fetch_report_reasons(client: &Client, token: &str) -> Result<Vec<ReportReason>, ApiError> {
    let form: serde_json::Value = get_json_cookie(
        client,
        "https://apis.roblox.com/abuse-reporting/v1/dynamic-dialog-sequential",
        token,
        &[
            ("surface", "web".to_owned()),
            ("version", "v1".to_owned()),
            ("context", "userprofile".to_owned()),
            ("locale", "en_us".to_owned()),
        ],
    )
    .await?;
    let reasons = report_reasons(&form);
    if reasons.is_empty() {
        return Err(ApiError::Empty("no report reasons".to_owned()));
    }
    Ok(reasons)
}

/// The reasons on the report form. One this shell cannot send is left out.
fn report_reasons(form: &serde_json::Value) -> Vec<ReportReason> {
    let list = |value: Option<&serde_json::Value>| {
        value
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    list(form.get("nodes"))
        .iter()
        .flat_map(|node| {
            list(node.pointer("/innerContentConfig/configurableComponentList/components"))
        })
        .filter(|part| part["formDataKey"] == "legacy_abuse_category")
        .flat_map(|part| list(part.pointer("/dropdown/items")))
        .filter_map(|item| {
            let value = item["formDataValue"].as_str()?;
            let (_, category) = REPORT_CATEGORIES.iter().find(|(id, _)| *id == value)?;
            Some(ReportReason {
                label: item["label"].as_str()?.trim().to_owned(),
                category,
            })
        })
        .collect()
}

/// The report as the form on roblox.com sends it.
fn report_body(
    submitter_id: u64,
    user_id: u64,
    category: &str,
    comment: &str,
) -> serde_json::Value {
    let tag = |value: &str| serde_json::json!({ "valueList": [{ "data": value }] });
    serde_json::json!({
        "tags": {
            "ENTRY_POINT": tag("website"),
            "REPORTED_ABUSE_CATEGORY": tag(category),
            "REPORTED_ABUSE_VECTOR": tag("user_profile"),
            "REPORTER_COMMENT": tag(comment.trim()),
            "SUBMITTER_USER_ID": tag(&submitter_id.to_string()),
            "REPORT_TARGET_USER_ID": tag(&user_id.to_string()),
        }
    })
}

async fn post_report(
    api: &Api,
    token: &str,
    user_id: u64,
    body: &serde_json::Value,
) -> Result<(), ApiError> {
    let cookies = session_with_visitor(api, token, user_id).await?;
    post_empty_cookie_csrf(
        &api.client,
        "https://apis.roblox.com/abuse-reporting/v2/abuse-report",
        &cookies,
        body,
    )
    .await
}

async fn csrf_token(client: &Client, token: &str) -> Result<String, ApiError> {
    let response = client
        .post("https://auth.roblox.com/v2/logout")
        .header("Accept", "application/json")
        .header("Cookie", format!(".ROBLOSECURITY={token}"))
        .send()
        .await
        .map_err(|error| ApiError::Network(error.to_string()))?;
    if let Some(value) = response.headers().get("x-csrf-token")
        && let Ok(value) = value.to_str()
    {
        return Ok(value.to_owned());
    }
    Err(ApiError::Http {
        status: response.status().as_u16(),
        detail: "Roblox did not return an X-CSRF-TOKEN".to_owned(),
    })
}

async fn post_empty_cookie_csrf(
    client: &Client,
    url: &str,
    token: &str,
    body: &serde_json::Value,
) -> Result<(), ApiError> {
    let csrf = csrf_token(client, token).await?;
    let response = client
        .post(url)
        .header("Accept", "application/json")
        .header("Cookie", format!(".ROBLOSECURITY={token}"))
        .header("X-CSRF-TOKEN", csrf)
        .json(body)
        .send()
        .await
        .map_err(|error| ApiError::Network(error.to_string()))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let detail = response
        .text()
        .await
        .unwrap_or_default()
        .replace(['\n', '\r'], " ");
    Err(ApiError::Http {
        status: status.as_u16(),
        detail: detail.chars().take(160).collect(),
    })
}

async fn get_json<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    query: &[(&str, String)],
) -> Result<T, ApiError> {
    get_json_inner(client, url, query, None).await
}

async fn get_json_cookie<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    token: &str,
    query: &[(&str, String)],
) -> Result<T, ApiError> {
    get_json_inner(client, url, query, Some(token)).await
}

async fn get_json_inner<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    query: &[(&str, String)],
    token: Option<&str>,
) -> Result<T, ApiError> {
    let mut last_error = None;
    for attempt in 0..3 {
        let mut request = client
            .get(url)
            .query(query)
            .header("Accept", "application/json");
        if let Some(token) = token {
            request = request.header("Cookie", format!(".ROBLOSECURITY={token}"));
        }
        let response = request.send().await;
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                last_error = Some(ApiError::Network(error.to_string()));
                if attempt < 2 {
                    tokio::time::sleep(Duration::from_millis(400 * (1 << attempt))).await;
                    continue;
                }
                break;
            }
        };

        let status = response.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            last_error = Some(ApiError::Http {
                status: status.as_u16(),
                detail: format!("retryable response from {url}"),
            });
            if attempt < 2 {
                tokio::time::sleep(Duration::from_millis(400 * (1 << attempt))).await;
                continue;
            }
            break;
        }

        if !status.is_success() {
            let detail = response
                .text()
                .await
                .unwrap_or_default()
                .replace(['\n', '\r'], " ");
            let detail = detail.chars().take(160).collect::<String>();
            return Err(ApiError::Http {
                status: status.as_u16(),
                detail,
            });
        }

        return response.json::<T>().await.map_err(|error| {
            // reqwest hides which field was wrong in the error's source.
            let cause = std::error::Error::source(&error)
                .map(|cause| format!(" ({cause})"))
                .unwrap_or_default();
            ApiError::Decode(format!("{url}: {error}{cause}"))
        });
    }

    Err(last_error.unwrap_or_else(|| ApiError::Network("request failed".to_owned())))
}

async fn post_json_cookie<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    token: &str,
    body: &serde_json::Value,
) -> Result<T, ApiError> {
    post_json_inner(client, url, Some(token), body).await
}

/// Cookie-authenticated POST that follows Roblox's CSRF handshake: the first
/// request is answered with 403 and an X-CSRF-TOKEN header to repeat it with.
async fn post_json_cookie_csrf<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    token: &str,
    body: &serde_json::Value,
) -> Result<T, ApiError> {
    let mut csrf: Option<String> = None;
    for _ in 0..2 {
        let mut request = client
            .post(url)
            .header("Accept", "application/json")
            .header("Cookie", format!(".ROBLOSECURITY={token}"))
            .json(body);
        if let Some(csrf) = &csrf {
            request = request.header("X-CSRF-TOKEN", csrf);
        }
        let response = request
            .send()
            .await
            .map_err(|error| ApiError::Network(error.to_string()))?;
        let status = response.status();
        if status == reqwest::StatusCode::FORBIDDEN
            && csrf.is_none()
            && let Some(value) = response
                .headers()
                .get("x-csrf-token")
                .and_then(|value| value.to_str().ok())
        {
            csrf = Some(value.to_owned());
            continue;
        }
        if !status.is_success() {
            let detail = response
                .text()
                .await
                .unwrap_or_default()
                .replace(['\n', '\r'], " ");
            return Err(ApiError::Http {
                status: status.as_u16(),
                detail: detail.chars().take(160).collect(),
            });
        }
        return response
            .json::<T>()
            .await
            .map_err(|error| ApiError::Decode(format!("{url}: {error}")));
    }
    Err(ApiError::Http {
        status: 403,
        detail: "CSRF token was rejected".to_owned(),
    })
}

async fn post_json_public<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    body: &serde_json::Value,
) -> Result<T, ApiError> {
    post_json_inner(client, url, None, body).await
}

async fn post_json_inner<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    token: Option<&str>,
    body: &serde_json::Value,
) -> Result<T, ApiError> {
    let mut request = client
        .post(url)
        .header("Accept", "application/json")
        .json(body);
    if let Some(token) = token {
        request = request.header("Cookie", format!(".ROBLOSECURITY={token}"));
    }
    let response = request
        .send()
        .await
        .map_err(|error| ApiError::Network(error.to_string()))?;

    let status = response.status();
    if !status.is_success() {
        let detail = response
            .text()
            .await
            .unwrap_or_default()
            .replace(['\n', '\r'], " ");
        let detail = detail.chars().take(160).collect::<String>();
        return Err(ApiError::Http {
            status: status.as_u16(),
            detail,
        });
    }

    response
        .json::<T>()
        .await
        .map_err(|error| ApiError::Decode(format!("{url}: {error}")))
}

/// Roblox answers 403 for the parts of a profile someone keeps private.
fn shared_state<T>(result: Result<T, ApiError>) -> Load<Shared<T>> {
    match result {
        Err(ApiError::Http {
            status: 403,
            detail,
        }) => {
            log::debug!("hidden profile part: {detail}");
            Load::Ready(None)
        }
        result => load_state_from_result(result.map(Some)),
    }
}

pub fn load_state_from_result<T>(result: Result<T, ApiError>) -> Load<T> {
    match result {
        Ok(value) => Load::Ready(value),
        Err(error) => {
            log::warn!("API error: {}", error.detail());
            Load::Failed(error.user_message())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continue_row_is_found_by_topic_id() {
        let value = serde_json::json!({
            "sorts": [
                {
                    "topic": "Recommended For You",
                    "topicId": 100000000,
                    "recommendationList": [{ "contentType": "Game", "contentId": 9 }]
                },
                {
                    "topic": "Continue",
                    "topicId": 100000003,
                    "recommendationList": [
                        { "contentType": "Game", "contentId": 111 },
                        { "contentType": "Game", "contentId": "222" },
                        { "contentType": "Game", "contentId": 111 }
                    ]
                }
            ],
            "contentMetadata": {
                "Game": {
                    "111": { "universeId": 111, "rootPlaceId": 1110, "name": "First" }
                }
            }
        });
        let (ids, games) = parse_continue_sort(&value);
        assert_eq!(ids, vec![111, 222]);
        assert_eq!(
            games.get(&111).map(|game| game.name.as_str()),
            Some("First")
        );
        assert!(!games.contains_key(&222));
    }

    #[test]
    fn about_text_is_read_and_optional() {
        let value = serde_json::json!({
            "components": { "About": { "description": " Hello\nthere " } }
        });
        assert_eq!(about_text(&value), "Hello\nthere");
        assert_eq!(
            about_text(&serde_json::json!({ "components": { "About": { "description": null } } })),
            ""
        );
        assert_eq!(about_text(&serde_json::json!({ "components": {} })), "");
    }

    #[test]
    fn created_games_are_sorted_by_visits() {
        let response: GroupGamesResponse = serde_json::from_value(serde_json::json!({
            "data": [
                { "id": 1, "name": "Small", "rootPlace": { "id": 10 }, "placeVisits": 5 },
                { "id": 2, "name": "Gone", "rootPlace": null, "placeVisits": 900 },
                { "id": 3, "name": "Big", "rootPlace": { "id": 30 }, "placeVisits": 500 }
            ]
        }))
        .unwrap();
        let names: Vec<String> = created_games(response.data, "")
            .into_iter()
            .map(|(game, _)| game.name)
            .collect();
        assert_eq!(names, ["Big", "Small"]);
    }

    #[test]
    fn the_visitor_cookie_is_found_without_its_attributes() {
        let headers = [
            "rbx-ip2=1; domain=roblox.com; path=/",
            "RBXEventTrackerV2=CreateDate=12/30/2026&rbxuid=&browserid=17; domain=roblox.com",
        ];
        assert_eq!(
            visitor_cookie(headers.into_iter()).as_deref(),
            Some("RBXEventTrackerV2=CreateDate=12/30/2026&rbxuid=&browserid=17")
        );
        assert_eq!(visitor_cookie(headers.into_iter().take(1)), None);
    }

    #[test]
    fn report_reasons_come_from_the_form() {
        let form = serde_json::json!({ "rootStepId": 0, "nodes": [
            { "stepId": 1, "innerContentConfig": null },
            { "stepId": 0, "innerContentConfig": { "configurableComponentList": { "components": [
                { "componentType": "reminder", "formDataKey": "" },
                { "componentType": "dropdown", "formDataKey": "legacy_abuse_category", "dropdown": {
                    "items": [
                        { "label": "Dating", "formDataValue": "4" },
                        { "label": "Something new", "formDataValue": "99" },
                        { "label": "Other rule violation", "formDataValue": "9" }
                    ]
                } }
            ] } } }
        ] });
        let reasons = report_reasons(&form);
        let labels: Vec<&str> = reasons.iter().map(|reason| reason.label.as_str()).collect();
        assert_eq!(labels, ["Dating", "Other rule violation"]);
        assert_eq!(reasons[0].category, "dating");
        assert!(report_reasons(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn reports_match_the_website_form() {
        let body = report_body(42, 156, "dating", " Said a thing \n");
        let tag = |name: &str| body["tags"][name]["valueList"][0]["data"].clone();
        assert_eq!(tag("ENTRY_POINT"), "website");
        assert_eq!(tag("REPORTED_ABUSE_CATEGORY"), "dating");
        assert_eq!(tag("REPORTED_ABUSE_VECTOR"), "user_profile");
        assert_eq!(tag("REPORTER_COMMENT"), "Said a thing");
        assert_eq!(tag("SUBMITTER_USER_ID"), "42");
        assert_eq!(tag("REPORT_TARGET_USER_ID"), "156");
    }

    #[test]
    fn a_403_reads_as_hidden_and_other_errors_stay_errors() {
        let http = |status| {
            Err::<u8, _>(ApiError::Http {
                status,
                detail: String::new(),
            })
        };
        assert!(matches!(shared_state(http(403)), Load::Ready(None)));
        assert!(matches!(shared_state(http(500)), Load::Failed(_)));
        assert!(matches!(shared_state(Ok(1)), Load::Ready(Some(1))));
    }

    #[test]
    fn missing_continue_row_is_empty() {
        let (ids, games) = parse_continue_sort(&serde_json::json!({ "sorts": [] }));
        assert!(ids.is_empty());
        assert!(games.is_empty());
    }
}
