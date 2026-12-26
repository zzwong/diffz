use crate::{
    app::Workbench,
    commands::Command,
    design::{
        ButtonStyle, Role as Ty, SPACE_4, SPACE_8, SPACE_12, TypeStyle, button, card, list_row,
        navigation_group,
    },
    theme::{Ground, Ink},
};
use diffz_core::{domain::Side, findings::Finding};
use gpui_kit::{prelude::*, *};

fn location(f: &Finding) -> String {
    let mut text = f.path.clone().unwrap_or_else(|| "No path".into());
    if let Some(start) = f.start {
        text.push_str(&format!(":{start}"));
        if let Some(end) = f.end.filter(|&n| n != start) {
            text.push_str(&format!("–{end}"));
        }
    }
    if let Some(side) = f.side {
        text.push_str(match side {
            Side::Left => " · Left",
            Side::Right => " · Right",
        });
    }
    if let Some(head) = &f.head {
        text.push_str(&format!(" · {}", &head[..10]));
    }
    text
}

impl Workbench {
    pub(crate) fn reset_report_scroll(&self) {
        if let Some(active) = &self.active {
            active
                .annotations_list
                .scroll
                .set_offset(Default::default());
        }
    }

    pub(crate) fn report_panel(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(active) = self.active.as_ref().filter(|_| self.supports_reports()) else {
            return vec![];
        };
        let list = &active.annotations_list;
        let skin = self.skin();
        let on = Ground::Surface;
        let open = button(
            "open-findings",
            if self.report.loaded.is_some() {
                "Replace Report…"
            } else {
                "Open Findings Report…"
            },
            skin,
        )
        .on(on)
        .style(ButtonStyle::Quiet)
        .on_click(cx.listener(|a, _, w, c| a.command(Command::OpenFindings, w, c)));
        let Some(report) = &self.report.loaded else {
            return vec![list.item("report-actions", open).into_any_element()];
        };
        let close = button("close-findings", "Remove", skin)
            .on(on)
            .style(ButtonStyle::Quiet)
            .on_click(cx.listener(|a, _, w, c| {
                if a.can_return_from_report() {
                    a.return_from_report(w, c);
                }
                a.report = Default::default();
                a.merge_annotations();
                a.context_selector.focus(w, c);
                c.notify();
            }));
        let caption = |s: String| {
            div()
                .ty(Ty::Caption)
                .text_color(skin.ink(Ink::Muted, skin.ground(Ground::Raised)))
                .child(s)
        };
        let mut summary = div()
            .flex()
            .flex_col()
            .p(SPACE_12)
            .gap(SPACE_4)
            .child(div().ty(Ty::Heading).child(report.tool.clone()))
            .child(caption(format!(
                "{}…{} · {}",
                &report.base[..10],
                &report.head[..10],
                if report.complete {
                    "Complete"
                } else {
                    "Partial coverage"
                }
            )))
            .child(div().ty(Ty::Body).child(report.coverage.clone()));
        if let Some(reason) = report.mismatch {
            summary = summary.child(div().ty(Ty::BodyMedium).child(reason));
        }
        let mut panel = card("findings-report", "Findings report", skin).row(summary);
        let count = report.findings.len();
        if let Some(f) = report.findings.get(self.report.selected) {
            let step = |forward: bool| {
                button(
                    if forward {
                        "next-finding"
                    } else {
                        "prev-finding"
                    },
                    if forward { "Next" } else { "Previous" },
                    skin,
                )
                .on(Ground::Raised)
                .style(ButtonStyle::Quiet)
                .on_click(cx.listener(move |a, _, _, c| {
                    a.report.selected =
                        (a.report.selected + if forward { 1 } else { count - 1 }) % count;
                    c.notify();
                }))
            };
            let mut detail = div()
                .flex()
                .flex_col()
                .gap(SPACE_8)
                .p(SPACE_12)
                .when(count > 1, |d| {
                    d.child(
                        list.item(
                            "report-pager",
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(step(false))
                                .child(caption(format!("{} of {count}", self.report.selected + 1)))
                                .child(step(true)),
                        )
                        .navigation(),
                    )
                })
                .child(div().ty(Ty::Heading).child(f.title.clone()))
                .child(caption(location(f)));
            if let Some(reason) = f.reason {
                detail = detail.child(div().ty(Ty::BodyMedium).child(reason));
            } else {
                detail = detail.child(
                    list.item(
                        "report-location",
                        button("jump-finding", "Show in Diff", skin)
                            .focus_handle(&self.report_jump_focus)
                            .on(Ground::Raised)
                            .style(ButtonStyle::Neutral)
                            .on_click(cx.listener(|a, _, w, c| a.jump_report(w, c))),
                    )
                    .destination(&self.report_jump_focus, true)
                    .reveal_below(crate::design::ROW_HEIGHT_TWO_LINE)
                    .navigation(),
                );
            }
            panel = panel.row(detail.child(div().ty(Ty::Body).child(f.explanation.clone())));
        } else {
            panel = panel.row(
                div()
                    .p(SPACE_12)
                    .ty(Ty::Body)
                    .child("No findings in this report."),
            );
        }
        let mut body = vec![
            list.item(
                "report-actions",
                div()
                    .flex()
                    .gap(SPACE_8)
                    .flex_wrap()
                    .child(open)
                    .child(close),
            )
            .into_any_element(),
            panel.into_any_element(),
        ];
        if count > 1 {
            let rows = report.findings.iter().enumerate().map(|(i, f)| {
                let row = list_row(("report-entry", i), f.title.clone(), skin)
                    .on(on)
                    .detail(f.reason.map(str::to_owned).unwrap_or_else(|| location(f)))
                    .current(self.report.selected == i)
                    .on_click(cx.listener(move |a, _, w, c| {
                        a.report.selected = i;
                        a.reset_report_scroll();
                        a.focus_report_action(w, c);
                        c.notify();
                    }));
                list.item(("report-item", i), row).navigation()
            });
            body.push(
                navigation_group("report-list", "Findings")
                    .children(rows)
                    .into_any_element(),
            );
        }
        body
    }
}
