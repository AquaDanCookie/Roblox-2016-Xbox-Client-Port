//! The part of the experience page below PLAY / FAVORITE: the experience's
//! store, an information table and its social media links. Drawn in the
//! 2016 shell's vocabulary: tracked uppercase section labels, square tiles
//! with the white focus band, and flat translucent panels.

use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, Vec2};

use crate::app::App;
use crate::canvas::Canvas;
use crate::models::{DetailsBundle, GamePass, SocialLink};
use crate::screens::details_popups::PopupKind;
use crate::screens::{self, Screen};
use crate::theme;
use crate::util;

/// Left and right edges of the page content, matching the thumbnail on the
/// left and the game images on the right.
const LEFT: f32 = 156.0;
const WIDTH: f32 = 1608.0;
/// Where the sections start, below the PLAY button (which ends at 1032).
pub const SECTIONS_TOP: f32 = 1112.0;

const LABEL_GAP: f32 = 44.0;
const SECTION_GAP: f32 = 64.0;

const PASS_TILE: f32 = 200.0;
const PASS_GAP: f32 = 34.0;
const PASS_COLUMNS: usize = 7;
const PASS_NAME_SIZE: f32 = 22.0;
const PASS_PRICE_H: f32 = 38.0;

const INFO_COLUMN_GAP: f32 = 36.0;
const INFO_ROW_H: f32 = 62.0;
const INFO_ROWS_PER_COLUMN: usize = 6;

const SOCIAL_TILE: f32 = 120.0;
const SOCIAL_GAP: f32 = 34.0;

/// What a click on one of the section controls asks for. Handled after
/// drawing so the canvas borrow has ended. Everything opens inside the
/// shell: a popup over the page or the shell's own profile screen.
enum Action {
    Popup(PopupKind, String),
    Servers,
    Group(u64),
    CreatorProfile { id: u64, name: String },
}

fn store_popup(selected: usize) -> Action {
    Action::Popup(
        PopupKind::Store { selected },
        format!("popup:store:{selected}"),
    )
}

enum Value {
    Text(String),
    Muted(String),
}

struct InfoRow {
    id: &'static str,
    label: &'static str,
    value: Value,
    verified: bool,
    action: Option<Action>,
}

impl App {
    /// Draws the sections starting at [`SECTIONS_TOP`] and returns the
    /// bottom edge of the page, in page coordinates.
    pub fn draw_details_sections(&mut self, canvas: &mut Canvas, bundle: &DetailsBundle) -> f32 {
        let place_id = bundle.details.root_place_id;
        let mut action = None;
        let mut y = SECTIONS_TOP;

        // STORE
        if store_header(canvas, y) {
            action = Some(store_popup(0));
        }
        y += LABEL_GAP;
        if bundle.passes.is_empty() {
            canvas.text_with_shadow(
                Pos2::new(LEFT, y + 18.0),
                Align2::LEFT_CENTER,
                "This experience has no passes for sale.",
                22.0,
                theme::TEXT_MUTED,
                false,
            );
            y += 36.0;
        } else {
            for pass in &bundle.passes {
                if let Some(url) = &pass.icon_url {
                    self.images.ensure(url);
                }
            }
            // When the store is bigger than one row, the last tile links to
            // the full store, like the "Store >" header on the website.
            let overflow = bundle.passes.len() > PASS_COLUMNS;
            let shown = if overflow {
                PASS_COLUMNS - 1
            } else {
                bundle.passes.len()
            };
            let mut bottom = y;
            for (index, pass) in bundle.passes.iter().take(shown).enumerate() {
                let x = LEFT + index as f32 * (PASS_TILE + PASS_GAP);
                let texture = pass
                    .icon_url
                    .as_ref()
                    .and_then(|url| self.images.get(url))
                    .cloned();
                let tile = pass_tile(
                    canvas,
                    format!("details:store:{index}"),
                    Pos2::new(x, y),
                    PASS_TILE,
                    pass,
                    texture.as_ref(),
                );
                bottom = bottom.max(tile.bottom);
                if tile.activated {
                    action = Some(store_popup(index));
                }
            }
            if overflow {
                let x = LEFT + shown as f32 * (PASS_TILE + PASS_GAP);
                let more = bundle.passes.len() - shown;
                if more_tile(canvas, Pos2::new(x, y), more) {
                    action = Some(store_popup(shown));
                }
            }
            y = bottom;
        }

        // INFORMATION
        y += SECTION_GAP;
        screens::section_label(canvas, LEFT, y, "Information");
        y += LABEL_GAP;
        let signed_in = self.session.is_some();
        let rows = info_rows(bundle, signed_in);
        let column_w = (WIDTH - INFO_COLUMN_GAP) * 0.5;
        let column_h = INFO_ROWS_PER_COLUMN as f32 * INFO_ROW_H;
        for column in 0..2 {
            let x = LEFT + column as f32 * (column_w + INFO_COLUMN_GAP);
            screens::panel(
                canvas,
                Rect::from_min_size(Pos2::new(x, y), Vec2::new(column_w, column_h)),
            );
        }
        for (index, row) in rows.into_iter().enumerate() {
            let column = index / INFO_ROWS_PER_COLUMN;
            let line = index % INFO_ROWS_PER_COLUMN;
            let rect = Rect::from_min_size(
                Pos2::new(
                    LEFT + column as f32 * (column_w + INFO_COLUMN_GAP),
                    y + line as f32 * INFO_ROW_H,
                ),
                Vec2::new(column_w, INFO_ROW_H),
            );
            if info_row(canvas, rect, &row, line + 1 < INFO_ROWS_PER_COLUMN) {
                action = row.action;
            }
        }
        y += column_h;

        // SOCIAL MEDIA
        if !bundle.social_links.is_empty() || !signed_in {
            y += SECTION_GAP;
            screens::section_label(canvas, LEFT, y, "Social Media");
            y += LABEL_GAP;
            if bundle.social_links.is_empty() {
                canvas.text_with_shadow(
                    Pos2::new(LEFT, y + 18.0),
                    Align2::LEFT_CENTER,
                    "Sign in to see this experience's social media links.",
                    22.0,
                    theme::TEXT_MUTED,
                    false,
                );
                y += 36.0;
            } else {
                let mut bottom = y;
                for (index, link) in bundle.social_links.iter().enumerate() {
                    let x = LEFT + index as f32 * (SOCIAL_TILE + SOCIAL_GAP);
                    let (activated, tile_bottom) =
                        social_tile(canvas, index, Pos2::new(x, y), link);
                    bottom = bottom.max(tile_bottom);
                    if activated {
                        action = Some(Action::Popup(
                            PopupKind::Social(index),
                            "popup:social:copy".to_owned(),
                        ));
                    }
                }
                y = bottom;
            }
        }

        match action {
            Some(Action::Popup(kind, focus)) => self.open_details_popup(kind, focus),
            Some(Action::Servers) => self.open_servers_popup(place_id),
            Some(Action::Group(id)) => self.open_group_popup(id),
            Some(Action::CreatorProfile { id, name }) => {
                self.open_profile(
                    id,
                    name.clone(),
                    name,
                    None,
                    String::new(),
                    0,
                    Screen::Details,
                );
            }
            None => {}
        }

        y + 80.0
    }
}

/// "STORE" with a chevron, like the website's "Store >" heading. The whole
/// heading opens the full store.
fn store_header(canvas: &mut Canvas, y: f32) -> bool {
    let label_w = canvas.text_width("STORE", 24.0, false) + 1.5 * 5.0;
    let rect = Rect::from_min_size(Pos2::new(LEFT, y - 4.0), Vec2::new(label_w + 34.0, 36.0));
    let response = canvas.focusable("details:store:header", rect, Sense::click());
    screens::section_label(canvas, LEFT, y, "Store");
    let color = if response.focused {
        theme::FOCUS
    } else {
        theme::TEXT_PRIMARY
    };
    chevron(
        canvas,
        Pos2::new(LEFT + label_w + 18.0, y + 14.0),
        7.0,
        color,
    );
    if response.focused {
        canvas.focus_ring_around(rect);
    }
    response.activated
}

pub struct PassTile {
    pub activated: bool,
    pub focused: bool,
    /// Bottom edge of the price bar.
    pub bottom: f32,
}

/// A game pass: square icon tile, name (up to two lines) and a dark price
/// bar. Used on the page and, smaller, in the store popup.
pub fn pass_tile(
    canvas: &mut Canvas,
    id: String,
    origin: Pos2,
    size: f32,
    pass: &GamePass,
    texture: Option<&egui::TextureHandle>,
) -> PassTile {
    let tile = Rect::from_min_size(origin, Vec2::splat(size));
    let name_lines = wrap_two_lines(canvas, &pass.name, size, PASS_NAME_SIZE);
    let name_top = tile.max.y + 12.0;
    let line_h = PASS_NAME_SIZE + 5.0;
    let price_top = name_top + 2.0 * line_h + 8.0;
    let price = Rect::from_min_size(
        Pos2::new(tile.min.x, price_top),
        Vec2::new(size, PASS_PRICE_H),
    );
    // The whole column is the hit area, so the name and price act as part
    // of the tile; the focus band sits on the icon tile like game cards.
    let hit = Rect::from_min_max(tile.min, price.max);
    let response = canvas.focusable(id, hit, Sense::click());

    canvas.rect_filled(tile, 0, theme::PANEL_SOLID);
    match texture {
        Some(texture) => canvas.image_contain(texture, tile.shrink(size * 0.07), Color32::WHITE),
        None => ticket_glyph(canvas, tile.center(), size * 0.5),
    }
    canvas.rect_stroke(tile, 0, Stroke::new(1.0, Color32::from_white_alpha(18)));

    for (line_index, line) in name_lines.iter().enumerate() {
        canvas.text_with_shadow(
            Pos2::new(tile.min.x, name_top + line_index as f32 * line_h),
            Align2::LEFT_TOP,
            line,
            PASS_NAME_SIZE,
            theme::TEXT_PRIMARY,
            false,
        );
    }

    // A dark bar keeps the green price readable; grey made it muddy.
    canvas.rect_filled(
        price,
        0,
        if response.focused {
            Color32::from_rgb(30, 46, 54)
        } else {
            Color32::from_rgb(16, 25, 30)
        },
    );
    canvas.rect_stroke(price, 0, Stroke::new(1.0, Color32::from_white_alpha(18)));
    if pass.owned {
        canvas.text_centered(price, "Owned", 22.0, theme::TEXT_SECONDARY, false);
    } else {
        canvas.text_centered(
            price,
            format!("R$ {}", util::format_number(pass.price)),
            22.0,
            theme::ROBUX,
            false,
        );
    }

    if response.focused {
        canvas.focus_ring(tile, 0);
    }
    PassTile {
        activated: response.activated,
        focused: response.focused,
        bottom: price.max.y,
    }
}

/// The last store tile when there are more passes than fit on one row.
fn more_tile(canvas: &mut Canvas, origin: Pos2, more: usize) -> bool {
    let tile = Rect::from_min_size(origin, Vec2::splat(PASS_TILE));
    let response = canvas.focusable("details:store:more", tile, Sense::click());
    canvas.rect_filled(tile, 0, theme::panel(205));
    canvas.rect_stroke(tile, 0, Stroke::new(1.0, Color32::from_white_alpha(18)));
    canvas.text_centered(
        Rect::from_center_size(
            tile.center() - Vec2::new(0.0, 18.0),
            Vec2::new(PASS_TILE, 50.0),
        ),
        format!("+{more}"),
        44.0,
        theme::TEXT_PRIMARY,
        true,
    );
    canvas.text_centered(
        Rect::from_center_size(
            tile.center() + Vec2::new(0.0, 30.0),
            Vec2::new(PASS_TILE, 30.0),
        ),
        "VIEW ALL",
        18.0,
        theme::TEXT_SECONDARY,
        false,
    );
    if response.focused {
        canvas.focus_ring(tile, 0);
    }
    response.activated
}

fn info_rows(bundle: &DetailsBundle, signed_in: bool) -> Vec<InfoRow> {
    let details = &bundle.details;
    let text_or = |text: &str, fallback: &str| {
        let text = text.trim();
        if text.is_empty() {
            Value::Muted(fallback.to_owned())
        } else {
            Value::Text(text.to_owned())
        }
    };
    let supported = |value: Option<bool>| match value {
        Some(true) => Value::Text("Supported".to_owned()),
        Some(false) => Value::Text("Not Supported".to_owned()),
        None if signed_in => Value::Muted("Unavailable".to_owned()),
        None => Value::Muted("Sign in to view".to_owned()),
    };
    let date = |iso: &str| {
        if iso.trim().is_empty() {
            Value::Muted("Unknown".to_owned())
        } else {
            Value::Text(util::format_date(iso))
        }
    };

    let creator = &details.creator;
    let developer_action = if creator.id == 0 {
        None
    } else if creator.creator_type == "User" {
        Some(Action::CreatorProfile {
            id: creator.id,
            name: creator.name.clone(),
        })
    } else {
        Some(Action::Group(creator.id))
    };

    vec![
        InfoRow {
            id: "details:info:visits",
            label: "Visits",
            value: Value::Text(util::format_count(details.visits)),
            verified: false,
            action: None,
        },
        InfoRow {
            id: "details:info:maturity",
            label: "Content Maturity",
            value: match &bundle.maturity {
                Some(maturity) => Value::Text(maturity.clone()),
                None => Value::Muted("Unrated".to_owned()),
            },
            verified: false,
            action: Some(Action::Popup(
                PopupKind::Maturity,
                "popup:maturity:ok".to_owned(),
            )),
        },
        InfoRow {
            id: "details:info:developer",
            label: "Developer",
            value: text_or(&creator.name, "Unknown"),
            verified: creator.verified,
            action: developer_action,
        },
        InfoRow {
            id: "details:info:server-size",
            label: "Server Size",
            value: if details.max_players == 0 {
                Value::Muted("Unknown".to_owned())
            } else {
                Value::Text(details.max_players.to_string())
            },
            verified: false,
            action: None,
        },
        InfoRow {
            id: "details:info:genre",
            label: "Genre",
            value: text_or(&details.genre_l1, "All"),
            verified: false,
            action: None,
        },
        InfoRow {
            id: "details:info:subgenre",
            label: "Subgenre",
            value: text_or(&details.genre_l2, "None"),
            verified: false,
            action: None,
        },
        InfoRow {
            id: "details:info:created",
            label: "Created",
            value: date(&details.created),
            verified: false,
            action: None,
        },
        InfoRow {
            id: "details:info:updated",
            label: "Updated",
            value: date(&details.updated),
            verified: false,
            action: None,
        },
        InfoRow {
            id: "details:info:voice",
            label: "Voice Chat",
            value: supported(bundle.voice),
            verified: false,
            action: None,
        },
        InfoRow {
            id: "details:info:camera",
            label: "Camera",
            value: supported(bundle.camera),
            verified: false,
            action: None,
        },
        InfoRow {
            id: "details:info:store",
            label: "Store",
            value: Value::Text("View".to_owned()),
            verified: false,
            action: Some(store_popup(0)),
        },
        InfoRow {
            id: "details:info:servers",
            label: "Servers",
            value: Value::Text("View".to_owned()),
            verified: false,
            action: Some(Action::Servers),
        },
    ]
}

/// One line of the information table: label on the left, value on the
/// right, a chevron when the row opens something. Returns whether the row
/// was activated.
fn info_row(canvas: &mut Canvas, rect: Rect, row: &InfoRow, divider: bool) -> bool {
    let interactive = row.action.is_some();
    let (focused, activated) = if interactive {
        let response = canvas.focusable(row.id, rect, Sense::click());
        if response.focused {
            canvas.rect_filled(rect, 0, Color32::from_white_alpha(10));
        }
        (response.focused, response.activated)
    } else {
        (false, false)
    };

    let center_y = rect.center().y;
    canvas.text(
        Pos2::new(rect.min.x + 26.0, center_y),
        Align2::LEFT_CENTER,
        row.label,
        23.0,
        theme::TEXT_SECONDARY,
        true,
    );

    let mut right = rect.max.x - 26.0;
    if interactive {
        chevron(
            canvas,
            Pos2::new(right - 4.0, center_y),
            6.0,
            if focused {
                theme::FOCUS
            } else {
                theme::TEXT_SECONDARY
            },
        );
        right -= 26.0;
    }
    if row.verified {
        verified_badge(canvas, Pos2::new(right - 11.0, center_y), 22.0);
        right -= 32.0;
    }
    let label_w = canvas.text_width(row.label, 23.0, true);
    let max_value_w = (right - (rect.min.x + 26.0 + label_w + 40.0)).max(40.0);
    let (text, color) = match &row.value {
        Value::Text(text) => (
            text.as_str(),
            if focused {
                theme::FOCUS
            } else {
                theme::TEXT_PRIMARY
            },
        ),
        Value::Muted(text) => (text.as_str(), theme::TEXT_MUTED),
    };
    let text = util::truncate_to_width(text, max_value_w, |text| {
        canvas.text_width(text, 23.0, false)
    });
    canvas.text(
        Pos2::new(right, center_y),
        Align2::RIGHT_CENTER,
        text,
        23.0,
        color,
        false,
    );

    if divider {
        canvas.line(
            Pos2::new(rect.min.x + 18.0, rect.max.y),
            Pos2::new(rect.max.x - 18.0, rect.max.y),
            Stroke::new(1.0, Color32::from_white_alpha(22)),
        );
    }
    if focused {
        canvas.focus_ring(rect, 0);
    }
    activated
}

/// A square social link tile with the network's glyph and its name below.
fn social_tile(canvas: &mut Canvas, index: usize, origin: Pos2, link: &SocialLink) -> (bool, f32) {
    let tile = Rect::from_min_size(origin, Vec2::splat(SOCIAL_TILE));
    let caption = Rect::from_min_size(
        Pos2::new(tile.min.x - 20.0, tile.max.y + 10.0),
        Vec2::new(SOCIAL_TILE + 40.0, 30.0),
    );
    let hit = Rect::from_min_max(tile.min, Pos2::new(tile.max.x, caption.max.y));
    let response = canvas.focusable(format!("details:social:{index}"), hit, Sense::click());

    canvas.rect_filled(tile, 0, theme::PANEL_SOLID);
    canvas.rect_stroke(tile, 0, Stroke::new(1.0, Color32::from_white_alpha(18)));
    social_glyph(
        canvas,
        tile.center(),
        SOCIAL_TILE * 0.42,
        &link.kind,
        &link.label(),
    );

    let label = util::truncate_to_width(&link.label(), caption.width(), |text| {
        canvas.text_width(text, 19.0, false)
    });
    canvas.text_centered_with_shadow(
        caption,
        label,
        19.0,
        if response.focused {
            theme::FOCUS
        } else {
            theme::TEXT_SECONDARY
        },
        false,
    );
    if response.focused {
        canvas.focus_ring(tile, 0);
    }
    (response.activated, caption.max.y)
}

pub fn social_glyph(canvas: &Canvas, center: Pos2, size: f32, kind: &str, label: &str) {
    let white = theme::TEXT_PRIMARY;
    match kind {
        "Discord" => discord_glyph(canvas, center, size, white),
        "YouTube" => {
            let body = Rect::from_center_size(center, Vec2::new(size, size * 0.7));
            canvas.rect_filled(body, (size * 0.18) as u8, white);
            let h = size * 0.17;
            let points = vec![
                canvas.pos(center.x - h * 0.8, center.y - h),
                canvas.pos(center.x + h * 1.1, center.y),
                canvas.pos(center.x - h * 0.8, center.y + h),
            ];
            canvas.painter.add(egui::Shape::convex_polygon(
                points,
                theme::PANEL_SOLID,
                Stroke::NONE,
            ));
        }
        "Twitter" => {
            let h = size * 0.4;
            let stroke = Stroke::new(size * 0.09, white);
            canvas.line(
                Pos2::new(center.x - h, center.y - h),
                Pos2::new(center.x + h, center.y + h),
                stroke,
            );
            canvas.line(
                Pos2::new(center.x + h, center.y - h),
                Pos2::new(center.x - h, center.y + h),
                stroke,
            );
        }
        _ => {
            let initial = label
                .chars()
                .next()
                .map(|ch| ch.to_uppercase().to_string())
                .unwrap_or_else(|| "?".to_owned());
            canvas.text_centered(
                Rect::from_center_size(center, Vec2::splat(size)),
                initial,
                size * 0.9,
                white,
                false,
            );
        }
    }
}

/// The Discord mascot: a wide face with ear points on top, two feet at the
/// bottom corners and two round eyes. The outline is star-shaped around
/// its centre, so a triangle fan fills it.
fn discord_glyph(canvas: &Canvas, center: Pos2, size: f32, color: Color32) {
    const OUTLINE: [(f32, f32); 20] = [
        (0.20, 0.10),
        (0.36, 0.03),
        (0.40, 0.11),
        (0.50, 0.10),
        (0.60, 0.11),
        (0.64, 0.03),
        (0.80, 0.10),
        (0.90, 0.28),
        (0.97, 0.55),
        (0.96, 0.66),
        (0.80, 0.77),
        (0.74, 0.79),
        (0.69, 0.70),
        (0.50, 0.73),
        (0.31, 0.70),
        (0.26, 0.79),
        (0.20, 0.77),
        (0.04, 0.66),
        (0.03, 0.55),
        (0.10, 0.28),
    ];
    let to_screen =
        |(x, y): (f32, f32)| canvas.pos(center.x + (x - 0.5) * size, center.y + (y - 0.42) * size);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(to_screen((0.5, 0.42)), color);
    for point in OUTLINE {
        mesh.colored_vertex(to_screen(point), color);
    }
    let count = OUTLINE.len() as u32;
    for index in 0..count {
        mesh.add_triangle(0, 1 + index, 1 + (index + 1) % count);
    }
    canvas.painter.add(egui::Shape::mesh(mesh));

    let eye_y = center.y + (0.45 - 0.42) * size;
    let eye_r = size * 0.085;
    for eye_x in [0.36, 0.64] {
        let eye = Pos2::new(center.x + (eye_x - 0.5) * size, eye_y);
        canvas.painter.add(egui::Shape::ellipse_filled(
            canvas.pos(eye.x, eye.y),
            Vec2::new(eye_r, eye_r * 1.12) * canvas.scale,
            theme::PANEL_SOLID,
        ));
    }
}

/// The grey ticket Roblox shows for passes without their own icon.
pub fn ticket_glyph(canvas: &Canvas, center: Pos2, width: f32) {
    let height = width * 0.42;
    let half = Vec2::new(width * 0.5, height * 0.5);
    // Rotated about -18 degrees, like the website's placeholder.
    let (sin, cos) = (-0.31_f32).sin_cos();
    let rotate = |offset: Vec2| {
        let rotated = Vec2::new(
            offset.x * cos - offset.y * sin,
            offset.x * sin + offset.y * cos,
        );
        canvas.pos(center.x + rotated.x, center.y + rotated.y)
    };
    let corners = [
        Vec2::new(-half.x, -half.y),
        Vec2::new(half.x, -half.y),
        Vec2::new(half.x, half.y),
        Vec2::new(-half.x, half.y),
    ];
    canvas.painter.add(egui::Shape::convex_polygon(
        corners.iter().map(|corner| rotate(*corner)).collect(),
        Color32::from_rgb(150, 156, 160),
        Stroke::NONE,
    ));
    // Perforation near the stub end.
    let stub_x = half.x * 0.45;
    for step in 0..7 {
        let t = -half.y + 4.0 + step as f32 * (height - 8.0) / 6.0;
        canvas.painter.circle_filled(
            rotate(Vec2::new(stub_x, t)),
            1.6 * canvas.scale,
            theme::PANEL_SOLID,
        );
    }
}

/// Small blue verified check, squared off like the rest of the 2016 shell.
pub fn verified_badge(canvas: &Canvas, center: Pos2, size: f32) {
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    canvas.rect_filled(rect, 3, Color32::from_rgb(51, 95, 255));
    let stroke = Stroke::new(2.4, Color32::WHITE);
    let s = size;
    canvas.line(
        Pos2::new(rect.min.x + s * 0.24, rect.min.y + s * 0.52),
        Pos2::new(rect.min.x + s * 0.43, rect.min.y + s * 0.70),
        stroke,
    );
    canvas.line(
        Pos2::new(rect.min.x + s * 0.43, rect.min.y + s * 0.70),
        Pos2::new(rect.min.x + s * 0.77, rect.min.y + s * 0.32),
        stroke,
    );
}

/// A right-pointing chevron centred on `center`.
fn chevron(canvas: &Canvas, center: Pos2, half: f32, color: Color32) {
    let stroke = Stroke::new(2.2, color);
    canvas.line(
        Pos2::new(center.x - half * 0.5, center.y - half),
        Pos2::new(center.x + half * 0.5, center.y),
        stroke,
    );
    canvas.line(
        Pos2::new(center.x + half * 0.5, center.y),
        Pos2::new(center.x - half * 0.5, center.y + half),
        stroke,
    );
}

/// Greedy word wrap into at most two lines; the second line ends in an
/// ellipsis when the text does not fit.
fn wrap_two_lines(canvas: &Canvas, text: &str, width: f32, size: f32) -> Vec<String> {
    let measure = |text: &str| canvas.text_width(text, size, false);
    let text = text.trim();
    if measure(text) <= width {
        return vec![text.to_owned()];
    }
    let mut first = String::new();
    let mut rest_start = 0;
    for (index, word) in text.split_inclusive(' ').enumerate() {
        let candidate = format!("{first}{word}");
        if index > 0 && measure(candidate.trim_end()) > width {
            break;
        }
        first = candidate;
        rest_start += word.len();
    }
    let first = first.trim_end();
    if measure(first) > width {
        // One very long word: cut it instead of wrapping.
        return vec![util::truncate_to_width(text, width, measure)];
    }
    let rest = text[rest_start..].trim();
    if rest.is_empty() {
        return vec![first.to_owned()];
    }
    vec![
        first.to_owned(),
        util::truncate_to_width(rest, width, measure),
    ]
}
