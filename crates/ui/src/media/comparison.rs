//! The selected pair can hold one displayed result and one replacement.
//! The slider itself holds the latest request, not a queue of full-size jobs.
use super::{
    pixels::{Operation, Output},
    *,
};
use crate::{
    app::Workbench,
    design::{TEXTURE_BORDER, texture_bytes},
};
use diffz_core::provider::Cancellation;
use gpui_kit::{AppContext, Context, Task, Window};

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

pub(super) fn eligible(before: &ImageState, after: &ImageState) -> Result<(), &'static str> {
    let (ImageState::Ready(a), ImageState::Ready(b)) = (before, after) else {
        return Err("Comparison needs both images.");
    };
    if a.facts.full_size() != b.facts.full_size() {
        return Err("Comparison needs equal sizes.");
    }
    if a.animated || b.animated {
        return Err("Comparison needs two still images.");
    }
    for ready in [a, b] {
        let size = ready.image.size(0);
        let facts = ready.facts;
        let limit = Budget::default();
        if ready.preview != facts.full_size()
            || facts.width == 0
            || facts.height == 0
            || facts.width > limit.side
            || facts.height > limit.side
            || facts.pixels() > limit.pixels
            || size.width.0 as u32 != facts.width + 2 * TEXTURE_BORDER
            || size.height.0 as u32 != facts.height + 2 * TEXTURE_BORDER
        {
            return Err("Comparison needs full resolution, not reduced previews.");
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
                .ready(&ImageKey::File {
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

struct Running {
    cancel: Cancellation,
    charge: Reservation,
    task: Task<()>,
}

struct Displayed {
    op: Operation,
    output: Output,
    charge: Reservation,
}

pub(super) struct Comparison {
    pub pair: Option<PairId>,
    /// A refresh can keep both decoded sides and still invalidate a comparison.
    pub epoch: usize,
    pub presentation: crate::design::Presentation,
    pub mode: Mode,
    pub percent: u8,
    serial: usize,
    pub memory_limited: bool,
    running: Option<Running>,
    displayed: Option<Displayed>,
    pub mode_focus: FocusHandle,
    pub range_focus: FocusHandle,
}

impl Comparison {
    pub fn new(cx: &mut App) -> Self {
        Self {
            pair: None,
            epoch: 0,
            presentation: Default::default(),
            mode: Mode::Pair,
            percent: 50,
            serial: 0,
            memory_limited: false,
            running: None,
            displayed: None,
            mode_focus: cx.focus_handle(),
            range_focus: cx.focus_handle(),
        }
    }

    pub fn output(&self) -> Option<&Output> {
        Some(&self.displayed.as_ref()?.output)
    }

    pub fn pending(&self) -> bool {
        self.running.is_some()
    }

    pub fn shown_percent(&self) -> u8 {
        match self.displayed.as_ref().map(|d| d.op) {
            Some(Operation::Blend(t)) => t,
            _ if self.percent == 100 => 100,
            _ => 0,
        }
    }

    pub fn onion_status(&self) -> String {
        let shown = self.shown_percent();
        if self.pending() && self.percent != shown {
            format!("Updating… Showing {shown}% After.")
        } else if self.memory_limited {
            "Memory limit reached. Showing Before.".to_string()
        } else if self.percent != shown {
            format!("Blend unavailable. Showing {shown}% After.")
        } else {
            format!("Showing {shown}% After.")
        }
    }

    /// A reversal makes the displayed blend the requested result again.
    /// Keep it and the cancelled worker's charge until that worker returns.
    pub(super) fn make_room(&mut self, store: &mut MediaStore, bytes: u64) {
        if let Some(old) = &self.displayed
            && Some(old.op) != self.mode.operation(self.percent)
            && store.fits_only_after_release(bytes, &old.charge)
        {
            self.clear_output(store);
        }
    }

    fn clear_output(&mut self, store: &mut MediaStore) {
        if let Some(old) = self.displayed.take() {
            store.retire_derived(old.charge, Some(old.output.image));
        }
    }

    fn retire(&mut self, store: &mut MediaStore) {
        if let Some(active) = self.running.take() {
            active.cancel.cancel();
            drop(active.task);
            store.retire_derived(active.charge, None);
        }
        self.clear_output(store);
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
                store.presentation(&ImageKey::File {
                    file: id.file.clone(),
                    side: Side::Left,
                })
            })
            .unwrap_or_default();
        self.pair = pair;
        self.mode = Mode::Pair;
        self.percent = 50;
    }
}

impl MediaView {
    #[cfg(test)]
    pub(crate) fn comparison_serial(&self) -> usize {
        self.compare.serial
    }

    #[cfg(test)]
    pub(crate) fn comparison_job(&self) -> (usize, Cancellation) {
        (
            self.compare.epoch,
            self.compare.running.as_ref().unwrap().cancel.clone(),
        )
    }

    /// Keep key dispatch mounted even if the next file has no comparison controls.
    pub(crate) fn restore_diff_focus(
        &mut self,
        diff: &FocusHandle,
        return_focus: &mut Option<FocusHandle>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !std::mem::take(&mut self.reset_card_focus) {
            return;
        }
        let controls = [
            &self.load_focus,
            &self.before_focus,
            &self.after_focus,
            &self.compare.mode_focus,
            &self.compare.range_focus,
        ];
        // A refresh can remove the opener while a dialog owns the keyboard.
        if return_focus.as_ref().is_some_and(|f| controls.contains(&f)) {
            *return_focus = Some(diff.clone());
        }
        if controls.iter().any(|focus| focus.is_focused(window)) {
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
        let switching = compare.mode != mode;
        if switching {
            compare.epoch += 1;
        }
        compare.mode = mode;
        compare.percent = percent;
        self.media.compare_scroll.set_offset(Default::default());
        self.derive_comparison(switching, cx);
        cx.notify();
    }

    /// Preserve the original textures, their device verdict and the current controls.
    pub(crate) fn refresh_comparison(&mut self, cx: &mut Context<Self>) {
        self.media.compare.epoch += 1;
        self.derive_comparison(true, cx);
    }

    fn derive_comparison(&mut self, reset: bool, cx: &mut Context<Self>) {
        let Some(store) = self.media.store.as_mut() else {
            return;
        };
        let compare = &mut self.media.compare;
        // Endpoints use the exact originals. A refresh cannot reuse even a
        // finished result when the new pair happens to have the same IDs.
        compare.memory_limited = false;
        let operation = compare.mode.operation(compare.percent);
        if reset || operation.is_none() || compare.presentation.failed() {
            compare.retire(store);
        }
        let Some(op) = operation else { return };
        if compare.displayed.as_ref().is_some_and(|d| d.op == op) {
            // Keep the reservation until the worker returns, even if the
            // slider moves away again before it observes cancellation.
            if let Some(active) = &compare.running {
                active.cancel.cancel();
            }
            return;
        }
        if compare.pending() {
            return;
        }
        let epoch = compare.epoch;
        let Some(id) = compare.pair.clone() else {
            return;
        };
        if compare.presentation.failed() || PairId::current(store, &id.file).as_ref() != Some(&id) {
            return;
        }
        let ready = |side| {
            store
                .ready(&ImageKey::File {
                    file: id.file.clone(),
                    side,
                })
                .expect("validated pair")
        };
        let facts = ready(Side::Left).facts;
        let a = ready(Side::Left).image.clone();
        let b = ready(Side::Right).image.clone();
        let bytes = texture_bytes(facts.width, facts.height);
        compare.make_room(store, bytes);
        let Some(charge) = store.reserve(bytes) else {
            compare.memory_limited = true;
            return;
        };
        compare.serial += 1;
        let serial = compare.serial;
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
                let Some(store) = view.media.store.as_mut() else {
                    return;
                };
                let compare = &mut view.media.compare;
                if compare.serial != serial
                    || compare.epoch != epoch
                    || compare.pair.as_ref() != Some(&id)
                    || PairId::current(store, &id.file).as_ref() != Some(&id)
                {
                    return;
                }
                let Some(active) = compare.running.take() else {
                    return;
                };
                if token.cancelled() {
                    // A completed but unpublished blend can race the reversal.
                    drop(output);
                    store.retire_derived(active.charge, None);
                    view.derive_comparison(false, cx);
                } else if let Some(output) = output.filter(|_| !compare.presentation.failed()) {
                    compare.clear_output(store);
                    compare.displayed = Some(Displayed {
                        op,
                        output,
                        charge: active.charge,
                    });
                    // Publish progress even during a continuous drag. All intervening
                    // inputs collapse into the current percentage.
                    if compare.mode.operation(compare.percent) != Some(op) {
                        view.derive_comparison(false, cx);
                    }
                } else {
                    store.retire_derived(active.charge, None);
                }
                cx.notify();
            });
        });
        compare.running = Some(Running {
            cancel,
            charge,
            task,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn only_a_denied_reservation_reports_memory_pressure(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            let mut comparison = Comparison::new(cx);
            comparison.mode = Mode::Onion;
            assert_eq!(
                comparison.onion_status(),
                "Blend unavailable. Showing 0% After."
            );
            comparison.memory_limited = true;
            assert_eq!(
                comparison.onion_status(),
                "Memory limit reached. Showing Before."
            );
        });
    }
}
