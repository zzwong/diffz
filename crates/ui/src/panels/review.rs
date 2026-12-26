use crate::{
    app::Workbench,
    design::{
        self, ButtonStyle, NoticeTone, Role as Ty, Segment, Status, TypeStyle, button, card, empty,
        field, key_hints, key_hints_without_enter, list_row, notice, row, section_label, segmented,
        status_mark, text_area,
    },
    theme::{Ground, Ink, Skin},
};
use diffz_core::{
    domain::ProviderId,
    review::{LocalOnlyDraft, OutboxState, PreparedReview, ReviewPreview, Verdict},
};
use gpui_kit::component::input::{IndentInline, OutdentInline};
use gpui_kit::{prelude::*, *};

const ON: Ground = Ground::Raised;

impl Workbench {
    /// The verdicts the review's provider takes. A choice it cannot take is left out rather
    /// than drawn dead.
    pub(crate) fn offered_verdicts(&self) -> Vec<(Verdict, &'static str)> {
        let target = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref());
        if target.is_some_and(|t| t.provider == ProviderId::ENTIRE) {
            return vec![
                (Verdict::Comment, "Publish findings"),
                (Verdict::Approve, "Approve"),
            ];
        }
        let provider = target.and_then(|t| self.services.provider(&t.provider));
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

    fn review_drafts(&self, body: &mut Vec<AnyElement>, skin: Skin, cx: &mut Context<Self>) {
        let Some(active) = self.active.as_ref() else {
            return;
        };
        let mut list = div().flex().flex_col().gap(design::SPACE_4);
        let mut count = 0;
        for (i, draft) in active
            .drafts
            .iter()
            .enumerate()
            .filter(|(_, d)| !d.published)
        {
            count += 1;
            let path = active.snapshot.file(&draft.file).map(|f| f.display_path());
            let title = path.as_deref().unwrap_or("Source").to_string();
            let place = if draft.is_file_level() {
                "File".to_string()
            } else {
                draft.side.span(draft.start_line, draft.line)
            };
            let selected = self.viewport.as_ref().is_some_and(|view| {
                let view = view.borrow();
                view.file == draft.file
                    && draft.snapshot == active.snapshot.id
                    && view.selection.as_ref().is_some_and(|s| {
                        s.start.side == draft.side
                            && s.start.line == draft.start_line
                            && s.end.line == draft.line
                    })
            });
            let mut item = list_row(("preview-draft", i), title, skin)
                .current(selected)
                .tooltip(crate::review_panels::preview(&draft.body, 500))
                .on(ON)
                .path()
                .tail(place)
                .detail(crate::review_panels::preview(&draft.body, 180));
            if path.is_some() && draft.snapshot == active.snapshot.id && !self.busy {
                let id = draft.id.clone();
                item = item.on_click(cx.listener(move |a, _, w, c| {
                    a.reveal_review_draft(&id, c);
                    if a.review_dock(w).is_none() {
                        a.command(crate::commands::Command::Cancel, w, c);
                        a.diff_focus.focus(w, c);
                    }
                }));
            }
            list = list.child(
                self.dialog_list
                    .item(("preview-draft-item", i), item)
                    .navigation(),
            );
        }
        if count > 0 {
            body.push(
                section_label(
                    "preview-drafts",
                    diffz_core::plural::count(count, "local draft", "local drafts"),
                    skin,
                    ON,
                )
                .into_any_element(),
            );
            body.push(list.into_any_element());
        }
    }

    fn reveal_review_draft(&mut self, id: &diffz_core::domain::DraftId, cx: &mut Context<Self>) {
        let Some(active) = self.active.as_ref() else {
            return;
        };
        let Some(draft) = active
            .drafts
            .iter()
            .find(|d| &d.id == id && !d.published && d.snapshot == active.snapshot.id)
        else {
            return;
        };
        let point = diffz_core::domain::SourcePoint {
            snapshot: draft.snapshot.clone(),
            file: draft.file.clone(),
            side: draft.side,
            line: draft.start_line,
            byte_column: 0,
        };
        let last = draft.line;
        self.review_revealed_lines = point.line > 0;
        self.select_file(point.file.clone(), cx);
        if point.line > 0
            && let Some(view) = self.viewport.as_ref()
        {
            let mut view = view.borrow_mut();
            view.reveal(point.clone());
            view.select_linked_lines(point, last);
        }
        cx.notify();
    }

    pub(super) fn preview_panel(
        &self,
        body: &mut Vec<AnyElement>,
        window: &Window,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let docked = self.review_dock(window).is_some();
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
        let target = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref());
        if target.is_some_and(|t| t.compare.is_some()) {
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
            self.review_drafts(body, skin, cx);
            return Some(footer());
        }
        let provider = target.and_then(|t| self.services.provider(&t.provider));
        let entire = target.is_some_and(|t| t.provider == ProviderId::ENTIRE);
        let off = entire && !self.services.writes_enabled_for(&ProviderId::ENTIRE);
        if let Some(reason) = provider
            .as_ref()
            .and_then(|p| p.read_only_reason().map(str::to_owned))
            .or_else(|| off.then(|| {
                "Entire publishing is unavailable. Relaunch with --allow-entire-writes and make sure entire and curl are installed. Local drafts and export remain available.".to_owned()
            }))
        {
            body.push(
                notice("preview-read-only", NoticeTone::Neutral, reason, skin).test_support()
                    .on(ON)
                    .into_any_element(),
            );
            if let Some((rules, target)) = provider.as_ref().zip(target) {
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
            self.review_drafts(body, skin, cx);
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
        if !docked && target.is_some() {
            body.push(
                div()
                    .ty(Ty::Body)
                    .text_color(skin.ink(Ink::Muted, skin.ground(ON)))
                    .child(if entire {
                        "Choose an action and review exactly what will go to Entire."
                    } else {
                        "Write a review summary. Inspect all comments before you publish."
                    })
                    .into_any_element(),
            );
        }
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
            .wrap()
            .on(ON)
            .segments(verdicts.iter().map(|(_, name)| Segment::new(*name)))
            .chosen(chosen);
        if !self.busy {
            let options: Vec<Verdict> = verdicts.iter().map(|(v, _)| *v).collect();
            group = group.on_pick(super::act(cx, move |a, ix: usize, _, c| {
                let Some(&v) = options.get(ix) else { return };
                a.verdict = v;
                a.review_preview = None;
                if let Some(active) = &mut a.active {
                    active.view.review_verdict = Some(v);
                }
                a.schedule_view_save(c);
            }));
        }
        body.push(
            self.dialog_list
                .item("preview-verdict", group)
                .guarded_by_child()
                .into_any_element(),
        );
        // Tab would indent here, and nothing after the box could be reached from the keyboard.
        // A summary has no use for tab characters, so Tab moves on.
        body.push(
            self.dialog_list
                .item(
                    "preview-summary",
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
                        ),
                )
                .guarded_by_child()
                .into_any_element(),
        );
        if self.review_preview.is_none() {
            self.review_drafts(body, skin, cx);
        }
        if target.is_none() {
            return Some(
                div()
                    .flex()
                    .items_center()
                    .gap(design::SPACE_8)
                    .child(
                        super::caption("This review stays on this device.", skin)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(
                        button("local-review-done", "Done", skin)
                            .on(ON)
                            .style(ButtonStyle::Primary)
                            .on_click(cx.listener(|a, _, w, c| {
                                a.command(crate::commands::Command::Cancel, w, c)
                            })),
                    )
                    .into_any_element(),
            );
        }
        let prepared = matches!(self.review_preview, Some(ReviewPreview::Ready(_)));
        let back = self.review_preview.is_some() && self.review_dock_space(window).is_some();
        let mut prepare = button(
            if back { "back-to-drafts" } else { "freeze" },
            if back {
                "Back to drafts"
            } else if docked {
                "Continue…"
            } else {
                "Continue to Review"
            },
            skin,
        )
        .style(if prepared || back {
            ButtonStyle::Neutral
        } else {
            ButtonStyle::Primary
        })
        .on(ON)
        .reason_beside();
        prepare = if self.busy {
            prepare.disabled("Working…")
        } else if back {
            prepare.on_click(cx.listener(|a, _, w, c| {
                a.review_preview = None;
                a.status.clear();
                a.summary_input.read(c).focus_handle(c).focus(w, c);
                c.notify();
            }))
        } else {
            prepare.on_click(cx.listener(|a, _, _, c| a.prepare(c)))
        };
        let action = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(design::SPACE_8)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .ty(Ty::Caption)
                    .text_color(skin.ink(Ink::Muted, skin.ground(ON)))
                    .child(match pending {
                        _ if entire && self.verdict_in_force() == Verdict::Approve => {
                            "Approval leaves all draft findings local.".to_owned()
                        }
                        _ if entire => {
                            "Add a summary, findings, or both. Check which drafts stay local."
                                .to_owned()
                        }
                        _ if docked => "Confirm before sending.".to_owned(),
                        0 => "Nothing local yet; only the summary forms the review".to_owned(),
                        1 => "1 local comment is part of the review".to_owned(),
                        n => format!("{n} local comments join the review"),
                    }),
            )
            .child(prepare)
            .into_any_element();
        if self.review_preview.is_none() {
            return Some(action);
        }
        body.push(action);
        if let Some(ReviewPreview::LocalOnly(drafts)) = &self.review_preview {
            body.push(
                notice(
                    "nothing-to-publish",
                    NoticeTone::Neutral,
                    "Nothing can be published yet. Add a summary or a finding on a file at the reviewed head.",
                    skin,
                )
                .test_support()
                .on(ON)
                .into_any_element(),
            );
            local_drafts(drafts, body, skin);
        }
        if let Some(ReviewPreview::Ready(p)) = &self.review_preview {
            if p.target.provider == ProviderId::ENTIRE {
                entire_preview(p, body, skin);
            } else {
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
                if entire {
                    if p.verdict == Verdict::Approve {
                        "Confirm approval on Entire"
                    } else {
                        "Confirm and publish findings on Entire"
                    }
                    .to_owned()
                } else {
                    format!("Send This Review Unchanged to {host}")
                },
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
                            .ty(Ty::Heading)
                            .mono()
                            .text_color(skin.ink(Ink::Text, skin.ground(ON)))
                            .whitespace_normal()
                            .child(c.source_path.clone()),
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
        let create = button(
            "export-file",
            if self.exporting {
                "Creating…"
            } else {
                "Create Private JSON File"
            },
            skin,
        )
        .style(ButtonStyle::Primary)
        .on(ON)
        .reason_beside();
        let create = if self.exporting {
            create.disabled("Writing the file.")
        } else if self.export_context.is_none() {
            create.disabled("Nothing is selected to export.")
        } else {
            create.on_click(cx.listener(|a, _, w, c| a.export(w, c)))
        };
        let path = field(
            "export-path",
            "New .json file, as an absolute path",
            &self.export_input,
            skin,
        )
        .on(ON);
        Some(
            div()
                .flex()
                .flex_col()
                .gap(design::SPACE_8)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(design::SPACE_8)
                        .child(div().flex_1().min_w_0().child(path))
                        .child(create),
                )
                .when_some(self.export_error.as_ref(), |d, error| {
                    d.child(
                        notice("export-error", NoticeTone::Warning, error.clone(), skin)
                            .test_support()
                            .on(ON),
                    )
                })
                .child(key_hints(
                    "export-keys",
                    &[("Tab", "Move"), ("Esc", "Close")],
                    "Create",
                    skin,
                    ON,
                ))
                .into_any_element(),
        )
    }

    pub(super) fn outbox_panel(
        &self,
        body: &mut Vec<AnyElement>,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let reconcilable = self
            .outbox
            .iter()
            .any(|e| e.state == OutboxState::UnknownOutcome);
        if reconcilable {
            body.push(
                notice(
                    "outbox-note",
                    NoticeTone::Neutral,
                    "Reconcile checks the original provider without resending. Zero or multiple matches leave the result unknown.",
                    skin,
                )
                .test_support()
                .on(ON)
                .into_any_element(),
            );
        }
        for (ix, e) in self.outbox.iter().enumerate() {
            let (status, tone, state) = match e.state {
                OutboxState::Prepared => (Status::Waiting, NoticeTone::Neutral, "Prepared"),
                OutboxState::InFlight => (Status::Working, NoticeTone::Accent, "In flight"),
                OutboxState::Confirmed => (Status::Done, NoticeTone::Ok, "Confirmed"),
                OutboxState::Rejected => (Status::Failed, NoticeTone::Danger, "Rejected"),
                OutboxState::UnknownOutcome => {
                    (Status::Stale, NoticeTone::Warning, "Result unknown")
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
            .path()
            .leading(status_mark(("outbox-status", ix), status, skin, ON))
            .wrapped_detail(format!(
                "{} · commit {}\nOperation {}",
                diffz_core::plural::count(e.prepared.comments.len(), "comment", "comments"),
                target.head,
                e.prepared.id.0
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
            body.push(
                self.dialog_list
                    .item(("outbox-item", ix), line)
                    .into_any_element(),
            );
            if e.state == OutboxState::Rejected
                && target.provider == ProviderId::ENTIRE
                && self
                    .active
                    .as_ref()
                    .is_some_and(|a| a.snapshot.id == e.prepared.snapshot)
                && let Some(provider) = self.services.provider(&target.provider)
            {
                let request = provider.reopen(target);
                let refresh = button(("refresh-change", ix), "Refresh", skin).on(ON);
                let refresh = if self.busy {
                    refresh.disabled("Working…")
                } else {
                    refresh
                        .on_click(cx.listener(move |a, _, _, c| a.open(request.clone(), true, c)))
                };
                body.push(
                    self.dialog_list
                        .item(("refresh-item", ix), refresh)
                        .into_any_element(),
                );
            }
            if let Some(d) = &e.diagnostic {
                body.push(
                    notice(("outbox-diagnostic", ix), tone, d.clone(), skin)
                        .test_support()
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

fn entire_preview(p: &PreparedReview, body: &mut Vec<AnyElement>, skin: Skin) {
    let t = &p.target;
    let findings = p.verdict == Verdict::Comment;
    let title = if findings {
        "Publish findings"
    } else {
        "Approve"
    };
    let item = |id: ElementId, label: String, value: String| {
        row(id, label, skin).subtitle(value).frame().test_support()
    };
    body.push(section_label("entire-review-title", title, skin, ON).into_any_element());
    let mut review = card("prepared-review", title, skin)
        .row(item(
            "prepared-repository".into(),
            "Repository".into(),
            format!(
                "{}/{} · Change #{}",
                t.repository.owner, t.repository.name, t.pr
            ),
        ))
        .row(item(
            "prepared-account".into(),
            "Entire account".into(),
            t.account.clone(),
        ));
    if findings {
        review = review.row(item(
            "prepared-base".into(),
            "Comparison base".into(),
            t.comparison_base.clone(),
        ));
    }
    review = review.row(item(
        "prepared-commit".into(),
        "Reviewed head".into(),
        t.head.clone(),
    ));
    if !p.summary.trim().is_empty() {
        review = review.row(item(
            "prepared-summary".into(),
            "Summary".into(),
            p.summary.clone(),
        ));
    }
    body.push(review.into_any_element());
    if !findings {
        return;
    }
    body.push(
        notice(
            "findings-gate",
            NoticeTone::Warning,
            "Each published comment becomes an Entire finding under your account and counts toward the repository’s Findings gate.",
            skin,
        ).test_support().on(ON).into_any_element()
    );
    if t.entire
        .as_ref()
        .is_some_and(|e| matches!(e.forge.as_str(), "github" | "gh"))
    {
        body.push(
            notice(
                "findings-mirror",
                NoticeTone::Neutral,
                "Findings go to Entire only. They do not appear on the GitHub pull request.",
                skin,
            )
            .test_support()
            .on(ON)
            .into_any_element(),
        );
    }
    if !p.comments.is_empty() {
        body.push(
            card("prepared-comments", "Findings", skin)
                .rows(p.comments.iter().enumerate().map(|(i, c)| {
                    let location = if c.file_level {
                        "file".into()
                    } else {
                        c.side.span(c.start_line, c.line)
                    };
                    item(
                        ("prepared-comment", i).into(),
                        format!("{} · {location} · low", c.path),
                        c.body.clone(),
                    )
                }))
                .into_any_element(),
        );
    }
    local_drafts(&p.local_only, body, skin);
}

fn local_drafts(drafts: &[LocalOnlyDraft], body: &mut Vec<AnyElement>, skin: Skin) {
    if !drafts.is_empty() {
        body.push(
            section_label("local-drafts-title", "Drafts that stay local", skin, ON)
                .into_any_element(),
        );
        body.push(
            card("local-only", "Drafts that stay local", skin)
                .rows(drafts.iter().enumerate().map(|(i, d)| {
                    row(
                        ("skipped-draft", i),
                        format!("{} · {}", d.location, d.reason),
                        skin,
                    )
                    .subtitle(d.body.clone())
                    .frame()
                    .test_support()
                }))
                .into_any_element(),
        );
    }
}
