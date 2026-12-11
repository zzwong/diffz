//! The end-of-file note sits after the text and never reaches the line numbers.
use super::{NOTE_GAP, NUMBER_INSET, PAD, Viewport};
use crate::native_text::label_width;
use diffz_core::{
    domain::{LineEnding, Snapshot},
    patch::parse_patch,
};
use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, Empty, TestAppContext, Window, WindowOptions, point, px,
    size,
};
use std::{ops::Range, sync::Arc};

fn window(cx: &mut TestAppContext) -> AnyWindowHandle {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Empty))
            .unwrap()
            .0
    })
}

fn viewport(first_line: u32, split: bool, wrap: bool) -> Viewport {
    viewport_with(
        first_line,
        split,
        wrap,
        "new text that is a little longer",
        true,
    )
}

fn viewport_with(first_line: u32, split: bool, wrap: bool, text: &str, note: bool) -> Viewport {
    let marker = if note {
        "\\ No newline at end of file\n"
    } else {
        ""
    };
    let patch = format!(
        "diff --git a/f.txt b/f.txt\n--- a/f.txt\n+++ b/f.txt\n@@ -{first_line},2 +{first_line},2 @@\n same\n-old\n{marker}+{text}\n{marker}"
    );
    let snapshot = Arc::new(Snapshot::new(
        "test".into(),
        parse_patch(patch.as_bytes(), Default::default()).unwrap(),
        None,
        vec![],
    ));
    let file = snapshot.patch.files[0].id.clone();
    Viewport::new(
        snapshot,
        file,
        split,
        wrap,
        14.,
        "DejaVu Sans Mono".into(),
        None,
    )
}

fn span(start: f32, width: f32) -> Range<f32> {
    start..start + width
}

fn overlaps(a: &Range<f32>, b: &Range<f32>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Checks every cell that carries the note in a frame, and returns how many there were.
fn assert_clear_of_numbers(v: &mut Viewport, window: &mut Window, horizontal: f32) -> usize {
    v.horizontal = horizontal;
    v.max_horizontal = 1e6;
    let frame = v.frame(
        Bounds::new(point(px(0.), px(0.)), size(px(900.), px(400.))),
        window,
    );
    let mut seen = 0;
    for p in &frame.rows {
        for cell in &p.row.cells {
            let Some((dx, _)) = v.note_offset(cell) else {
                assert_ne!(cell.cell.ending, LineEnding::None);
                continue;
            };
            seen += 1;
            let text_start = cell.x + cell.gutter - horizontal;
            let note_width = cell.note.unwrap() - NOTE_GAP;
            let note = span(text_start + dx, note_width);
            // The text area is masked at the gutter's edge, so only this part is drawn.
            let drawn = note.start.max(cell.x + cell.gutter)..note.end.min(cell.x + cell.width);
            let number = v.number_label(&p.row, cell);
            let numbers = span(
                cell.x + NUMBER_INSET,
                label_width(&number, v.font_size, &v.family, window),
            );
            assert!(
                !overlaps(&drawn, &numbers),
                "note {drawn:?} meets numbers {numbers:?} for {number:?}"
            );
            assert!(dx > 0.0, "the note starts after the text");
            if horizontal == 0.0 {
                assert!(
                    note.start >= cell.x + cell.gutter,
                    "the note begins in the content column: {note:?}"
                );
                assert!(
                    drawn.start < drawn.end,
                    "the note is visible beside the text: {note:?}"
                );
            }
        }
    }
    seen
}

#[gpui_kit::test]
fn the_note_stays_out_of_the_line_numbers(cx: &mut TestAppContext) {
    let handle = window(cx);
    for split in [false, true] {
        for wrap in [false, true] {
            for first_line in [1, 12, 123, 1234, 12345] {
                for horizontal in [0.0, 40.0] {
                    cx.update_window(handle, |_, window, _| {
                        let mut v = viewport(first_line, split, wrap);
                        let seen = assert_clear_of_numbers(&mut v, window, horizontal);
                        assert_eq!(
                            seen, 2,
                            "split {split} wrap {wrap} line {first_line}: one note per side or one in unified"
                        );
                    })
                    .unwrap();
                }
            }
        }
    }
}

#[gpui_kit::test]
fn the_note_does_not_change_the_row_height(cx: &mut TestAppContext) {
    let handle = window(cx);
    cx.update_window(handle, |_, window, _| {
        let mut v = viewport(1, false, false);
        let frame = v.frame(
            Bounds::new(point(px(0.), px(0.)), size(px(900.), px(400.))),
            window,
        );
        let line = (v.font_size * 1.4).ceil() + PAD * 2.0;
        for p in frame.rows.iter().filter(|p| !p.row.cells.is_empty()) {
            assert_eq!(p.row.height, line);
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_note_does_not_change_how_a_line_wraps(cx: &mut TestAppContext) {
    let handle = window(cx);
    let text = "word ".repeat(40);
    // A split column at the narrowest window the app opens at, with five-digit numbers.
    for (split, width) in [(true, 618.), (true, 400.), (false, 900.), (false, 500.)] {
        cx.update_window(handle, |_, window, _| {
            let heights = |note: bool, window: &mut Window| {
                let mut v = viewport_with(12000, split, true, &text, note);
                let frame = v.frame(
                    Bounds::new(point(px(0.), px(0.)), size(px(width), px(2000.))),
                    window,
                );
                frame
                    .rows
                    .iter()
                    .filter(|p| !p.row.cells.is_empty())
                    .map(|p| p.row.height)
                    .collect::<Vec<_>>()
            };
            let with_note = heights(true, window);
            let without = heights(false, window);
            assert!(
                with_note
                    .iter()
                    .any(|h| *h > (14.0_f32 * 1.4).ceil() + PAD * 2.0),
                "the test text wraps at {width}px"
            );
            assert_eq!(with_note, without, "split {split} at {width}px");
        })
        .unwrap();
    }
}
