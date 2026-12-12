use super::*;
use crate::design::{
    ButtonStyle, FIELD_HEIGHT, ICON_SIZE, Overlay, Role as Ty, SPACE_2, SPACE_4, SPACE_8, SPACE_12,
    TypeStyle as _, anchored_overlay, button, chip, empty, field, icon_button, key_hints,
    key_hints_without_enter, list_row, menu, menu_row, size_grid,
};
use crate::theme::{Ground, Ink};
use gpui_kit::{base::FocusTrapElement, component::IconName};

fn reply_accessory_style(cursor: bool) -> ButtonStyle {
    // Primary shares the cursor's accent fill and on-accent icon ink.
    if cursor {
        ButtonStyle::Primary
    } else {
        ButtonStyle::Quiet
    }
}

/// The count a table dimension takes after a step of `delta`, kept inside what a table
/// allows.
pub(super) fn stepped_dimension(current: usize, delta: isize) -> usize {
    (current as isize + delta).clamp(1, MAX_TABLE_DIMENSION as isize) as usize
}

impl Workbench {
    fn step_table_dimension(
        &mut self,
        columns: bool,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (current_columns, current_rows) =
            (self.composer.table_columns, self.composer.table_rows);
        let (columns, rows) = if columns {
            (stepped_dimension(current_columns, delta), current_rows)
        } else {
            (current_columns, stepped_dimension(current_rows, delta))
        };
        self.set_table_dimensions(columns, rows, window, cx);
    }

    /// A count with a step button on each side. The field also steps with Up and Down.
    fn table_dimension_control(&self, columns: bool, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Raised;
        let axis = if columns { "columns" } else { "rows" };
        let input = if columns {
            &self.composer.table_columns_input
        } else {
            &self.composer.table_rows_input
        };
        let side = usize::from(!columns);
        let step = |id: &'static str, icon: IconName, delta: isize, cx: &mut Context<Self>| {
            let name = if delta < 0 { "Fewer" } else { "More" };
            icon_button((id, side), icon, format!("{name} {axis}"), skin)
                .style(ButtonStyle::Quiet)
                .focus_handle(if delta < 0 {
                    &self.composer.table_buttons.fewer[side]
                } else {
                    &self.composer.table_buttons.more[side]
                })
                .on(on)
                .on_click(
                    cx.listener(move |a, _, w, c| a.step_table_dimension(columns, delta, w, c)),
                )
        };
        div()
            .debug_selector(|| axis.into())
            .flex()
            .flex_col()
            .gap(SPACE_2)
            .child(
                div()
                    .ty(Ty::Caption)
                    .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                    .child(if columns { "Columns" } else { "Rows" }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_4)
                    .child(step("table-fewer", IconName::Minus, -1, cx))
                    .child(
                        div().w(FIELD_HEIGHT * 2.).child(
                            field(
                                ("table-field", side),
                                if columns { "Columns" } else { "Rows" },
                                input,
                                skin,
                            )
                            .number()
                            .on(on),
                        ),
                    )
                    .child(step("table-more", IconName::Plus, 1, cx)),
            )
            .into_any_element()
    }

    /// The first line of a second step: the way back and the step's name.
    fn slash_step_header(&self, name: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Raised;
        let back = button("comment-menu-back", "Back", skin).focus_handle(&self.composer.menu_back);
        div()
            .flex()
            .items_center()
            .gap(SPACE_8)
            .px(SPACE_4)
            .pb(SPACE_4)
            .child(
                back.style(ButtonStyle::Quiet)
                    .icon(AppIcon::ArrowLeft)
                    .on(on)
                    .on_click(cx.listener(|a, _, w, c| {
                        a.composer.draft_input.read(c).focus_handle(c).focus(w, c);
                        a.composer.menu_scroll.scroll_to_item(0);
                        a.composer.comment_slash = Some(SlashMenu::Commands);
                        a.composer.comment_slash_index = 0;
                        c.notify();
                    })),
            )
            .child(chip("comment-menu-step", name, None, skin, on))
            .into_any_element()
    }

    /// The menu follows the slash button above or below the toolbar. The textarea
    /// drives the cursor until Tab or a click moves focus into the picker.
    pub(crate) fn comment_slash_menu(
        &self,
        menu_step: SlashMenu,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Overlay {
        let skin = self.skin();
        let on = Ground::Raised;
        let index = self.composer.comment_slash_index;
        let name = match menu_step {
            SlashMenu::Commands => "Insert",
            SlashMenu::Table => "Table",
            SlashMenu::Language => "Code language",
            SlashMenu::Replies => "Saved replies",
        };
        let this = cx.entity().downgrade();
        // A click outside lands here in the capture phase, so the click must go on to
        // whatever was under the pointer; only the Esc path stops propagation.
        let dismiss = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |a, cx| {
                a.composer
                    .draft_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
                a.composer.comment_slash = None;
                cx.notify();
            });
        };
        let overlay = if menu_step == SlashMenu::Table {
            anchored_overlay(
                "comment-slash-menu",
                name,
                &self.composer.slash_anchor,
                skin,
            )
        } else {
            menu(
                "comment-slash-menu",
                name,
                &self.composer.slash_anchor,
                skin,
            )
        }
        .esc_handled_elsewhere()
        .on_dismiss(dismiss);
        let mut rows = div()
            .id("comment-menu-rows")
            .debug_selector(|| "comment-menu-rows".into())
            .min_h_0()
            .flex()
            .flex_col()
            .gap(SPACE_2)
            .track_scroll(&self.composer.menu_scroll)
            .overflow_y_scroll();
        let mut enter = Some("Insert");
        let mut hints: &[(&str, &str)] = &[("↑↓", "Move"), ("Esc", "Close")];
        if menu_step != SlashMenu::Commands {
            rows = rows.child(self.slash_step_header(name, cx));
        }
        match menu_step {
            SlashMenu::Commands => {
                let commands = self.matching_comment_commands();
                enter = (!commands.is_empty()).then_some("Choose");
                if commands.is_empty() {
                    rows = rows.child(empty(
                        "comment-no-commands",
                        "No matching commands",
                        skin,
                        on,
                    ));
                }
                for (ix, cmd) in commands.into_iter().enumerate() {
                    let mut row = list_row(("comment-command", ix), cmd.title(), skin)
                        .arrow_driven()
                        .pickable()
                        .detail(cmd.detail())
                        .leading(Icon::default().path(cmd.icon()).size(ICON_SIZE))
                        .cursor(ix == index)
                        .on_click(cx.listener(move |a, _, w, c| a.choose_slash_command(cmd, w, c)));
                    if cmd != SlashCommand::QuoteSource {
                        row = row.opens();
                    }
                    rows = rows.child(menu_row(row));
                }
            }
            SlashMenu::Table => {
                let valid = self.valid_table_dimensions(cx).is_some();
                enter = valid.then_some("Insert");
                if self.composer.menu_focus.contains_focused(window, cx) {
                    hints = &[("Tab", "Move"), ("Esc", "Close")];
                    let buttons = &self.composer.table_buttons;
                    if self.composer.menu_back.is_focused(window) {
                        enter = Some("Back");
                    } else if buttons.fewer.iter().any(|h| h.is_focused(window)) {
                        enter = Some("Decrease");
                    } else if buttons.more.iter().any(|h| h.is_focused(window)) {
                        enter = Some("Increase");
                    }
                } else {
                    hints = &[("←↑→↓", "Resize"), ("Esc", "Close")];
                }
                let columns = self.composer.table_columns;
                let rows_count = self.composer.table_rows;
                let (preview_columns, preview_rows) = self
                    .composer
                    .table_hover_dimensions
                    .unwrap_or((columns, rows_count));
                let this = cx.entity().downgrade();
                let pick = {
                    let this = this.clone();
                    move |column: usize, row: usize, window: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |a, c| {
                            a.insert_slash_edit(table(column, row), window, c)
                        });
                    }
                };
                let hover = move |column: usize,
                                  row: usize,
                                  entered: bool,
                                  _: &mut Window,
                                  cx: &mut App| {
                    let _ = this.update(cx, |a, c| {
                        let current = Some((column, row));
                        if entered && a.composer.table_hover_dimensions != current {
                            a.composer.table_hover_dimensions = current;
                            c.notify();
                        } else if !entered && a.composer.table_hover_dimensions == current {
                            a.composer.table_hover_dimensions = None;
                            c.notify();
                        }
                    });
                };
                rows = rows
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .flex_wrap()
                            .flex_shrink_0()
                            .gap(SPACE_12)
                            .px(SPACE_4)
                            .child(
                                size_grid(
                                    "comment-table-grid",
                                    "Table size",
                                    preview_columns,
                                    preview_rows,
                                    skin,
                                )
                                .on(on)
                                .on_pick(pick)
                                .on_hover(hover),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(SPACE_8)
                                    .child(self.table_dimension_control(true, cx))
                                    .child(self.table_dimension_control(false, cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .flex_shrink_0()
                            .px(SPACE_4)
                            .py(SPACE_8)
                            .child({
                                let insert = button(
                                    "insert-table",
                                    format!("Insert {columns} × {rows_count}"),
                                    skin,
                                )
                                .style(ButtonStyle::Primary)
                                .focus_handle(&self.composer.table_buttons.insert)
                                .on(on)
                                .on_click(cx.listener(|a, _, w, c| {
                                    if let Some((columns, rows)) = a.valid_table_dimensions(c) {
                                        a.insert_slash_edit(table(columns, rows), w, c);
                                    }
                                }));
                                if valid {
                                    insert
                                } else {
                                    insert
                                        .disabled("Use 1 to 20 for columns and rows.")
                                        .reason_beside()
                                }
                            }),
                    );
            }
            SlashMenu::Language => {
                let back = self.composer.menu_back.is_focused(window);
                if back {
                    hints = &[("Esc", "Close")];
                    enter = Some("Back");
                }
                for (ix, (label, language)) in LANGUAGES.into_iter().enumerate() {
                    rows = rows.child(menu_row(
                        list_row(("code-language", ix), label, skin)
                            .arrow_driven()
                            .pickable()
                            .tail(format!("```{language}"))
                            .tail_mono()
                            .cursor(!back && ix == index)
                            .on_click(cx.listener(move |a, _, w, c| {
                                a.insert_slash_edit(code_block(language, ""), w, c)
                            })),
                    ));
                }
            }
            SlashMenu::Replies => {
                let candidate = self.reply_to_save(cx);
                let cursor = self.composer.reply_cursor(window, candidate.is_ok());
                if self.composer.menu_focus.contains_focused(window, cx) {
                    hints = &[("Tab", "Move"), ("Esc", "Close")];
                    enter = Some(if index == 0 { "Back" } else { "Remove" });
                } else if index == 0 {
                    enter = candidate.is_ok().then_some("Save");
                    if enter.is_none() {
                        hints = &[("Tab", "Back"), ("Esc", "Close")];
                    }
                }
                let save = list_row("save-reply", "Save This Draft", skin)
                    .arrow_driven()
                    .pickable()
                    .leading(Icon::new(IconName::Plus).size(ICON_SIZE));
                rows = rows.child(menu_row(match candidate {
                    Ok(_) => save
                        .detail("Reuse it in another review")
                        .cursor(cursor == Some(0))
                        .on_click(cx.listener(|a, _, w, c| a.save_comment_reply(w, c))),
                    Err(reason) => save.disabled(reason),
                }));
                if self.settings.saved_replies.is_empty() {
                    rows = rows.child(empty(
                        "comment-no-replies",
                        "No saved replies yet. Save a draft to build your library.",
                        skin,
                        on,
                    ));
                }
                for (ix, reply) in self.settings.saved_replies.iter().enumerate() {
                    let body = reply.body.clone();
                    let excerpt = reply
                        .body
                        .lines()
                        .skip(1)
                        .find(|line| !line.trim().is_empty())
                        .unwrap_or("Click to insert")
                        .chars()
                        .take(72)
                        .collect::<String>();
                    rows = rows.child(menu_row(
                        list_row(("saved-reply", ix), reply.title.clone(), skin)
                            .arrow_driven()
                            .pickable()
                            .detail(excerpt)
                            .cursor(cursor == Some(ix + 1))
                            .on_click(cx.listener(move |a, _, w, c| {
                                let at = body.len();
                                a.insert_slash_edit(Edit::caret(body.clone(), at), w, c);
                            }))
                            .accessory(
                                icon_button(
                                    ("remove-reply", ix),
                                    IconName::Close,
                                    format!("Remove saved reply: {}", reply.title),
                                    skin,
                                )
                                .style(reply_accessory_style(cursor == Some(ix + 1)))
                                .focus_handle(&self.composer.reply_controls[ix + 1])
                                .on(on)
                                .tooltip("Remove")
                                .on_click(cx.listener(
                                    move |a, event, w, c| a.remove_saved_reply(ix, event, w, c),
                                )),
                            ),
                    ));
                }
            }
        }
        overlay
            .child(rows.focus_trap("comment-menu-rows", &self.composer.menu_focus))
            .footer(match enter {
                Some(action) => key_hints("comment-menu-keys", hints, action, skin, on),
                None => key_hints_without_enter("comment-menu-keys", hints, skin, on),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn saved_reply_remove_uses_the_cursor_ink_in_both_skins() {
        for dark in [true, false] {
            let skin = Skin::new(dark);
            let colors = crate::design::button_colors(
                reply_accessory_style(true),
                false,
                true,
                skin,
                Ground::Raised,
            );
            assert_eq!(colors.fill, skin.accent);
            assert_eq!(colors.ink, skin.on_accent());
            assert_eq!(colors.hover_ink, skin.on_accent());
            assert_eq!(reply_accessory_style(false), ButtonStyle::Quiet);
        }
    }

    #[test]
    fn a_step_stays_inside_what_a_table_allows() {
        assert_eq!(stepped_dimension(3, 1), 4);
        assert_eq!(stepped_dimension(3, -1), 2);
        assert_eq!(stepped_dimension(1, -1), 1);
        assert_eq!(
            stepped_dimension(MAX_TABLE_DIMENSION, 1),
            MAX_TABLE_DIMENSION
        );
    }
}
