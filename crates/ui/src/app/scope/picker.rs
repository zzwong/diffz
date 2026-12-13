use super::*;
#[cfg(test)]
mod tests;
use crate::{
    design::{self, Modal, NoticeTone, TypeStyle},
    theme::Ground,
};

#[derive(Default, Clone, PartialEq, Eq)]
enum Page {
    #[default]
    Main,
    From,
    To(Oid),
    Link,
    Confirm(LocalAction),
    Pointer {
        evidence: Arc<LocalDisclosure>,
        index: usize,
        offset: usize,
    },
}

#[derive(Clone, PartialEq, Eq)]
enum Pick {
    CheckGithub(String),
    Page(Page),
    Compare(ReviewScope),
    Save(LocalAction),
    AcceptPointer,
}

struct Row {
    label: String,
    detail: String,
    pick: Option<Pick>,
    oid: Option<Oid>,
    default_endpoint: bool,
}

impl Row {
    fn new(label: impl Into<String>, detail: impl Into<String>, pick: Pick) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
            pick: Some(pick),
            oid: None,
            default_endpoint: false,
        }
    }

    fn disabled(label: &str, reason: impl ToString) -> Self {
        Self {
            label: label.into(),
            detail: reason.to_string(),
            pick: None,
            oid: None,
            default_endpoint: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Press {
    Pointer,
    Enter,
    Space,
}

#[derive(Default)]
pub(super) struct Picker {
    press: Rc<std::cell::Cell<Option<(usize, Press)>>>,
    tip: Option<Rc<design::TipBounds>>,
    evidence: Option<Arc<LocalDisclosure>>,
    pointer: Option<PointerPart>,
    painted: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    page_id: usize,
    pending: Option<Vec<KeyDownEvent>>,
    options: Option<ScopeOptions>,
    page: Page,
    message: Option<String>,
    error: Option<String>,
    rows: Vec<Row>,
    cursor: usize,
    scroll: ScrollHandle,
    size: Option<Size<Pixels>>,
    showing_notice: bool,
}

// Path bytes cannot safely enter a label verbatim: line breaks, bidi controls
// and lossy UTF-8 can make two different paths look like the same approval.
struct PointerPart {
    lines: Vec<String>,
    next: Option<Page>,
}

impl PointerPart {
    fn new(evidence: &Arc<LocalDisclosure>, index: usize, offset: usize) -> Self {
        let change = &evidence.changes[index];
        let path = &change.path;
        let mut end = offset;
        let mut parts = Vec::new();
        // Keep each escape together. Bound work and the visible disclosure,
        // even for paths too long to fit in one viewport.
        for _ in 0..3 {
            let mut line = String::new();
            for &byte in &path[end..] {
                let plain = byte.is_ascii_graphic() && byte != b'\\';
                if line.len() + if plain { 1 } else { 4 } > 48 {
                    break;
                }
                if plain {
                    line.push(char::from(byte));
                } else {
                    line.push_str(&format!("\\x{byte:02x}"));
                }
                end += 1;
            }
            parts.push(line);
            if end == path.len() {
                break;
            }
        }
        let mut lines = vec![format!(
            "Path bytes {}–{} of {} (\\xHH escapes)",
            offset + 1,
            end,
            path.len()
        )];
        lines.extend(parts);
        lines.push(match &change.prior {
            Some(tip) => format!("Previous head: {}", tip.head.as_str()),
            None => format!("Base: {}", evidence.base.as_str()),
        });
        lines.push(format!("Current head:  {}", evidence.head.as_str()));
        lines.push(format!(
            "Old pointer:   {}",
            change
                .before
                .as_ref()
                .map_or("None (addition)", Oid::as_str)
        ));
        lines.push(format!(
            "New pointer:   {}",
            change.after.as_ref().map_or("None (deletion)", Oid::as_str)
        ));
        let next = if end < path.len() {
            Some(Page::Pointer {
                evidence: evidence.clone(),
                index,
                offset: end,
            })
        } else if index + 1 < evidence.changes.len() {
            Some(Page::Pointer {
                evidence: evidence.clone(),
                index: index + 1,
                offset: 0,
            })
        } else {
            None
        };
        Self { lines, next }
    }
}

// Escape controls, Unicode format characters (Cf), line separators and the
// invisible grapheme joiner, not ordinary letters or combining accents.
// Literal backslashes must not impersonate those escapes.
fn endpoint_subject(subject: &str) -> String {
    let mut label = String::with_capacity(subject.len());
    for c in subject.chars() {
        if c == '\\' {
            label.push_str(r"\\");
        } else if c.is_control()
            || matches!(c,
                '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' |
                '\u{70f}' | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{180e}' |
                '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' |
                '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' |
                '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}' |
                '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}'
            )
        {
            label.extend(c.escape_unicode());
        } else {
            label.push(c);
        }
    }
    label.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn everything() -> Row {
    Row::new(
        "Everything",
        "Return to the full review with comments and file marks.",
        Pick::Compare(ReviewScope::Everything),
    )
}

impl Picker {
    pub(super) fn interrupt(&self) {
        self.press.set(None);
    }

    pub(super) fn queue_navigation(&mut self) {
        self.pending = Some(Vec::new());
    }

    pub(super) fn loading(&mut self, message: &str) {
        self.message = Some(message.into());
        self.rows = vec![everything()];
    }

    pub(super) fn offer_github(&mut self, source: String) {
        self.rows = vec![
            everything(),
            Row::new(
                "Check GitHub",
                "Read review history and commits for this pull request.",
                Pick::CheckGithub(source),
            ),
        ];
    }

    pub(super) fn failed(&mut self, reason: Unavailable) {
        self.error = Some(reason.to_string());
    }

    pub(super) fn refused(&mut self, evidence: Arc<LocalDisclosure>, options: ScopeOptions) {
        if evidence.changes.is_empty() {
            self.failed(Unavailable::Unverified);
            self.evidence = None;
        } else {
            self.failed(evidence.reason());
            self.evidence = Some(evidence);
        }
        self.loaded(Ok(options), false);
    }

    pub(super) fn loaded(&mut self, options: ScopeResult<ScopeOptions>, saved: bool) {
        self.message = saved.then(|| "Saved locally. Nothing was sent.".into());
        match options {
            Ok(options) => {
                self.options = Some(options);
                self.page(Page::Main);
            }
            Err(reason) => {
                self.rows = vec![
                    everything(),
                    Row::disabled("Since Last Review", reason),
                    Row::disabled("Commit Range…", reason),
                ];
            }
        }
    }

    fn page(&mut self, page: Page) {
        let Some(opts) = self.options.as_ref() else {
            return;
        };
        // A mouse release must not choose the same index on a replacement page.
        static NEXT_PAGE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        self.page_id = NEXT_PAGE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.cursor = 0;
        self.press = Default::default();
        self.pointer = None;
        self.painted = Default::default();
        self.scroll = Default::default();
        self.size = None;
        let head = short(&opts.head);
        let mut rows = vec![Row::new(
            "Back",
            "Choose another scope.",
            Pick::Page(Page::Main),
        )];
        match &page {
            Page::Main => {
                rows[0] = everything();
                rows.push(match &opts.since {
                    Ok(tip) => Row::new(
                        "Since Last Review",
                        if tip.head == opts.head {
                            if opts.local.is_some() {
                                "No changes since your last review.".into()
                            } else {
                                "No changes since your last review. Verify on GitHub.".into()
                            }
                        } else if opts.local.is_some() {
                            format!("Compare local review {} with {head}.", short(&tip.head))
                        } else {
                            format!(
                                "Read changes on GitHub from your review at {} to {head}.",
                                short(&tip.head)
                            )
                        },
                        Pick::Compare(ReviewScope::Since(tip.clone())),
                    ),
                    Err(reason) => Row::disabled("Since Last Review", reason),
                });
                rows.push(match &opts.commits {
                    Ok(_) => Row::new(
                        "Commit Range…",
                        "Choose From (exclusive) and To (inclusive).",
                        Pick::Page(Page::From),
                    ),
                    Err(reason) => Row::disabled("Commit Range…", reason),
                });
                if let Some(local) = &opts.local {
                    if local.linked.is_none() {
                        rows.push(if local.choices.is_empty() {
                            Row::disabled(
                                "Continue Local Review…",
                                "No completed review at this repository and base.",
                            )
                        } else {
                            Row::new(
                                "Continue Local Review…",
                                "Choose an earlier head to link to this review.",
                                Pick::Page(Page::Link),
                            )
                        });
                    }
                    let label = "Mark Review Done…";
                    rows.push(match (&local.linked, &opts.since) {
                        (Some(_), Err(reason)) => Row::disabled(label, reason),
                        (Some(tip), _) if tip.head == opts.head => {
                            Row::disabled(label, "You already marked this head done.")
                        }
                        (expected, _) => Row::new(
                            label,
                            if expected.is_some() {
                                format!(
                                    "Advance the linked local review to {head}. Nothing is sent."
                                )
                            } else {
                                format!("Start a separate local review at {head}. Nothing is sent.")
                            },
                            Pick::Page(Page::Confirm(LocalAction::Done {
                                expected: expected.clone(),
                            })),
                        ),
                    });
                    if let Some(evidence) = &self.evidence {
                        rows.push(Row::new(
                            "Done Anyway…",
                            "Review each hidden submodule change before saving locally.",
                            Pick::Page(Page::Pointer {
                                evidence: evidence.clone(),
                                index: 0,
                                offset: 0,
                            }),
                        ));
                    }
                }
            }
            Page::From | Page::To(_) => {
                let Ok(commits) = &opts.commits else { return };
                let endpoints = std::iter::once((&opts.base, "Comparison base"))
                    .chain(commits.iter().map(|c| (&c.oid, c.subject.as_str())));
                for (oid, subject) in endpoints {
                    let pick = match &page {
                        Page::To(from) => Pick::Compare(ReviewScope::Range {
                            from: from.clone(),
                            to: oid.clone(),
                        }),
                        _ => Pick::Page(Page::To(oid.clone())),
                    };
                    let default_endpoint = match &page {
                        Page::To(_) => oid == &opts.head,
                        _ => oid == &opts.base,
                    };
                    if default_endpoint {
                        self.cursor = rows.len();
                    }
                    rows.push(Row {
                        label: endpoint_subject(subject),
                        detail: match (
                            oid == &opts.head,
                            matches!(page, Page::To(_)) && opts.local.is_none(),
                        ) {
                            (true, true) => "Installed head · Read changes on GitHub.",
                            (false, true) => "Read changes on GitHub.",
                            (true, false) => "Installed head",
                            _ => "",
                        }
                        .into(),
                        oid: Some(oid.clone()),
                        pick: Some(pick),
                        default_endpoint,
                    });
                }
            }
            Page::Link => {
                let Some(local) = &opts.local else { return };
                rows.extend(local.choices.iter().map(|tip| {
                    Row::new(
                        format!("Continue From {}…", short(&tip.head)),
                        format!(
                            "Local review {} · Ancestry is checked before linking.",
                            tip.sequence
                        ),
                        Pick::Page(Page::Confirm(LocalAction::Continue(tip.clone()))),
                    )
                }));
            }
            Page::Pointer {
                evidence,
                index,
                offset,
            } => {
                let part = PointerPart::new(evidence, *index, *offset);
                let (label, detail) = match part.next {
                    Some(Page::Pointer { offset: 0, .. }) => (
                        "Acknowledge and Continue",
                        "Review the next hidden change. Nothing is saved yet.",
                    ),
                    Some(_) => (
                        "Next Path Part",
                        "Read the rest of this path before acknowledging the change.",
                    ),
                    None if evidence.expected.is_some() => (
                        "Acknowledge and Mark Done",
                        "Advance the linked review locally. Nothing is sent.",
                    ),
                    None => (
                        "Acknowledge and Mark Done",
                        "Start a separate local review. Nothing is sent.",
                    ),
                };
                self.pointer = Some(part);
                rows.push(Row::new(label, detail, Pick::AcceptPointer));
            }
            Page::Confirm(action) => {
                let (label, detail) = match action {
                    LocalAction::Acknowledge(_) => return,
                    LocalAction::Continue(tip) => (
                        "Continue Local Review",
                        format!(
                            "Link {} to {head} locally. Nothing is sent.",
                            short(&tip.head)
                        ),
                    ),
                    LocalAction::Done { expected: None } => (
                        "Mark Review Done",
                        format!("Start a new local review at {head}. Nothing is sent."),
                    ),
                    LocalAction::Done {
                        expected: Some(tip),
                    } => (
                        "Mark Review Done",
                        format!(
                            "Advance {} to {head} locally. Nothing is sent.",
                            short(&tip.head)
                        ),
                    ),
                };
                rows.push(Row::new(label, detail, Pick::Save(action.clone())));
            }
        }
        self.page = page;
        self.rows = rows;
    }

    fn guarded(&self, index: usize) -> bool {
        match self.rows.get(index).and_then(|row| row.pick.as_ref()) {
            Some(Pick::Save(_) | Pick::CheckGithub(_) | Pick::AcceptPointer) => true,
            Some(Pick::Compare(ReviewScope::Since(_) | ReviewScope::Range { .. })) => self
                .options
                .as_ref()
                .is_some_and(|opts| opts.local.is_none()),
            _ => false,
        }
    }

    fn visible(&self, index: usize) -> bool {
        let Some(mut row) = self.scroll.bounds_for_item(index + 1) else {
            return false;
        };
        row.origin += self.scroll.offset();
        (self.pointer.is_none() || index == 0 || self.painted.get() == Some(row))
            && row.size.height > px(0.)
            && self.scroll.bounds().intersect(&row) == row
            && !self
                .tip
                .as_ref()
                .and_then(|tip| tip.get())
                .is_some_and(|tip| tip.intersects(&row))
    }

    fn can_press(&self, index: usize, window: &Window) -> bool {
        window.is_window_active()
            && window.is_visible()
            && self.size == Some(window.viewport_size())
            && self.visible(index)
    }

    fn reveal(&self) {
        self.scroll.scroll_to_item(self.cursor + 1);
    }
}

impl Workbench {
    // Only the last pointer page writes history. Earlier pages can still advance.
    pub(in crate::app) fn scope_save_blocker(&self) -> Option<(NoticeTone, &'static str)> {
        let picker = &self.scope.picker;
        if !matches!(picker.page, Page::Confirm(_))
            && picker
                .pointer
                .as_ref()
                .is_none_or(|part| part.next.is_some())
        {
            return None;
        }
        let reason = self.scope_blocker()?;
        Some(match self.save_state() {
            shutdown::SaveState::Pending => (
                NoticeTone::Neutral,
                "Wait for saving to finish, then try again.",
            ),
            shutdown::SaveState::Failed => (
                NoticeTone::Danger,
                "Save failed. Press Esc, then choose Retry Saving.",
            ),
            shutdown::SaveState::Ready => (NoticeTone::Warning, reason),
        })
    }

    pub(crate) fn scope_panel(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let ground = Ground::Raised;
        let blocker = self.scope_save_blocker();
        let picker = &mut self.scope.picker;
        picker.tip = Some(design::watch_tip(window, cx));
        if blocker.is_some()
            || picker.press.get().is_some_and(|(i, _)| !picker.visible(i))
            || !window.is_window_active()
            || !window.is_visible()
            || !self.panel_focus.is_focused(window)
        {
            picker.press.set(None);
        }
        // The notice takes more room than the key hints. Keep a visible group in
        // view on that transition without undoing a deliberate wheel scroll.
        let notice_appeared = blocker.is_some() && !picker.showing_notice;
        picker.showing_notice = blocker.is_some();
        if picker.size.replace(window.viewport_size()) != Some(window.viewport_size())
            || (notice_appeared && picker.visible(picker.cursor))
        {
            picker.press.set(None);
            picker.reveal();
        }
        let title = match &picker.page {
            Page::Main => "Review scope".to_owned(),
            Page::From => "From · exclude this tree".to_owned(),
            Page::To(from) => format!("To · include this tree after {}", short(from)),
            Page::Link => "Continue local review".to_owned(),
            Page::Confirm(_) => "Save local review".to_owned(),
            Page::Pointer {
                index, evidence, ..
            } => format!(
                "Hidden submodule change {} of {}",
                index + 1,
                evidence.changes.len()
            ),
        };
        let mut info = div().flex().flex_col().flex_shrink_0().gap(design::SPACE_4);
        if let Some(opts) = &picker.options
            && let Some(active) = &self.active
        {
            let place = source(&active.snapshot);
            info = info
                .child(design::note("scope-source", place, skin, ground))
                .child(design::note(
                    "scope-pins",
                    format!(
                        "Base {} · Head {} · Comparisons are read-only.",
                        short(&opts.base),
                        short(&opts.head)
                    ),
                    skin,
                    ground,
                ));
        }
        if let Some(message) = &picker.message {
            info = info.child(design::note("scope-status", message.clone(), skin, ground));
        }
        if let Some(error) = &picker.error {
            info = info.child(
                design::notice("scope-error", NoticeTone::Warning, error.clone(), skin).on(ground),
            );
        }
        let generation = self.scope.generation;
        let page_id = picker.page_id;
        let view = cx.entity().downgrade();
        let mode = if picker.pointer.is_some() {
            Modal::Sheet
        } else {
            Modal::Picker
        };
        let mut frame = design::modal("scope-picker", title, mode, skin)
            .focus(&self.panel_focus)
            .esc_handled_elsewhere()
            .track_scroll(&picker.scroll)
            .on_dismiss(move |w, c| {
                let _ = view.update(c, |a, c| {
                    if a.panel == Panel::Scope && a.scope.generation == generation {
                        a.command(commands::Command::Cancel, w, c);
                    }
                });
            })
            .child(info);
        let applied = self
            .scope
            .display
            .as_ref()
            .map_or(&ReviewScope::Everything, |d| &d.choice);
        let page: SharedString =
            format!("scope-choice-{}-{}", self.scope.generation, picker.page_id).into();
        for (i, choice) in picker.rows.iter().enumerate() {
            let guarded = picker.guarded(i);
            let current = match (&picker.page, applied) {
                (Page::From, ReviewScope::Range { from, .. }) => choice.oid.as_ref() == Some(from),
                (Page::To(_), ReviewScope::Range { to, .. }) => choice.oid.as_ref() == Some(to),
                (Page::Main, _) => match &choice.pick {
                    Some(Pick::Compare(scope)) => scope == applied,
                    Some(Pick::Page(Page::From)) => matches!(applied, ReviewScope::Range { .. }),
                    _ => false,
                },
                _ => choice.default_endpoint,
            };
            let mut row = design::list_row((page.clone(), i), choice.label.clone(), skin)
                .on(ground)
                .pickable()
                .arrow_driven()
                .current(current)
                .checked(current)
                .cursor(i == picker.cursor && self.panel_focus.is_focused(window));
            if let Some(oid) = &choice.oid {
                row = row
                    .code(short(oid).to_string())
                    .tooltip(oid.as_str().to_string());
            }
            if !choice.detail.is_empty() {
                row = row.detail(choice.detail.clone());
            }
            row = match &choice.pick {
                Some(Pick::Page(Page::Link | Page::Confirm(_) | Page::Pointer { .. }))
                | Some(Pick::AcceptPointer)
                    if self.scope.display.is_some() =>
                {
                    row.disabled("Return to Everything first.")
                }
                None => row.disabled(choice.detail.clone()),
                Some(pick) => {
                    let pick = pick.clone();
                    row.on_click(cx.listener(move |a, event: &ClickEvent, w, c| {
                        let p = &a.scope.picker;
                        if generation != a.scope.generation
                            || page_id != p.page_id
                            || a.enabled_scope(i) != Some(&pick)
                        {
                            return;
                        }
                        if guarded
                            && (p.press.take() != Some((i, Press::Pointer))
                                || !p.can_press(i, w)
                                || !a.panel_focus.is_focused(w)
                                || event.modifiers().modified()
                                || event.click_count() > 1)
                        {
                            return;
                        }
                        a.choose_scope(i, w, c);
                    }))
                }
            };
            frame = if guarded {
                // A local write or hosted read needs an uninterrupted disclosure.
                let press = picker.press.clone();
                let disclosure = match &choice.pick {
                    Some(Pick::CheckGithub(place)) => Some(design::note(
                        "scope-repository",
                        place.clone(),
                        skin,
                        ground,
                    )),
                    _ => None,
                };
                let pointer = picker.pointer.as_ref().map(|part| {
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .pb(design::SPACE_8)
                        .children(part.lines.iter().enumerate().map(|(n, line)| {
                            design::note(("scope-pointer", n), line.clone(), skin, ground).mono()
                        }))
                });
                let painted = picker.painted.clone();
                let active_press = press.clone();
                let proof = pointer.is_some().then(|| {
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, w, _| {
                            let visible = (w.content_mask().bounds.intersect(&bounds) == bounds)
                                .then_some(bounds);
                            if painted.replace(visible) != visible || visible.is_none() {
                                active_press.set(None);
                            }
                        },
                    )
                    .absolute()
                    .inset_0()
                });
                frame.child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |a, event: &MouseDownEvent, w, c| {
                                let p = &a.scope.picker;
                                if a.panel != Panel::Scope
                                    || generation != a.scope.generation
                                    || page_id != p.page_id
                                    // The first click can put a new action under the pointer.
                                    || event.click_count > 1
                                    || event.modifiers.modified()
                                {
                                    return;
                                }
                                a.panel_focus.focus(w, c);
                                if p.can_press(i, w) && a.scope_save_blocker().is_none() {
                                    p.press.set(Some((i, Press::Pointer)));
                                } else {
                                    p.press.set(None);
                                    p.scroll.scroll_to_item(i + 1);
                                    c.notify();
                                }
                            }),
                        )
                        .on_children_prepainted(move |bounds, w, _| {
                            if press.get().is_some_and(|(index, _)| index == i)
                                && !bounds
                                    .iter()
                                    .all(|b| w.content_mask().bounds.intersect(b) == *b)
                            {
                                press.set(None);
                            }
                        })
                        .children(disclosure)
                        .children(pointer)
                        .child(row)
                        .children(proof),
                )
            } else {
                frame.child(row)
            };
        }
        // Catch the wheel before the scroll view consumes it. A round trip
        // between frames must not restore a cancelled press.
        let press = picker.press.clone();
        let wheel = canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                w.on_mouse_event(move |_: &ScrollEvent, phase, _, _| {
                    if phase.capture() {
                        press.set(None);
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        // Keep the reason in view even when the disclosure scrolls.
        let frame = match blocker {
            Some((tone, reason)) => {
                frame.footer(design::notice("scope-blocker", tone, reason, skin).on(ground))
            }
            None => frame.footer(design::key_hints(
                "scope-hints",
                &[("↑ ↓", "Move"), ("Esc", "Close")],
                "Choose",
                skin,
                ground,
            )),
        };
        div()
            .absolute()
            .inset_0()
            .child(wheel)
            .child(frame)
            .into_any_element()
    }

    fn enabled_scope(&self, i: usize) -> Option<&Pick> {
        let pick = self.scope.picker.rows.get(i)?.pick.as_ref()?;
        if self.scoped()
            && matches!(
                pick,
                Pick::Save(_)
                    | Pick::AcceptPointer
                    | Pick::Page(Page::Link | Page::Confirm(_) | Page::Pointer { .. })
            )
        {
            return None;
        }
        Some(pick)
    }

    fn choose_scope(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel != Panel::Scope {
            return;
        }
        let Some(pick) = self.enabled_scope(index).cloned() else {
            return;
        };
        self.panel_focus.focus(window, cx);
        let picker = &mut self.scope.picker;
        picker.cursor = index;
        picker.reveal();
        if picker.guarded(index) && !picker.visible(index) {
            cx.notify();
            return;
        }
        match pick {
            Pick::CheckGithub(_) => self.scope_request(Request::Options, window, cx),
            Pick::Compare(ReviewScope::Everything) => self.everything(window, cx),
            Pick::Compare(choice) => {
                if let Some(head) = picker.options.as_ref().map(|o| o.head.clone()) {
                    self.scope_request(Request::Compare(choice, head), window, cx);
                }
            }
            Pick::Page(page) => {
                picker.error = None;
                picker.message = None;
                picker.page(page);
            }
            Pick::AcceptPointer => {
                let (Page::Pointer { evidence, .. }, Some(part)) = (&picker.page, &picker.pointer)
                else {
                    picker.page(Page::Main);
                    picker.failed(Unavailable::Unverified);
                    cx.notify();
                    return;
                };
                if let Some(next) = part.next.clone() {
                    picker.page(next);
                } else {
                    // A pending save can refuse the request before it dismisses this page.
                    let action = LocalAction::Acknowledge(evidence.clone());
                    self.scope_request(Request::Local(action), window, cx);
                }
            }
            Pick::Save(action) => self.scope_request(Request::Local(action), window, cx),
        }
        cx.notify();
    }

    pub(crate) fn release_scope_key(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = &self.scope.picker;
        if matches!(
            (event.keystroke.key.as_str(), p.press.take()),
            ("enter", Some((i, Press::Enter))) | ("space", Some((i, Press::Space))) if i == p.cursor
        ) && !event.keystroke.modifiers.modified()
            && self.panel_focus.is_focused(window)
            && p.can_press(p.cursor, window)
            && p.guarded(p.cursor)
        {
            self.choose_scope(p.cursor, window, cx);
            cx.stop_propagation();
        }
    }

    // A slow graph read must not turn Down, Enter into Everything. Only
    // replay navigation in this picker, never a write or a hosted read.
    pub(super) fn resume_scope_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(keys) = self.scope.picker.pending.take() else {
            return;
        };
        if self.scope.picker.options.is_none() || !self.panel_focus.is_focused(window) {
            return;
        }
        let generation = self.scope.generation;
        for key in keys {
            if self.scope.generation != generation {
                break;
            }
            if matches!(key.keystroke.key.as_str(), "enter" | "space")
                && self.scope.picker.guarded(self.scope.picker.cursor)
            {
                self.scope.picker.reveal();
                continue;
            }
            self.scope_keys(&key, window, cx);
        }
    }

    pub(crate) fn scope_keys(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        // A repeat must not leave a hosted read or a local save armed for key-up.
        self.scope.picker.interrupt();
        if event.keystroke.modifiers.modified() || event.prefer_character_input {
            return;
        }
        if let Some(keys) = &mut self.scope.picker.pending
            && (matches!(key, "up" | "down" | "home" | "end")
                || (!keys.is_empty() && matches!(key, "enter" | "space")))
        {
            if !event.is_held || !matches!(key, "enter" | "space") {
                keys.push(event.clone());
            }
            cx.stop_propagation();
            return;
        }
        let at = self.scope.picker.cursor;
        let len = self.scope.picker.rows.len();
        match key {
            "enter" | "space" if self.panel_focus.is_focused(window) => {
                if !event.is_held {
                    if self.scope.picker.guarded(at) {
                        let picker = &self.scope.picker;
                        if picker.can_press(at, window) && self.scope_save_blocker().is_none() {
                            let press = if key == "enter" {
                                Press::Enter
                            } else {
                                Press::Space
                            };
                            picker.press.set(Some((at, press)));
                        } else {
                            picker.reveal();
                            cx.notify();
                        }
                    } else {
                        self.choose_scope(at, window, cx);
                    }
                }
            }
            "up" | "down" | "home" | "end" => {
                let enabled = |i: &usize| self.enabled_scope(*i).is_some();
                let next = match key {
                    "up" => (0..at).rev().find(enabled),
                    "down" => (at + 1..len).find(enabled),
                    "home" => (0..len).find(enabled),
                    _ => (0..len).rev().find(enabled),
                };
                self.panel_focus.focus(window, cx);
                self.scope.picker.cursor = next.unwrap_or(at);
                self.scope.picker.reveal();
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}
