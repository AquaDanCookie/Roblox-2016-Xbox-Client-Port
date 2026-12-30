//! Popups over the experience page: the server browser, the full store,
//! the content maturity breakdown, the developer's community and social
//! links. They keep the 2016 shell's look: a dimmed page, a flat slate
//! panel, tracked uppercase labels and the white focus band.

use std::collections::HashMap;
use std::time::Instant;

use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use secrecy::ExposeSecret;

use crate::api::ApiError;
use crate::app::{App, LaunchTarget, open_url};
use crate::audio::Sfx;
use crate::canvas::Canvas;
use crate::input::Action;
use crate::models::{
    DetailsBundle, GroupBundle, Load, ServerJoin, ServerKind, ServerPage, ServerRow,
};
use crate::screens::details_sections::{self, social_glyph, verified_badge};
use crate::screens::{self, ButtonKind, Screen};
use crate::theme;
use crate::util;

const ROW_H: f32 = 112.0;
const ROW_GAP: f32 = 12.0;
const STORE_TILE: f32 = 168.0;
const STORE_GAP: f32 = 26.0;
const STORE_COLUMNS: usize = 4;
const GROUP_CARD: f32 = 232.0;
const GROUP_GAP: f32 = 26.0;
const GROUP_COLUMNS: usize = 5;

pub struct DetailsPopup {
    pub kind: PopupKind,
    pub opened_at: Instant,
    /// Control to focus on the first frame, so the D-pad starts inside.
    pub focus_pending: Option<String>,
    pub scroll: f32,
    pub scroll_target: f32,
    /// Height of the scrolling part as last drawn.
    pub content_height: f32,
}

pub enum PopupKind {
    Servers(Box<ServersPopup>),
    /// The full store; `selected` is the pass shown on the right.
    Store {
        selected: usize,
    },
    Maturity,
    Group(GroupPopup),
    /// Index into the bundle's social links.
    Social(usize),
}

pub struct ServersPopup {
    pub place_id: u64,
    pub tab: ServerKind,
    pub lists: [ServerList; 3],
    pub headshots: HashMap<u64, String>,
    pub token_headshots: HashMap<String, String>,
}

#[derive(Default)]
pub struct ServerList {
    pub rows: Vec<ServerRow>,
    pub next_cursor: Option<String>,
    pub state: Load<()>,
    pub loading_more: bool,
}

pub struct GroupPopup {
    pub group_id: u64,
    pub load: Load<GroupBundle>,
}

/// Headshot URLs for the server rows being drawn.
struct Faces {
    by_user: HashMap<u64, String>,
    by_token: HashMap<String, String>,
}

/// What a popup control asks for, applied after drawing.
enum Outcome {
    Close,
    Join(LaunchTarget),
    Tab(ServerKind),
    Refresh,
    LoadMore,
    Profile { id: u64, name: String },
    Details { universe_id: u64, place_id: u64 },
    OpenLink(String),
    CopyLink(String),
    RetryGroup,
}

/// Saved canvas state while a clipped, scrolled region is drawn.
pub struct ScrollRegion {
    scroll: f32,
    outer_clip: Rect,
    painter: egui::Painter,
    translate: Vec2,
    first_item: usize,
}

pub fn begin_region(canvas: &mut Canvas, rect: Rect, scroll: f32) -> ScrollRegion {
    let screen = canvas.screen_rect(rect);
    let outer_clip = canvas.ui.clip_rect();
    canvas.ui.set_clip_rect(screen.intersect(outer_clip));
    let clipped = canvas.painter.with_clip_rect(screen.intersect(outer_clip));
    let painter = std::mem::replace(&mut canvas.painter, clipped);
    let translate = canvas.translate;
    canvas.translate = translate - Vec2::new(0.0, scroll * canvas.scale);
    ScrollRegion {
        scroll,
        outer_clip,
        painter,
        translate,
        first_item: canvas.registry.len(),
    }
}

/// Restores the canvas and moves this region's controls to where they
/// appear on screen. Returns the rectangle of the focused control in the
/// region, if any, for keyboard follow.
pub fn end_region(canvas: &mut Canvas, region: ScrollRegion) -> Option<Rect> {
    for item in &mut canvas.registry[region.first_item..] {
        item.rect = item.rect.translate(Vec2::new(0.0, -region.scroll));
    }
    canvas.translate = region.translate;
    canvas.painter = region.painter;
    canvas.ui.set_clip_rect(region.outer_clip);
    let focused = canvas.focus.current.clone()?;
    canvas.registry[region.first_item..]
        .iter()
        .find(|item| item.id == focused)
        .map(|item| item.rect)
}

impl DetailsPopup {
    fn new(kind: PopupKind, focus: impl Into<String>) -> Self {
        Self {
            kind,
            opened_at: Instant::now(),
            focus_pending: Some(focus.into()),
            scroll: 0.0,
            scroll_target: 0.0,
            content_height: 0.0,
        }
    }

    fn reset_scroll(&mut self) {
        self.scroll = 0.0;
        self.scroll_target = 0.0;
    }
}

impl App {
    fn session_token(&self) -> Option<String> {
        self.session
            .as_ref()
            .map(|session| session.token.expose_secret().to_owned())
    }

    pub fn open_details_popup(&mut self, kind: PopupKind, focus: impl Into<String>) {
        self.scroll_drag = None;
        self.details.popup = Some(DetailsPopup::new(kind, focus));
    }

    pub fn open_servers_popup(&mut self, place_id: u64) {
        self.open_details_popup(
            PopupKind::Servers(Box::new(ServersPopup {
                place_id,
                tab: ServerKind::Public,
                lists: Default::default(),
                headshots: HashMap::new(),
                token_headshots: HashMap::new(),
            })),
            "popup:servers:tab:0",
        );
        self.ensure_server_list(ServerKind::Public, false);
    }

    pub fn open_group_popup(&mut self, group_id: u64) {
        self.open_details_popup(
            PopupKind::Group(GroupPopup {
                group_id,
                load: Load::Loading,
            }),
            "popup:close",
        );
        self.api.load_group(group_id, self.api_tx.clone());
    }

    pub fn close_details_popup(&mut self) {
        self.details.popup = None;
        self.scroll_drag = None;
    }

    /// Requests a server list when it has not been loaded yet. `force`
    /// reloads it (Refresh). Lists that need a session stay idle while
    /// signed out; the popup says so instead.
    fn ensure_server_list(&mut self, kind: ServerKind, force: bool) {
        let token = self.session_token();
        let Some(DetailsPopup {
            kind: PopupKind::Servers(servers),
            ..
        }) = &mut self.details.popup
        else {
            return;
        };
        if kind != ServerKind::Public && token.is_none() {
            return;
        }
        let list = &mut servers.lists[kind.index()];
        if !force && !list.state.is_idle() {
            return;
        }
        *list = ServerList {
            state: Load::Loading,
            ..ServerList::default()
        };
        self.api
            .load_servers(servers.place_id, kind, None, token, self.api_tx.clone());
    }

    fn load_more_servers(&mut self) {
        let token = self.session_token();
        let Some(DetailsPopup {
            kind: PopupKind::Servers(servers),
            ..
        }) = &mut self.details.popup
        else {
            return;
        };
        let kind = servers.tab;
        let list = &mut servers.lists[kind.index()];
        let Some(cursor) = list.next_cursor.clone() else {
            return;
        };
        if list.loading_more {
            return;
        }
        list.loading_more = true;
        self.api.load_servers(
            servers.place_id,
            kind,
            Some(cursor),
            token,
            self.api_tx.clone(),
        );
    }

    pub fn receive_servers(
        &mut self,
        place_id: u64,
        kind: ServerKind,
        append: bool,
        result: Result<ServerPage, ApiError>,
    ) {
        let Some(DetailsPopup {
            kind: PopupKind::Servers(servers),
            ..
        }) = &mut self.details.popup
        else {
            return;
        };
        if servers.place_id != place_id {
            return;
        }
        let list = &mut servers.lists[kind.index()];
        let mut failed_more = None;
        match result {
            Ok(page) => {
                servers.headshots.extend(page.headshots);
                servers.token_headshots.extend(page.token_headshots);
                if append {
                    // Pages can overlap when servers move between requests.
                    for row in page.rows {
                        if !list.rows.iter().any(|existing| existing.key == row.key) {
                            list.rows.push(row);
                        }
                    }
                } else {
                    list.rows = page.rows;
                }
                list.next_cursor = page.next_cursor;
                list.state = Load::Ready(());
            }
            Err(error) => {
                log::warn!("servers ({kind:?}): {}", error.detail());
                if append {
                    failed_more = Some(error.user_message());
                } else {
                    list.state = Load::Failed(error.user_message());
                }
            }
        }
        list.loading_more = false;
        if let Some(message) = failed_more {
            self.toast(format!("Could not load more servers: {message}"));
        }
    }

    pub fn receive_group(&mut self, group_id: u64, result: Result<GroupBundle, ApiError>) {
        if let Some(DetailsPopup {
            kind: PopupKind::Group(group),
            ..
        }) = &mut self.details.popup
            && group.group_id == group_id
        {
            if let Err(error) = &result {
                log::warn!("group {group_id}: {}", error.detail());
            }
            group.load = crate::api::load_state_from_result(result);
        }
    }

    /// Bumpers switch server tabs; triggers scroll the popup.
    pub fn details_popup_shoulder(&mut self, action: Action) {
        let Some(popup) = &mut self.details.popup else {
            return;
        };
        match action {
            Action::TabPrev | Action::TabNext => {
                if let PopupKind::Servers(servers) = &mut popup.kind {
                    let index = servers.tab.index();
                    let next = if action == Action::TabNext {
                        (index + 1) % 3
                    } else {
                        (index + 2) % 3
                    };
                    let kind = ServerKind::ALL[next];
                    servers.tab = kind;
                    popup.reset_scroll();
                    popup.focus_pending = Some(format!("popup:servers:tab:{next}"));
                    self.ensure_server_list(kind, false);
                }
            }
            Action::PagePrev => popup.scroll_target = (popup.scroll_target - 400.0).max(0.0),
            Action::PageNext => popup.scroll_target += 400.0,
            _ => {}
        }
    }

    /// Draws the open popup over the page. The page underneath has already
    /// been drawn with its input switched off. `bundle` is the experience,
    /// which only the community popup can do without: profiles open it too.
    pub fn draw_details_popup(&mut self, canvas: &mut Canvas, bundle: Option<&DetailsBundle>) {
        let Some(mut popup) = self.details.popup.take() else {
            return;
        };
        let progress = theme::popup_progress(popup.opened_at);
        if progress < 1.0 {
            canvas.ui.ctx().request_repaint();
        }

        let size = match popup.kind {
            PopupKind::Servers(_) | PopupKind::Store { .. } | PopupKind::Group(_) => {
                Vec2::new(1440.0, 880.0)
            }
            PopupKind::Maturity => Vec2::new(940.0, 620.0),
            PopupKind::Social(_) => Vec2::new(820.0, 460.0),
        };
        let center = Pos2::new(
            theme::CANVAS_W * 0.5,
            theme::CANVAS_H * 0.5 + 8.0 + (1.0 - progress) * 70.0,
        );
        let panel = Rect::from_center_size(center, size);

        // Modal: the page's controls leave the focus graph, and a
        // full-screen catcher keeps the pointer off them.
        canvas.registry.clear();
        canvas.rect_filled(
            screens::full(),
            0,
            Color32::from_black_alpha((200.0 * progress) as u8),
        );
        #[allow(deprecated)]
        let catcher = canvas.ui.interact(
            canvas.screen_rect(screens::full()),
            egui::Id::new("details:popup-modal"),
            Sense::click(),
        );
        let mut outcome = None;
        if catcher.clicked()
            && let Some(pointer) = canvas.ui.input(|input| input.pointer.interact_pos())
            && !canvas.screen_rect(panel).contains(pointer)
        {
            outcome = Some(Outcome::Close);
        }

        canvas.rect_filled(panel, 0, theme::PANEL_SOLID);
        canvas.rect_stroke(panel, 0, Stroke::new(1.0, Color32::from_white_alpha(35)));
        // The 2016 popups carried a thin accent rule along the top edge.
        canvas.rect_filled(
            Rect::from_min_size(panel.min, Vec2::new(panel.width(), 4.0)),
            0,
            theme::ACCENT,
        );

        let wheel = canvas.ui.input(|input| input.smooth_scroll_delta.y);
        let over_panel = canvas.ui.rect_contains_pointer(canvas.screen_rect(panel));
        if wheel != 0.0 && over_panel {
            popup.scroll_target -= wheel;
            popup.scroll -= wheel;
        }

        let drawn = match (&popup.kind, bundle) {
            (PopupKind::Group(_), _) => self.draw_group(canvas, &mut popup, panel),
            (PopupKind::Servers(_), Some(bundle)) => {
                self.draw_servers(canvas, &mut popup, panel, bundle)
            }
            (PopupKind::Store { .. }, Some(bundle)) => {
                self.draw_store(canvas, &mut popup, panel, bundle)
            }
            (PopupKind::Maturity, Some(bundle)) => self.draw_maturity(canvas, panel, bundle),
            (PopupKind::Social(index), Some(bundle)) => {
                self.draw_social(canvas, panel, bundle, *index)
            }
            (_, None) => None,
        };
        if outcome.is_none() {
            outcome = drawn;
        }
        if close_button(canvas, panel) {
            outcome = Some(Outcome::Close);
        }
        if let Some(Outcome::CopyLink(url)) = &outcome {
            canvas.ui.ctx().copy_text(url.clone());
        }

        if let Some(id) = popup.focus_pending.take() {
            if canvas.registry.iter().any(|item| item.id == id) {
                canvas.focus.set(id);
            } else if let Some(first) = canvas.registry.iter().find(|item| item.enabled) {
                canvas.focus.set(first.id.clone());
            }
        }

        self.details.popup = Some(popup);
        if let Some(outcome) = outcome {
            self.apply_popup_outcome(outcome, bundle.map(|bundle| bundle.details.id));
        }
    }

    fn apply_popup_outcome(&mut self, outcome: Outcome, open_universe: Option<u64>) {
        match outcome {
            Outcome::Close => {
                self.close_details_popup();
            }
            Outcome::Join(target) => {
                self.close_details_popup();
                self.open_launch(target, Screen::Details);
            }
            Outcome::Tab(kind) => {
                if let Some(popup) = &mut self.details.popup
                    && let PopupKind::Servers(servers) = &mut popup.kind
                    && servers.tab != kind
                {
                    servers.tab = kind;
                    popup.reset_scroll();
                    self.ensure_server_list(kind, false);
                }
            }
            Outcome::Refresh => {
                if let Some(DetailsPopup {
                    kind: PopupKind::Servers(servers),
                    ..
                }) = &self.details.popup
                {
                    let kind = servers.tab;
                    self.ensure_server_list(kind, true);
                }
            }
            Outcome::LoadMore => self.load_more_servers(),
            Outcome::Profile { id, name } => {
                self.close_details_popup();
                self.open_profile(id, name.clone(), name, None, String::new(), 0, self.screen);
            }
            Outcome::Details {
                universe_id,
                place_id,
            } => {
                if open_universe == Some(universe_id) {
                    self.close_details_popup();
                } else {
                    // Between experiences, keep the original way back
                    // instead of stacking pages.
                    let from = if self.screen == Screen::Profile {
                        Screen::Profile
                    } else {
                        self.details.from
                    };
                    self.open_details(universe_id, place_id, from);
                }
            }
            Outcome::OpenLink(url) => {
                if let Err(error) = open_url(&url) {
                    self.toast(error);
                }
            }
            Outcome::CopyLink(_) => {
                self.toast_silent("Link copied to the clipboard.");
            }
            Outcome::RetryGroup => {
                if let Some(DetailsPopup {
                    kind: PopupKind::Group(group),
                    ..
                }) = &mut self.details.popup
                {
                    group.load = Load::Loading;
                    let id = group.group_id;
                    self.api.load_group(id, self.api_tx.clone());
                }
            }
        }
    }

    // ---------------------------------------------------------------- servers

    fn draw_servers(
        &mut self,
        canvas: &mut Canvas,
        popup: &mut DetailsPopup,
        panel: Rect,
        bundle: &DetailsBundle,
    ) -> Option<Outcome> {
        let PopupKind::Servers(servers) = &popup.kind else {
            return None;
        };
        let tab = servers.tab;
        let mut outcome = None;
        header(canvas, panel, "Servers", &bundle.details.name);

        // Tabs, in the 2016 style: plain labels with an accent bar under
        // the selected one.
        let tabs_y = panel.min.y + 150.0;
        let mut x = panel.min.x + 48.0;
        for kind in ServerKind::ALL {
            let label = kind.label().to_uppercase();
            let width = canvas.text_width(&label, 22.0, false) + 1.5 * label.len() as f32;
            let rect = Rect::from_min_size(
                Pos2::new(x - 10.0, tabs_y - 24.0),
                Vec2::new(width + 20.0, 48.0),
            );
            let response = canvas.focusable(
                format!("popup:servers:tab:{}", kind.index()),
                rect,
                Sense::click(),
            );
            let selected = kind == tab;
            canvas.text_tracked(
                Pos2::new(x, tabs_y - 13.0),
                &label,
                22.0,
                if selected || response.focused {
                    theme::TEXT_PRIMARY
                } else {
                    theme::TEXT_MUTED
                },
                1.5,
                false,
            );
            if selected {
                canvas.rect_filled(
                    Rect::from_min_size(Pos2::new(x, tabs_y + 18.0), Vec2::new(width, 3.0)),
                    0,
                    theme::ACCENT,
                );
            }
            if response.focused {
                canvas.focus_ring_around(rect);
            }
            if response.activated {
                outcome = Some(Outcome::Tab(kind));
            }
            x += width + 56.0;
        }
        let refresh = Rect::from_min_size(
            Pos2::new(panel.max.x - 48.0 - 170.0, tabs_y - 26.0),
            Vec2::new(170.0, 52.0),
        );
        if screens::button(
            canvas,
            "popup:servers:refresh",
            refresh,
            "Refresh",
            ButtonKind::Secondary,
            true,
        ) {
            outcome = Some(Outcome::Refresh);
        }
        canvas.line(
            Pos2::new(panel.min.x + 48.0, tabs_y + 34.0),
            Pos2::new(panel.max.x - 48.0, tabs_y + 34.0),
            Stroke::new(1.0, Color32::from_white_alpha(24)),
        );

        let list = Rect::from_min_max(
            Pos2::new(panel.min.x + 48.0, tabs_y + 52.0),
            Pos2::new(panel.max.x - 70.0, panel.max.y - 36.0),
        );
        let signed_in = self.session.is_some();
        let PopupKind::Servers(servers) = &popup.kind else {
            return outcome;
        };
        let server_list = &servers.lists[tab.index()];

        // Messages instead of a list.
        let message = match (&server_list.state, tab) {
            (_, ServerKind::Friends) if !signed_in => {
                Some("Sign in to see the servers your friends are in.".to_owned())
            }
            (_, ServerKind::Private) if !signed_in => {
                Some("Sign in to see the private servers you can join.".to_owned())
            }
            (Load::Idle | Load::Loading, _) => Some("Loading servers...".to_owned()),
            (Load::Failed(error), _) => Some(error.clone()),
            (Load::Ready(()), _) if server_list.rows.is_empty() => Some(
                match tab {
                    ServerKind::Public => {
                        "No servers are running right now. Press Play to start one."
                    }
                    ServerKind::Friends => {
                        "None of your friends are in a server you can join right now."
                    }
                    ServerKind::Private if !bundle.details.private_servers_allowed => {
                        "This experience does not support private servers."
                    }
                    ServerKind::Private => {
                        "You don't have any private servers here. Private servers you own or are invited to show up in this list."
                    }
                }
                .to_owned(),
            ),
            _ => None,
        };
        if let Some(message) = message {
            let failed = matches!(server_list.state, Load::Failed(_));
            let text_rect = Rect::from_min_size(
                Pos2::new(list.min.x, list.min.y + 40.0),
                Vec2::new(list.width(), 120.0),
            );
            let galley = canvas.wrapped(
                text_rect,
                &message,
                24.0,
                if failed {
                    theme::NEGATIVE
                } else {
                    theme::TEXT_SECONDARY
                },
                false,
            );
            canvas.galley_clipped(text_rect.min, galley, theme::TEXT_SECONDARY, text_rect);
            if failed
                && screens::button(
                    canvas,
                    "popup:servers:retry",
                    Rect::from_min_size(
                        Pos2::new(list.min.x, list.min.y + 140.0),
                        Vec2::new(200.0, 56.0),
                    ),
                    "Retry",
                    ButtonKind::Primary,
                    true,
                )
            {
                outcome = Some(Outcome::Refresh);
            }
            popup.content_height = 0.0;
            return outcome;
        }

        let rows = server_list.rows.clone();
        let next_cursor = server_list.next_cursor.is_some();
        let loading_more = server_list.loading_more;
        let faces = Faces {
            by_user: servers.headshots.clone(),
            by_token: servers.token_headshots.clone(),
        };
        let content_height = rows.len() as f32 * (ROW_H + ROW_GAP)
            + if next_cursor || loading_more {
                90.0
            } else {
                0.0
            };
        step_scroll(canvas, popup, list.height(), content_height);

        let region = begin_region(canvas, list, popup.scroll);
        for (index, row) in rows.iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(list.min.x, list.min.y + index as f32 * (ROW_H + ROW_GAP)),
                Vec2::new(list.width(), ROW_H),
            );
            // Skip rows far outside the view; they still need their join
            // button registered for the D-pad only when close by.
            if rect.max.y < list.min.y + popup.scroll - 2.0 * ROW_H
                || rect.min.y > list.max.y + popup.scroll + 2.0 * ROW_H
            {
                continue;
            }
            if let Some(target) = self.server_row(canvas, rect, index, row, tab, &faces, bundle) {
                outcome = Some(Outcome::Join(target));
            }
        }
        let footer_y = list.min.y + rows.len() as f32 * (ROW_H + ROW_GAP) + 10.0;
        if loading_more {
            canvas.text(
                Pos2::new(list.center().x, footer_y + 30.0),
                Align2::CENTER_CENTER,
                "Loading more servers...",
                22.0,
                theme::TEXT_MUTED,
                false,
            );
        } else if next_cursor
            && screens::button(
                canvas,
                "popup:servers:more",
                Rect::from_center_size(
                    Pos2::new(list.center().x, footer_y + 30.0),
                    Vec2::new(280.0, 56.0),
                ),
                "Load More",
                ButtonKind::Secondary,
                true,
            )
        {
            outcome = Some(Outcome::LoadMore);
        }
        let focused = end_region(canvas, region);
        follow_focus(canvas, popup, list, focused);
        scrollbar(self, canvas, popup, list, content_height);
        outcome
    }

    /// One server: who is in it, how full it is, and JOIN.
    #[allow(clippy::too_many_arguments)]
    fn server_row(
        &mut self,
        canvas: &mut Canvas,
        rect: Rect,
        index: usize,
        row: &ServerRow,
        tab: ServerKind,
        faces: &Faces,
        bundle: &DetailsBundle,
    ) -> Option<LaunchTarget> {
        canvas.rect_filled(rect, 0, Color32::from_rgb(35, 52, 60));
        canvas.rect_stroke(rect, 0, Stroke::new(1.0, Color32::from_white_alpha(16)));

        let mut left = rect.min.x + 28.0;
        // A private server leads with its owner's picture, like Roblox's
        // own server list.
        if tab == ServerKind::Private {
            let tile = Rect::from_min_size(
                Pos2::new(left - 6.0, rect.center().y - 40.0),
                Vec2::splat(80.0),
            );
            let url = faces.by_user.get(&row.owner_id);
            self.face_tile(canvas, tile, url);
            left = tile.max.x + 24.0;
        }
        let full = row.max_players > 0 && row.playing >= row.max_players;
        let count = if row.max_players > 0 {
            format!("{} of {} people max", row.playing, row.max_players)
        } else {
            format!("{} playing", row.playing)
        };
        let (title, detail) = match tab {
            ServerKind::Private => (
                row.name
                    .clone()
                    .unwrap_or_else(|| "Private Server".to_owned()),
                match &row.owner {
                    Some(owner) => format!("Owned by {owner}  ·  {count}"),
                    None => count.clone(),
                },
            ),
            ServerKind::Friends => {
                let names: Vec<&str> = row.players.iter().map(|(_, name)| name.as_str()).collect();
                (
                    count.clone(),
                    if names.is_empty() {
                        "Friends are playing here".to_owned()
                    } else {
                        format!("With {}", names.join(", "))
                    },
                )
            }
            ServerKind::Public => (
                count.clone(),
                match row.ping {
                    Some(ping) => format!("Ping {ping} ms"),
                    None => String::new(),
                },
            ),
        };
        let text_w = (rect.min.x + 610.0 - left).min(560.0);
        let title =
            util::truncate_to_width(&title, text_w, |text| canvas.text_width(text, 26.0, false));
        canvas.text(
            Pos2::new(left, rect.min.y + 32.0),
            Align2::LEFT_CENTER,
            title,
            26.0,
            theme::TEXT_PRIMARY,
            false,
        );
        let detail =
            util::truncate_to_width(&detail, text_w, |text| canvas.text_width(text, 19.0, false));
        canvas.text(
            Pos2::new(left, rect.min.y + 62.0),
            Align2::LEFT_CENTER,
            detail,
            19.0,
            theme::TEXT_MUTED,
            false,
        );
        // Capacity bar.
        let bar = Rect::from_min_size(Pos2::new(left, rect.min.y + 84.0), Vec2::new(320.0, 6.0));
        canvas.rect_filled(bar, 0, Color32::from_white_alpha(28));
        if row.max_players > 0 {
            let ratio = (row.playing as f32 / row.max_players as f32).clamp(0.0, 1.0);
            canvas.rect_filled(
                Rect::from_min_size(bar.min, Vec2::new(bar.width() * ratio, bar.height())),
                0,
                if full {
                    theme::TEXT_MUTED
                } else {
                    theme::ACCENT
                },
            );
        }

        // People: the faces of everyone Roblox shows (named friends, or the
        // anonymous tokens of a public server), otherwise a seat per player.
        // Both fill the space up to the JOIN button and no further; what does
        // not fit is summed up in a count at the end of the row.
        let faces_x = rect.min.x + 640.0;
        let people_right = rect.max.x - 28.0 - 200.0 - 28.0;
        let people: Vec<Option<&String>> = if !row.players.is_empty() {
            row.players
                .iter()
                .map(|(user_id, _)| faces.by_user.get(user_id))
                .collect()
        } else {
            row.player_tokens
                .iter()
                .map(|token| faces.by_token.get(token))
                .collect()
        };
        if !people.is_empty() {
            let total = people.len().max(row.playing as usize);
            let (shown, label) =
                fit_row(canvas, faces_x, people_right, 64.0, 10.0, total, |shown| {
                    format!("+{}", total - shown)
                });
            for (slot, url) in people.iter().take(shown).enumerate() {
                let tile = Rect::from_min_size(
                    Pos2::new(faces_x + slot as f32 * 74.0, rect.center().y - 32.0),
                    Vec2::splat(64.0),
                );
                self.face_tile(canvas, tile, *url);
            }
            if let Some(label) = label {
                canvas.text(
                    Pos2::new(people_right, rect.center().y),
                    Align2::RIGHT_CENTER,
                    label,
                    22.0,
                    theme::TEXT_SECONDARY,
                    false,
                );
            }
        } else if row.max_players > 0 {
            let max = row.max_players as usize;
            let (seats, label) = fit_row(canvas, faces_x, people_right, 28.0, 8.0, max, |_| {
                format!("{} / {}", row.playing, row.max_players)
            });
            for slot in 0..seats {
                let tile = Rect::from_min_size(
                    Pos2::new(faces_x + slot as f32 * 36.0, rect.center().y - 14.0),
                    Vec2::splat(28.0),
                );
                if (slot as u64) < row.playing {
                    screens::default_profile(canvas, tile);
                } else {
                    canvas.rect_stroke(tile, 0, Stroke::new(1.0, Color32::from_white_alpha(40)));
                }
            }
            if let Some(label) = label {
                canvas.text(
                    Pos2::new(people_right, rect.center().y),
                    Align2::RIGHT_CENTER,
                    label,
                    20.0,
                    theme::TEXT_SECONDARY,
                    false,
                );
            }
        }

        let join_rect = Rect::from_min_size(
            Pos2::new(rect.max.x - 28.0 - 200.0, rect.center().y - 30.0),
            Vec2::new(200.0, 60.0),
        );
        let target = match &row.join {
            ServerJoin::Instance(id) => Some(LaunchTarget {
                name: bundle.details.name.clone(),
                place_id: bundle.details.root_place_id,
                universe_id: bundle.details.id,
                game_instance: Some(id.clone()),
                access_code: None,
            }),
            ServerJoin::AccessCode(code) => Some(LaunchTarget {
                name: bundle.details.name.clone(),
                place_id: bundle.details.root_place_id,
                universe_id: bundle.details.id,
                game_instance: None,
                access_code: Some(code.clone()),
            }),
            ServerJoin::Unavailable => None,
        };
        let clicked = screens::button(
            canvas,
            &format!("popup:servers:join:{index}"),
            join_rect,
            if target.is_some() {
                "Join"
            } else {
                "Unavailable"
            },
            ButtonKind::Play,
            target.is_some(),
        );
        if clicked {
            // The launch swoosh confirms the join; skip the select click.
            if matches!(canvas.sfx.last(), Some(Sfx::Select)) {
                canvas.sfx.pop();
            }
            return target;
        }
        None
    }

    /// A square headshot on the shell's slate tile, or the default
    /// profile picture while it loads or when there is none.
    fn face_tile(&mut self, canvas: &Canvas, tile: Rect, url: Option<&String>) {
        let texture = url.and_then(|url| {
            self.images.ensure(url);
            self.images.get(url).cloned()
        });
        match texture {
            Some(texture) => {
                canvas.rect_filled(tile, 0, Color32::from_rgb(61, 87, 97));
                canvas.image_cover(&texture, tile, Color32::WHITE);
            }
            None => screens::default_profile(canvas, tile),
        }
    }

    // ------------------------------------------------------------------ store

    fn draw_store(
        &mut self,
        canvas: &mut Canvas,
        popup: &mut DetailsPopup,
        panel: Rect,
        bundle: &DetailsBundle,
    ) -> Option<Outcome> {
        let PopupKind::Store { selected } = popup.kind else {
            return None;
        };
        let mut outcome = None;
        header(canvas, panel, "Store", &bundle.details.name);
        let passes = &bundle.passes;
        if passes.is_empty() {
            canvas.text(
                Pos2::new(panel.min.x + 48.0, panel.min.y + 190.0),
                Align2::LEFT_CENTER,
                "This experience has no passes for sale.",
                24.0,
                theme::TEXT_SECONDARY,
                false,
            );
            return None;
        }
        let selected = selected.min(passes.len() - 1);
        for pass in passes {
            if let Some(url) = &pass.icon_url {
                self.images.ensure(url);
            }
        }

        let grid_w = STORE_COLUMNS as f32 * STORE_TILE + (STORE_COLUMNS - 1) as f32 * STORE_GAP;
        let list = Rect::from_min_size(
            Pos2::new(panel.min.x + 48.0, panel.min.y + 140.0),
            Vec2::new(grid_w + 20.0, panel.height() - 140.0 - 36.0),
        );
        let row_h = STORE_TILE + 12.0 + 2.0 * 24.0 + 8.0 + 34.0 + 30.0;
        let rows = passes.len().div_ceil(STORE_COLUMNS);
        let content_height = rows as f32 * row_h;
        step_scroll(canvas, popup, list.height(), content_height);

        let mut new_selected = selected;
        let region = begin_region(canvas, list, popup.scroll);
        for (index, pass) in passes.iter().enumerate() {
            let column = index % STORE_COLUMNS;
            let row = index / STORE_COLUMNS;
            let origin = Pos2::new(
                list.min.x + 6.0 + column as f32 * (STORE_TILE + STORE_GAP),
                list.min.y + 8.0 + row as f32 * row_h,
            );
            let texture = pass
                .icon_url
                .as_ref()
                .and_then(|url| self.images.get(url))
                .cloned();
            let tile = details_sections::pass_tile(
                canvas,
                format!("popup:store:{index}"),
                origin,
                STORE_TILE,
                pass,
                texture.as_ref(),
            );
            if index == selected && !tile.focused {
                canvas.rect_stroke(
                    Rect::from_min_size(origin, Vec2::splat(STORE_TILE)),
                    0,
                    Stroke::new(2.0, theme::ACCENT_BRIGHT),
                );
            }
            if tile.activated || (tile.focused && canvas.focus_visible) {
                new_selected = index;
            }
        }
        let focused = end_region(canvas, region);
        follow_focus(canvas, popup, list, focused);
        scrollbar(self, canvas, popup, list, content_height);
        popup.kind = PopupKind::Store {
            selected: new_selected,
        };

        // Detail pane for the selected pass.
        let pass = &passes[new_selected];
        let pane = Rect::from_min_max(
            Pos2::new(list.max.x + 48.0, panel.min.y + 140.0),
            Pos2::new(panel.max.x - 48.0, panel.max.y - 40.0),
        );
        canvas.rect_filled(pane, 0, Color32::from_rgb(35, 52, 60));
        canvas.rect_stroke(pane, 0, Stroke::new(1.0, Color32::from_white_alpha(16)));
        let icon = Rect::from_min_size(
            Pos2::new(pane.min.x + 32.0, pane.min.y + 32.0),
            Vec2::splat(180.0),
        );
        canvas.rect_filled(icon, 0, theme::PANEL_SOLID);
        match pass
            .icon_url
            .as_ref()
            .and_then(|url| self.images.get(url))
            .cloned()
        {
            Some(texture) => canvas.image_contain(&texture, icon.shrink(10.0), Color32::WHITE),
            None => details_sections::ticket_glyph(canvas, icon.center(), 100.0),
        }
        let text_x = icon.max.x + 28.0;
        let text_w = pane.max.x - 32.0 - text_x;
        let name_rect =
            Rect::from_min_size(Pos2::new(text_x, icon.min.y), Vec2::new(text_w, 110.0));
        let name = canvas.wrapped(name_rect, &pass.name, 32.0, theme::TEXT_PRIMARY, false);
        let name_h = (name.size().y / canvas.scale).min(110.0);
        canvas.galley_clipped(name_rect.min, name, theme::TEXT_PRIMARY, name_rect);
        canvas.text(
            Pos2::new(text_x, icon.min.y + name_h + 26.0),
            Align2::LEFT_CENTER,
            format!("R$ {}", util::format_number(pass.price)),
            30.0,
            theme::ROBUX,
            false,
        );
        if pass.owned {
            let badge = Rect::from_min_size(
                Pos2::new(text_x, icon.min.y + name_h + 52.0),
                Vec2::new(110.0, 32.0),
            );
            canvas.rect_filled(badge, 0, theme::SUCCESS);
            canvas.text_centered(badge, "OWNED", 18.0, theme::TEXT_PRIMARY, false);
        }

        let description_rect = Rect::from_min_max(
            Pos2::new(pane.min.x + 32.0, icon.max.y + 32.0),
            Pos2::new(pane.max.x - 32.0, pane.max.y - 190.0),
        );
        let description = if pass.description.is_empty() {
            "No description was provided."
        } else {
            pass.description.as_str()
        };
        let galley = canvas.wrapped(
            description_rect,
            description,
            22.0,
            theme::TEXT_SECONDARY,
            false,
        );
        canvas.galley_clipped(
            description_rect.min,
            galley,
            theme::TEXT_SECONDARY,
            description_rect,
        );

        let note_rect = Rect::from_min_size(
            Pos2::new(pane.min.x + 32.0, pane.max.y - 176.0),
            Vec2::new(pane.width() - 64.0, 70.0),
        );
        let note = if pass.owned {
            "You own this pass. Its perks apply the next time you play."
        } else {
            "Passes are bought from the experience's own shop once you're in game."
        };
        let note = canvas.wrapped(note_rect, note, 19.0, theme::TEXT_MUTED, false);
        canvas.galley_clipped(note_rect.min, note, theme::TEXT_MUTED, note_rect);
        if screens::button(
            canvas,
            "popup:store:play",
            Rect::from_min_size(
                Pos2::new(pane.min.x + 32.0, pane.max.y - 96.0),
                Vec2::new(pane.width() - 64.0, 64.0),
            ),
            "Play",
            ButtonKind::Play,
            true,
        ) {
            if matches!(canvas.sfx.last(), Some(Sfx::Select)) {
                canvas.sfx.pop();
            }
            outcome = Some(Outcome::Join(LaunchTarget {
                name: bundle.details.name.clone(),
                place_id: bundle.details.root_place_id,
                universe_id: bundle.details.id,
                game_instance: None,
                access_code: None,
            }));
        }
        outcome
    }

    // --------------------------------------------------------------- maturity

    fn draw_maturity(
        &mut self,
        canvas: &mut Canvas,
        panel: Rect,
        bundle: &DetailsBundle,
    ) -> Option<Outcome> {
        header(canvas, panel, "Content Maturity", &bundle.details.name);
        let left = panel.min.x + 48.0;
        let width = panel.width() - 96.0;
        let label = bundle.maturity.as_deref().unwrap_or("Unrated");
        canvas.text(
            Pos2::new(left, panel.min.y + 180.0),
            Align2::LEFT_CENTER,
            label,
            48.0,
            theme::TEXT_PRIMARY,
            true,
        );
        let summary_rect =
            Rect::from_min_size(Pos2::new(left, panel.min.y + 222.0), Vec2::new(width, 90.0));
        let summary = canvas.wrapped(
            summary_rect,
            maturity_summary(label),
            22.0,
            theme::TEXT_SECONDARY,
            false,
        );
        canvas.galley_clipped(
            summary_rect.min,
            summary,
            theme::TEXT_SECONDARY,
            summary_rect,
        );

        let mut y = panel.min.y + 330.0;
        screens::section_label(canvas, left, y, "Content");
        y += 50.0;
        if bundle.maturity_descriptors.is_empty() {
            let text = if self.session.is_some() {
                "Roblox lists no specific content descriptors for this experience."
            } else {
                "Sign in to see the content descriptors behind this label."
            };
            canvas.text(
                Pos2::new(left, y + 14.0),
                Align2::LEFT_CENTER,
                text,
                22.0,
                theme::TEXT_MUTED,
                false,
            );
        } else {
            // Descriptor chips, wrapping onto new lines.
            let mut x = left;
            for descriptor in &bundle.maturity_descriptors {
                let w = canvas.text_width(descriptor, 22.0, false) + 36.0;
                if x + w > left + width {
                    x = left;
                    y += 54.0;
                }
                let chip = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, 42.0));
                canvas.rect_filled(chip, 0, Color32::from_rgb(35, 52, 60));
                canvas.rect_stroke(chip, 0, Stroke::new(1.0, Color32::from_white_alpha(24)));
                canvas.text_centered(chip, descriptor, 22.0, theme::TEXT_PRIMARY, false);
                x += w + 14.0;
            }
        }

        if screens::button(
            canvas,
            "popup:maturity:ok",
            Rect::from_min_size(
                Pos2::new(panel.max.x - 48.0 - 220.0, panel.max.y - 48.0 - 60.0),
                Vec2::new(220.0, 60.0),
            ),
            "OK",
            ButtonKind::Primary,
            true,
        ) {
            return Some(Outcome::Close);
        }
        None
    }

    // ------------------------------------------------------------------ group

    fn draw_group(
        &mut self,
        canvas: &mut Canvas,
        popup: &mut DetailsPopup,
        panel: Rect,
    ) -> Option<Outcome> {
        let PopupKind::Group(group) = &popup.kind else {
            return None;
        };
        let left = panel.min.x + 48.0;
        let group = match &group.load {
            Load::Ready(group) => group.clone(),
            Load::Idle | Load::Loading => {
                header(canvas, panel, "Community", "");
                canvas.text(
                    Pos2::new(left, panel.min.y + 190.0),
                    Align2::LEFT_CENTER,
                    "Loading community...",
                    24.0,
                    theme::TEXT_SECONDARY,
                    false,
                );
                return None;
            }
            Load::Failed(error) => {
                header(canvas, panel, "Community", "");
                canvas.text(
                    Pos2::new(left, panel.min.y + 190.0),
                    Align2::LEFT_CENTER,
                    error,
                    24.0,
                    theme::NEGATIVE,
                    false,
                );
                if screens::button(
                    canvas,
                    "popup:group:retry",
                    Rect::from_min_size(
                        Pos2::new(left, panel.min.y + 240.0),
                        Vec2::new(200.0, 56.0),
                    ),
                    "Retry",
                    ButtonKind::Primary,
                    true,
                ) {
                    return Some(Outcome::RetryGroup);
                }
                return None;
            }
        };
        let mut outcome = None;

        // Header: icon, name with the verified check, owner and members.
        let icon = Rect::from_min_size(Pos2::new(left, panel.min.y + 52.0), Vec2::splat(150.0));
        canvas.rect_filled(icon, 0, Color32::from_rgb(35, 52, 60));
        if let Some(url) = &group.icon_url {
            self.images.ensure(url);
            if let Some(texture) = self.images.get(url).cloned() {
                canvas.image_cover(&texture, icon, Color32::WHITE);
            }
        }
        canvas.rect_stroke(icon, 0, Stroke::new(1.0, Color32::from_white_alpha(24)));
        let text_x = icon.max.x + 32.0;
        let name = util::truncate_to_width(&group.name, 900.0, |text| {
            canvas.text_width(text, 44.0, true)
        });
        let name_w = canvas.text_width(&name, 44.0, true);
        canvas.text(
            Pos2::new(text_x, icon.min.y + 30.0),
            Align2::LEFT_CENTER,
            &name,
            44.0,
            theme::TEXT_PRIMARY,
            true,
        );
        if group.verified {
            verified_badge(
                canvas,
                Pos2::new(text_x + name_w + 24.0, icon.min.y + 32.0),
                26.0,
            );
        }
        canvas.text(
            Pos2::new(text_x, icon.min.y + 76.0),
            Align2::LEFT_CENTER,
            format!(
                "Community  ·  {} Members",
                util::format_count(group.member_count)
            ),
            21.0,
            theme::TEXT_MUTED,
            false,
        );
        if group.owner_id > 0 && !group.owner_name.is_empty() {
            let label = format!("Owned by {}", group.owner_name);
            let w = canvas.text_width(&label, 21.0, false);
            let rect = Rect::from_min_size(
                Pos2::new(text_x - 6.0, icon.min.y + 100.0),
                Vec2::new(w + 12.0, 36.0),
            );
            let response = canvas.focusable("popup:group:owner", rect, Sense::click());
            canvas.text(
                Pos2::new(text_x, rect.center().y),
                Align2::LEFT_CENTER,
                &label,
                21.0,
                if response.focused {
                    theme::FOCUS
                } else {
                    theme::ACCENT_BRIGHT
                },
                false,
            );
            if response.focused {
                canvas.focus_ring_around(rect);
            }
            if response.activated {
                outcome = Some(Outcome::Profile {
                    id: group.owner_id,
                    name: group.owner_name.clone(),
                });
            }
        }

        let description_rect = Rect::from_min_size(
            Pos2::new(left, icon.max.y + 24.0),
            Vec2::new(panel.width() - 96.0, 84.0),
        );
        let description = if group.description.is_empty() {
            "This community has no description."
        } else {
            group.description.as_str()
        };
        let galley = canvas.wrapped(
            description_rect,
            description,
            21.0,
            theme::TEXT_SECONDARY,
            false,
        );
        canvas.galley_clipped(
            description_rect.min,
            galley,
            theme::TEXT_SECONDARY,
            description_rect,
        );

        let label_y = description_rect.max.y + 18.0;
        screens::section_label(canvas, left, label_y, "Experiences");
        let list = Rect::from_min_max(
            Pos2::new(left, label_y + 46.0),
            Pos2::new(panel.max.x - 70.0, panel.max.y - 30.0),
        );
        if group.games.is_empty() {
            canvas.text(
                Pos2::new(left, list.min.y + 24.0),
                Align2::LEFT_CENTER,
                "This community has no public experiences.",
                22.0,
                theme::TEXT_MUTED,
                false,
            );
            return outcome;
        }
        let games: Vec<_> = group.games.iter().map(|(game, _)| game.clone()).collect();
        self.ensure_thumbnails_for(&games);
        let row_h = GROUP_CARD + 64.0;
        let rows = group.games.len().div_ceil(GROUP_COLUMNS);
        let content_height = rows as f32 * row_h;
        step_scroll(canvas, popup, list.height(), content_height);

        let region = begin_region(canvas, list, popup.scroll);
        for (index, (game, visits)) in group.games.iter().enumerate() {
            let column = index % GROUP_COLUMNS;
            let row = index / GROUP_COLUMNS;
            let rect = Rect::from_min_size(
                Pos2::new(
                    list.min.x + 6.0 + column as f32 * (GROUP_CARD + GROUP_GAP),
                    list.min.y + 8.0 + row as f32 * row_h,
                ),
                Vec2::splat(GROUP_CARD),
            );
            let texture = self.thumbnail(game.universe_id).cloned();
            if screens::game_card_with_detail(
                canvas,
                &format!("popup:group:game:{index}"),
                rect,
                rect,
                game,
                texture.as_ref(),
                Some(&format!("{} visits", util::format_count(*visits))),
            ) {
                outcome = Some(Outcome::Details {
                    universe_id: game.universe_id,
                    place_id: game.root_place_id,
                });
            }
            let name = util::truncate_to_width(&game.name, GROUP_CARD, |text| {
                canvas.text_width(text, 20.0, false)
            });
            canvas.text(
                Pos2::new(rect.min.x, rect.max.y + 22.0),
                Align2::LEFT_CENTER,
                name,
                20.0,
                theme::TEXT_SECONDARY,
                false,
            );
        }
        let focused = end_region(canvas, region);
        follow_focus(canvas, popup, list, focused);
        scrollbar(self, canvas, popup, list, content_height);
        outcome
    }

    // ----------------------------------------------------------------- social

    fn draw_social(
        &mut self,
        canvas: &mut Canvas,
        panel: Rect,
        bundle: &DetailsBundle,
        index: usize,
    ) -> Option<Outcome> {
        let link = bundle.social_links.get(index)?;
        header(canvas, panel, &link.label(), &bundle.details.name);
        let tile = Rect::from_min_size(
            Pos2::new(panel.min.x + 48.0, panel.min.y + 140.0),
            Vec2::splat(150.0),
        );
        canvas.rect_filled(tile, 0, Color32::from_rgb(35, 52, 60));
        canvas.rect_stroke(tile, 0, Stroke::new(1.0, Color32::from_white_alpha(18)));
        social_glyph(
            canvas,
            tile.center(),
            150.0 * 0.42,
            &link.kind,
            &link.label(),
        );

        let text_x = tile.max.x + 32.0;
        let text_w = panel.max.x - 48.0 - text_x;
        let title = if link.title.trim().is_empty() {
            link.label()
        } else {
            link.title.trim().to_owned()
        };
        let title =
            util::truncate_to_width(&title, text_w, |text| canvas.text_width(text, 30.0, false));
        canvas.text(
            Pos2::new(text_x, tile.min.y + 30.0),
            Align2::LEFT_CENTER,
            title,
            30.0,
            theme::TEXT_PRIMARY,
            false,
        );
        let url = util::truncate_to_width(&link.url, text_w, |text| {
            canvas.text_width(text, 20.0, false)
        });
        canvas.text(
            Pos2::new(text_x, tile.min.y + 72.0),
            Align2::LEFT_CENTER,
            url,
            20.0,
            theme::ACCENT_BRIGHT,
            false,
        );
        let note_rect = Rect::from_min_size(
            Pos2::new(text_x, tile.min.y + 98.0),
            Vec2::new(text_w, 60.0),
        );
        let note = canvas.wrapped(
            note_rect,
            "This link leads outside Roblox. Copy it to open it on your phone or another device.",
            18.0,
            theme::TEXT_MUTED,
            false,
        );
        canvas.galley_clipped(note_rect.min, note, theme::TEXT_MUTED, note_rect);

        let buttons_y = panel.max.y - 48.0 - 60.0;
        let mut outcome = None;
        if screens::button(
            canvas,
            "popup:social:copy",
            Rect::from_min_size(
                Pos2::new(panel.min.x + 48.0, buttons_y),
                Vec2::new(300.0, 60.0),
            ),
            "Copy Link",
            ButtonKind::Primary,
            true,
        ) {
            outcome = Some(Outcome::CopyLink(link.url.clone()));
        }
        if screens::button(
            canvas,
            "popup:social:open",
            Rect::from_min_size(
                Pos2::new(panel.min.x + 48.0 + 324.0, buttons_y),
                Vec2::new(300.0, 60.0),
            ),
            "Open in Browser",
            ButtonKind::Secondary,
            true,
        ) {
            outcome = Some(Outcome::OpenLink(link.url.clone()));
        }
        outcome
    }
}

/// Popup title in the shell's light face, with the experience name under it.
fn header(canvas: &Canvas, panel: Rect, title: &str, subtitle: &str) {
    canvas.text(
        Pos2::new(panel.min.x + 48.0, panel.min.y + 62.0),
        Align2::LEFT_CENTER,
        title,
        46.0,
        theme::TEXT_PRIMARY,
        true,
    );
    if !subtitle.is_empty() {
        let subtitle = util::truncate_to_width(subtitle, panel.width() - 200.0, |text| {
            canvas.text_width(text, 21.0, false)
        });
        canvas.text(
            Pos2::new(panel.min.x + 48.0, panel.min.y + 104.0),
            Align2::LEFT_CENTER,
            subtitle,
            21.0,
            theme::TEXT_MUTED,
            false,
        );
    }
}

/// The round close control in the top-right corner, like the lightbox.
fn close_button(canvas: &mut Canvas, panel: Rect) -> bool {
    let rect = Rect::from_center_size(
        Pos2::new(panel.max.x - 50.0, panel.min.y + 52.0),
        Vec2::splat(56.0),
    );
    let response = canvas.focusable("popup:close", rect, Sense::click());
    let color = if response.focused {
        theme::FOCUS
    } else {
        theme::TEXT_PRIMARY
    };
    canvas.circle_stroke(rect.center(), 24.0, Stroke::new(1.5, color));
    let c = rect.center();
    canvas.line(
        Pos2::new(c.x - 8.0, c.y - 8.0),
        Pos2::new(c.x + 8.0, c.y + 8.0),
        Stroke::new(2.0, color),
    );
    canvas.line(
        Pos2::new(c.x + 8.0, c.y - 8.0),
        Pos2::new(c.x - 8.0, c.y + 8.0),
        Stroke::new(2.0, color),
    );
    if response.focused {
        canvas.focus_ring_around(rect);
    }
    response.activated
}

/// How many `size`-wide tiles fit between `left` and `right`. When not all
/// `total` fit, room is left at the right end for the count `label` makes
/// from the number shown, and that label is returned.
fn fit_row(
    canvas: &Canvas,
    left: f32,
    right: f32,
    size: f32,
    gap: f32,
    total: usize,
    label: impl Fn(usize) -> String,
) -> (usize, Option<String>) {
    let fits = |width: f32| ((width + gap) / (size + gap)).floor().max(0.0) as usize;
    if total <= fits(right - left) {
        return (total, None);
    }
    // The label's width depends on how many are shown; measure the widest
    // case (nothing shown) so it never runs into the last tile.
    let label_w = canvas.text_width(&label(0), 22.0, false);
    let shown = fits(right - left - label_w - 16.0).min(total);
    (shown, Some(label(shown)))
}

/// Clamps and eases the popup's scroll toward its target.
fn step_scroll(canvas: &Canvas, popup: &mut DetailsPopup, viewport: f32, content: f32) {
    let max = (content - viewport).max(0.0);
    popup.content_height = content;
    popup.scroll_target = popup.scroll_target.clamp(0.0, max);
    popup.scroll = popup.scroll.clamp(0.0, max);
    let gap = popup.scroll_target - popup.scroll;
    if gap.abs() < 0.5 {
        popup.scroll = popup.scroll_target;
    } else {
        let dt = canvas.ui.input(|input| input.stable_dt).clamp(0.0, 0.1);
        popup.scroll += gap * (1.0 - (-dt * 14.0).exp());
        canvas.ui.ctx().request_repaint();
    }
}

/// Keyboard and gamepad focus pulls the list along.
fn follow_focus(canvas: &Canvas, popup: &mut DetailsPopup, list: Rect, focused: Option<Rect>) {
    let Some(rect) = focused else {
        return;
    };
    if !canvas.focus_visible {
        return;
    }
    let max = (popup.content_height - list.height()).max(0.0);
    if rect.min.y < list.min.y + 8.0 {
        popup.scroll_target -= list.min.y + 8.0 - rect.min.y;
    } else if rect.max.y + 40.0 > list.max.y {
        popup.scroll_target += rect.max.y + 40.0 - list.max.y;
    }
    popup.scroll_target = popup.scroll_target.clamp(0.0, max);
}

fn scrollbar(
    app: &mut App,
    canvas: &mut Canvas,
    popup: &mut DetailsPopup,
    list: Rect,
    content: f32,
) {
    let before = popup.scroll_target;
    screens::drag_scrollbar(
        canvas,
        "popup:scrollbar",
        Rect::from_min_size(
            Pos2::new(list.max.x + 14.0, list.min.y),
            Vec2::new(5.0, list.height()),
        ),
        content,
        list.height(),
        &mut popup.scroll_target,
        &mut app.scroll_drag,
    );
    if popup.scroll_target != before {
        popup.scroll = popup.scroll_target;
    }
}

/// Roblox's short explanation for each maturity label.
fn maturity_summary(label: &str) -> &'static str {
    match label.to_ascii_lowercase().as_str() {
        "minimal" => {
            "May contain occasional mild violence, light unrealistic blood, and/or occasional mild fear."
        }
        "mild" => {
            "May contain repeated mild violence, heavy unrealistic blood, mild crude humor, and/or repeated mild fear."
        }
        "moderate" => {
            "May contain moderate violence, light realistic blood, moderate crude humor, unplayable gambling content, and/or moderate fear."
        }
        "restricted" => {
            "Restricted to verified users 18 and older. May contain strong violence, heavy realistic blood, romantic themes, alcohol, strong language and other mature content."
        }
        _ => "Roblox has not published a content maturity label for this experience.",
    }
}
