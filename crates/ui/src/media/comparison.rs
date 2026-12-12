//! The selected pair owns at most one derived texture or pending reservation.
use super::{
    pixels::{Operation, Output},
    *,
};
use crate::{
    app::Workbench,
    design::{AnchorSlot, TEXTURE_BORDER, texture_bytes},
};
use diffz_core::provider::Cancellation;
use gpui_kit::{AppContext, Context, ScrollHandle, Task, Window};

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
    /// A refresh can keep both decoded sides and still invalidate a comparison.
    pub epoch: usize,
    pub presentation: crate::design::Presentation,
    pub mode: Mode,
    pub percent: u8,
    derived: Option<Derived>,
    pub mode_focus: FocusHandle,
    pub range_focus: FocusHandle,
    pub scroll: ScrollHandle,
    pub anchors: [AnchorSlot; 2],
    reset_focus: bool,
}

impl Comparison {
    pub fn new(cx: &mut App) -> Self {
        Self {
            pair: None,
            epoch: 0,
            presentation: Default::default(),
            mode: Mode::Pair,
            percent: 50,
            derived: None,
            mode_focus: cx.focus_handle(),
            range_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            anchors: Default::default(),
            reset_focus: false,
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
        self.epoch += 1;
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
        if self.pair.is_none() {
            self.reset_focus = true;
            self.scroll.set_offset(Default::default());
        }
    }
}

impl MediaView {
    #[cfg(test)]
    pub(crate) fn comparison_job(&self) -> (usize, Cancellation) {
        (
            self.compare.epoch,
            self.compare.derived.as_ref().unwrap().cancel.clone(),
        )
    }

    pub(crate) fn select(&mut self, file: &FileId) {
        if let Some(store) = self.store.as_mut()
            && store.select(file)
        {
            self.compare.reset(store, None);
        }
    }

    /// Keep key dispatch mounted even if the next file has no comparison controls.
    pub(crate) fn restore_diff_focus(
        &mut self,
        diff: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) {
        if std::mem::take(&mut self.compare.reset_focus)
            && [
                &self.before_focus,
                &self.after_focus,
                &self.compare.mode_focus,
                &self.compare.range_focus,
            ]
            .iter()
            .any(|focus| focus.is_focused(window))
        {
            diff.focus(window, cx);
        }
    }
}

impl Workbench {
    pub(super) fn change_comparison(&mut self, mode: Mode, percent: u8, cx: &mut Context<Self>) {
        let compare = &mut self.media.compare;
        if compare.pair.is_none() || (compare.mode, compare.percent) == (mode, percent) {
            return;
        }
        if compare.mode != mode {
            compare.epoch += 1;
        }
        compare.mode = mode;
        compare.percent = percent;
        compare.scroll.set_offset(Default::default());
        self.restart_derivation(cx);
        cx.notify();
    }

    /// Preserve the original textures, their device verdict and the current controls.
    pub(crate) fn refresh_comparison(&mut self, cx: &mut Context<Self>) {
        self.media.compare.epoch += 1;
        self.restart_derivation(cx);
    }

    fn restart_derivation(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.media.store.as_mut() else {
            return;
        };
        let compare = &mut self.media.compare;
        compare.retire(store);
        // A slider endpoint reuses the exact original, including transparent pixels.
        let Some(op) = compare.mode.operation(compare.percent) else {
            return;
        };
        let epoch = compare.epoch;
        let Some(id) = compare.pair.clone() else {
            return;
        };
        if compare.presentation.failed() || PairId::current(store, &id.file).as_ref() != Some(&id) {
            return;
        }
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
                if compare.epoch != epoch
                    || compare.pair.as_ref() != Some(&id)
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
