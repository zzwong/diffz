//! A projection lives only as long as the exact review that supplied its sources.
use super::*;
use crate::design::PromptPress;
use diffz_core::review_details::description::{
    Access, Block, Failure, Passage, Picture, Source, blocks,
};
use gpui_kit::{ClickEvent, KeyDownEvent, KeyboardButton, SharedString, Window};

#[cfg(test)]
#[derive(Default)]
pub(crate) struct OpenedReviews(pub std::cell::RefCell<Vec<String>>);
#[cfg(test)]
impl gpui_kit::Global for OpenedReviews {}

pub(crate) struct Description {
    pub parts: Vec<Part>,
    pub visible: Vec<usize>,
    pub keys: PictureKeys,
    pointer_down: Option<FocusHandle>,
    /// A measurement or press must not survive even a brief interruption.
    pub exposure: u64,
}

/// Keep key lifetimes independent of focus and of which mat is currently drawn.
#[derive(Default)]
pub(crate) struct PictureKeys {
    enter: bool,
    space: bool,
    armed: Option<KeyboardButton>,
}

impl PictureKeys {
    fn button(key: &str) -> Option<KeyboardButton> {
        match key {
            "enter" => Some(KeyboardButton::Enter),
            "space" => Some(KeyboardButton::Space),
            _ => None,
        }
    }

    fn held(&mut self, button: KeyboardButton) -> &mut bool {
        match button {
            KeyboardButton::Enter => &mut self.enter,
            KeyboardButton::Space => &mut self.space,
        }
    }

    /// Only a down that bubbled through the picture's disclosure guard can
    /// complete a click. GPUI's own pending click tracks focus, not the key.
    pub fn arm(&mut self, event: &KeyDownEvent, window: &Window) {
        if !event.is_held && !window.default_prevented() && !event.keystroke.modifiers.modified() {
            self.armed = Self::button(&event.keystroke.key);
        }
    }
}

pub(crate) enum Part {
    Prose(Vec<Section>),
    Image(Occurrence),
}

pub(crate) enum Section {
    Text(SharedString),
    Video {
        offset: usize,
        name: String,
        focus: FocusHandle,
        press: PromptPress,
    },
}

pub(crate) struct Occurrence {
    // Keep the original byte span alongside the surrounding Markdown headings.
    pub picture: Picture,
    pub focus: FocusHandle,
    pub press: PromptPress,
    pub access: Access,
    pub consent: bool,
    // Decoded dimensions survive texture eviction, so the list doesn't jump.
    pub natural: Option<(u32, u32)>,
}

impl Occurrence {
    pub fn name(&self) -> &str {
        let alt = self.picture.alt.trim();
        if alt.is_empty() { "Image" } else { alt }
    }

    pub fn allowed(&self) -> bool {
        matches!(self.access, Access::Attachment) || self.consent
    }

    fn read(&self) -> Option<Read> {
        let prompt = match &self.access {
            Access::Attachment => None,
            Access::Load { host, source } if self.consent => Some(Access::Load {
                host: host.clone(),
                source: source.clone(),
            }),
            _ => return None,
        };
        Some(Read {
            source: self.picture.source.clone(),
            prompt,
        })
    }
}

pub(crate) enum Projected {
    Prose(Vec<Passage>),
    Image(Picture, Access),
}

pub(crate) fn projects_description(snapshot: &Snapshot) -> bool {
    snapshot.local.is_none()
        && snapshot.remote.as_ref().is_some_and(|r| {
            r.provider.is_github()
                && r.repository.host == "github.com"
                && r.pr > 0
                && r.compare.is_none()
                && r.entire.is_none()
        })
        && snapshot
            .overview
            .description
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty())
}

pub(crate) fn project(
    snapshot: &Arc<Snapshot>,
    services: &dyn WorkbenchServices,
) -> Vec<Projected> {
    blocks(snapshot)
        .into_iter()
        .map(|block| match block {
            Block::Text(text) => Projected::Prose(vec![Passage::Text(text)]),
            Block::WithVideos(parts) => Projected::Prose(parts),
            Block::Image(picture) => {
                let access = services.description_access(snapshot, &picture.source);
                Projected::Image(picture, access)
            }
        })
        .collect()
}

impl Description {
    pub fn new() -> Self {
        Self {
            parts: Vec::new(),
            visible: Vec::new(),
            keys: PictureKeys::default(),
            pointer_down: None,
            exposure: 0,
        }
    }

    pub fn press(&mut self, focus: &FocusHandle) {
        self.pointer_down = Some(focus.clone());
    }

    // GPUI preserves a pending click by element ID. Only the uninterrupted
    // occurrence owns this handle. Keyboard releases pass through key_up.
    pub fn accepts(&mut self, event: &ClickEvent, focus: &FocusHandle) -> bool {
        matches!(event, ClickEvent::Keyboard(_)) || self.pointer_down.take().as_ref() == Some(focus)
    }

    pub(super) fn interrupt(&mut self) {
        self.keys.armed = None;
        self.pointer_down = None;
        self.exposure += 1;
    }

    /// Even an unmarked second down must not arm GPUI's click on release.
    /// Track the whole window, but only suppress clicks on our own controls.
    pub fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window) {
        let button = PictureKeys::button(&event.keystroke.key);
        // A matching repeat may continue a disclosed press, never start one.
        if !event.is_held || self.keys.armed != button || event.keystroke.modifiers.modified() {
            self.keys.armed = None;
        }
        if let Some(button) = button
            && !event.is_held
            && std::mem::replace(self.keys.held(button), true)
            && self.action_focused(window)
        {
            window.prevent_default();
        }
    }

    pub fn key_up(&mut self, key: &str, window: &mut Window) {
        // With overlapping keys, only the newest press can own the click.
        // The first release either completes that press or cancels it.
        let armed = self.keys.armed.take();
        if let Some(button) = PictureKeys::button(key) {
            *self.keys.held(button) = false;
            if armed != Some(button) && self.action_focused(window) {
                window.prevent_default();
            }
        }
    }

    pub fn action_focused(&self, window: &Window) -> bool {
        self.any_action(|focus| focus.is_focused(window))
    }

    pub fn any_action(&self, matches: impl Fn(&FocusHandle) -> bool) -> bool {
        self.parts.iter().any(|part| match part {
            Part::Image(p) => matches(&p.focus),
            Part::Prose(sections) => sections
                .iter()
                .any(|s| matches!(s, Section::Video { focus, .. } if matches(focus))),
        })
    }

    /// Only an identical body has the same occurrences in the same order.
    /// Carry layout across the swap, never sources, presses, focus or consent.
    pub fn refreshed(&self, parts: Vec<Projected>, cx: &App) -> Self {
        let mut next = Self::new();
        next.install(parts, cx);
        for (old, new) in self.parts.iter().zip(&mut next.parts) {
            if let (Part::Image(old), Part::Image(new)) = (old, new) {
                new.natural = old.natural;
            }
        }
        next
    }

    pub fn install(&mut self, parts: Vec<Projected>, cx: &App) {
        self.parts = parts
            .into_iter()
            .map(|part| match part {
                Projected::Prose(parts) => Part::Prose(
                    parts
                        .into_iter()
                        .map(|s| match s {
                            Passage::Text(text) => Section::Text(text.into()),
                            Passage::Video { offset, name } => Section::Video {
                                offset,
                                name,
                                focus: cx.focus_handle(),
                                press: PromptPress::default(),
                            },
                        })
                        .collect(),
                ),
                Projected::Image(picture, access) => Part::Image(Occurrence {
                    picture,
                    access,
                    focus: cx.focus_handle(),
                    press: PromptPress::default(),
                    consent: false,
                    natural: None,
                }),
            })
            .collect();
    }

    pub fn image(&self, index: usize) -> Option<&Occurrence> {
        match self.parts.get(index)? {
            Part::Image(p) => Some(p),
            _ => None,
        }
    }
}

impl MediaView {
    /// Withdraw demand immediately, before a slot or a completed read can
    /// advance the queue. Keep the projection and any pinned viewer intact.
    pub fn suspend_panel(&mut self) {
        let Some(description) = &mut self.description else {
            return;
        };
        description.interrupt();
        if !description.visible.is_empty() {
            description.visible.clear();
            if let Some(store) = &mut self.store {
                store.suspend_panel();
            }
        }
    }

    pub fn panel_jobs(&mut self, visible: Vec<usize>) -> Vec<Job> {
        let (Some(description), Some(store)) = (&mut self.description, &mut self.store) else {
            return Vec::new();
        };
        description.visible = visible;
        store.show_description(description.visible.clone())
    }

    pub fn picture_preview(&self, i: usize) -> Option<crate::design::PicturePreview> {
        let store = self.store.as_ref()?;
        let key = ImageKey::Description(i);
        let ready = store.ready(&key)?;
        Some(crate::design::PicturePreview {
            image: ready.image.clone(),
            facts: ready.facts,
            preview: ready.preview,
            note: ready.note(),
            presentation: Some(store.presentation(&key)),
        })
    }

    pub fn image_state(&self, i: usize) -> Option<&ImageState> {
        self.store.as_ref()?.state(&ImageKey::Description(i))
    }

    pub(super) fn read(&self, key: &ImageKey) -> Option<Read> {
        let ImageKey::Description(i) = key else {
            return None;
        };
        self.description.as_ref()?.image(*i)?.read()
    }
}

pub(super) struct Read {
    source: Source,
    prompt: Option<Access>,
}

impl Read {
    pub(super) fn run(
        self,
        services: &dyn WorkbenchServices,
        snapshot: &Arc<Snapshot>,
        job: &Job,
    ) -> Outcome {
        if job.cancel.cancelled() {
            return Outcome::Cancelled;
        }
        match services.read_description_image(
            snapshot,
            &self.source,
            self.prompt,
            job.cancel.clone(),
        ) {
            Ok(bytes) => decode(bytes, job, Budget::default(), false),
            Err(Failure::Cancelled) => Outcome::Cancelled,
            Err(reason) => Outcome::Failed(reason.to_string()),
        }
    }
}
