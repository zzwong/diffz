use super::{SlashMenu, markdown::slash_query};
use crate::design::AnchorSlot;
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::*;
use std::ops::Range;

pub(crate) struct TableButtons {
    pub fewer: [FocusHandle; 2],
    pub more: [FocusHandle; 2],
    pub insert: FocusHandle,
}

#[derive(PartialEq)]
struct BodyTarget {
    focus: Option<FocusHandle>,
    viewport: Size<Pixels>,
    width: Pixels,
    index: usize,
    cursor: usize,
    warning: bool,
}

pub(crate) struct ComposerState {
    pub table_buttons: TableButtons,
    pub toolbar_focus: FocusHandle,
    pub retry_focus: FocusHandle,
    pub body_scroll: ScrollHandle,
    body_target: Option<BodyTarget>,
    pub(super) inserted_caret: Option<usize>,
    pub draft_input: Entity<TextareaState>,
    pub table_columns_input: Entity<InputState>,
    pub table_rows_input: Entity<InputState>,
    pub table_columns: usize,
    pub table_rows: usize,
    pub table_hover_dimensions: Option<(usize, usize)>,
    /// The toolbar button the menu follows when the form moves or wraps.
    pub slash_anchor: AnchorSlot,
    pub menu_focus: FocusHandle,
    pub menu_back: FocusHandle,
    pub menu_scroll: ScrollHandle,
    menu_target: Option<(FocusHandle, Size<Pixels>)>,
    /// Back, then one Remove button per saved reply, in tab order.
    pub reply_controls: Vec<FocusHandle>,
    /// The roots chosen in the gutter, not threads from the opposite split lane.
    pub reading_threads: Vec<u64>,
    pub from_gutter: bool,
    pub comment_preview: bool,
    pub comment_slash: Option<SlashMenu>,
    pub comment_slash_range: Option<Range<usize>>,
    pub comment_slash_query: String,
    pub comment_slash_index: usize,
}

impl ComposerState {
    pub fn new(
        draft_input: Entity<TextareaState>,
        table_columns_input: Entity<InputState>,
        table_rows_input: Entity<InputState>,
        cx: &App,
    ) -> Self {
        Self {
            toolbar_focus: cx.focus_handle(),
            retry_focus: cx.focus_handle(),
            body_scroll: ScrollHandle::new(),
            body_target: None,
            inserted_caret: None,
            table_buttons: TableButtons {
                fewer: std::array::from_fn(|_| cx.focus_handle()),
                more: std::array::from_fn(|_| cx.focus_handle()),
                insert: cx.focus_handle(),
            },
            draft_input,
            table_columns_input,
            table_rows_input,
            table_columns: 3,
            table_rows: 2,
            table_hover_dimensions: None,
            slash_anchor: AnchorSlot::new(),
            menu_focus: cx.focus_handle(),
            menu_back: cx.focus_handle(),
            menu_scroll: ScrollHandle::new(),
            menu_target: None,
            reply_controls: Vec::new(),
            reading_threads: vec![],
            from_gutter: false,
            comment_preview: false,
            comment_slash: None,
            comment_slash_range: None,
            comment_slash_query: String::new(),
            comment_slash_index: 0,
        }
    }

    pub fn reveal_body(
        &mut self,
        toolbar: usize,
        width: Pixels,
        warning: bool,
        window: &Window,
        cx: &mut App,
    ) {
        if let Some(caret) = self.inserted_caret.take() {
            // Kit clamps selection scrolling to the last layout. Ask again once
            // the inserted lines and the field without the picker have been measured.
            let input = self.draft_input.clone();
            window.defer(cx, move |window, cx| {
                input.update(cx, |input, cx| {
                    if input.focus_handle(cx).is_focused(window)
                        && input.selected_range() == (caret..caret)
                    {
                        input.set_selected_range(caret..caret, cx);
                    }
                });
            });
        }
        let input = self.draft_input.read(cx);
        // The toolbar, field and optional warning are consecutive body children.
        let index = if self.toolbar_focus.contains_focused(window, cx) {
            toolbar
        } else if warning && self.retry_focus.is_focused(window) {
            toolbar + 2
        } else if input.focus_handle(cx).is_focused(window) && self.comment_slash.is_none() {
            toolbar + 1
        } else {
            self.body_target = None;
            return;
        };
        let target = BodyTarget {
            // All toolbar stops share one scroll item, but Tab can move between them.
            focus: window.focused(cx),
            viewport: window.viewport_size(),
            width,
            index,
            cursor: input.cursor(),
            warning,
        };
        // A redraw alone must not undo a wheel scroll to the notes or warning.
        if self.body_target.as_ref() != Some(&target) {
            if index == toolbar {
                // Leave room below the last row for the ring, which paints outside the button.
                self.body_scroll.scroll_to_top_of_item(index);
            } else if index == toolbar + 1 && !warning {
                // Include the bottom padding so the focus ring clears the footer.
                self.body_scroll.scroll_to_bottom();
            } else {
                self.body_scroll.scroll_to_item(index);
            }
            self.body_target = Some(target);
        }
    }

    pub fn reply_cursor(&self, window: &Window, can_save: bool) -> Option<usize> {
        // Back shares index zero with Save. An empty library may have no action at all.
        let index = self.comment_slash_index;
        (!self.menu_back.is_focused(window) && (index != 0 || can_save)).then_some(index)
    }

    pub fn sync_menu_focus(&mut self, window: &Window, cx: &App) {
        // Read focus before layout. The cursor can stay on the same reply while
        // the wheel moves it out of sight and Tab moves focus into its button.
        let arrows = self.comment_slash == Some(SlashMenu::Replies)
            && self
                .draft_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
        let target = window
            .focused(cx)
            .filter(|_| arrows || self.menu_focus.contains_focused(window, cx))
            .map(|focus| (focus, window.viewport_size()));
        if self.menu_target == target {
            return;
        }
        self.menu_target = target;
        let Some((focus, _)) = &self.menu_target else {
            return;
        };
        let row = match self.comment_slash {
            // The textarea keeps focus while the arrows move past the Back header.
            Some(SlashMenu::Replies) if arrows => self.comment_slash_index + 1,
            Some(SlashMenu::Replies) => {
                let Some(index) = self.reply_controls.iter().position(|h| h == focus) else {
                    return;
                };
                self.comment_slash_index = index;
                // Back precedes Save and the first reply.
                if index == 0 { 0 } else { index + 1 }
            }
            Some(SlashMenu::Language) => 0,
            Some(SlashMenu::Table) if focus == &self.menu_back => 0,
            Some(SlashMenu::Table) if focus == &self.table_buttons.insert => 2,
            Some(SlashMenu::Table) => 1,
            _ => return,
        };
        self.menu_scroll.scroll_to_item(row);
    }

    pub fn reset(&mut self) {
        self.body_scroll = ScrollHandle::new();
        self.body_target = None;
        self.inserted_caret = None;
        self.menu_scroll = ScrollHandle::new();
        self.menu_target = None;
        self.reply_controls.clear();
        self.reading_threads.clear();
        self.from_gutter = false;
        self.comment_preview = false;
        self.comment_slash = None;
        self.comment_slash_range = None;
        self.comment_slash_query.clear();
        self.comment_slash_index = 0;
        self.table_hover_dimensions = None;
    }

    pub(super) fn sync_slash(&mut self, text: &str, cursor: usize, selection_empty: bool) -> bool {
        let previous = (
            self.comment_slash,
            self.comment_slash_range.clone(),
            self.comment_slash_query.clone(),
            self.comment_slash_index,
        );
        if let Some((range, query)) = selection_empty.then(|| slash_query(text, cursor)).flatten() {
            if self.comment_slash_range.as_ref() != Some(&range)
                || self.comment_slash_query != query
            {
                self.comment_slash_index = 0;
                self.comment_slash = Some(SlashMenu::Commands);
            }
            self.comment_slash_range = Some(range);
            self.comment_slash_query = query;
        } else if self.comment_slash_range.is_some() {
            self.comment_slash = None;
            self.comment_slash_range = None;
            self.comment_slash_query.clear();
        }
        previous
            != (
                self.comment_slash,
                self.comment_slash_range.clone(),
                self.comment_slash_query.clone(),
                self.comment_slash_index,
            )
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use core::prelude::v1::test;
    use gpui_kit::component::input::Textarea;

    struct Harness(ComposerState);

    impl Render for Harness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Textarea::new(&self.0.draft_input)
        }
    }

    #[gpui_kit::gpui::test]
    fn slash_menu_tracks_textarea_selection_and_resets_on_new_draft(cx: &mut TestAppContext) {
        cx.skip_drawing();
        let window = cx.add_window(|window, cx| {
            let draft = cx.new(|cx| TextareaState::new(window, cx));
            let columns = cx.new(|cx| InputState::new(window, cx));
            let rows = cx.new(|cx| InputState::new(window, cx));
            Harness(ComposerState::new(draft, columns, rows, cx))
        });
        window
            .update(cx, |harness, window, cx| {
                let focus = harness.0.draft_input.read(cx).focus_handle(cx);
                focus.focus(window, cx);
                assert!(focus.is_focused(window));
                harness.0.draft_input.update(cx, |input, cx| {
                    input.set_value("/tab", window, cx);
                    input.set_selected_range(4..4, cx);
                });
                let (text, cursor, empty) = {
                    let input = harness.0.draft_input.read(cx);
                    (
                        input.value().to_string(),
                        input.cursor(),
                        input.selected_range().is_empty(),
                    )
                };
                assert!(harness.0.sync_slash(&text, cursor, empty));
                assert_eq!(harness.0.comment_slash, Some(SlashMenu::Commands));
                assert_eq!(harness.0.comment_slash_query, "tab");
                harness
                    .0
                    .draft_input
                    .update(cx, |input, cx| input.set_selected_range(0..4, cx));
                assert!(harness.0.sync_slash("/tab", 4, false));
                assert_eq!(harness.0.comment_slash, None);
                harness.0.comment_slash = Some(SlashMenu::Table);
                harness.0.comment_preview = true;
                harness.0.reset();
                assert_eq!(harness.0.comment_slash, None);
                assert!(!harness.0.comment_preview);
                assert_eq!(harness.0.draft_input.read(cx).value().as_ref(), "/tab");
            })
            .unwrap();
    }
}
