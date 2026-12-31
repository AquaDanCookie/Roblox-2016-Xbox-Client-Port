//! The 2016 shell's side panel: a dark shield over the screen and a list of
//! actions sliding in from the right. Used for a person's actions instead of
//! rows of buttons, with the steps to confirm one or fill in a report.

use std::time::Instant;

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use secrecy::ExposeSecret;

use crate::api::ApiError;
use crate::app::{App, LaunchTarget, open_url};
use crate::canvas::{Canvas, FOCUS_INSET};
use crate::models::{Load, Relation, ReportReason};
use crate::screens::{self, Screen};
use crate::theme;

const PANEL_W: f32 = 620.0;
const ROW_H: f32 = 84.0;
const ROW_GAP: f32 = 10.0;
/// The report reasons are a longer list and use smaller rows.
const REASON_H: f32 = 60.0;
const REASON_GAP: f32 = 6.0;
const COMMENT_H: f32 = 190.0;
const COMMENT_LIMIT: usize = 1000;
/// Shield colour and opacity copied from the 2016 console scripts.
const SHIELD: (u8, u8, u8, f32) = (41, 41, 41, 0.8);

#[derive(Clone, Debug)]
pub struct Person {
    pub user_id: u64,
    pub name: String,
    pub username: String,
    pub headshot_url: Option<String>,
    pub presence: String,
    pub place_id: u64,
}

#[derive(Clone, Debug)]
pub enum SideAction {
    ViewProfile,
    Chat,
    Join,
    AddFriend,
    Unfriend,
    Block,
    Report,
}

impl SideAction {
    fn label(&self, blocked: bool) -> &'static str {
        match self {
            Self::ViewProfile => "View Profile",
            Self::Chat => "Chat",
            Self::Join => "Join Game",
            Self::AddFriend => "Send Friend Request",
            Self::Unfriend => "Unfriend",
            Self::Block if blocked => "Unblock",
            Self::Block => "Block",
            Self::Report => "Report",
        }
    }
}

/// What the panel shows.
#[derive(Clone, Debug)]
enum Page {
    Actions,
    Confirm(Relation),
    Reasons,
    Report(ReportReason),
}

/// What a row does.
#[derive(Clone, Debug)]
enum Choice {
    Action(SideAction),
    Change(Relation),
    Reason(ReportReason),
    ReloadReasons,
    Send(ReportReason),
    Website,
    Back,
}

pub struct SideBar {
    pub person: Person,
    pub actions: Vec<SideAction>,
    pub from: Screen,
    page: Page,
    comment: String,
    editing: bool,
    sending: bool,
    error: Option<String>,
    opened_at: Instant,
    closing_at: Option<Instant>,
    return_focus: Option<String>,
}

impl SideBar {
    pub fn is_closing(&self) -> bool {
        self.closing_at.is_some()
    }
}

fn item_id(index: usize) -> String {
    format!("sidebar:item:{index}")
}

impl App {
    pub fn is_friend(&self, user_id: u64) -> bool {
        self.session
            .as_ref()
            .and_then(|session| session.friends.ready())
            .is_some_and(|friends| friends.iter().any(|friend| friend.id == user_id))
    }

    pub fn is_blocked(&self, user_id: u64) -> bool {
        self.social.blocked.get(&user_id).copied().unwrap_or(false)
    }

    /// Opens the action panel for a person. `on_profile` leaves out what
    /// their profile page already has buttons for.
    pub fn open_person_sidebar(&mut self, person: Person, on_profile: bool, from: Screen) {
        let friend = self.is_friend(person.user_id);
        let mut actions = Vec::new();
        if !on_profile {
            if person.place_id > 0 {
                actions.push(SideAction::Join);
            }
            actions.extend([SideAction::ViewProfile, SideAction::Chat]);
            if !friend {
                actions.push(SideAction::AddFriend);
            }
        }
        if let Some(session) = &self.session {
            if friend {
                actions.push(SideAction::Unfriend);
            }
            actions.extend([SideAction::Block, SideAction::Report]);
            self.api.load_block_state(
                session.token.expose_secret().to_owned(),
                person.user_id,
                self.api_tx.clone(),
            );
        }
        let return_focus = if on_profile {
            "profile:more".to_owned()
        } else {
            format!("friends:row:{}", person.user_id)
        };
        self.focus.set(item_id(0));
        self.sidebar = Some(SideBar {
            person,
            actions,
            from,
            page: Page::Actions,
            comment: String::new(),
            editing: false,
            sending: false,
            error: None,
            opened_at: Instant::now(),
            closing_at: None,
            return_focus: Some(return_focus),
        });
        self.music
            .play_sfx(crate::audio::Sfx::Slide, &self.paths, &self.config);
    }

    pub fn close_sidebar(&mut self) {
        let Some(sidebar) = &mut self.sidebar else {
            return;
        };
        if sidebar.closing_at.is_none() {
            sidebar.closing_at = Some(Instant::now());
            self.music
                .play_sfx(crate::audio::Sfx::SlideOut, &self.paths, &self.config);
        }
    }

    /// One step back inside the panel, or out of it.
    pub fn sidebar_back(&mut self) {
        let page = match self.sidebar.as_ref().map(|sidebar| &sidebar.page) {
            Some(Page::Confirm(_) | Page::Reasons) => Page::Actions,
            Some(Page::Report(_)) => Page::Reasons,
            _ => {
                self.close_sidebar();
                return;
            }
        };
        self.show_sidebar_page(page);
    }

    /// Asks before a change that has its own button outside the panel.
    pub fn confirm_relation(&mut self, person: Person, relation: Relation, from: Screen) {
        self.open_person_sidebar(person, true, from);
        self.show_sidebar_page(Page::Confirm(relation));
    }

    fn show_sidebar_page(&mut self, page: Page) {
        // Nothing that changes or sends something starts selected, so a
        // second press cannot do it by accident.
        let focus = match page {
            Page::Actions | Page::Reasons => item_id(0),
            Page::Confirm(_) => item_id(1),
            Page::Report(_) => "sidebar:comment".to_owned(),
        };
        if let Some(sidebar) = &mut self.sidebar {
            sidebar.page = page;
            sidebar.editing = false;
            sidebar.error = None;
            self.focus.set(focus);
        }
    }

    /// Drawn on top of the current screen. The screen's controls are dropped
    /// from the focus list and a full-screen catcher takes the clicks, so
    /// only the panel can be used while it is open.
    pub fn show_sidebar(&mut self, canvas: &mut Canvas) {
        let Some(sidebar) = &self.sidebar else {
            return;
        };
        let reduced = self.config.reduced_motion;
        let open = if reduced {
            1.0
        } else {
            theme::popup_progress(sidebar.opened_at)
        };
        let amount = match sidebar.closing_at {
            Some(start) => {
                let closed = if reduced {
                    1.0
                } else {
                    theme::popup_progress(start)
                };
                if closed >= 1.0 {
                    let return_focus = sidebar.return_focus.clone();
                    self.sidebar = None;
                    if let Some(id) = return_focus {
                        canvas.focus.set(id);
                    }
                    return;
                }
                open.min(1.0 - closed)
            }
            None => open,
        };
        let person = sidebar.person.clone();
        let actions = sidebar.actions.clone();
        let page = sidebar.page.clone();
        let sending = sidebar.sending;
        let error = sidebar.error.clone();
        let from = sidebar.from;
        let closing = sidebar.is_closing();

        canvas.registry.clear();
        let full = screens::full();
        let (r, g, b, alpha) = SHIELD;
        canvas.rect_filled(
            full,
            0,
            Color32::from_rgba_unmultiplied(r, g, b, (alpha * amount * 255.0) as u8),
        );
        #[allow(deprecated)]
        let shield = canvas.ui.interact(
            canvas.screen_rect(full),
            egui::Id::new("sidebar:shield"),
            Sense::click(),
        );

        let x = theme::CANVAS_W - PANEL_W * amount;
        let panel = Rect::from_min_size(Pos2::new(x, 0.0), Vec2::new(PANEL_W, theme::CANVAS_H));
        #[allow(deprecated)]
        canvas.ui.interact(
            canvas.screen_rect(panel),
            egui::Id::new("sidebar:panel"),
            Sense::click(),
        );
        canvas.rect_filled(panel, 0, Color32::from_rgb(30, 30, 30));
        canvas.line(
            panel.left_top(),
            panel.left_bottom(),
            Stroke::new(1.0, Color32::from_white_alpha(30)),
        );

        let left = x + 56.0;
        let head = Rect::from_min_size(Pos2::new(left, 110.0), Vec2::splat(96.0));
        let texture = person
            .headshot_url
            .as_ref()
            .and_then(|url| self.images.get(url))
            .cloned();
        match &texture {
            Some(texture) => canvas.image_cover(texture, head, Color32::WHITE),
            None => screens::default_profile(canvas, head),
        }
        let text_x = head.max.x + 24.0;
        let name_width = panel.max.x - 48.0 - text_x;
        canvas.text(
            Pos2::new(text_x, head.min.y + 30.0),
            Align2::LEFT_CENTER,
            crate::util::truncate_to_width(&person.name, name_width, |text| {
                canvas.text_width(text, 32.0, false)
            }),
            32.0,
            theme::TEXT_PRIMARY,
            false,
        );
        let username = format!("@{}", person.username);
        let presence = if person.presence.is_empty() {
            username.as_str()
        } else {
            person.presence.as_str()
        };
        canvas.text(
            Pos2::new(text_x, head.min.y + 70.0),
            Align2::LEFT_CENTER,
            crate::util::truncate_to_width(presence, name_width, |text| {
                canvas.text_width(text, 18.0, false)
            }),
            18.0,
            theme::TEXT_MUTED,
            false,
        );

        let content = Rect::from_min_max(
            Pos2::new(x + 56.0, 250.0),
            Pos2::new(panel.max.x - 56.0, theme::CANVAS_H),
        );
        let blocked = self.is_blocked(person.user_id);
        let (mut y, rows) = match &page {
            Page::Actions => (
                290.0,
                actions
                    .into_iter()
                    .map(|action| (action.label(blocked).to_owned(), Choice::Action(action)))
                    .collect(),
            ),
            Page::Confirm(relation) => {
                let (title, text, label) = confirmation(*relation, &person.name);
                (
                    heading(canvas, content, &title, text),
                    vec![
                        (label.to_owned(), Choice::Change(*relation)),
                        ("Cancel".to_owned(), Choice::Back),
                    ],
                )
            }
            Page::Reasons => match &self.social.report_reasons {
                Load::Ready(reasons) => (
                    heading(
                        canvas,
                        content,
                        "Report",
                        "How do you think this person is breaking the rules of Roblox?",
                    ),
                    reasons
                        .iter()
                        .map(|reason| (reason.label.clone(), Choice::Reason(reason.clone())))
                        .collect(),
                ),
                Load::Failed(message) => (
                    heading(canvas, content, "Report", message),
                    vec![
                        ("Try Again".to_owned(), Choice::ReloadReasons),
                        ("Report on roblox.com".to_owned(), Choice::Website),
                    ],
                ),
                Load::Idle | Load::Loading => (
                    heading(canvas, content, "Report", "Loading the reasons..."),
                    vec![("Cancel".to_owned(), Choice::Back)],
                ),
            },
            Page::Report(reason) => {
                let y = heading(
                    canvas,
                    content,
                    &reason.label,
                    "Roblox reviews every report and does not tell the person who sent it. Reporting does not block them.",
                );
                let field = Rect::from_min_size(
                    Pos2::new(content.min.x, y),
                    Vec2::new(content.width(), COMMENT_H),
                );
                self.comment_field(canvas, field);
                let mut y = field.max.y + 24.0;
                let mut rows = Vec::new();
                if let Some(error) = &error {
                    y = paragraph(canvas, content, y, error, theme::NEGATIVE) + 20.0;
                    rows.push(("Report on roblox.com".to_owned(), Choice::Website));
                }
                let send = if sending { "Sending..." } else { "Send Report" };
                rows.insert(0, (send.to_owned(), Choice::Send(reason.clone())));
                rows.push(("Cancel".to_owned(), Choice::Back));
                (y, rows)
            }
        };
        let (row_h, gap, size) = match page {
            Page::Reasons if rows.len() > 2 => (REASON_H, REASON_GAP, 21.0),
            _ => (ROW_H, ROW_GAP, 28.0),
        };

        let mut chosen = None;
        for (index, (label, choice)) in rows.into_iter().enumerate() {
            let row = Rect::from_min_size(Pos2::new(x + 40.0, y), Vec2::new(PANEL_W - 80.0, row_h));
            y += row_h + gap;
            let response = canvas.focusable(item_id(index), row, Sense::click());
            if response.hovered && !response.focused {
                canvas.rect_filled(row, 0, Color32::from_white_alpha(10));
            }
            let text_x = row.min.x + FOCUS_INSET + 8.0;
            let light = size > 24.0;
            canvas.text(
                Pos2::new(text_x, row.center().y),
                Align2::LEFT_CENTER,
                crate::util::truncate_to_width(&label, row.max.x - 20.0 - text_x, |text| {
                    canvas.text_width(text, size, light)
                }),
                size,
                theme::TEXT_PRIMARY,
                light,
            );
            if response.focused {
                canvas.focus_ring(row, 0);
            }
            if response.activated && !closing {
                chosen = Some(choice);
            }
        }

        if shield.clicked() && !closing && chosen.is_none() {
            let pointer = canvas.ui.input(|input| input.pointer.interact_pos());
            if pointer.is_some_and(|pointer| !canvas.screen_rect(panel).contains(pointer)) {
                self.close_sidebar();
            }
        }

        if let Some(choice) = chosen {
            self.run_choice(choice, person, from);
        }
        // The canvas holds the focus while a screen is drawn.
        if let Some(id) = self.focus.current.take() {
            canvas.focus.set(id);
        }
    }

    fn run_choice(&mut self, choice: Choice, person: Person, from: Screen) {
        match choice {
            Choice::Action(SideAction::Unfriend) => {
                self.show_sidebar_page(Page::Confirm(Relation::Unfriend));
            }
            Choice::Action(SideAction::Block) => {
                self.show_sidebar_page(Page::Confirm(if self.is_blocked(person.user_id) {
                    Relation::Unblock
                } else {
                    Relation::Block
                }));
            }
            Choice::Action(SideAction::Report) => {
                self.ensure_report_reasons();
                self.show_sidebar_page(Page::Reasons);
            }
            Choice::Action(action) => {
                self.sidebar = None;
                self.run_side_action(action, person, from);
            }
            Choice::Change(relation) => {
                self.close_sidebar();
                self.change_relation(person.user_id, person.name, relation);
            }
            Choice::Reason(reason) => self.show_sidebar_page(Page::Report(reason)),
            Choice::ReloadReasons => self.ensure_report_reasons(),
            Choice::Send(reason) => self.send_report(person.user_id, &reason),
            Choice::Website => {
                let submitter = self.session.as_ref().map_or(0, |session| session.user.id);
                let url = format!(
                    "https://www.roblox.com/report-abuse/?targetId={}&submitterId={submitter}&abuseVector=userprofile",
                    person.user_id
                );
                if let Err(error) = open_url(&url) {
                    self.toast(error);
                }
            }
            Choice::Back => self.sidebar_back(),
        }
    }

    fn ensure_report_reasons(&mut self) {
        if let Some(session) = &self.session
            && matches!(self.social.report_reasons, Load::Idle | Load::Failed(_))
        {
            self.social.report_reasons = Load::Loading;
            self.api.load_report_reasons(
                session.token.expose_secret().to_owned(),
                self.api_tx.clone(),
            );
        }
    }

    fn send_report(&mut self, user_id: u64, reason: &ReportReason) {
        let (Some(session), Some(sidebar)) = (&self.session, &mut self.sidebar) else {
            return;
        };
        if sidebar.sending {
            return;
        }
        sidebar.sending = true;
        sidebar.editing = false;
        sidebar.error = None;
        self.api.send_report(
            session.token.expose_secret().to_owned(),
            session.user.id,
            user_id,
            reason.category,
            sidebar.comment.clone(),
            self.api_tx.clone(),
        );
    }

    pub fn receive_report(&mut self, user_id: u64, result: Result<(), ApiError>) {
        let panel = self
            .sidebar
            .as_mut()
            .filter(|sidebar| sidebar.sending && sidebar.person.user_id == user_id);
        match (result, panel) {
            (Ok(()), panel) => {
                if panel.is_some() {
                    self.close_sidebar();
                }
                self.toast_silent("Report sent. Roblox will review it.");
            }
            (Err(error), Some(sidebar)) => {
                sidebar.sending = false;
                sidebar.error = Some(format!("Not sent. {}", error.user_message()));
            }
            (Err(error), None) => {
                self.toast(format!("Report not sent. {}", error.user_message()));
            }
        }
    }

    fn change_relation(&mut self, user_id: u64, name: String, relation: Relation) {
        let Some(session) = &self.session else {
            return;
        };
        if self.social.pending.insert(user_id) {
            self.api.change_relation(
                session.token.expose_secret().to_owned(),
                user_id,
                name,
                relation,
                self.api_tx.clone(),
            );
        }
    }

    pub fn receive_relation(
        &mut self,
        user_id: u64,
        name: &str,
        relation: Relation,
        result: Result<(), ApiError>,
    ) {
        self.social.pending.remove(&user_id);
        if let Err(error) = result {
            let verb = match relation {
                Relation::Unfriend => "unfriend",
                Relation::Block => "block",
                Relation::Unblock => "unblock",
            };
            self.toast(format!("Could not {verb} {name}. {}", error.user_message()));
            return;
        }
        let Some(session) = &mut self.session else {
            return;
        };
        // Blocking someone ends the friendship too.
        if relation != Relation::Unblock {
            if let Load::Ready(friends) = &mut session.friends {
                friends.retain(|friend| friend.id != user_id);
            }
            session.presence.remove(&user_id);
        }
        if relation != Relation::Unfriend {
            self.social
                .blocked
                .insert(user_id, relation == Relation::Block);
        }
        self.toast_silent(match relation {
            Relation::Unfriend => format!("{name} is no longer your friend."),
            Relation::Block => format!("Blocked {name}."),
            Relation::Unblock => format!("Unblocked {name}."),
        });
    }

    fn comment_field(&mut self, canvas: &mut Canvas, rect: Rect) {
        let Some(sidebar) = &mut self.sidebar else {
            return;
        };
        let response = canvas.focusable("sidebar:comment", rect, Sense::click());
        let start = response.activated && !sidebar.editing;
        canvas.rect_filled(rect, 0, theme::panel(235));
        canvas.rect_stroke(
            rect,
            0,
            if sidebar.editing {
                Stroke::new(2.0, theme::ACCENT)
            } else {
                Stroke::new(1.0, Color32::from_white_alpha(40))
            },
        );
        let area = canvas.screen_rect(rect.shrink(14.0));
        let font = FontId::new(20.0 * canvas.scale, egui::FontFamily::Proportional);
        let enabled = !sidebar.sending;
        let edit = canvas
            .ui
            .scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("sidebar:comment-scroll")
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.add_enabled(
                            enabled,
                            egui::TextEdit::multiline(&mut sidebar.comment)
                                .frame(egui::Frame::NONE)
                                .hint_text("Describe it in your own words (optional)")
                                .font(font)
                                .text_color(theme::TEXT_PRIMARY)
                                .char_limit(COMMENT_LIMIT)
                                .desired_width(f32::INFINITY)
                                .min_size(area.size()),
                        )
                    })
                    .inner
            })
            .inner;
        if start {
            edit.request_focus();
        }
        sidebar.editing = start || edit.has_focus();
        if response.focused && !sidebar.editing {
            canvas.focus_ring(rect, 0);
        }
    }

    fn run_side_action(&mut self, action: SideAction, person: Person, from: Screen) {
        match action {
            SideAction::ViewProfile => self.open_profile(
                person.user_id,
                person.name,
                person.username,
                person.headshot_url,
                person.presence,
                person.place_id,
                from,
            ),
            SideAction::Chat => self.open_chat_with(
                person.user_id,
                person.name,
                person.username,
                person.headshot_url,
                from,
            ),
            SideAction::Join => {
                let target: LaunchTarget =
                    self.friend_launch_target(person.user_id, &person.name, person.place_id);
                self.open_launch(target, from);
            }
            SideAction::AddFriend => {
                self.open_add_friend(Some((person.user_id, person.name)));
            }
            // These have their own pages in the panel.
            SideAction::Unfriend | SideAction::Block | SideAction::Report => {}
        }
    }
}

/// The title, explanation and confirm label for a change.
fn confirmation(relation: Relation, name: &str) -> (String, &'static str, &'static str) {
    match relation {
        Relation::Unfriend => (
            format!("Unfriend {name}?"),
            "To be friends again, one of you has to send a new friend request.",
            "Unfriend",
        ),
        Relation::Block => (
            format!("Block {name}?"),
            "You will not be friends or followers any more, and neither of you can message or invite the other. Roblox does not tell them. You can unblock them from their profile.",
            "Block",
        ),
        Relation::Unblock => (
            format!("Unblock {name}?"),
            "You will be able to contact each other again. This does not add them back as a friend.",
            "Unblock",
        ),
    }
}

/// A title with text under it. Returns where the rows start.
fn heading(canvas: &Canvas, content: Rect, title: &str, text: &str) -> f32 {
    let galley = canvas.wrapped(content, title, 30.0, theme::TEXT_PRIMARY, true);
    let height = galley.size().y / canvas.scale;
    canvas.painter.galley(
        canvas.pos(content.min.x, content.min.y),
        galley,
        theme::TEXT_PRIMARY,
    );
    let y = content.min.y + height + 12.0;
    paragraph(canvas, content, y, text, theme::TEXT_SECONDARY) + 28.0
}

/// Wrapped text at `y`. Returns its bottom edge.
fn paragraph(canvas: &Canvas, content: Rect, y: f32, text: &str, color: Color32) -> f32 {
    let galley = canvas.wrapped(content, text, 20.0, color, false);
    let height = galley.size().y / canvas.scale;
    canvas
        .painter
        .galley(canvas.pos(content.min.x, y), galley, color);
    y + height
}
