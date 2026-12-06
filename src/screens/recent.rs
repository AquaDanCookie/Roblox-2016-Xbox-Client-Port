use egui::{Align2, Pos2, Rect, TextureHandle, Vec2};

use crate::app::App;
use crate::canvas::Canvas;
use crate::models::Load;
use crate::screens::favorites::{self, CARD, COLUMNS, GAP, GRID_X};
use crate::screens::{self, ButtonKind, GridCard, Screen};
use crate::theme;
use crate::util;

impl App {
    pub fn show_recent(&mut self, canvas: &mut Canvas, background: &TextureHandle) {
        let dim = screens::adaptive_dim(canvas, 30);
        screens::chrome(canvas, background, dim);

        if screens::back_button(canvas, "recent:back", "Games") {
            self.goto(self.recent.from);
            return;
        }

        screens::section_label(canvas, GRID_X, 190.0, "Recently Played");

        let games = self.recent_games();
        let server_state = match &self.recent.server {
            Load::Failed(error) => Some(Err(error.clone())),
            Load::Loading | Load::Idle => Some(Ok(())),
            Load::Ready(_) => None,
        };

        if games.is_empty() {
            match server_state {
                Some(Ok(())) => favorites::draw_skeletons(canvas, "Loading recently played..."),
                Some(Err(error)) => {
                    let rect = Rect::from_min_size(
                        Pos2::new(GRID_X, favorites::GRID_Y),
                        Vec2::new(1460.0, 300.0),
                    );
                    if screens::error_panel(
                        canvas,
                        rect,
                        &error,
                        Some("Games you join from this shell are listed here as well."),
                        "recent:retry",
                    ) {
                        self.recent.requested = false;
                    }
                }
                None => favorites::empty_message(
                    canvas,
                    if self.session.is_some() {
                        "No recently played experiences yet. Games you join show up here."
                    } else {
                        "No recently played experiences yet. Sign in to see the games you played on any device."
                    },
                ),
            }
            return;
        }

        let summaries: Vec<_> = games.iter().map(|(game, _)| game.clone()).collect();
        self.ensure_thumbnails_for(&summaries);
        let cards: Vec<GridCard> = games
            .iter()
            .map(|(game, played)| GridCard {
                game,
                texture: self.thumbnail(game.universe_id).cloned(),
                detail: played.map(|played| format!("Played {}", util::format_ago(played))),
            })
            .collect();
        let activated = screens::game_grid(
            canvas,
            "recent",
            favorites::grid_viewport(),
            COLUMNS,
            CARD,
            GAP,
            &cards,
            &mut self.recent.scroll,
            &mut self.scroll_drag,
        );

        let footer = match &server_state {
            Some(Ok(())) => "Loading your Roblox history...".to_owned(),
            Some(Err(error)) => {
                format!("Showing games joined from this shell. Roblox history: {error}")
            }
            None if self.session.is_none() => {
                "Showing games joined from this shell. Sign in to include other devices.".to_owned()
            }
            None => format!(
                "{} experience{}",
                games.len(),
                if games.len() == 1 { "" } else { "s" }
            ),
        };
        let footer =
            util::truncate_to_width(&footer, 1200.0, |text| canvas.text_width(text, 16.0, false));
        canvas.text(
            Pos2::new(GRID_X, 1000.0),
            Align2::LEFT_CENTER,
            footer,
            16.0,
            theme::TEXT_MUTED,
            false,
        );
        if matches!(server_state, Some(Err(_)))
            && screens::button(
                canvas,
                "recent:retry-footer",
                Rect::from_min_size(Pos2::new(1530.0, 976.0), Vec2::new(160.0, 48.0)),
                "Retry",
                ButtonKind::Secondary,
                true,
            )
        {
            self.recent.requested = false;
        }

        if let Some((game, _)) = activated.and_then(|index| games.get(index)) {
            self.open_details(game.universe_id, game.root_place_id, Screen::Recent);
        }
    }
}
