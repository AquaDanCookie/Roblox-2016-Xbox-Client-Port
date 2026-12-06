use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};

use crate::app::App;
use crate::audio::Sfx;
use crate::canvas::Canvas;
use crate::models::{GameSummary, Load};
use crate::screens::{self, ButtonKind, Screen};
use crate::theme;
use crate::util;

const SELECTED_SIZE: f32 = 440.0;
const CARD_SIZE: f32 = 300.0;
const CARD_GAP: f32 = 16.0;
const ROW_X: f32 = 100.0;
const ROW_Y: f32 = 220.0;

impl App {
    pub fn show_browse(
        &mut self,
        canvas: &mut Canvas,
        background: &TextureHandle,
        _wordmark: Option<&TextureHandle>,
    ) {
        let dim = screens::adaptive_dim(canvas, 36);
        screens::chrome(canvas, background, dim);

        // Mouse hover must not drive selection here. Moving the cursor would
        // otherwise re-layout the sliding row under the pointer and race to
        // one end of the list.
        canvas.hover_enabled = false;

        let mut page_slide = (1.0 - theme::popup_progress(self.browse.opened_at)) * 180.0;
        if let Some(start) = self.browse.closing_at {
            let close = theme::popup_progress(start);
            page_slide = close * 180.0;
            canvas.input_enabled = false;
            if close >= 1.0 {
                self.goto(self.browse.from);
                return;
            }
        }
        canvas.translate.x = page_slide;

        let back_label = match self.browse.from {
            Screen::Home => "Home",
            _ => "Games",
        };
        if screens::back_button(canvas, "browse:back", back_label) {
            if matches!(canvas.sfx.last(), Some(Sfx::Select)) {
                canvas.sfx.pop();
            }
            self.start_browse_close();
            return;
        }

        let title = if self.browse.title.is_empty() {
            "Featured".to_owned()
        } else {
            self.browse.title.to_uppercase()
        };
        canvas.text_with_shadow(
            Pos2::new(120.0, 175.0),
            Align2::LEFT_CENTER,
            &title,
            36.0,
            theme::TEXT_PRIMARY,
            true,
        );
        let title_width = canvas.text_width(&title, 36.0, true);
        let chevron_center = Pos2::new(120.0 + title_width + 42.0, 175.0);
        let chevron_rect = Rect::from_center_size(chevron_center, Vec2::splat(48.0));
        let chevron = canvas.focusable("browse:category", chevron_rect, Sense::click());
        canvas.circle_stroke(
            chevron_center,
            14.0,
            Stroke::new(1.5, theme::TEXT_SECONDARY),
        );
        let chevron_color = if chevron.focused {
            theme::FOCUS
        } else {
            theme::TEXT_SECONDARY
        };
        canvas.line(
            Pos2::new(chevron_center.x - 5.0, chevron_center.y - 2.0),
            Pos2::new(chevron_center.x, chevron_center.y + 3.0),
            Stroke::new(2.0, chevron_color),
        );
        canvas.line(
            Pos2::new(chevron_center.x, chevron_center.y + 3.0),
            Pos2::new(chevron_center.x + 5.0, chevron_center.y - 2.0),
            Stroke::new(2.0, chevron_color),
        );
        if chevron.activated {
            self.cycle_browse_category();
            return;
        }

        let games = match self.catalog.sort_games.get(&self.browse.sort_id) {
            Some(Load::Ready(games)) => games.clone(),
            Some(Load::Failed(message)) => {
                let rect = Rect::from_min_size(Pos2::new(100.0, ROW_Y), Vec2::new(1720.0, 400.0));
                if screens::error_panel(canvas, rect, message, None, "browse:retry") {
                    let sort_id = self.browse.sort_id.clone();
                    self.retry_sort_content(&sort_id);
                }
                return;
            }
            _ => {
                self.draw_skeletons(canvas);
                return;
            }
        };

        if games.is_empty() {
            let rect = Rect::from_min_size(Pos2::new(100.0, ROW_Y), Vec2::new(1720.0, 220.0));
            screens::panel(canvas, rect);
            canvas.text_centered(
                rect,
                "No experiences in this category right now.",
                24.0,
                theme::TEXT_SECONDARY,
                false,
            );
            return;
        }

        let last = games.len() - 1;
        let dt = canvas.ui.input(|input| input.stable_dt);
        let scroll_input = screens::scroll_input(canvas, self.config.game_scroll_speed);
        let input = scroll_input.distance / (CARD_SIZE + CARD_GAP);
        // One wheel notch moves exactly one card.
        self.browse.glide.nudge(scroll_input.notches);
        self.browse.glide.update(dt, input, last as f32);
        let scrolled = input != 0.0 || scroll_input.notches != 0.0;
        let position = self.browse.glide.pos;

        // The big card is whichever card the carousel is on or heading to.
        let heading = (self.browse.glide.current().round().max(0.0) as usize).min(last);
        if heading != self.browse.selected {
            self.browse.selected = heading;
            canvas.focus.set(format!("browse:card:{heading}"));
            if scrolled || self.browse.glide.current() == heading as f32 {
                canvas.sfx.push(Sfx::Navigate);
            }
        }
        let selected = self.browse.selected;

        self.ensure_thumbnails_for(&games);

        let mut activate = None;
        let mut picked = None;
        for (index, game) in games.iter().enumerate() {
            let rect = card_rect(index as f32 - position);
            if rect.max.x < 0.0 || rect.min.x > theme::CANVAS_W {
                continue;
            }
            let id = format!("browse:card:{index}");
            let response = canvas.focusable(&id, rect, Sense::click());
            draw_card_image(canvas, rect, game, self.thumbnail(game.universe_id));
            if index == selected || response.focused {
                canvas.focus_ring(rect, 0);
            }
            if response.activated {
                if index == selected {
                    activate = Some((game.universe_id, game.root_place_id));
                } else {
                    picked = Some(index);
                }
            }
        }

        // Keyboard focus moved to another card (Tab, D-pad).
        if picked.is_none()
            && let Some(id) = canvas.focus.current.as_deref()
            && let Some(index) = id
                .strip_prefix("browse:card:")
                .and_then(|value| value.parse::<usize>().ok())
            && index < games.len()
            && index != selected
        {
            picked = Some(index);
        }
        if let Some(index) = picked {
            self.browse.selected = index;
            self.browse.glide.glide_to(index as f32);
        }

        if games.len() > 1 {
            let mut scroll = self.browse.glide.pos.clamp(0.0, last as f32);
            let before = scroll;
            screens::drag_horizontal_scrollbar(
                canvas,
                "browse:scrollbar",
                Rect::from_min_size(Pos2::new(100.0, 1016.0), Vec2::new(1720.0, 5.0)),
                games.len() as f32,
                1.0,
                &mut scroll,
                &mut self.scroll_drag,
            );
            let dragging = self
                .scroll_drag
                .as_ref()
                .is_some_and(|drag| drag.id == "browse:scrollbar");
            if dragging {
                // Follow the thumb exactly; it settles on a card when let go.
                self.browse.glide.jump(scroll);
            } else if scroll != before {
                self.browse.glide.glide_to(scroll.round());
            }
        }

        let game = &games[selected];
        let favorite_universe = game.universe_id;
        self.ensure_favorite_status(favorite_universe);
        let favorite_state = self.favorite_states.get(&favorite_universe).copied();
        let favorite_busy = self.favorite_pending.contains(&favorite_universe);
        let name = util::truncate_to_width(&game.name, 900.0, |text| {
            canvas.text_width(text, 50.0, true)
        });
        canvas.text_with_shadow(
            Pos2::new(120.0, 700.0),
            Align2::LEFT_CENTER,
            name,
            50.0,
            theme::TEXT_PRIMARY,
            true,
        );
        screens::rating_summary(canvas, 120.0, 760.0, 520.0, game.up_votes, game.down_votes);
        let creator = if game.creator_name.is_empty() {
            String::new()
        } else {
            format!("By {}", game.creator_name)
        };
        if !creator.is_empty() {
            canvas.text_with_shadow(
                Pos2::new(120.0, 826.0),
                Align2::LEFT_CENTER,
                util::truncate_to_width(&creator, 520.0, |text| {
                    canvas.text_width(text, 22.0, false)
                }),
                22.0,
                theme::TEXT_MUTED,
                false,
            );
        }

        let play = Rect::from_min_size(Pos2::new(100.0, 900.0), Vec2::new(232.0, 80.0));
        let favorite = Rect::from_min_size(Pos2::new(356.0, 900.0), Vec2::new(220.0, 80.0));
        if screens::button(canvas, "browse:play", play, "Play", ButtonKind::Play, true) {
            self.open_launch(crate::app::LaunchTarget::game(game), Screen::Browse);
            return;
        }
        if screens::button(
            canvas,
            "browse:favorite",
            favorite,
            if favorite_state == Some(true) {
                "Favorited"
            } else {
                "Favorite"
            },
            ButtonKind::Secondary,
            !favorite_busy,
        ) {
            self.toggle_favorite(favorite_universe);
        }

        if let Some((universe_id, root_place_id)) = activate {
            self.open_details(universe_id, root_place_id, Screen::Browse);
        }
    }

    fn cycle_browse_category(&mut self) {
        let Some(sorts) = self.catalog.sorts.ready().cloned() else {
            return;
        };
        if sorts.is_empty() {
            return;
        }
        let index = sorts
            .iter()
            .position(|sort| sort.sort_id == self.browse.sort_id)
            .unwrap_or(0);
        let next = &sorts[(index + 1) % sorts.len()];
        self.browse.sort_id = next.sort_id.clone();
        self.browse.title = if next.display_name.is_empty() {
            next.sort_id.clone()
        } else {
            next.display_name.clone()
        };
        self.browse.selected = 0;
        self.browse.glide.jump(0.0);
        self.ensure_sort_content(&next.sort_id);
    }

    fn draw_skeletons(&self, canvas: &mut Canvas) {
        for index in 0..5 {
            let rect = Rect::from_min_size(
                Pos2::new(ROW_X + index as f32 * (CARD_SIZE + CARD_GAP), ROW_Y),
                Vec2::splat(CARD_SIZE),
            );
            screens::skeleton_card(canvas, rect);
        }
        canvas.text(
            Pos2::new(ROW_X + 8.0, ROW_Y + 18.0),
            Align2::LEFT_TOP,
            "Loading experiences...",
            16.0,
            Color32::from_white_alpha(170),
            false,
        );
    }
}

/// Card placement for a card `offset` slots from the carousel position. The
/// card at offset 0 is the large selected one; between whole offsets the size
/// and position blend, so the row can sit anywhere while it moves.
fn card_rect(offset: f32) -> Rect {
    let step = CARD_SIZE + CARD_GAP;
    let after_selected = ROW_X + SELECTED_SIZE + CARD_GAP;
    let x = if offset < 0.0 {
        ROW_X + offset * step
    } else if offset < 1.0 {
        ROW_X + offset * (after_selected - ROW_X)
    } else {
        after_selected + (offset - 1.0) * step
    };
    let grow = 1.0 - offset.abs().min(1.0);
    let size = CARD_SIZE + (SELECTED_SIZE - CARD_SIZE) * grow;
    Rect::from_min_size(Pos2::new(x, ROW_Y), Vec2::splat(size))
}

fn draw_card_image(
    canvas: &Canvas,
    rect: Rect,
    game: &GameSummary,
    texture: Option<&TextureHandle>,
) {
    match texture {
        Some(texture) => canvas.image_cover(texture, rect, Color32::WHITE),
        None => {
            canvas.rect_filled(rect, 0, theme::PANEL_SOLID);
            canvas.text_centered(
                rect,
                util::initials(&game.name),
                42.0,
                theme::TEXT_MUTED,
                true,
            );
        }
    }
}
