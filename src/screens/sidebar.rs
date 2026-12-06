//! The 2016 shell's side panel: a dark shield over the screen and a list of
//! actions sliding in from the right. Used for a friend's actions instead of
//! rows of buttons.

use std::time::Instant;

use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, Vec2};

use crate::app::{App, LaunchTarget};
use crate::canvas::{Canvas, FOCUS_INSET};
use crate::screens::{self, Screen};
use crate::theme;

const PANEL_W: f32 = 620.0;
const ROW_H: f32 = 84.0;
const ROW_GAP: f32 = 10.0;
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
}

impl SideAction {
    fn label(&self) -> &'static str {
        match self {
            Self::ViewProfile => "View Profile",
            Self::Chat => "Chat",
            Self::Join => "Join Game",
            Self::AddFriend => "Send Friend Request",
        }
    }
}

pub struct SideBar {
    pub person: Person,
    pub actions: Vec<SideAction>,
    pub from: Screen,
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
    /// Opens the action panel for a friend. `friend` adds the actions that
    /// only make sense for someone already on the friends list.
    pub fn open_person_sidebar(&mut self, person: Person, friend: bool, from: Screen) {
        let mut actions = vec![SideAction::ViewProfile, SideAction::Chat];
        if person.place_id > 0 {
            actions.insert(0, SideAction::Join);
        }
        if !friend {
            actions.push(SideAction::AddFriend);
        }
        let return_focus = self.focus.current.clone();
        self.focus.set(item_id(0));
        self.sidebar = Some(SideBar {
            person,
            actions,
            from,
            opened_at: Instant::now(),
            closing_at: None,
            return_focus,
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
        let presence = if person.presence.is_empty() {
            "Offline"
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

        let mut chosen = None;
        for (index, action) in actions.iter().enumerate() {
            let row = Rect::from_min_size(
                Pos2::new(x + 40.0, 290.0 + index as f32 * (ROW_H + ROW_GAP)),
                Vec2::new(PANEL_W - 80.0, ROW_H),
            );
            let response = canvas.focusable(item_id(index), row, Sense::click());
            if response.hovered && !response.focused {
                canvas.rect_filled(row, 0, Color32::from_white_alpha(10));
            }
            canvas.text(
                Pos2::new(row.min.x + FOCUS_INSET + 8.0, row.center().y),
                Align2::LEFT_CENTER,
                action.label(),
                28.0,
                theme::TEXT_PRIMARY,
                true,
            );
            if response.focused {
                canvas.focus_ring(row, 0);
            }
            if response.activated && !closing {
                chosen = Some(action.clone());
            }
        }

        if shield.clicked() && !closing && chosen.is_none() {
            let pointer = canvas.ui.input(|input| input.pointer.interact_pos());
            if pointer.is_some_and(|pointer| !canvas.screen_rect(panel).contains(pointer)) {
                self.close_sidebar();
            }
        }

        if let Some(action) = chosen {
            self.sidebar = None;
            self.run_side_action(action, person, from);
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
        }
    }
}
