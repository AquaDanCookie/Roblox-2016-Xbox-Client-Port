//! Someone's profile: avatar, bio and what they are wearing at the top, then
//! their friends, communities, experiences, favorites and badges as rows of
//! square tiles on a scrolling page, like the experience page.

use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};

use crate::app::{App, open_url};
use crate::canvas::Canvas;
use crate::models::{AvatarAsset, GameSummary, Load, ProfileBundle, Relation, Shared};
use crate::screens::details_popups::{begin_region, end_region};
use crate::screens::details_sections::verified_badge;
use crate::screens::sidebar::Person;
use crate::screens::{self, ButtonKind, Screen};
use crate::theme;
use crate::util;

/// Scrolled page content is clipped below the back button.
const PAGE_CLIP_TOP: f32 = 104.0;
const FOLLOW_TOP: f32 = PAGE_CLIP_TOP + 30.0;
const FOLLOW_BOTTOM: f32 = 40.0;

const LEFT: f32 = 104.0;
const RIGHT: f32 = 1816.0;
/// Left edge of the column next to the avatar.
const INFO_X: f32 = 680.0;
const INFO_W: f32 = RIGHT - INFO_X;
const AVATAR_BOTTOM: f32 = 830.0;

const COLUMNS: usize = 7;
const TILE: f32 = 220.0;
const TILE_GAP: f32 = (RIGHT - LEFT - TILE * COLUMNS as f32) / (COLUMNS - 1) as f32;
/// Name and caption under a tile.
const TILE_TEXT_H: f32 = 64.0;
const ROW_STEP: f32 = TILE + TILE_TEXT_H + 22.0;
const LABEL_GAP: f32 = 46.0;
const SECTION_GAP: f32 = 36.0;

const WORN: usize = 8;
const WORN_GAP: f32 = 18.0;
const WORN_TILE: f32 = (INFO_W - WORN_GAP * (WORN - 1) as f32) / WORN as f32;

/// What a control on the page asks for, applied once drawing is done.
enum Action {
    Chat,
    AddFriend,
    Join,
    Unblock,
    More,
    Reload,
    OpenInBrowser,
    Toggle(&'static str),
    Person {
        id: u64,
        name: String,
        username: String,
        headshot_url: Option<String>,
    },
    Community(u64),
    Game {
        universe_id: u64,
        place_id: u64,
    },
}

/// The picture on a tile.
enum Picture {
    /// Drawn as a game card, which shows its player count on hover.
    Game(GameSummary),
    Image(Option<String>),
    Face(Option<String>),
}

struct Tile {
    picture: Picture,
    name: String,
    caption: String,
    verified: bool,
    action: Option<Action>,
}

/// A titled row of tiles.
struct Section {
    id: &'static str,
    title: &'static str,
    /// Shown when there are no tiles: loading, an error, or nothing there.
    message: String,
    failed: bool,
    tiles: Vec<Tile>,
}

impl Section {
    /// `idle` is the message for a section that was never asked for, because
    /// it needs a session.
    fn new<T>(
        id: &'static str,
        title: &'static str,
        load: &Load<Shared<T>>,
        idle: &str,
        empty: &str,
        tiles: impl FnOnce(&T) -> Vec<Tile>,
    ) -> Self {
        let (message, tiles) = match load {
            Load::Idle => (idle.to_owned(), Vec::new()),
            Load::Loading => ("Loading...".to_owned(), Vec::new()),
            Load::Failed(error) => (error.clone(), Vec::new()),
            Load::Ready(None) => ("Hidden".to_owned(), Vec::new()),
            Load::Ready(Some(value)) => (empty.to_owned(), tiles(value)),
        };
        Self {
            id,
            title,
            message,
            failed: load.error().is_some(),
            tiles,
        }
    }
}

impl App {
    pub fn show_profile(&mut self, canvas: &mut Canvas, background: &TextureHandle) {
        let dim = screens::adaptive_dim(canvas, 48);
        screens::chrome(canvas, background, dim);

        // Under a community popup or the side panel the page is only a
        // backdrop.
        let popup_open = self.details.popup.is_some();
        let covered = popup_open || self.sidebar.is_some();
        let input_was = canvas.input_enabled;
        if covered {
            canvas.input_enabled = false;
        }
        self.scroll_profile(canvas, covered);

        let viewport = Rect::from_min_max(
            Pos2::new(0.0, PAGE_CLIP_TOP),
            Pos2::new(theme::CANVAS_W, theme::CANVAS_H),
        );
        let page_scroll = self.profile.page_scroll;
        let region = begin_region(canvas, viewport, page_scroll);
        let mut action = None;
        let mut y = self.draw_profile_header(canvas, &mut action);
        for section in self.profile_sections() {
            y = self.draw_profile_section(canvas, y, section, &mut action) + SECTION_GAP;
        }
        if screens::button(
            canvas,
            "profile:view",
            Rect::from_min_size(Pos2::new(LEFT, y), Vec2::new(300.0, 48.0)),
            "Open in browser",
            ButtonKind::Ghost,
            true,
        ) {
            action = Some(Action::OpenInBrowser);
        }
        let page_height = y + 48.0 + 50.0;
        let focused = end_region(canvas, region);
        self.profile.page_height = page_height;

        // Keyboard and gamepad focus pulls the page along; mouse hover does
        // not, so pointing at a half-visible tile does not jump.
        if canvas.focus_visible
            && !covered
            && let Some(rect) = focused
        {
            let rect = rect.translate(Vec2::new(0.0, page_scroll));
            // Room for the section label above and the name below.
            let top = rect.min.y - 70.0;
            let bottom = rect.max.y + TILE_TEXT_H + 10.0;
            let target = &mut self.profile.page_scroll_target;
            if bottom <= theme::CANVAS_H - FOLLOW_BOTTOM {
                *target = 0.0;
            } else if top - *target < FOLLOW_TOP {
                *target = top - FOLLOW_TOP;
            } else if bottom - *target > theme::CANVAS_H - FOLLOW_BOTTOM {
                *target = bottom - (theme::CANVAS_H - FOLLOW_BOTTOM);
            }
        }

        // Under a popup the bar is drawn but ignores the pointer.
        let before = self.profile.page_scroll_target;
        let mut target = before;
        let mut idle_drag = None;
        screens::drag_scrollbar(
            canvas,
            "profile:page-scrollbar",
            Rect::from_min_size(
                Pos2::new(theme::CANVAS_W - 44.0, FOLLOW_TOP),
                Vec2::new(5.0, theme::CANVAS_H - FOLLOW_TOP - FOLLOW_BOTTOM),
            ),
            page_height,
            theme::CANVAS_H,
            &mut target,
            if covered {
                &mut idle_drag
            } else {
                &mut self.scroll_drag
            },
        );
        if target != before && !covered {
            self.profile.page_scroll_target = target;
            self.profile.page_scroll = target;
        }

        // Drawn last so it stays on top of content scrolled under it.
        let back_label = match self.profile.from {
            Screen::Placeholder => "Friends",
            Screen::Home => "Home",
            Screen::Chat => "Chat",
            Screen::Profile => "Profile",
            _ => "Back",
        };
        if screens::back_button(canvas, "profile:back", back_label) {
            self.leave_page();
            return;
        }

        canvas.input_enabled = input_was;
        if popup_open {
            self.draw_details_popup(canvas, None);
            return;
        }
        if let Some(action) = action {
            self.apply_profile_action(action);
        }
    }

    /// Applies the wheel and eases the page toward its scroll target.
    fn scroll_profile(&mut self, canvas: &Canvas, popup_open: bool) {
        let profile = &mut self.profile;
        let max = (profile.page_height - theme::CANVAS_H).max(0.0);
        let wheel = if popup_open {
            0.0
        } else {
            canvas.ui.input(|input| input.smooth_scroll_delta.y)
        };
        // The wheel is already smoothed by egui; move both values so it is
        // not eased a second time.
        profile.page_scroll_target = (profile.page_scroll_target - wheel).clamp(0.0, max);
        profile.page_scroll = (profile.page_scroll - wheel).clamp(0.0, max);
        let gap = profile.page_scroll_target - profile.page_scroll;
        if gap.abs() < 0.5 {
            profile.page_scroll = profile.page_scroll_target;
        } else {
            let dt = canvas.ui.input(|input| input.stable_dt).clamp(0.0, 0.1);
            profile.page_scroll += gap * (1.0 - (-dt * 14.0).exp());
            canvas.ui.ctx().request_repaint();
        }
    }

    /// The display name and username. The profile itself knows them best;
    /// links from an experience only carry one name.
    fn profile_names(&self) -> (String, String) {
        let known = self.profile.bundle.ready().map(|bundle| &bundle.profile);
        let pick = |loaded: Option<&String>, given: &String| {
            loaded
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(given)
                .clone()
        };
        let username = pick(known.map(|profile| &profile.name), &self.profile.username);
        let mut display = pick(
            known.map(|profile| &profile.display_name),
            &self.profile.display_name,
        );
        if display.is_empty() {
            display = format!("User {}", self.profile.user_id);
        }
        (display, username)
    }

    fn texture(&mut self, url: Option<&String>) -> Option<TextureHandle> {
        let url = url?;
        self.images.ensure(url);
        self.images.get(url).cloned()
    }

    /// Everything beside the avatar. Returns where the sections start.
    fn draw_profile_header(&mut self, canvas: &mut Canvas, action: &mut Option<Action>) -> f32 {
        let (display, username) = self.profile_names();
        let bundle = self.profile.bundle.ready().cloned();
        let headshot_url = self.profile.headshot_url.clone();
        let headshot = self.texture(headshot_url.as_ref());
        let avatar = self.texture(
            bundle
                .as_ref()
                .and_then(|bundle| bundle.avatar_url.as_ref()),
        );

        let avatar_panel = Rect::from_min_max(
            Pos2::new(LEFT, 170.0),
            Pos2::new(LEFT + 520.0, AVATAR_BOTTOM),
        );
        canvas.gradient_v(
            avatar_panel,
            Color32::from_rgb(47, 103, 126),
            Color32::from_rgb(23, 56, 67),
        );
        match (&avatar, &headshot) {
            (Some(texture), _) => canvas.image_cover(texture, avatar_panel, Color32::WHITE),
            (None, Some(texture)) => {
                canvas.image_contain(texture, avatar_panel.shrink(48.0), Color32::WHITE);
            }
            (None, None) => screens::default_profile(canvas, avatar_panel.shrink(80.0)),
        }
        canvas.rect_stroke(
            avatar_panel,
            0,
            Stroke::new(1.5, Color32::from_rgba_unmultiplied(170, 228, 247, 120)),
        );

        let head = Rect::from_min_size(Pos2::new(INFO_X, 180.0), Vec2::splat(108.0));
        match &headshot {
            Some(texture) => canvas.image_cover(texture, head, Color32::WHITE),
            None => screens::default_profile(canvas, head),
        }
        canvas.rect_stroke(head, 0, Stroke::new(1.0, Color32::from_white_alpha(40)));

        let name =
            util::truncate_to_width(&display, 900.0, |text| canvas.text_width(text, 42.0, true));
        canvas.text_with_shadow(
            Pos2::new(812.0, 202.0),
            Align2::LEFT_CENTER,
            &name,
            42.0,
            theme::TEXT_PRIMARY,
            true,
        );
        if bundle
            .as_ref()
            .is_some_and(|bundle| bundle.profile.verified)
        {
            let x = 812.0 + canvas.text_width(&name, 42.0, true) + 26.0;
            verified_badge(canvas, Pos2::new(x, 204.0), 26.0);
        }
        if !username.is_empty() {
            canvas.text_with_shadow(
                Pos2::new(812.0, 246.0),
                Align2::LEFT_CENTER,
                format!("@{username}"),
                22.0,
                theme::TEXT_SECONDARY,
                false,
            );
        }
        // Empty until Roblox has said; signed out it never does.
        if !self.profile.presence.is_empty() {
            canvas.circle_filled(
                Pos2::new(816.0, 286.0),
                4.0,
                if self.profile.presence == "Offline" {
                    theme::TEXT_MUTED
                } else {
                    theme::SUCCESS
                },
            );
            canvas.text_with_shadow(
                Pos2::new(828.0, 286.0),
                Align2::LEFT_CENTER,
                util::truncate_to_width(&self.profile.presence, 560.0, |text| {
                    canvas.text_width(text, 18.0, false)
                }),
                18.0,
                theme::TEXT_MUTED,
                false,
            );
        }

        if let Some(bundle) = &bundle {
            for (index, (value, label)) in [
                (bundle.friends, "Friends"),
                (bundle.followers, "Followers"),
                (bundle.following, "Following"),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = Rect::from_min_size(
                    Pos2::new(INFO_X + index as f32 * 202.0, 324.0),
                    Vec2::new(188.0, 44.0),
                );
                canvas.rect_filled(rect, 0, Color32::from_black_alpha(110));
                canvas.rect_stroke(rect, 0, Stroke::new(1.0, Color32::from_white_alpha(25)));
                canvas.text_centered(
                    rect,
                    format!("{} {label}", util::format_count(value)),
                    18.0,
                    theme::TEXT_SECONDARY,
                    false,
                );
            }
        }

        let user_id = self.profile.user_id;
        let session = self.session.as_ref();
        let own = session.is_some_and(|session| session.user.id == user_id);
        let more = session.is_some() && !own;
        let friends = self.is_friend(user_id);
        let blocked = self.is_blocked(user_id);
        let mut x = INFO_X;
        for (id, label, width, kind, shown, wanted) in [
            (
                "profile:chat",
                "Chat",
                188.0,
                ButtonKind::Primary,
                !own && !blocked,
                Action::Chat,
            ),
            (
                "profile:unblock",
                "Unblock",
                188.0,
                ButtonKind::Secondary,
                blocked,
                Action::Unblock,
            ),
            (
                "profile:add",
                "Add Friend",
                214.0,
                ButtonKind::Secondary,
                !own && !friends && !blocked,
                Action::AddFriend,
            ),
            (
                "profile:join",
                "Join",
                150.0,
                ButtonKind::Play,
                !own && !blocked && self.profile.place_id > 0,
                Action::Join,
            ),
        ] {
            if !shown {
                continue;
            }
            let rect = Rect::from_min_size(Pos2::new(x, 392.0), Vec2::new(width, 56.0));
            if screens::button(canvas, id, rect, label, kind, true) {
                *action = Some(wanted);
            }
            x += width + 16.0;
        }
        // The menu with Unfriend, Block and Report.
        if more
            && screens::ellipsis_button(
                canvas,
                "profile:more",
                Rect::from_min_size(Pos2::new(x, 392.0), Vec2::new(96.0, 56.0)),
            )
        {
            *action = Some(Action::More);
        }

        let bottom = match &self.profile.bundle {
            Load::Ready(bundle) => {
                let bundle = bundle.clone();
                let y = self.draw_about(canvas, 484.0, &bundle);
                self.draw_wearing(canvas, y + 30.0, &bundle)
            }
            Load::Failed(error) => {
                canvas.text(
                    Pos2::new(INFO_X, 500.0),
                    Align2::LEFT_TOP,
                    error,
                    18.0,
                    theme::NEGATIVE,
                    false,
                );
                if screens::button(
                    canvas,
                    "profile:retry",
                    Rect::from_min_size(Pos2::new(INFO_X, 544.0), Vec2::new(160.0, 48.0)),
                    "Retry",
                    ButtonKind::Secondary,
                    true,
                ) {
                    *action = Some(Action::Reload);
                }
                600.0
            }
            Load::Idle | Load::Loading => {
                canvas.text(
                    Pos2::new(INFO_X, 500.0),
                    Align2::LEFT_TOP,
                    "Loading profile...",
                    20.0,
                    theme::TEXT_MUTED,
                    false,
                );
                540.0
            }
        };
        bottom.max(AVATAR_BOTTOM) + 44.0
    }

    /// The bio, join date and visits. Returns the bottom edge.
    fn draw_about(&self, canvas: &Canvas, y: f32, bundle: &ProfileBundle) -> f32 {
        screens::section_label(canvas, INFO_X, y, "About");
        let mut y = y + 42.0;
        let loaded = match &self.profile.sections.about {
            Load::Ready(Some(about)) => about.trim(),
            _ => "",
        };
        let bio = if loaded.is_empty() {
            bundle.profile.description.trim()
        } else {
            loaded
        };
        let (text, color) = match &self.profile.sections.about {
            _ if !bio.is_empty() => (bio, theme::TEXT_SECONDARY),
            Load::Idle => ("Sign in to see their bio.", theme::TEXT_MUTED),
            Load::Loading => ("Loading...", theme::TEXT_MUTED),
            Load::Failed(error) => (error.as_str(), theme::NEGATIVE),
            Load::Ready(None) => ("Hidden", theme::TEXT_MUTED),
            Load::Ready(Some(_)) => ("No bio yet.", theme::TEXT_MUTED),
        };
        let rect = Rect::from_min_size(Pos2::new(INFO_X, y), Vec2::new(INFO_W, 0.0));
        let galley = canvas.wrapped(rect, text, 21.0, color, false);
        let height = galley.size().y / canvas.scale;
        canvas
            .painter
            .galley(canvas.pos(rect.min.x, rect.min.y), galley, color);
        y += height + 22.0;

        let mut facts = Vec::new();
        if !bundle.profile.created.is_empty() {
            facts.push(format!(
                "Joined {}",
                util::format_date(&bundle.profile.created)
            ));
        }
        if let Load::Ready(Some(created)) = &self.profile.sections.experiences
            && created.complete
            && !created.games.is_empty()
        {
            let visits = created.games.iter().map(|(_, visits)| visits).sum();
            facts.push(format!("{} place visits", util::format_count(visits)));
        }
        canvas.text_with_shadow(
            Pos2::new(INFO_X, y),
            Align2::LEFT_CENTER,
            facts.join("  ·  "),
            18.0,
            theme::TEXT_MUTED,
            false,
        );
        y + 12.0
    }

    fn draw_wearing(&mut self, canvas: &Canvas, y: f32, bundle: &ProfileBundle) -> f32 {
        let worn: Vec<&AvatarAsset> = bundle
            .assets
            .iter()
            .filter(|asset| is_wearable(asset))
            .take(WORN)
            .collect();
        if worn.is_empty() {
            return y;
        }
        screens::section_label(canvas, INFO_X, y, "Currently Wearing");
        let y = y + 42.0;
        for (index, asset) in worn.into_iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(INFO_X + index as f32 * (WORN_TILE + WORN_GAP), y),
                Vec2::splat(WORN_TILE),
            );
            canvas.rect_filled(rect, 0, theme::panel(210));
            match self.texture(bundle.asset_urls.get(&asset.id)) {
                Some(texture) => canvas.image_contain(&texture, rect.shrink(6.0), Color32::WHITE),
                None => {
                    canvas.text_centered(
                        rect,
                        util::initials(&asset.name),
                        28.0,
                        theme::TEXT_MUTED,
                        true,
                    );
                }
            }
            canvas.rect_stroke(rect, 0, Stroke::new(1.0, Color32::from_white_alpha(25)));
            canvas.text_with_shadow(
                Pos2::new(rect.min.x, rect.max.y + 8.0),
                Align2::LEFT_TOP,
                util::truncate_to_width(&asset.name, rect.width(), |text| {
                    canvas.text_width(text, 16.0, false)
                }),
                16.0,
                theme::TEXT_SECONDARY,
                false,
            );
        }
        y + WORN_TILE + 30.0
    }

    fn profile_sections(&self) -> [Section; 5] {
        let sections = &self.profile.sections;
        let game_tile = |game: &GameSummary, caption: String| Tile {
            name: game.name.clone(),
            caption,
            verified: false,
            action: Some(Action::Game {
                universe_id: game.universe_id,
                place_id: game.root_place_id,
            }),
            picture: Picture::Game(game.clone()),
        };
        [
            Section::new(
                "friends",
                "Friends",
                &sections.friends,
                "Sign in to see their friends.",
                "No friends to show.",
                |friends| {
                    friends
                        .iter()
                        .map(|entry| {
                            let friend = &entry.friend;
                            let name = if friend.display().is_empty() {
                                format!("User {}", friend.id)
                            } else {
                                friend.display().to_owned()
                            };
                            Tile {
                                caption: if friend.name.is_empty() {
                                    String::new()
                                } else {
                                    format!("@{}", friend.name)
                                },
                                verified: false,
                                action: Some(Action::Person {
                                    id: friend.id,
                                    name: name.clone(),
                                    username: friend.name.clone(),
                                    headshot_url: entry.headshot_url.clone(),
                                }),
                                picture: Picture::Face(entry.headshot_url.clone()),
                                name,
                            }
                        })
                        .collect()
                },
            ),
            Section::new(
                "communities",
                "Communities",
                &sections.communities,
                "",
                "Not in any communities.",
                |communities| {
                    communities
                        .iter()
                        .map(|community| Tile {
                            name: community.name.clone(),
                            caption: format!(
                                "{}  ·  {} members",
                                community.role,
                                util::format_count(community.member_count)
                            ),
                            verified: community.verified,
                            action: Some(Action::Community(community.id)),
                            picture: Picture::Image(community.icon_url.clone()),
                        })
                        .collect()
                },
            ),
            Section::new(
                "experiences",
                "Experiences",
                &sections.experiences,
                "",
                "No public experiences.",
                |created| {
                    created
                        .games
                        .iter()
                        .map(|(game, visits)| {
                            game_tile(game, format!("{} visits", util::format_count(*visits)))
                        })
                        .collect()
                },
            ),
            Section::new(
                "favorites",
                "Favorites",
                &sections.favorites,
                "",
                "No favorite experiences.",
                |games| {
                    games
                        .iter()
                        .map(|game| {
                            let caption = if game.creator_name.is_empty() {
                                String::new()
                            } else {
                                format!("By {}", game.creator_name)
                            };
                            game_tile(game, caption)
                        })
                        .collect()
                },
            ),
            Section::new(
                "badges",
                "Recent Badges",
                &sections.badges,
                "Sign in to see their badges.",
                "No badges yet.",
                |badges| {
                    badges
                        .iter()
                        .map(|badge| Tile {
                            name: badge.name.clone(),
                            caption: badge.description.replace(['\n', '\r'], " "),
                            verified: false,
                            action: None,
                            picture: Picture::Image(badge.icon_url.clone()),
                        })
                        .collect()
                },
            ),
        ]
    }

    /// Draws one section with its label at `y` and returns its bottom edge.
    fn draw_profile_section(
        &mut self,
        canvas: &mut Canvas,
        y: f32,
        section: Section,
        action: &mut Option<Action>,
    ) -> f32 {
        let Section {
            id,
            title,
            message,
            failed,
            mut tiles,
        } = section;
        screens::section_label(canvas, LEFT, y, title);
        let total = tiles.len();
        let expanded = self.profile.expanded.contains(id);
        if total > COLUMNS {
            let label = if expanded {
                "Show less".to_owned()
            } else {
                format!("Show {} more", total - COLUMNS)
            };
            let rect =
                Rect::from_min_size(Pos2::new(RIGHT - 160.0, y - 4.0), Vec2::new(160.0, 34.0));
            if screens::text_link(canvas, &format!("profile:{id}:all"), rect, &label, true) {
                *action = Some(Action::Toggle(id));
            }
            if !expanded {
                tiles.truncate(COLUMNS);
            }
        }
        let y = y + LABEL_GAP;
        if tiles.is_empty() {
            canvas.text_with_shadow(
                Pos2::new(LEFT, y + 14.0),
                Align2::LEFT_CENTER,
                message,
                22.0,
                if failed {
                    theme::NEGATIVE
                } else {
                    theme::TEXT_MUTED
                },
                false,
            );
            if failed
                && screens::button(
                    canvas,
                    &format!("profile:{id}:retry"),
                    Rect::from_min_size(Pos2::new(LEFT, y + 42.0), Vec2::new(160.0, 48.0)),
                    "Retry",
                    ButtonKind::Secondary,
                    true,
                )
            {
                *action = Some(Action::Reload);
            }
            return y + if failed { 100.0 } else { 36.0 };
        }

        let mut games: Vec<GameSummary> = tiles
            .iter()
            .filter_map(|tile| match &tile.picture {
                Picture::Game(game) => Some(game.clone()),
                _ => None,
            })
            .collect();
        self.ensure_thumbnails_for(&games);
        self.fill_player_counts(&mut games);
        let mut games = games.into_iter();

        let rows = tiles.len().div_ceil(COLUMNS);
        let scroll = self.profile.page_scroll;
        for (index, tile) in tiles.into_iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(
                    LEFT + (index % COLUMNS) as f32 * (TILE + TILE_GAP),
                    y + (index / COLUMNS) as f32 * ROW_STEP,
                ),
                Vec2::splat(TILE),
            );
            let game = match &tile.picture {
                Picture::Game(_) => games.next(),
                _ => None,
            };
            let tile_id = format!("profile:{id}:{index}");
            // Tiles out of view are not drawn and load no picture, but stay
            // reachable with the D-pad.
            if rect.max.y + TILE_TEXT_H < scroll + PAGE_CLIP_TOP
                || rect.min.y > scroll + theme::CANVAS_H
            {
                canvas.register(tile_id, rect, true);
                continue;
            }
            let activated = match (&tile.picture, &game) {
                (Picture::Game(_), Some(game)) => {
                    let texture = self.thumbnail(game.universe_id).cloned();
                    screens::game_card(canvas, &tile_id, rect, game, texture.as_ref())
                }
                (Picture::Image(url), _) => {
                    let texture = self.texture(url.as_ref());
                    picture_tile(canvas, &tile_id, rect, |canvas| match &texture {
                        Some(texture) => {
                            canvas.rect_filled(rect, 0, theme::panel(210));
                            canvas.image_contain(texture, rect, Color32::WHITE);
                        }
                        None => {
                            canvas.rect_filled(rect, 0, theme::PANEL_SOLID);
                            canvas.text_centered(
                                rect,
                                util::initials(&tile.name),
                                42.0,
                                theme::TEXT_MUTED,
                                true,
                            );
                        }
                    })
                }
                (Picture::Face(url), _) => {
                    let texture = self.texture(url.as_ref());
                    picture_tile(canvas, &tile_id, rect, |canvas| match &texture {
                        Some(texture) => canvas.image_cover(texture, rect, Color32::WHITE),
                        None => screens::default_profile(canvas, rect),
                    })
                }
                (Picture::Game(_), None) => false,
            };
            tile_text(canvas, rect, &tile);
            if activated && tile.action.is_some() {
                *action = tile.action;
            }
        }
        y + rows as f32 * ROW_STEP - 22.0
    }

    fn apply_profile_action(&mut self, action: Action) {
        let user_id = self.profile.user_id;
        let (display, username) = self.profile_names();
        match action {
            Action::Chat => {
                let from = self.profile_root();
                let headshot_url = self.profile.headshot_url.clone();
                self.open_chat_with(user_id, display, username, headshot_url, from);
            }
            Action::AddFriend => self.open_add_friend(Some((user_id, display))),
            Action::Join => {
                let target = self.friend_launch_target(user_id, &display, self.profile.place_id);
                self.open_launch(target, Screen::Profile);
            }
            Action::Unblock | Action::More => {
                let unblock = matches!(action, Action::Unblock);
                let person = Person {
                    user_id,
                    name: display,
                    username,
                    headshot_url: self.profile.headshot_url.clone(),
                    presence: self.profile.presence.clone(),
                    place_id: self.profile.place_id,
                };
                if unblock {
                    self.confirm_relation(person, Relation::Unblock, Screen::Profile);
                } else {
                    self.open_person_sidebar(person, true, Screen::Profile);
                }
            }
            Action::Reload => self.profile.reload(),
            Action::OpenInBrowser => {
                let url = format!("https://www.roblox.com/users/{user_id}/profile");
                if let Err(error) = open_url(&url) {
                    self.toast(error);
                }
            }
            Action::Toggle(id) => {
                if !self.profile.expanded.remove(id) {
                    self.profile.expanded.insert(id);
                }
            }
            Action::Person {
                id,
                name,
                username,
                headshot_url,
            } => self.open_profile(
                id,
                name,
                username,
                headshot_url,
                String::new(),
                0,
                Screen::Profile,
            ),
            Action::Community(id) => self.open_group_popup(id),
            Action::Game {
                universe_id,
                place_id,
            } => self.open_details(universe_id, place_id, Screen::Profile),
        }
    }
}

/// A square tile with the 2016 focus band on its edge.
fn picture_tile(canvas: &mut Canvas, id: &str, rect: Rect, draw: impl FnOnce(&Canvas)) -> bool {
    let response = canvas.focusable(id, rect, Sense::click());
    draw(canvas);
    if response.focused {
        canvas.focus_ring(rect, 0);
    } else {
        canvas.rect_stroke(rect, 0, Stroke::new(1.0, Color32::from_white_alpha(25)));
    }
    response.activated
}

fn tile_text(canvas: &Canvas, rect: Rect, tile: &Tile) {
    let badge_w = if tile.verified { 26.0 } else { 0.0 };
    let name = util::truncate_to_width(tile.name.trim(), rect.width() - badge_w, |text| {
        canvas.text_width(text, 21.0, false)
    });
    canvas.text_with_shadow(
        Pos2::new(rect.min.x, rect.max.y + 22.0),
        Align2::LEFT_CENTER,
        &name,
        21.0,
        theme::TEXT_PRIMARY,
        false,
    );
    if tile.verified {
        let x = rect.min.x + canvas.text_width(&name, 21.0, false) + 16.0;
        verified_badge(canvas, Pos2::new(x, rect.max.y + 23.0), 17.0);
    }
    let caption = util::truncate_to_width(tile.caption.trim(), rect.width(), |text| {
        canvas.text_width(text, 16.0, false)
    });
    canvas.text_with_shadow(
        Pos2::new(rect.min.x, rect.max.y + 48.0),
        Align2::LEFT_CENTER,
        caption,
        16.0,
        theme::TEXT_MUTED,
        false,
    );
}

fn is_wearable(asset: &AvatarAsset) -> bool {
    matches!(
        asset.asset_type.id,
        2 | 8 | 11 | 12 | 18 | 41 | 42 | 43 | 44 | 45 | 46 | 47
    )
}
