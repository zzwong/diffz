use super::*;
use diffz_core::patch::FileChange;

/// Below this panel width two 130 px preview cards and their connector no longer have
/// comfortable room side by side, so the movement view stacks them.
const NARROW_WIDTH: f32 = 360.;

struct Preview {
    widths: Vec<f32>,
    start: usize,
    count: usize,
}

fn preview(file: &FileChange, point: &SourcePoint, len: u32) -> Preview {
    let mut widths = Vec::new();
    let mut start = 0;
    let mut count = 0;
    let end = point.line.saturating_add(len);
    let first = point.line.saturating_sub(3);
    let last = end.saturating_add(3);
    for h in &file.hunks {
        let (base, n) = match point.side {
            Side::Left => (h.old_start, h.old_count),
            Side::Right => (h.new_start, h.new_count),
        };
        if base >= last || base.saturating_add(n) <= first {
            continue;
        }
        for row in h.rows.iter() {
            let Some(line) = row.number(point.side) else {
                continue;
            };
            if line >= last {
                break;
            }
            if line < first {
                continue;
            }
            if line < point.line {
                start += 1
            } else if line < end {
                if len > 8 && !(line - point.line).is_multiple_of(len.div_ceil(8)) {
                    continue;
                }
                count += 1;
            }
            widths.push(row.text().chars().take(80).count() as f32);
        }
    }
    Preview {
        widths,
        start,
        count,
    }
}

impl Workbench {
    pub(super) fn movement(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active = self.active.as_ref()?;
        let report = self.lens_reports.iter().find(|r| r.spec.id == "moves")?;
        let Mark::Move(from, to, len) = report.marks.get(self.lenses.selected)? else {
            return None;
        };
        let skin = self.skin();
        let narrow = self.overview_width < NARROW_WIDTH;
        let mut panels = Vec::new();
        let mut centers = Vec::new();
        for (rev, side, p) in [
            (true, "From · old lines", from),
            (false, "To · new lines", to),
        ] {
            let f = &active.snapshot.patch.files[active.stats.files.get(&p.file)?.index];
            let view = preview(f, p, *len);
            let title = format!("{}  {}–{}", f.display_path(), p.line, p.line + len - 1);
            let current = self.lenses.reverse == rev;
            let offset = (14. - view.widths.len() as f32) * 3.;
            centers.push(offset + 6. * view.start as f32 + 3. * view.count as f32);
            let bars = canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for (i, w) in view.widths.iter().enumerate() {
                        let moved = (view.start..view.start + view.count).contains(&i);
                        let y = bounds.top() + px(offset + 6. * i as f32 + 3.);
                        let x = bounds.left() + px(8.);
                        let mut stroke = PathBuilder::stroke(px(3.));
                        stroke.move_to(point(x, y));
                        stroke.line_to(point(
                            x + (bounds.size.width - px(16.)) * (0.04 + *w * 0.012),
                            y,
                        ));
                        if let Ok(path) = stroke.build() {
                            window.paint_path(path, if moved { skin.accent } else { skin.border })
                        }
                    }
                },
            )
            .w_full()
            .h(px(84.));
            panels.push(
                div()
                    .id(side)
                    .v_flex()
                    .min_w_0()
                    .when(!narrow, |d| d.flex_1())
                    .rounded_md()
                    .border_1()
                    .border_color(if current { skin.accent } else { skin.border })
                    .cursor_pointer()
                    .hover(move |s| s.bg(skin.raised))
                    .child(
                        div()
                            .px_2()
                            .h(px(22.))
                            .truncate()
                            .ty(Ty::Caption)
                            .text_color(skin.muted)
                            .child(side),
                    )
                    .child(div().px_2().h(px(22.)).truncate().child(title))
                    .child(bars)
                    .on_click(cx.listener(move |a, _, _, cx| {
                        a.lenses.reverse = rev;
                        a.select_result(a.lenses.selected, false, None, cx)
                    })),
            );
        }
        let wire = if narrow {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let x = bounds.left() + bounds.size.width * 0.5;
                    let top = bounds.top();
                    let bottom = bounds.bottom() - px(2.);
                    let mut path = PathBuilder::stroke(px(2.));
                    path.move_to(point(x, top));
                    path.line_to(point(x, bottom));
                    path.move_to(point(x - px(5.), bottom - px(6.)));
                    path.line_to(point(x, bottom));
                    path.line_to(point(x + px(5.), bottom - px(6.)));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, skin.accent)
                    }
                },
            )
            .w_full()
            .h(px(18.))
            .into_any_element()
        } else {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let x = bounds.left();
                    let end = bounds.right();
                    let mid = x + bounds.size.width * 0.5;
                    let a = bounds.top() + px(45. + centers[0]);
                    let b = bounds.top() + px(45. + centers[1]);
                    let mut path = PathBuilder::stroke(px(2.));
                    path.move_to(point(x, a));
                    path.cubic_bezier_to(point(end - px(2.), b), point(mid, a), point(mid, b));
                    path.move_to(point(end - px(8.), b - px(5.)));
                    path.line_to(point(end - px(2.), b));
                    path.line_to(point(end - px(8.), b + px(5.)));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, skin.accent)
                    }
                },
            )
            .w(relative(0.15))
            .h(px(130.))
            .into_any_element()
        };
        let to_panel = panels.pop()?;
        let from_panel = panels.pop()?;
        let pair = if narrow {
            div()
                .v_flex()
                .gap_1()
                .flex_shrink_0()
                .items_stretch()
                .child(from_panel)
                .child(wire)
                .child(to_panel)
        } else {
            div()
                .h_flex()
                .flex_shrink_0()
                .items_stretch()
                .child(from_panel)
                .child(wire)
                .child(to_panel)
        };
        Some(pair.into_any_element())
    }
}
