use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};

use crate::app::{App, LaunchPhase};
use crate::canvas::{Canvas, FOCUS_INSET};
use crate::launch::RUNTIME;
use crate::screens::{self, ButtonKind};
use crate::theme;
use crate::util;

impl App {
    pub fn show_launch(&mut self, canvas: &mut Canvas, _background: &TextureHandle) {
        loading_backdrop(canvas);

        let name = if self.launch.name.is_empty() {
            "the experience".to_owned()
        } else {
            self.launch.name.clone()
        };
        let phase = self.launch.phase;
        let waiting = matches!(
            phase,
            LaunchPhase::Checking | LaunchPhase::Launching | LaunchPhase::Waiting
        );
        if waiting {
            self.show_loading(canvas, &name);
            return;
        }

        let panel = Rect::from_center_size(Pos2::new(960.0, 520.0), Vec2::new(920.0, 460.0));
        canvas.rect_filled(panel, 0, Color32::from_rgba_unmultiplied(41, 41, 41, 230));

        let title = match phase {
            LaunchPhase::Checking => format!("Checking {RUNTIME} session..."),
            LaunchPhase::Launching => format!("Handing off to {RUNTIME}..."),
            LaunchPhase::Waiting => format!("Joining {name}..."),
            LaunchPhase::Joined => format!("Joined {name}"),
            LaunchPhase::SessionUnverified => format!("{RUNTIME} session could not be verified"),
            LaunchPhase::Mismatch => "Different account".to_owned(),
            LaunchPhase::Failed => "Launch failed".to_owned(),
        };
        canvas.text_centered(
            Rect::from_min_size(Pos2::new(0.0, 470.0), Vec2::new(theme::CANVAS_W, 40.0)),
            title,
            30.0,
            theme::TEXT_PRIMARY,
            true,
        );

        let subtitle = match phase {
            LaunchPhase::Checking => {
                format!("The shell will use {RUNTIME}'s signed-in account for the game.")
            }
            LaunchPhase::Launching => "Starting the Roblox runtime.".to_owned(),
            LaunchPhase::Waiting => {
                format!("Waiting for {RUNTIME} to confirm the join. This can take up to 90 seconds.")
            }
            #[cfg(windows)]
            LaunchPhase::Joined if self.joined_with_other_account() => {
                "Roblox joined with a different account than the one signed in here. Switch to Roblox to play, or return to the shell.".to_owned()
            }
            LaunchPhase::Joined => {
                format!(
                    "{RUNTIME} has the game. Switch to {RUNTIME} to play, or return to the shell."
                )
            }
            LaunchPhase::SessionUnverified => {
                self.launch.session_error.clone().unwrap_or_else(|| {
                    format!("{RUNTIME} is not signed in. Open {RUNTIME}, sign in, then retry.")
                })
            }
            LaunchPhase::Mismatch => {
                let app = self
                    .session
                    .as_ref()
                    .map(|session| session.user.display().to_owned())
                    .unwrap_or_else(|| "Guest".to_owned());
                let sober = self
                    .launch
                    .sober_account
                    .as_ref()
                    .map(|account| account.display().to_owned())
                    .unwrap_or_else(|| "unknown".to_owned());
                format!(
                    "The shell is signed in as {app}. {RUNTIME} is signed in as {sober}. Launching will join as {sober}."
                )
            }
            LaunchPhase::Failed => self
                .launch
                .message
                .clone()
                .unwrap_or_else(|| "The launch could not be completed.".to_owned()),
        };

        let subtitle_rect = Rect::from_min_size(
            Pos2::new(panel.min.x + 60.0, 510.0),
            Vec2::new(panel.width() - 120.0, 60.0),
        );
        let galley = canvas.wrapped(subtitle_rect, &subtitle, 18.0, theme::TEXT_SECONDARY, false);
        canvas.galley_centered_clipped(subtitle_rect, galley, theme::TEXT_SECONDARY);

        if let Some(path) = &self.launch.log_path
            && matches!(phase, LaunchPhase::Failed | LaunchPhase::Waiting)
        {
            let text = format!("{RUNTIME} log: {}", path.display());
            let text = util::truncate_to_width(&text, 800.0, |value| {
                canvas.text_width(value, 14.0, false)
            });
            canvas.text_centered(
                Rect::from_min_size(Pos2::new(0.0, 585.0), Vec2::new(theme::CANVAS_W, 24.0)),
                text,
                14.0,
                theme::TEXT_MUTED,
                false,
            );
        }

        let primary = Rect::from_min_size(Pos2::new(540.0, 650.0), Vec2::new(220.0, 52.0));
        let joined_primary = Rect::from_min_size(Pos2::new(540.0, 650.0), Vec2::new(320.0, 52.0));
        let secondary = Rect::from_min_size(Pos2::new(790.0, 650.0), Vec2::new(220.0, 52.0));
        let back = Rect::from_min_size(Pos2::new(1040.0, 650.0), Vec2::new(160.0, 52.0));

        match phase {
            LaunchPhase::Checking | LaunchPhase::Launching | LaunchPhase::Waiting => {}
            LaunchPhase::Joined => {
                if screens::button(
                    canvas,
                    "launch:return",
                    joined_primary,
                    "Return to shell",
                    ButtonKind::Secondary,
                    true,
                ) {
                    self.leave_launch();
                    return;
                }
            }
            LaunchPhase::Failed => {
                if screens::button(
                    canvas,
                    "launch:retry",
                    primary,
                    "Retry",
                    ButtonKind::Primary,
                    true,
                ) {
                    self.retry_launch();
                }
                if screens::button(
                    canvas,
                    "launch:failed-open",
                    secondary,
                    &if cfg!(windows) && !self.runtime.installed {
                        format!("Get {RUNTIME}")
                    } else {
                        format!("Open {RUNTIME}")
                    },
                    ButtonKind::Secondary,
                    true,
                ) {
                    self.open_runtime();
                }
                if screens::button(
                    canvas,
                    "launch:failed-back",
                    back,
                    "Back",
                    ButtonKind::Ghost,
                    true,
                ) {
                    self.leave_launch();
                    return;
                }
            }
            LaunchPhase::SessionUnverified => {
                if screens::button(
                    canvas,
                    "launch:anyway",
                    primary,
                    "Launch anyway",
                    ButtonKind::Primary,
                    true,
                ) {
                    self.launch_anyway();
                }
                if screens::button(
                    canvas,
                    "launch:open",
                    secondary,
                    &format!("Open {RUNTIME}"),
                    ButtonKind::Secondary,
                    true,
                ) {
                    self.open_runtime();
                }
                if screens::button(
                    canvas,
                    "launch:unverified-back",
                    back,
                    "Back",
                    ButtonKind::Ghost,
                    true,
                ) {
                    self.leave_launch();
                    return;
                }
            }
            LaunchPhase::Mismatch => {
                if screens::button(
                    canvas,
                    "launch:mismatch-launch",
                    primary,
                    &format!("Launch as {RUNTIME}"),
                    ButtonKind::Primary,
                    true,
                ) {
                    self.launch_anyway();
                }
                if screens::button(
                    canvas,
                    "launch:mismatch-cancel",
                    secondary,
                    "Cancel",
                    ButtonKind::Secondary,
                    true,
                ) {
                    self.leave_launch();
                    return;
                }
            }
        }
    }

    #[cfg(windows)]
    fn joined_with_other_account(&self) -> bool {
        let joined = self.launch.log.as_ref().and_then(|log| log.user_id());
        let shell = self.session.as_ref().map(|session| session.user.id);
        matches!((joined, shell), (Some(joined), Some(shell)) if joined != shell)
    }

    /// The 2016 loading screen: game name at the bottom left, a ring
    /// spinner at the bottom right and Cancel at the top right.
    fn show_loading(&mut self, canvas: &mut Canvas, name: &str) {
        let canceling = self.launch.cancel_at.is_some();
        if let Some(at) = self.launch.cancel_at
            && at.elapsed().as_secs_f32() >= CANCEL_SECONDS
        {
            self.toast_silent(format!("Stopped waiting. {RUNTIME} may still launch."));
            self.leave_launch();
            return;
        }

        let status = match self.launch.phase {
            LaunchPhase::Checking => format!("Checking {RUNTIME} session..."),
            LaunchPhase::Launching => format!("Starting {RUNTIME}..."),
            _ => "Joining... this can take up to 90 seconds.".to_owned(),
        };
        let title =
            util::truncate_to_width(name, 1300.0, |text| canvas.text_width(text, 56.0, true));
        canvas.text(
            Pos2::new(104.0, 950.0),
            Align2::LEFT_CENTER,
            title,
            56.0,
            theme::TEXT_PRIMARY,
            true,
        );
        canvas.text(
            Pos2::new(106.0, 1004.0),
            Align2::LEFT_CENTER,
            status,
            20.0,
            theme::TEXT_SECONDARY,
            false,
        );

        let rotation = if self.config.reduced_motion {
            0.0
        } else {
            self.launch.started.elapsed().as_secs_f32() * 4.2
        };
        draw_spinner(canvas, Pos2::new(1733.0, 965.0), 58.0, rotation);

        let label = if canceling { "Canceling..." } else { "Cancel" };
        let width = canvas.text_width(label, 40.0, true);
        let rect = Rect::from_min_max(
            Pos2::new(1820.0 - width - FOCUS_INSET, 32.0),
            Pos2::new(1820.0 + FOCUS_INSET, 32.0 + 48.0 + FOCUS_INSET),
        );
        let response = canvas.focusable_enabled("launch:cancel", rect, Sense::click(), !canceling);
        let color = if canceling {
            theme::TEXT_MUTED
        } else if response.hovered || response.focused {
            theme::TEXT_PRIMARY
        } else {
            theme::TEXT_SECONDARY
        };
        canvas.text(
            Pos2::new(1820.0, rect.center().y),
            Align2::RIGHT_CENTER,
            label,
            40.0,
            color,
            true,
        );
        if response.focused && !canceling {
            canvas.focus_ring(rect, 0);
        }
        if response.activated {
            self.begin_launch_cancel();
        }
    }
}

/// "Canceling..." stays up this long before returning to the menu.
const CANCEL_SECONDS: f32 = 0.45;

/// The dark grey low-poly backdrop behind the 2016 loading screen: squares
/// split on the diagonal, each half a slightly different grey.
fn loading_backdrop(canvas: &Canvas) {
    const CELL: f32 = 96.0;
    let mut mesh = egui::Mesh::default();
    let columns = (theme::CANVAS_W / CELL).ceil() as u32 + 1;
    let rows = (theme::CANVAS_H / CELL).ceil() as u32 + 1;
    let shade = |column: u32, row: u32, half: u32| -> Color32 {
        let mut hash = column.wrapping_mul(73_856_093)
            ^ row.wrapping_mul(19_349_663)
            ^ half.wrapping_mul(83_492_791);
        hash ^= hash >> 13;
        hash = hash.wrapping_mul(1_274_126_177);
        let value = 56 + (hash >> 24) % 13;
        Color32::from_gray(value as u8)
    };
    for row in 0..rows {
        for column in 0..columns {
            let x = column as f32 * CELL;
            let y = row as f32 * CELL;
            let corners = [
                canvas.pos(x, y),
                canvas.pos(x + CELL, y),
                canvas.pos(x + CELL, y + CELL),
                canvas.pos(x, y + CELL),
            ];
            for (half, triangle) in [[0, 1, 3], [1, 2, 3]].iter().enumerate() {
                let color = shade(column, row, half as u32);
                let base = mesh.vertices.len() as u32;
                for corner in triangle {
                    mesh.colored_vertex(corners[*corner], color);
                }
                mesh.add_triangle(base, base + 1, base + 2);
            }
        }
    }
    canvas.painter.add(egui::Shape::mesh(mesh));
}

/// A ring with a bright blue head fading into a dark track, as in 2016.
fn draw_spinner(canvas: &Canvas, center: Pos2, radius: f32, rotation: f32) {
    const SEGMENTS: usize = 72;
    canvas.circle_stroke(
        center,
        radius,
        Stroke::new(10.0, Color32::from_rgba_unmultiplied(30, 30, 30, 150)),
    );
    let mut points = Vec::with_capacity(2);
    for index in 0..SEGMENTS {
        let t0 = index as f32 / SEGMENTS as f32;
        let t1 = (index + 1) as f32 / SEGMENTS as f32;
        let angle = |t: f32| rotation - t * std::f32::consts::TAU * 0.85;
        points.clear();
        for t in [t0, t1] {
            points.push(canvas.pos(
                center.x + angle(t).cos() * radius,
                center.y + angle(t).sin() * radius,
            ));
        }
        let alpha = ((1.0 - t0).powf(1.4) * 255.0) as u8;
        canvas.painter.line_segment(
            [points[0], points[1]],
            Stroke::new(
                10.0 * canvas.scale,
                Color32::from_rgba_unmultiplied(74, 168, 230, alpha),
            ),
        );
    }
}
