//! A ("rich") rendered diff for prose: Markdown blocks appear whole, marked added,
//! removed, changed, or unchanged, rather than one source line at a time.
//! Read-only; commenting and selection live in the source view.
use crate::{
    app::Workbench,
    design::{Role as Ty, SPACE_4, SPACE_6, SPACE_8, SPACE_20, TypeStyle, markdown_style_sized},
    reader::file_note,
    theme::{Ground, Ink, Skin, Tone},
    viewport::{BAR, thumb_color, vertical_thumb},
};
use diffz_core::domain::{FileId, SnapshotId};
use diffz_core::rich::{RichBlock, RichItem, RichKind, rich_diff};
use gpui_kit::base::text::TextView;
use gpui_kit::component::StyledExt;
use gpui_kit::{prelude::*, *};
use std::rc::Rc;

/// One file's items, keyed on snapshot, file, and the (word marks, dark) pair; toggling
/// or switching themes rebuilds them, and each item's flag tells HTML from Markdown.
pub struct RichCache {
    pub snapshot: SnapshotId,
    pub file: FileId,
    /// (word marks, dark, split, font size × 10): each input that can alter a row's content or its height.
    pub mode: (bool, bool, bool, u32),
    pub items: Rc<Vec<(RichItem, bool)>>,
    /// Virtualized list state; each frame lays out only the blocks on screen.
    pub list: ListState,
}
impl Workbench {
    /// A lens links to source lines, which only the source view can place. Its overview and
    /// settings pages link to nothing in the open file.
    pub(crate) fn lens_reads_source(&self) -> bool {
        self.lenses.open
            && !matches!(self.lenses.page, "" | "settings")
            && self.inspector_visible
            && self.panel != crate::app::Panel::Preview
            && self.shown_kind() == crate::review_panels::ContextKind::Lenses
    }

    /// Set when the open file is prose and the rich setting is enabled.
    pub(crate) fn rich_active(&self) -> bool {
        !self.scoped()
            && self.settings.rich
            && !self.at_report_target()
            && !self.lens_reads_source()
            && self.viewport.as_ref().is_some_and(|v| {
                let v = v.borrow();
                v.snapshot
                    .file(&v.file)
                    .is_some_and(|f| diffz_core::presentation::default_wrap(&f.display_path()))
            })
    }
    pub(crate) fn prepare_rich_view(&mut self) -> Option<(&RichCache, bool, f32)> {
        let skin = self.skin();
        let v = self.viewport.as_ref()?.borrow();
        let file = v.snapshot.file(&v.file)?;
        let inline = self.settings.rich_inline;
        let (split, font) = (v.split, v.font_size);
        let key = (
            v.snapshot.id.clone(),
            v.file.clone(),
            (inline, self.dark, split, (font * 10.) as u32),
        );
        let fresh = self
            .rich_cache
            .as_ref()
            .is_some_and(|c| (&c.snapshot, &c.file, c.mode) == (&key.0, &key.1, key.2));
        if !fresh {
            let added_color = hex(blend(skin.positive, skin.base, 0.4));
            let items: Vec<(RichItem, bool)> = rich_diff(file)
                .into_iter()
                .map(|item| match item {
                    RichItem::Block(mut b)
                        if inline
                            && b.kind == RichKind::Changed
                            && b.old.is_some()
                            && b.new.is_some() =>
                    {
                        let (old, new) = (b.old.take().unwrap(), b.new.take().unwrap());
                        let html = plain_paragraph(&old) && plain_paragraph(&new);
                        let (o, n) = if html {
                            let (o, n) = diffz_core::rich::mark_words(
                                &old,
                                &new,
                                ["\u{1}", "\u{2}"],
                                ["\u{3}", "\u{4}"],
                            );
                            (to_html(&o, &added_color), to_html(&n, &added_color))
                        } else {
                            // Markdown text inside a block can't sit under inline HTML, so blocks with
                            // Markdown syntax keep only the strikethrough.
                            let (o, n) =
                                diffz_core::rich::mark_words(&old, &new, ["~~", "~~"], ["", ""]);
                            (fit_strikes(&o), n)
                        };
                        b.old = Some(o);
                        b.new = Some(n);
                        (RichItem::Block(b), html)
                    }
                    item => (item, false),
                })
                .collect();
            self.rich_cache = Some(RichCache {
                snapshot: key.0,
                file: key.1,
                mode: key.2,
                list: ListState::new(items.len(), ListAlignment::Top, px(600.)),
                items: Rc::new(items),
            });
        }
        Some((self.rich_cache.as_ref()?, split, font))
    }

    pub(crate) fn rich_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let Some((cache, split, font)) = self.prepare_rich_view() else {
            return div().into_any_element();
        };
        let (items, state) = (cache.items.clone(), cache.list.clone());
        let wheel_state = state.clone();
        let (move_state, up_state) = (state.clone(), state.clone());
        let container = div()
            .id("rich-diff")
            .flex_1()
            .min_h_0()
            .key_context("WorkbenchDiff")
            .track_focus(&self.diff_focus)
            .px(SPACE_20)
            .content_size(font)
            .text_color(skin.text)
            // The list handles its own scrolling first (children bubble ahead of parents); here we
            // track the gesture and choose whether a pull at either end turns to another file.
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                this.wheel(
                    event,
                    crate::scrolling::ScrollTarget::Rich(wheel_state.clone()),
                    window,
                    cx,
                )
            }))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if !this.scrollbar_drag {
                    return;
                }
                if event.pressed_button != Some(MouseButton::Left) {
                    this.scrollbar_drag = false;
                    move_state.scrollbar_drag_ended();
                    return;
                }
                scroll_to_pointer(&move_state, event.position.y);
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if !this.scrollbar_drag {
                        return;
                    }
                    this.scrollbar_drag = false;
                    up_state.scrollbar_drag_ended();
                    cx.notify();
                }),
            );
        let pull = self.gesture.pull();
        if items.is_empty() {
            let note = self.viewport.as_ref().and_then(|v| {
                let v = v.borrow();
                v.snapshot.file(&v.file).and_then(|f| f.empty_note())
            });
            return container
                .flex()
                .items_center()
                .justify_center()
                .px(SPACE_20)
                .child(match note {
                    Some(note) => file_note("rich-note", note, skin),
                    None => file_note(
                        "rich-empty",
                        "This file has nothing to render.".into(),
                        skin,
                    ),
                })
                .into_any_element();
        }
        let bar_state = state.clone();
        let thumb = self
            .viewport
            .as_ref()
            .filter(|v| v.borrow().scrollbars_visible)
            .and_then(|_| thumb_geometry(&bar_state));
        container
            .relative()
            .child(pull_bar(pull, &skin))
            .child(
                list(state, move |ix, _, _| {
                    let row = match &items[ix] {
                        (RichItem::Gap { count, .. }, _) => gap(*count, &skin),
                        (RichItem::Block(b), html) => {
                            if split {
                                split_row(ix, b, &skin, font, *html)
                            } else {
                                stacked_row(ix, b, &skin, font, *html)
                            }
                        }
                    };
                    row.w_full().py(SPACE_6).into_any_element()
                })
                .size_full(),
            )
            .when_some(thumb, |d, (top, height)| {
                d.child(scrollbar(top, height, bar_state, &skin, cx))
            })
            .into_any_element()
    }
}
/// Page the visible prose list, leaving the source view's saved position alone.
pub(crate) fn scroll_page(list: &ListState, forward: bool) {
    let height = list.viewport_bounds().size.height;
    list.scroll_by(height * if forward { 0.85 } else { -0.85 });
}
/// Thumb top and height for the list's own scroll metrics, or none while the content
/// fits. The list measures item heights lazily, so the travel it reports can shift as
/// rows come into view.
fn thumb_geometry(list: &ListState) -> Option<(f32, f32)> {
    let view = f32::from(list.viewport_bounds().size.height);
    let travel = f32::from(list.max_offset_for_scrollbar().y);
    if view <= 0. || travel <= 0. {
        return None;
    }
    let scrolled = f32::from(-list.scroll_px_offset_for_scrollbar().y);
    Some(vertical_thumb(view, view + travel, scrolled))
}
/// The same auto-hiding thumb the source view paints, over the right edge of the list.
/// The track is not occluding, so a wheel over it still scrolls the list beneath.
fn scrollbar(
    top: f32,
    height: f32,
    list: ListState,
    skin: &Skin,
    cx: &mut Context<Workbench>,
) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(BAR))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.scrollbar_drag = true;
                list.scrollbar_drag_started();
                scroll_to_pointer(&list, event.position.y);
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .child(
            div()
                .absolute()
                .top(px(top))
                .left(px(2.))
                .w(px(BAR - 4.))
                .h(px(height))
                .bg(thumb_color(*skin)),
        )
}
/// Scroll the list to the pointer's share of the track, as the source view does.
fn scroll_to_pointer(list: &ListState, y: Pixels) {
    let bounds = list.viewport_bounds();
    let height = f32::from(bounds.size.height).max(1.0);
    let fraction = (f32::from(y - bounds.top()) / height).clamp(0.0, 1.0);
    let travel = f32::from(list.max_offset_for_scrollbar().y);
    list.set_offset_from_scrollbar(point(px(0.), px(-travel * fraction)));
}
/// A thin bar along the edge being pulled, filling as the pull nears the turn.
fn pull_bar((edge, progress): (i8, f32), skin: &Skin) -> AnyElement {
    if edge == 0 || progress <= 0. {
        return div().into_any_element();
    }
    let bar = div()
        .absolute()
        .left_0()
        .right_0()
        .h(px(3.))
        .child(div().h_full().w(relative(progress)).bg(skin.accent));
    if edge > 0 {
        bar.bottom_0()
    } else {
        bar.top_0()
    }
    .into_any_element()
}
/// Word marks, prototype stage: strikes on removed words, highlights on added ones.
/// A block carrying no Markdown syntax, so rendering it as an HTML paragraph is safe.
fn plain_paragraph(text: &str) -> bool {
    !text.contains(['`', '[', '*', '_', '<', '>', '|', '!'])
        // The HTML word-mark path collapses newlines, unlike Markdown hard breaks.
        && !text.contains("  \n")
        && !text.contains("\\\n")
        && !text.contains("  \r\n")
        && !text.contains("\\\r\n")
        && text.lines().all(|l| {
            let t = l.trim_start();
            !(t.starts_with('#')
                || t.starts_with('-')
                || t.starts_with('+')
                || t.starts_with(|c: char| c.is_ascii_digit()) && t.contains(". "))
        })
}
/// Turn a marked paragraph into HTML, swapping sentinels for strikethrough and mark tags.
fn to_html(marked: &str, added_color: &str) -> String {
    let mut out = String::with_capacity(marked.len() + 64);
    out.push_str("<p>");
    for c in marked.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push(' '),
            '\u{1}' => out.push_str("<s>"),
            '\u{2}' => out.push_str("</s>"),
            '\u{3}' => {
                out.push_str("<mark style=\"background-color: ");
                out.push_str(added_color);
                out.push_str("\">");
            }
            '\u{4}' => out.push_str("</mark>"),
            c => out.push(c),
        }
    }
    out.push_str("</p>");
    out
}
/// Make the `~~` marks parseable. A span crossing a line is dropped (Markdown
/// strikethrough stops at list items), and each marker moves outward to the
/// closest whitespace so it never lands in a code span or on an emphasis delimiter.
/// Widening spans that meet are merged. A terminal backslash run stays next to
/// the newline, since a closing marker there would change the Markdown break.
fn fit_strikes(marked: &str) -> String {
    let mut out = String::with_capacity(marked.len());
    // Offset in `out` right before the last `~~` that closed, when one exists.
    let mut last_close: Option<usize> = None;
    let mut last_open: Option<usize> = None;
    let mut rest = marked;
    while let Some(open) = rest.find("~~") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find("~~") else {
            out.push_str(after);
            rest = "";
            break;
        };
        let inner = &after[..close];
        rest = &after[close + 2..];
        if inner.contains('\n') {
            out.push_str(inner);
            continue;
        }
        // Push the opening marker back to whitespace; merge into the previous span
        // if the widening reaches it.
        let mut start = out.len();
        while start > 0 {
            let prev = out[..start].chars().next_back().unwrap_or(' ');
            if prev.is_whitespace() {
                break;
            }
            start -= prev.len_utf8();
        }
        let merged = last_close.is_some_and(|c| start <= c + 2);
        if merged {
            let c = last_close.unwrap_or(0);
            let tail = out[c + 2..].to_owned();
            out.truncate(c);
            out.push_str(&tail);
        } else {
            out.insert_str(start, "~~");
            last_open = Some(start);
        }
        out.push_str(inner);
        // Push the closing marker ahead to whitespace.
        let extra = rest
            .char_indices()
            .find(|(_, c)| c.is_whitespace() || *c == '~')
            .map_or(rest.len(), |(i, _)| i);
        out.push_str(&rest[..extra]);
        rest = &rest[extra..];
        if rest.starts_with('\n') || rest.starts_with("\r\n") {
            let slash_start = out.trim_end_matches('\\').len();
            if slash_start < out.len() {
                let slashes = out[slash_start..].to_owned();
                out.truncate(slash_start);
                if last_open.is_some_and(|start| out.len() == start + 2) {
                    // A backslash-only change has no text left to strike.
                    out.truncate(last_open.unwrap_or(0));
                    last_open = None;
                    last_close = None;
                } else {
                    last_close = Some(out.len());
                    out.push_str("~~");
                }
                out.push_str(&slashes);
                continue;
            }
        }
        last_close = Some(out.len());
        out.push_str("~~");
    }
    out.push_str(rest);
    out
}
fn blend(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    Rgba {
        r: a.r * t + b.r * (1. - t),
        g: a.g * t + b.g * (1. - t),
        b: a.b * t + b.b * (1. - t),
        a: 1.,
    }
    .into()
}
fn hex(c: Hsla) -> String {
    let c = c.to_rgb();
    let ch = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", ch(c.r), ch(c.g), ch(c.b))
}
fn gap(count: u32, skin: &Skin) -> Div {
    let rule = || div().flex_1().h(px(1.)).bg(skin.border);
    div()
        .h_flex()
        .items_center()
        .gap(SPACE_8)
        .py(SPACE_4)
        .ty(Ty::Caption)
        .text_color(skin.ink(Ink::Muted, skin.ground(Ground::Base)))
        .child(rule())
        .child(format!(
            "{count} unchanged line{}",
            if count == 1 { "" } else { "s" }
        ))
        .child(rule())
}
/// Unified layout: a changed block puts removed text over added text.
fn stacked_row(i: usize, b: &RichBlock, skin: &Skin, font: f32, html: bool) -> Div {
    let mut row = div().v_flex().gap(SPACE_4);
    match b.kind {
        RichKind::Same => {
            if let Some(text) = &b.new {
                row = row.child(cell(("rich-same", i), text, None, skin, font, html));
            }
        }
        RichKind::Added => {
            if let Some(text) = &b.new {
                row = row.child(cell(
                    ("rich-new", i),
                    text,
                    Some(Tone::Ok),
                    skin,
                    font,
                    html,
                ));
            }
        }
        RichKind::Removed => {
            if let Some(text) = &b.old {
                row = row.child(cell(
                    ("rich-old", i),
                    text,
                    Some(Tone::Danger),
                    skin,
                    font,
                    html,
                ));
            }
        }
        RichKind::Changed => {
            if let Some(text) = &b.old {
                row = row.child(cell(
                    ("rich-old", i),
                    text,
                    Some(Tone::Danger),
                    skin,
                    font,
                    html,
                ));
            }
            if let Some(text) = &b.new {
                row = row.child(cell(
                    ("rich-new", i),
                    text,
                    Some(Tone::Ok),
                    skin,
                    font,
                    html,
                ));
            }
        }
    }
    row
}
/// Split layout: old left, new right, with empty cells holding the alignment.
fn split_row(i: usize, b: &RichBlock, skin: &Skin, font: f32, html: bool) -> Div {
    let (old_tint, new_tint) = match b.kind {
        RichKind::Same => (None, None),
        RichKind::Added => (None, Some(Tone::Ok)),
        RichKind::Removed => (Some(Tone::Danger), None),
        RichKind::Changed => (Some(Tone::Danger), Some(Tone::Ok)),
    };
    // Each side takes half the row: under flex the text element reports its
    // unwrapped width, so one long line would crush the other side entirely.
    let side = |id: (&'static str, usize), text: Option<&String>, tint: Option<Tone>| {
        let half = div().w_1_2().flex_none().min_w_0();
        match text {
            Some(text) => half.child(cell(id, text, tint, skin, font, html)),
            None => half,
        }
    };
    div()
        .flex()
        .flex_row()
        .items_start()
        .w_full()
        .child(side(("rich-old", i), b.old.as_ref(), old_tint).pr(SPACE_6))
        .child(side(("rich-new", i), b.new.as_ref(), new_tint).pl(SPACE_6))
}
/// One block of prose, in the shared Markdown style at the size the reader chose for code. A
/// changed block takes the tint of its tone over the diff's ground.
fn cell(
    id: (&'static str, usize),
    text: &str,
    tint: Option<Tone>,
    skin: &Skin,
    font: f32,
    html: bool,
) -> Div {
    let style = markdown_style_sized(*skin, Ground::Base, font);
    div()
        .w_full()
        .min_w_0()
        .px(SPACE_8)
        .py(SPACE_4)
        .when_some(tint, |d, tone| d.bg(skin.tint(tone, Ground::Base)))
        .child(if html {
            TextView::html(id, text.to_owned())
                .selectable(false)
                .style(style)
        } else {
            TextView::markdown(id, text.to_owned())
                .selectable(false)
                .style(style)
        })
}
#[cfg(test)]
mod tests {
    use super::{fit_strikes, plain_paragraph, scroll_page};
    use gpui_kit as gpui;
    use gpui_kit::{
        AppContext, Context, IntoElement, ListAlignment, ListState, Render, Styled, TestAppContext,
        VisualTestContext, Window, div, list, point, px, size,
    };

    struct PageTestView(ListState, fn(usize) -> f32);

    impl Render for PageTestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let row_height = self.1;
            list(self.0.clone(), move |ix, _, _| {
                div().h(px(row_height(ix))).w_full().into_any_element()
            })
            .size_full()
        }
    }

    fn draw_list(cx: &mut VisualTestContext, state: &ListState, height: f32) {
        draw_rows(cx, state, height, |_| 20.);
    }

    fn draw_rows(
        cx: &mut VisualTestContext,
        state: &ListState,
        height: f32,
        row_height: fn(usize) -> f32,
    ) {
        cx.draw(
            point(px(0.), px(0.)),
            size(px(100.), px(height)),
            |_, cx| {
                cx.new(|_| PageTestView(state.clone(), row_height))
                    .into_any_element()
            },
        );
    }

    #[gpui::test]
    fn paging_scrolls_the_rich_list_in_both_directions(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let state =
            ListState::new(100, ListAlignment::Top, px(0.)).with_uniform_item_height(px(20.));
        draw_list(cx, &state, 200.);

        scroll_page(&state, true);
        draw_list(cx, &state, 200.);
        assert_eq!(state.logical_scroll_top().item_ix, 8);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(10.));

        scroll_page(&state, true);
        draw_list(cx, &state, 200.);
        assert_eq!(state.logical_scroll_top().item_ix, 17);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));

        scroll_page(&state, false);
        draw_list(cx, &state, 200.);
        assert_eq!(state.logical_scroll_top().item_ix, 8);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(10.));
    }

    #[gpui::test]
    fn rich_paging_uses_current_height_and_clamps_at_the_edges(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let state =
            ListState::new(100, ListAlignment::Top, px(0.)).with_uniform_item_height(px(20.));
        draw_list(cx, &state, 200.);
        scroll_page(&state, false);
        draw_list(cx, &state, 200.);
        assert_eq!(state.logical_scroll_top().item_ix, 0);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));

        draw_list(cx, &state, 400.);
        scroll_page(&state, true);
        draw_list(cx, &state, 400.);
        assert_eq!(state.logical_scroll_top().item_ix, 17);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));

        state.scroll_to_end();
        draw_list(cx, &state, 400.);
        let bottom = state.logical_scroll_top();
        scroll_page(&state, true);
        draw_list(cx, &state, 400.);
        assert_eq!(state.logical_scroll_top().item_ix, bottom.item_ix);
        assert_eq!(
            state.logical_scroll_top().offset_in_item,
            bottom.offset_in_item
        );
    }

    #[gpui::test]
    fn rich_paging_moves_within_a_block_taller_than_the_viewport(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let state = ListState::new(1, ListAlignment::Top, px(0.));
        let draw = |cx: &mut VisualTestContext| {
            draw_rows(cx, &state, 200., |_| 1_000.);
        };
        draw(cx);
        scroll_page(&state, true);
        draw(cx);
        assert_eq!(state.logical_scroll_top().item_ix, 0);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(170.));
        scroll_page(&state, false);
        draw(cx);
        assert_eq!(state.logical_scroll_top().item_ix, 0);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));
    }

    #[gpui::test]
    fn rich_paging_handles_lazy_variable_height_rows(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let state = ListState::new(20, ListAlignment::Top, px(0.));
        let draw = |cx: &mut VisualTestContext| {
            draw_rows(cx, &state, 200., |ix| if ix % 2 == 0 { 60. } else { 100. });
        };
        draw(cx);
        scroll_page(&state, true);
        draw(cx);
        assert_eq!(state.logical_scroll_top().item_ix, 2);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(10.));
        scroll_page(&state, false);
        draw(cx);
        assert_eq!(state.logical_scroll_top().item_ix, 0);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));
    }

    #[gpui::test]
    fn rich_paging_does_not_move_empty_or_short_lists(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        for count in [0, 1, 5] {
            let state = ListState::new(count, ListAlignment::Top, px(0.));
            draw_list(cx, &state, 200.);
            scroll_page(&state, true);
            draw_list(cx, &state, 200.);
            assert_eq!(state.logical_scroll_top().item_ix, 0);
            assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));
            scroll_page(&state, false);
            draw_list(cx, &state, 200.);
            assert_eq!(state.logical_scroll_top().item_ix, 0);
            assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));
        }
    }

    #[test]
    fn rich_paging_before_layout_is_a_noop() {
        let state =
            ListState::new(100, ListAlignment::Top, px(0.)).with_uniform_item_height(px(20.));
        scroll_page(&state, true);
        scroll_page(&state, false);
        assert_eq!(state.logical_scroll_top().item_ix, 0);
        assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));
    }

    #[test]
    fn hard_breaks_keep_the_markdown_word_mark_path() {
        for text in [
            "alpha  \nbeta",
            "alpha   \nbeta",
            "alpha\\\nbeta",
            "alpha  \r\nbeta",
            "alpha\\\r\nbeta",
        ] {
            assert!(!plain_paragraph(text), "{text:?}");
        }
        for text in ["alpha\nbeta", "alpha \nbeta", "alpha    "] {
            assert!(plain_paragraph(text), "{text:?}");
        }
    }

    #[test]
    fn markdown_word_marks_preserve_the_hard_break() {
        for new in ["alpha  \nbeta", "bravo  \nbeta", "bravo\\\nbeta"] {
            assert!(!plain_paragraph(new));
            let (_, marked_new) =
                diffz_core::rich::mark_words("alpha\nbeta", new, ["~~", "~~"], ["", ""]);
            assert_eq!(marked_new, new);
        }
    }

    #[test]
    fn removed_word_marks_keep_break_syntax_and_word_marks() {
        for (old, new, expected_old) in [
            ("alpha\\\nbeta", "alpha\nbeta", "~~alpha~~\\\nbeta"),
            ("alpha\\\\\nbeta", "alpha\nbeta", "~~alpha~~\\\\\nbeta"),
            ("alpha\\\\\\\nbeta", "alpha\nbeta", "~~alpha~~\\\\\\\nbeta"),
            ("alpha\\\nbeta", "bravo\\\nbeta", "~~alpha~~\\\nbeta"),
            ("alpha  \nbeta", "bravo\nbeta", "~~alpha~~  \nbeta"),
            ("alpha\\\r\nbeta", "alpha\r\nbeta", "~~alpha~~\\\r\nbeta"),
            ("\\\nbeta", "\nbeta", "\\\nbeta"),
        ] {
            let (marked_old, marked_new) =
                diffz_core::rich::mark_words(old, new, ["~~", "~~"], ["", ""]);
            assert_eq!(fit_strikes(&marked_old), expected_old, "old={old:?}");
            assert_eq!(marked_new, new, "new={new:?}");
        }

        // Adding a break does not alter the unmarked new source.
        let (old, new) =
            diffz_core::rich::mark_words("alpha\nbeta", "alpha\\\nbeta", ["~~", "~~"], ["", ""]);
        assert_eq!(fit_strikes(&old), "alpha\nbeta");
        assert_eq!(new, "alpha\\\nbeta");
    }

    #[test]
    fn strikes_are_widened_to_whitespace_and_multiline_ones_are_dropped() {
        assert_eq!(fit_strikes("a ~~b~~ c"), "a ~~b~~ c");
        assert_eq!(
            fit_strikes("- ~~one\n- two~~ three ~~x~~"),
            "- one\n- two three ~~x~~"
        );
        assert_eq!(fit_strikes("~~open"), "open");
        assert_eq!(
            fit_strikes("- **`throwOnError~~: true`**: guard with `'json' in err`~~."),
            "- ~~**`throwOnError: true`**: guard with `'json' in err`.~~"
        );
        assert_eq!(fit_strikes("~~foo~~-~~bar~~ end"), "~~foo-bar~~ end");
    }
}
