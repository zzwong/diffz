use crate::{
    app::Workbench,
    design::{
        self, ButtonStyle, NoticeTone, Role as Ty, Segment, Status, TypeStyle, button, card, empty,
        field, key_hints, key_hints_without_enter, list_row, notice, row, section_label, segmented,
        status_mark, text_area,
    },
    theme::{Ground, Ink, Skin},
};
use diffz_core::review::{OutboxState, Verdict};
use gpui_kit::component::input::{IndentInline, OutdentInline};
use gpui_kit::{prelude::*, *};

const ON: Ground = Ground::Raised;

impl Workbench {
    /// The verdicts the review's provider takes. A choice it cannot take is left out rather
    /// than drawn dead.
    fn offered_verdicts(&self) -> Vec<(Verdict, &'static str)> {
        let provider = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref())
            .and_then(|t| self.services.provider(&t.provider));
        [
            (Verdict::Comment, "Comment"),
            (Verdict::Approve, "Approve"),
            (Verdict::RequestChanges, "Request changes"),
        ]
        .into_iter()
        .filter(|(v, _)| provider.as_ref().is_none_or(|p| p.supports(*v)))
        .collect()
    }

    /// The verdict drawn chosen and the one a review is prepared with. A stored choice the
    /// provider cannot take gives way to the first it offers, so the screen and the payload
    /// agree.
    pub(crate) fn verdict_in_force(&self) -> Verdict {
        let offered = self.offered_verdicts();
        if offered.iter().any(|(v, _)| *v == self.verdict) {
            self.verdict
        } else {
            offered.first().map_or(self.verdict, |(v, _)| *v)
        }
    }

    pub(super) fn preview_panel(
        &self,
        body: &mut Vec<AnyElement>,
        window: &Window,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // In the summary box Enter starts a new line, so the footer names no Enter action there.
        let in_summary = self
            .summary_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let footer = || {
            let keys: &[(&str, &str)] = &[("Tab", "Move"), ("Esc", "Close")];
            if in_summary {
                key_hints_without_enter("preview-keys", keys, skin, ON)
            } else {
                key_hints("preview-keys", keys, "Activate", skin, ON)
            }
            .into_any_element()
        };
        if self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref())
            .is_some_and(|t| t.compare.is_some())
        {
            body.push(
                notice(
                    "preview-compare",
                    NoticeTone::Neutral,
                    "This is a compare, which is read-only: reviews, comments, and approvals cannot be sent to the provider. Local drafts stay on this machine and can be exported.",
                    skin,
                )
                .on(ON)
                .into_any_element(),
            );
            return Some(footer());
        }
        let provider = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref())
            .and_then(|t| self.services.provider(&t.provider));
        if let Some(reason) = provider
            .as_ref()
            .and_then(|p| p.read_only_reason().map(str::to_owned))
        {
            body.push(
                notice("preview-read-only", NoticeTone::Neutral, reason, skin)
                    .on(ON)
                    .into_any_element(),
            );
            if let Some((rules, target)) = provider.as_ref().zip(
                self.active
                    .as_ref()
                    .and_then(|active| active.snapshot.remote.as_ref()),
            ) {
                let address = rules.reopen_address(target);
                if address.starts_with("https://") {
                    body.push(
                        button(
                            "open-read-only-provider",
                            format!("Open in {}", rules.name()),
                            skin,
                        )
                        .on(ON)
                        .on_click(cx.listener(move |a, _, _, c| a.open_external_url(&address, c)))
                        .into_any_element(),
                    );
                }
            }
            return Some(footer());
        }
        if let Some(note) = provider
            .as_ref()
            .and_then(|p| p.preview_note().map(str::to_owned))
        {
            body.push(
                notice("preview-note", NoticeTone::Neutral, note, skin)
                    .on(ON)
                    .into_any_element(),
            );
        }
        body.push(
            div()
                .ty(Ty::Body)
                .text_color(skin.ink(Ink::Muted, skin.ground(ON)))
                .child("Write a review summary. Inspect all comments before you publish.")
                .into_any_element(),
        );
        let pending = self
            .active
            .as_ref()
            .map_or(0, |a| a.drafts.iter().filter(|d| !d.published).count());
        let verdicts = self.offered_verdicts();
        let chosen = verdicts
            .iter()
            .position(|(v, _)| *v == self.verdict_in_force())
            .unwrap_or(0);
        let mut group = segmented("verdict", "Verdict", skin)
            .on(ON)
            .segments(verdicts.iter().map(|(_, name)| Segment::new(*name)))
            .chosen(chosen);
        if !self.busy {
            let options: Vec<Verdict> = verdicts.iter().map(|(v, _)| *v).collect();
            group = group.on_pick(super::act(cx, move |a, ix: usize, _, c| {
                let Some(&v) = options.get(ix) else { return };
                a.verdict = v;
                a.prepared = None;
                if let Some(active) = &mut a.active {
                    active.view.review_verdict = Some(v);
                }
                a.schedule_view_save(c);
            }));
        }
        body.push(group.into_any_element());
        // Tab would indent here, and nothing after the box could be reached from the keyboard.
        // A summary has no use for tab characters, so Tab moves on.
        body.push(
            div()
                .capture_action(|_: &IndentInline, window, cx| {
                    window.focus_next(cx);
                    cx.stop_propagation();
                })
                .capture_action(|_: &OutdentInline, window, cx| {
                    window.focus_prev(cx);
                    cx.stop_propagation();
                })
                .child(
                    text_area(
                        "review-summary",
                        "Review summary",
                        &self.summary_input,
                        skin,
                    )
                    .on(ON)
                    .readonly(self.busy),
                )
                .into_any_element(),
        );
        let prepared = self.prepared.is_some();
        let mut prepare = button("freeze", "Continue to Review", skin)
            .style(if prepared {
                ButtonStyle::Neutral
            } else {
                ButtonStyle::Primary
            })
            .on(ON)
            .reason_beside();
        prepare = if self.busy {
            prepare.disabled("Working…")
        } else {
            prepare.on_click(cx.listener(|a, _, _, c| a.prepare(c)))
        };
        body.push(
            div()
                .flex()
                .items_center()
                .gap(design::SPACE_8)
                .child(
                    div()
                        .flex_1()
                        .ty(Ty::Caption)
                        .text_color(skin.ink(Ink::Muted, skin.ground(ON)))
                        .child(match pending {
                            0 => "Nothing local yet; only the summary forms the review".to_owned(),
                            1 => "1 local comment is part of the review".to_owned(),
                            n => format!("{n} local comments join the review"),
                        }),
                )
                .child(prepare)
                .into_any_element(),
        );
        if let Some(p) = &self.prepared {
            body.push(
                card("prepared-review", "Prepared review", skin)
                    .row(facts(
                        "prepared-repository",
                        "Repository",
                        format!(
                            "{} / {} · Review #{}",
                            p.target.repository.owner, p.target.repository.name, p.target.pr
                        ),
                        skin,
                    ))
                    .row(facts(
                        "prepared-account",
                        "Account",
                        format!("{} @ {}", p.target.account, p.target.repository.host),
                        skin,
                    ))
                    .row(facts(
                        "prepared-commit",
                        "Reviewed commit",
                        p.target.head.to_string(),
                        skin,
                    ))
                    .row(facts(
                        "prepared-verdict",
                        "Verdict",
                        format!("{:?}", p.verdict),
                        skin,
                    ))
                    .row(facts(
                        "prepared-fingerprint",
                        "Fingerprint",
                        p.fingerprint.to_string(),
                        skin,
                    ))
                    .row(row("prepared-summary", "Summary", skin).subtitle(p.summary.clone()))
                    .into_any_element(),
            );
            if !p.comments.is_empty() {
                body.push(
                    card("prepared-comments", "Local comments", skin)
                        .rows(p.comments.iter().enumerate().map(|(ix, c)| {
                            row(
                                ("prepared-comment", ix),
                                format!(
                                    "{} · {} · {}",
                                    ix + 1,
                                    c.path,
                                    c.side.span(c.start_line, c.line)
                                ),
                                skin,
                            )
                            .subtitle(c.body.clone())
                        }))
                        .into_any_element(),
                );
            }
            let provider = self.services.provider(&p.target.provider);
            let host = provider
                .as_ref()
                .map_or_else(|| p.target.provider.to_string(), |r| r.name().to_string());
            let writes = self.services.writes_enabled_for(&p.target.provider);
            if !writes {
                body.push(
                    notice(
                        "preview-publication-off",
                        NoticeTone::Warning,
                        match &provider {
                            Some(r) => format!(
                                "{host} publication is off. Relaunch with {} to confirm and publish.",
                                r.write_flag()
                            ),
                            None => format!("No provider named {host} is available to publish."),
                        },
                        skin,
                    )
                    .on(ON)
                    .into_any_element(),
                );
            }
            let send = button(
                "publish-exact",
                format!("Send This Review Unchanged to {host}"),
                skin,
            )
            .style(ButtonStyle::Primary)
            .on(ON)
            .reason_beside();
            let send = if !writes {
                send.disabled("Publication is off.")
            } else if self.busy {
                send.disabled("Working…")
            } else {
                send.on_click(cx.listener(|a, _, _, c| a.publish(c)))
            };
            body.push(div().flex().justify_end().child(send).into_any_element());
        }
        Some(footer())
    }

    pub(super) fn export_panel(
        &self,
        body: &mut Vec<AnyElement>,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        body.push(
            notice(
                "export-note",
                NoticeTone::Neutral,
                "Export includes only the chosen source range and local notes. Check for secrets. Nothing goes to a model or provider.",
                skin,
            )
            .on(ON)
            .into_any_element(),
        );
        if let Some(c) = &self.export_context {
            let ink = skin.ink(Ink::Muted, skin.ground(ON));
            // Each fact is one unit, so a narrow panel breaks the line between facts and
            // never inside one. The title is a path or a long name and gives way to an ellipsis.
            let fact = |text: String| div().whitespace_nowrap().child(text);
            body.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(design::SPACE_2)
                    .ty(Ty::Caption)
                    .text_color(ink)
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(design::with_arrows(&c.title, ink)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(design::SPACE_8)
                            .child(fact(
                                c.selection
                                    .start
                                    .side
                                    .span(c.selection.start.line, c.selection.end.line),
                            ))
                            .child(fact(diffz_core::plural::count(
                                c.text.len(),
                                "source byte",
                                "source bytes",
                            )))
                            .child(fact(diffz_core::plural::count(
                                c.notes.len(),
                                "note",
                                "notes",
                            ))),
                    )
                    .into_any_element(),
            );
            let code = skin.control(ON);
            body.push(
                div()
                    .p(design::SPACE_12)
                    .rounded(design::RADIUS_MD)
                    .bg(code)
                    .ty(Ty::Body)
                    .mono()
                    .text_color(skin.ink(Ink::Text, code))
                    .whitespace_normal()
                    .child(c.text.clone())
                    .into_any_element(),
            );
            if !c.notes.is_empty() {
                body.push(
                    card("export-notes", "Notes", skin)
                        .rows(
                            c.notes
                                .iter()
                                .enumerate()
                                .map(|(ix, note)| row(("export-note", ix), note.clone(), skin)),
                        )
                        .into_any_element(),
                );
            }
        }
        body.push(
            div()
                .flex()
                .flex_col()
                .child(section_label("export-path-label", "File path", skin, ON))
                .child(
                    field(
                        "export-path",
                        "New .json file, as an absolute path",
                        &self.export_input,
                        skin,
                    )
                    .on(ON),
                )
                .into_any_element(),
        );
        let create = button("export-file", "Create New Private JSON File", skin)
            .style(ButtonStyle::Primary)
            .on(ON)
            .reason_beside();
        let create = if self.export_context.is_none() {
            create.disabled("Nothing is selected to export.")
        } else {
            create.on_click(cx.listener(|a, _, _, c| a.export(c)))
        };
        body.push(div().flex().justify_end().child(create).into_any_element());
        Some(
            key_hints(
                "export-keys",
                &[("Tab", "Move"), ("Esc", "Close")],
                "Create",
                skin,
                ON,
            )
            .into_any_element(),
        )
    }

    pub(super) fn outbox_panel(
        &self,
        body: &mut Vec<AnyElement>,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        body.push(
            notice(
                "outbox-note",
                NoticeTone::Neutral,
                "Unknown outcomes need reconciliation before any retry. Reconciliation reads only the original provider. Zero or multiple matches leave the result unknown.",
                skin,
            )
            .on(ON)
            .into_any_element(),
        );
        for (ix, e) in self.outbox.iter().enumerate() {
            let (status, tone, state) = match e.state {
                OutboxState::Prepared => (Status::Waiting, NoticeTone::Neutral, "Prepared"),
                OutboxState::InFlight => (Status::Working, NoticeTone::Accent, "In flight"),
                OutboxState::Confirmed => (Status::Done, NoticeTone::Ok, "Confirmed"),
                OutboxState::Rejected => (Status::Failed, NoticeTone::Danger, "Rejected"),
                OutboxState::UnknownOutcome => {
                    (Status::Stale, NoticeTone::Warning, "Unknown outcome")
                }
            };
            let target = &e.prepared.target;
            let mut line = list_row(
                ("outbox", ix),
                format!(
                    "{}/{}#{}",
                    target.repository.owner, target.repository.name, target.pr
                ),
                skin,
            )
            .on(ON)
            .leading(status_mark(("outbox-status", ix), status, skin, ON))
            .detail(format!(
                "Operation {} · {} · commit {}",
                e.prepared.id.0,
                diffz_core::plural::count(e.prepared.comments.len(), "comment", "comments"),
                target.head
            ))
            .tail(state);
            if e.state == OutboxState::UnknownOutcome {
                let id = e.prepared.id.clone();
                let reconcile = button(("reconcile", ix), "Reconcile", skin)
                    .on(ON)
                    .tooltip("Read only: asks the original provider what happened.")
                    .reason_beside();
                line = line.accessory(if self.busy {
                    reconcile.disabled("Working…")
                } else {
                    reconcile.on_click(cx.listener(move |a, _, _, c| a.reconcile(id.clone(), c)))
                });
            }
            body.push(line.into_any_element());
            if let Some(d) = &e.diagnostic {
                body.push(
                    notice(("outbox-diagnostic", ix), tone, d.clone(), skin)
                        .on(ON)
                        .into_any_element(),
                );
            }
        }
        if self.outbox.is_empty() {
            body.push(
                empty(
                    "outbox-empty",
                    "No prepared or submitted reviews.",
                    skin,
                    ON,
                )
                .into_any_element(),
            );
        }
        let keys: &[(&str, &str)] = &[("Tab", "Move"), ("Esc", "Close")];
        let reconcilable = self
            .outbox
            .iter()
            .any(|e| e.state == OutboxState::UnknownOutcome);
        Some(
            if reconcilable {
                key_hints("outbox-keys", keys, "Reconcile", skin, ON)
            } else {
                key_hints_without_enter("outbox-keys", keys, skin, ON)
            }
            .into_any_element(),
        )
    }
}

/// One fact of a prepared review: a label and its value in the code font, since most of
/// them are identifiers the reader may compare.
fn facts(id: &'static str, label: &'static str, value: String, skin: Skin) -> design::Row {
    let fill = skin.ground(ON);
    row(id, label, skin).control(
        div()
            .ty(Ty::Body)
            .mono()
            .text_color(skin.ink(Ink::Text, fill))
            .child(value),
    )
}
