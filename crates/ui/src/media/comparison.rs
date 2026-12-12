//! The selected pair owns at most one derived texture or pending reservation.
use super::{
    pixels::{Operation, Output},
    *,
};
use crate::{
    app::Workbench,
    design::{AnchorSlot, SPACE_8, TEXTURE_BORDER, texture_bytes},
};
use diffz_core::provider::Cancellation;
use gpui_kit::{AppContext, Context, ScrollHandle, Task, Window, point, px};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Pair,
    Swipe,
    Onion,
    Difference,
}

impl Mode {
    pub const ALL: [Self; 4] = [Self::Pair, Self::Swipe, Self::Onion, Self::Difference];
    pub fn label(self) -> &'static str {
        match self {
            Self::Pair => "Side by Side",
            Self::Swipe => "Swipe",
            Self::Onion => "Onion Skin",
            Self::Difference => "Difference",
        }
    }
    fn operation(self, percent: u8) -> Option<Operation> {
        match self {
            Self::Onion if (1..100).contains(&percent) => Some(Operation::Blend(percent)),
            Self::Difference => Some(Operation::Difference),
            _ => None,
        }
    }
}

pub(super) fn eligible(before: &ImageState, after: &ImageState) -> Result<(), String> {
    let (ImageState::Ready(a), ImageState::Ready(b)) = (before, after) else {
        if matches!(before, ImageState::Pending) || matches!(after, ImageState::Pending) {
            return Err(String::new());
        }
        return Err("Comparison needs both images.".into());
    };
    if dimension_change(before, after).is_some() {
        return Err(format!(
            "Dimensions changed from {} to {}. Comparison needs equal sizes.",
            dimensions(&a.facts),
            dimensions(&b.facts)
        ));
    }
    if a.animated || b.animated {
        return Err("Comparison needs two still images.".into());
    }
    for ready in [a, b] {
        let size = ready.image.size(0);
        let facts = ready.facts;
        let limit = Budget::default();
        if facts.width == 0
            || facts.height == 0
            || facts.width > limit.side
            || facts.height > limit.side
            || facts.pixels() > limit.pixels
            || size.width.0 as u32 != facts.width + 2 * TEXTURE_BORDER
            || size.height.0 as u32 != facts.height + 2 * TEXTURE_BORDER
        {
            return Err("Comparison needs full resolution, not reduced previews.".into());
        }
    }
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct PairId {
    generation: u64,
    file: FileId,
    images: [usize; 2],
}

impl PairId {
    pub fn current(store: &MediaStore, file: &FileId) -> Option<Self> {
        let id = |side| {
            store
                .ready(&ImageKey {
                    file: file.clone(),
                    side,
                })
                .map(|r| r.image.id.0)
        };
        Some(Self {
            generation: store.generation(),
            file: file.clone(),
            images: [id(Side::Left)?, id(Side::Right)?],
        })
    }
}

struct Derived {
    cancel: Cancellation,
    charge: Reservation,
    output: Option<Output>,
    task: Task<()>,
}

pub(super) struct Comparison {
    pub pair: Option<PairId>,
    pub presentation: crate::design::Presentation,
    pub mode: Mode,
    pub percent: u8,
    derived: Option<Derived>,
    pub mode_focus: FocusHandle,
    pub range_focus: FocusHandle,
    pub scroll: ScrollHandle,
    pub anchors: [AnchorSlot; 2],
}

impl Comparison {
    pub fn new(cx: &mut App) -> Self {
        Self {
            pair: None,
            presentation: Default::default(),
            mode: Mode::Pair,
            percent: 50,
            derived: None,
            mode_focus: cx.focus_handle(),
            range_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            anchors: Default::default(),
        }
    }

    pub fn output(&self) -> Option<&Output> {
        self.derived.as_ref()?.output.as_ref()
    }

    pub fn pending(&self) -> bool {
        self.derived.is_some() && self.output().is_none()
    }

    fn retire(&mut self, store: &mut MediaStore) {
        if let Some(active) = self.derived.take() {
            active.cancel.cancel();
            drop(active.task);
            store.retire(active.charge, active.output.map(|o| o.image));
        }
    }

    pub fn retire_failed(&mut self, store: &mut MediaStore) {
        if self.presentation.failed() {
            self.retire(store);
        }
    }

    pub fn reset(&mut self, store: &mut MediaStore, pair: Option<PairId>) {
        self.retire(store);
        self.presentation = pair
            .as_ref()
            .map(|id| {
                store.presentation(&ImageKey {
                    file: id.file.clone(),
                    side: Side::Left,
                })
            })
            .unwrap_or_default();
        self.pair = pair;
        self.mode = Mode::Pair;
        self.percent = 50;
        self.scroll.set_offset(Default::default());
    }
}

impl MediaView {
    pub(crate) fn select(&mut self, file: &FileId) {
        if let Some(store) = self.store.as_mut() {
            if self.compare.pair.as_ref().is_none_or(|id| &id.file != file) {
                self.compare.reset(store, None);
            }
            store.select(file);
        }
    }

    pub(crate) fn watch_cards(&self, window: &mut Window, cx: &mut Context<Workbench>) {
        for (index, focus) in [&self.before_focus, &self.after_focus]
            .into_iter()
            .enumerate()
        {
            cx.on_focus(focus, window, move |view, window, cx| {
                let compare = &view.media.compare;
                let Some(card) = compare.anchors[index].bounds() else {
                    return;
                };
                let viewport = compare.scroll.bounds();
                let dy = if card.top() < viewport.top() || card.size.height > viewport.size.height {
                    viewport.top() - card.top() + SPACE_8
                } else if card.bottom() > viewport.bottom() {
                    viewport.bottom() - card.bottom() - SPACE_8
                } else {
                    return;
                };
                compare
                    .scroll
                    .set_offset(compare.scroll.offset() + point(px(0.), dy));
                // Focus arrives after layout; repaint even if no more input follows.
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            })
            .detach();
        }
    }
}

impl Workbench {
    /// A slider endpoint reuses the exact original, including transparent pixels.
    pub(super) fn change_comparison(&mut self, mode: Mode, percent: u8, cx: &mut Context<Self>) {
        let Some(store) = self.media.store.as_mut() else {
            return;
        };
        let compare = &mut self.media.compare;
        let Some(id) = compare.pair.clone() else {
            return;
        };
        if (compare.mode, compare.percent) == (mode, percent)
            || PairId::current(store, &id.file).as_ref() != Some(&id)
        {
            return;
        }
        compare.retire(store);
        compare.mode = mode;
        compare.percent = percent;
        compare.scroll.set_offset(Default::default());
        cx.notify();
        if compare.presentation.failed() {
            return;
        }
        let Some(op) = mode.operation(percent) else {
            return;
        };
        let ready = |side| {
            store
                .ready(&ImageKey {
                    file: id.file.clone(),
                    side,
                })
                .expect("validated pair")
        };
        let facts = ready(Side::Left).facts;
        let a = ready(Side::Left).image.clone();
        let b = ready(Side::Right).image.clone();
        let Some(charge) = store.reserve(texture_bytes(facts.width, facts.height)) else {
            return;
        };
        let cancel = Cancellation::default();
        let token = cancel.clone();
        let slots = self.media.slots.clone();
        let task = cx.spawn(async move |weak, cx| {
            let work = token.clone();
            let output = cx
                .background_spawn(
                    async move { slots.run(|| pixels::derive(&a, &b, op, &work)).await },
                )
                .await;
            let _ = weak.update(cx, |view, cx| {
                if token.cancelled() {
                    return;
                }
                let Some(store) = view.media.store.as_mut() else {
                    return;
                };
                let compare = &mut view.media.compare;
                if compare.pair.as_ref() != Some(&id)
                    || PairId::current(store, &id.file).as_ref() != Some(&id)
                {
                    return;
                }
                if let Some(active) = &mut compare.derived {
                    active.output = output;
                }
                cx.notify();
            });
        });
        compare.derived = Some(Derived {
            cancel,
            charge,
            output: None,
            task,
        });
    }
}
