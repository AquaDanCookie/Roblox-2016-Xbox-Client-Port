use egui::{Align2, Pos2, Rect, TextureHandle, Vec2};

use crate::app::App;
use crate::canvas::Canvas;
use crate::models::Load;
use crate::screens::{self, GridCard, Screen};
use crate::theme;

pub const GRID_X: f32 = 230.0;
pub const GRID_Y: f32 = 230.0;
pub const CARD: f32 = 230.0;
pub const GAP: f32 = 16.0;
pub const COLUMNS: usize = 6;
/// Three full rows; the rest scrolls.
pub const GRID_H: f32 = CARD * 3.0 + GAP * 2.0;

pub fn grid_viewport() -> Rect {
    Rect::from_min_size(
        Pos2::new(GRID_X, GRID_Y),
        Vec2::new(CARD * COLUMNS as f32 + GAP * (COLUMNS - 1) as f32, GRID_H),
    )
}

pub fn draw_skeletons(canvas: &Canvas, label: &str) {
    for index in 0..COLUMNS * 2 {
        let rect = Rect::from_min_size(
            Pos2::new(
                GRID_X + (index % COLUMNS) as f32 * (CARD + GAP),
                GRID_Y + (index / COLUMNS) as f32 * (CARD + GAP),
            ),
            Vec2::splat(CARD),
        );
        screens::skeleton_card(canvas, rect);
    }
    canvas.text(
        Pos2::new(GRID_X + 8.0, GRID_Y + 16.0),
        Align2::LEFT_TOP,
        label,
        16.0,
        theme::TEXT_MUTED,
        false,
    );
}

pub fn empty_message(canvas: &Canvas, text: &str) {
    canvas.text(
        Pos2::new(GRID_X, GRID_Y + 20.0),
        Align2::LEFT_TOP,
        text,
        24.0,
        theme::TEXT_SECONDARY,
        false,
    );
}

impl App {
    pub fn show_favorites(&mut self, canvas: &mut Canvas, background: &TextureHandle) {
        let dim = screens::adaptive_dim(canvas, 30);
        screens::chrome(canvas, background, dim);

        if screens::back_button(canvas, "favorites:back", "Games") {
            self.goto(self.favorites.from);
            return;
        }

        screens::section_label(canvas, GRID_X, 190.0, "My Favorites");

        if self.session.is_none() {
            empty_message(canvas, "Sign in to see your favorite experiences.");
            return;
        }

        let mut games = match &self.favorites.games {
            Load::Ready(games) => games.clone(),
            Load::Loading | Load::Idle => {
                draw_skeletons(canvas, "Loading favorites...");
                return;
            }
            Load::Failed(error) => {
                let rect = Rect::from_min_size(Pos2::new(GRID_X, GRID_Y), Vec2::new(1460.0, 300.0));
                if screens::error_panel(canvas, rect, error, None, "favorites:retry") {
                    self.favorites.requested = false;
                    self.favorites.games = Load::Idle;
                }
                return;
            }
        };

        if games.is_empty() {
            empty_message(canvas, "You have not favorited any experiences yet.");
            return;
        }

        self.ensure_thumbnails_for(&games);
        self.fill_player_counts(&mut games);
        let cards: Vec<GridCard> = games
            .iter()
            .map(|game| GridCard {
                game,
                texture: self.thumbnail(game.universe_id).cloned(),
                detail: None,
            })
            .collect();
        let activated = screens::game_grid(
            canvas,
            "favorites",
            grid_viewport(),
            COLUMNS,
            CARD,
            GAP,
            &cards,
            &mut self.favorites.scroll,
            &mut self.scroll_drag,
        );

        canvas.text(
            Pos2::new(GRID_X, 1000.0),
            Align2::LEFT_CENTER,
            if games.len() == 1 {
                "1 favorite".to_owned()
            } else {
                format!("{} favorites", games.len())
            },
            16.0,
            theme::TEXT_MUTED,
            false,
        );

        if let Some(game) = activated.and_then(|index| games.get(index)) {
            self.open_details(game.universe_id, game.root_place_id, Screen::Favorites);
        }
    }
}
