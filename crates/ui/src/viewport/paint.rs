use super::*;
use crate::icons::AppIcon;

struct LineFill {
    base: Hsla,
    selection: Option<Hsla>,
    dim: Option<Hsla>,
}

impl LineFill {
    fn new(skin: Skin, kind: RowKind, caret: bool, dimmed: bool) -> Self {
        Self {
            base: match kind {
                RowKind::Added => skin.added,
                RowKind::Removed => skin.removed,
                RowKind::Context => skin.base,
            },
            selection: caret.then(|| skin.accent.opacity(0.12)),
            dim: dimmed.then(|| skin.base.opacity(0.6)),
        }
    }

    fn marker_ground(&self) -> Hsla {
        [self.selection, self.dim]
            .into_iter()
            .flatten()
            .fold(self.base, Hsla::blend)
    }
}

impl Viewport {
    pub fn paint(&self, frame: &Frame, skin: Skin, window: &mut Window, cx: &mut App) {
        let colors = self.paint_colors();
        window.paint_quad(fill(frame.bounds, skin.base));
        // Hit bounds are in display order, including the two cells of a split row.
        let mut markers = frame.markers.iter().peekable();
        for p in &frame.rows {
            let y = frame.bounds.top() + px(p.y);
            let row_bounds = Bounds::new(
                point(frame.bounds.left(), y),
                size(px(self.width), px(p.row.height)),
            );
            if let Some(label) = &p.row.label {
                let label_ground = if self.hunk_target == Some(p.index) {
                    skin.selection
                } else {
                    skin.surface
                };
                window.paint_quad(fill(row_bounds, label_ground));
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: row_bounds.intersect(&frame.bounds),
                    }),
                    |window| {
                        let label_ink = if label.ends_with("Show Lines") {
                            skin.tone_ink(Tone::Accent, label_ground)
                        } else {
                            skin.ink(Ink::Muted, label_ground)
                        };
                        paint_label(
                            label,
                            point(
                                row_bounds.left() + px(10.0),
                                y + px((p.row.height
                                    - p.row.band
                                    - crate::design::diff_label_size(self.font_size) * 1.4)
                                    / 2.),
                            ),
                            label_ink,
                            crate::design::diff_label_size(self.font_size),
                            &self.family,
                            window,
                            cx,
                        )
                    },
                );
                if p.row.band > 0.0 {
                    let band = Bounds::new(
                        point(frame.bounds.left(), y + px(p.row.height - p.row.band)),
                        size(px(self.width), px(p.row.band)),
                    );
                    window.paint_quad(fill(band, skin.base));
                    window.paint_quad(fill(band, skin.accent.opacity(0.07)));
                    window.paint_quad(fill(
                        Bounds::new(band.origin, size(px(self.width), px(1.0))),
                        skin.border,
                    ));
                    let text_y = band.top()
                        + px((p.row.band - crate::design::Role::Caption.size() * 1.4) / 2.);
                    for c in frame.context_controls.iter().filter(|c| c.row == p.index) {
                        let origin = point(band.left() + px(c.x.start), text_y);
                        paint_label(
                            &c.label,
                            origin,
                            skin.tone_ink(Tone::Accent, skin.base),
                            crate::design::Role::Caption.size(),
                            &self.family,
                            window,
                            cx,
                        );
                    }
                }
                continue;
            }
            for cell in &p.row.cells {
                let x = frame.bounds.left() + px(cell.x);
                let cb = Bounds::new(point(x, y), size(px(cell.width), px(p.row.height)));
                let caret = self.selection.as_ref().is_some_and(|s| {
                    s.start == s.end && p.row.source_number(cell, s.end.side) == Some(s.end.line)
                });
                let hover = self
                    .hovered
                    .as_ref()
                    .is_some_and(|p| p.side == cell.side && p.line == cell.cell.number);
                let mark = self.line_release(cell.cell.kind, cell.cell.number, hover);
                let release = mark.as_ref();
                let line =
                    LineFill::new(skin, cell.cell.kind, caret, release.is_some_and(|r| r.dim));
                let moved = self.moved.contains(&(cell.side, cell.cell.number));
                let moved_icon = if moved {
                    match cell.cell.kind {
                        RowKind::Removed => Some(AppIcon::ArrowUpRight),
                        RowKind::Added => Some(AppIcon::ArrowDownRight),
                        RowKind::Context => None,
                    }
                } else {
                    None
                };
                let bg = if moved {
                    skin.tint(Tone::Accent, crate::theme::Ground::Base)
                } else {
                    line.base
                };
                window.paint_quad(fill(cb, bg));
                if let Some(wash) = line.selection {
                    window.paint_quad(fill(cb, wash));
                }
                if let Some((index, dim)) = release.and_then(|r| Some((r.release?, r.dim))) {
                    // A band between the line numbers and the text, in the release's color.
                    let band = Bounds::new(
                        point(x + px(cell.gutter - 4.), y),
                        size(px(3.), px(p.row.height)),
                    );
                    let color = skin.release(index);
                    window.paint_quad(fill(band, if dim { color.opacity(0.3) } else { color }));
                }

                let number = self.number_label(&p.row, cell);
                let add_comment = !self.scoped
                    && hover
                    && self.original_row(p.index)
                    && !self.marked(cell.side, cell.cell.number);
                let show_arrow = moved_icon.is_some();
                let marker = if add_comment {
                    "+"
                } else {
                    match cell.cell.kind {
                        RowKind::Added => "+",
                        RowKind::Removed => "−",
                        RowKind::Context => " ",
                    }
                };
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: cb.intersect(&frame.bounds),
                    }),
                    |window| {
                        let mut at = point(x + px(NUMBER_INSET), y + px(PAD));
                        if self.stacked_numbers
                            && cell.cell.kind == RowKind::Context
                            && let Some(old) = p.row.old_number
                        {
                            paint_label(
                                &old.to_string(),
                                at,
                                skin.muted,
                                self.font_size,
                                &self.family,
                                window,
                                cx,
                            );
                            at.y += px((self.font_size * 1.4).ceil());
                        }
                        paint_label(
                            &number,
                            at,
                            skin.muted,
                            self.font_size,
                            &self.family,
                            window,
                            cx,
                        );
                        if !show_arrow {
                            paint_label(
                                marker,
                                point(x + px(cell.gutter - 20.0), y + px(PAD)),
                                match cell.cell.kind {
                                    RowKind::Added => skin.positive,
                                    RowKind::Removed => skin.negative,
                                    _ => skin.muted,
                                },
                                self.font_size,
                                &self.family,
                                window,
                                cx,
                            );
                        }
                        if show_arrow && let Some(icon) = moved_icon {
                            let icon_size = px(crate::design::diff_glyph_size(self.font_size)
                                .round()
                                .clamp(10.0, 14.0));
                            let line_height = cell
                                .native
                                .as_ref()
                                .map_or((self.font_size * 1.4).ceil(), |line| line.line_height);
                            let top = y + px(PAD + (line_height - f32::from(icon_size)) / 2.0);
                            let bounds = Bounds::new(
                                point(
                                    x + px(cell.gutter - 16.0) - px(f32::from(icon_size) / 2.0),
                                    top,
                                ),
                                size(icon_size, icon_size),
                            );
                            let data = if cfg!(test) {
                                AppIcon::bytes(icon.path())
                            } else {
                                None
                            };
                            let _ = window.paint_svg(
                                bounds,
                                icon.path().into(),
                                data,
                                Default::default(),
                                skin.ink(Ink::Muted, bg),
                                cx,
                            );
                        }
                    },
                );
                if add_comment && cell.width >= cell.gutter {
                    let fragment_y = cell.native.as_ref().map_or(0., |n| {
                        n.fragment_for_source(self.hovered.as_ref().map_or(0, |p| p.byte_column))
                            as f32
                            * n.line_height
                    });
                    let extent = 20.0_f32.min(self.font_size * 1.4);
                    let py = y + px(PAD + fragment_y + (self.font_size * 1.4 - extent) / 2.);
                    // A moved row keeps its gutter arrow in the action column, so its
                    // comment trigger uses the free marker column while unmarked.
                    let center = if moved {
                        x + px(cell.gutter - 47.)
                    } else {
                        x + px(cell.gutter - 14.)
                    };
                    let button =
                        Bounds::new(point(center - px(10.), py), size(px(20.), px(extent)));
                    window.paint_quad(fill(button, skin.accent).corner_radii(px(4.)));
                    let center = button.center();
                    for bar in [
                        Bounds::new(
                            point(center.x - px(4.), center.y - px(0.75)),
                            size(px(8.), px(1.5)),
                        ),
                        Bounds::new(
                            point(center.x - px(0.75), center.y - px(4.)),
                            size(px(1.5), px(8.)),
                        ),
                    ] {
                        window.paint_quad(fill(bar, skin.on_accent()));
                    }
                }
                let text_bounds = Bounds::new(
                    point(x + px(cell.gutter), y + px(PAD)),
                    size(
                        px((cell.width - cell.gutter - 4.0).max(1.0)),
                        px(p.row.height - PAD * 2.0),
                    ),
                )
                .intersect(&frame.bounds);
                let origin = point(x + px(cell.gutter - frame.horizontal), y + px(PAD));
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: text_bounds,
                    }),
                    |window| {
                        let Ok(line) = &cell.native else {
                            paint_label(
                                cell.native
                                    .as_ref()
                                    .err()
                                    .map(String::as_str)
                                    .unwrap_or("layout unavailable"),
                                origin,
                                skin.warning,
                                self.font_size,
                                &self.family,
                                window,
                                cx,
                            );
                            return;
                        };
                        let word_bg = if cell.cell.kind == RowKind::Removed {
                            skin.removed_word
                        } else {
                            skin.added_word
                        };
                        for range in cell.cell.intra.iter().filter(|_| !moved) {
                            for rect in line.rectangles(range.clone()) {
                                window.paint_quad(fill(
                                    Bounds::new(origin + rect.origin, rect.size),
                                    word_bg,
                                ));
                            }
                        }
                        if let Some(range) =
                            self.selection_range(cell, p.row.unified, p.row.old_number)
                        {
                            for rect in line.rectangles(range) {
                                window.paint_quad(fill(
                                    Bounds::new(origin + rect.origin, rect.size),
                                    if self
                                        .active_search
                                        .as_ref()
                                        .zip(self.selection.as_ref())
                                        .is_some_and(|(a, b)| a.start == b.start && a.end == b.end)
                                    {
                                        skin.warning.opacity(0.55)
                                    } else {
                                        skin.selection
                                    },
                                ));
                            }
                        }
                        let spans: Vec<_> = colors
                            .line(cell.side, cell.cell.number)
                            .map(|s| (s.bytes, skin.token(s.token)))
                            .collect();
                        line.paint(origin, text_bounds, skin.text, &spans, window, cx);
                        if let Some((dx, dy)) = self.note_offset(cell) {
                            paint_label(
                                cell.cell.ending.label(),
                                point(origin.x + px(dx), origin.y + px(dy)),
                                skin.ink(Ink::Muted, bg),
                                crate::design::diff_label_size(self.font_size),
                                &self.family,
                                window,
                                cx,
                            );
                        }
                    },
                );
                // Continuation symbols belong to the gutter and stay out of copied source.
                if let Ok(line) = &cell.native {
                    let first = (((-p.y - PAD) / line.line_height).floor().max(1.0)) as usize;
                    for i in first..line.fragments.len() {
                        let cy = y + px(PAD + i as f32 * line.line_height);
                        if cy > frame.bounds.bottom() {
                            break;
                        }
                        paint_label(
                            "↪",
                            point(x + px(cell.gutter - 20.0), cy),
                            skin.ink(Ink::Muted, bg),
                            crate::design::diff_glyph_size(self.font_size),
                            &self.family,
                            window,
                            cx,
                        );
                    }
                    if cell.cell.ending == LineEnding::CrLf {
                        let text = cell.cell.ending.label();
                        let at = y + px(p.row.height - self.font_size - 4.0);
                        if at >= frame.bounds.top() && at <= frame.bounds.bottom() {
                            paint_label(
                                text,
                                point(x + px(6.0), at),
                                skin.ink(Ink::Muted, bg),
                                crate::design::diff_glyph_size(self.font_size),
                                &self.family,
                                window,
                                cx,
                            );
                        }
                    }
                }
                // Lines from releases other than the one the view is narrowed to fade back.
                if let Some(wash) = line.dim {
                    window.paint_quad(fill(cb, wash));
                }
                if let Some(hit) = markers.next_if(|h| h.cell == (p.index, cell.side)) {
                    let state = crate::design::MarkerState {
                        focused: hit.selected && self.marker_focus,
                        hovered: hit.bounds.contains(&window.mouse_position()),
                    };
                    hit.marker
                        .paint(hit.bounds, skin, line.marker_ground(), state, window, cx);
                }
                if let Some(release) = release.filter(|_| hover) {
                    let font = crate::design::diff_glyph_size(self.font_size);
                    let width = label_width(&release.label, font, &self.family, window) + 16.;
                    let chip = Bounds::new(
                        point(
                            x + px((cell.width - width - 8.).max(cell.gutter)),
                            y + px(PAD),
                        ),
                        size(px(width), px(font * 1.4 + 2.)),
                    );
                    window.with_content_mask(
                        Some(ContentMask {
                            bounds: cb.intersect(&frame.bounds),
                        }),
                        |window| {
                            window.paint_quad(fill(chip, skin.raised).corner_radii(px(4.)));
                            window.paint_quad(fill(
                                Bounds::new(chip.origin, size(px(3.), chip.size.height)),
                                release.release.map_or(skin.muted, |i| skin.release(i)),
                            ));
                            paint_label(
                                &release.label,
                                point(chip.left() + px(10.), chip.top() + px(1.)),
                                skin.ink(Ink::Text, skin.raised),
                                crate::design::diff_glyph_size(self.font_size),
                                &self.family,
                                window,
                                cx,
                            );
                        },
                    );
                }
            }
            if self.split {
                window.paint_quad(fill(
                    Bounds::new(
                        point(frame.bounds.left() + px((self.width - 1.0) / 2.0), y),
                        size(px(1.0), px(p.row.height)),
                    ),
                    skin.border,
                ));
            }
        }
        if self.scrollbars_visible && self.height_index.total() > self.height {
            window.paint_quad(fill(frame.thumb, thumb_color(skin)));
        }
        if self.scrollbars_visible && self.max_horizontal > 0.0 {
            window.paint_quad(fill(frame.horizontal_thumb, thumb_color(skin)));
        }
        let (edge, progress) = self.pull;
        if edge != 0 && progress > 0.0 {
            let y = if edge > 0 {
                frame.bounds.bottom() - px(3.0)
            } else {
                frame.bounds.top()
            };
            window.paint_quad(fill(
                Bounds::new(
                    point(frame.bounds.left(), y),
                    size(px(self.width * progress.clamp(0.0, 1.0)), px(3.0)),
                ),
                skin.accent,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LineFill, Rgba, RowKind, Skin};
    use crate::{
        design::{Marker, MarkerState},
        theme::to_rgb,
    };
    use diffz_core::{
        annotation::Severity::*,
        palette::{Palette, Rgb},
        theme::Theme,
    };

    #[test]
    fn marker_inks_read_on_the_composited_line_even_when_focus_leaves() {
        let palette = include_str!("../../../core/tests/fixtures/themes/gruvbox/colors.toml");
        let mut theme = Theme::from_palette(Palette::parse(palette).unwrap());
        theme.skin.base = Rgb(116, 116, 116);
        theme.skin.added = Rgb(110, 122, 111);
        theme.skin.removed = Rgb(126, 109, 111);
        for skin in [Skin::new(false), Skin::new(true), Skin::from_theme(&theme)] {
            for (kind, base) in [
                (RowKind::Added, skin.added),
                (RowKind::Removed, skin.removed),
                (RowKind::Context, skin.base),
            ] {
                for (caret, dimmed) in [(false, false), (true, false), (false, true), (true, true)]
                {
                    let ground = LineFill::new(skin, kind, caret, dimmed).marker_ground();
                    let mut expected = Rgba::from(base);
                    if caret {
                        expected = expected.blend(Rgba {
                            a: 0.12,
                            ..skin.accent.into()
                        });
                    }
                    if dimmed {
                        expected = expected.blend(Rgba {
                            a: 0.6,
                            ..skin.base.into()
                        });
                    }
                    assert_eq!(to_rgb(ground), to_rgb(expected.into()));
                    for (focused, hovered) in
                        [(false, false), (true, false), (false, true), (true, true)]
                    {
                        for severity in [Note, Info, Warning, Error] {
                            let marker = Marker {
                                conversation: true,
                                severity: Some(severity),
                                count: 12,
                            };
                            marker.assert_contrast(skin, ground, MarkerState { focused, hovered });
                        }
                    }
                }
            }
        }
    }
}
