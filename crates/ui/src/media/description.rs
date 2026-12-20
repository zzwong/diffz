//! A projection lives only as long as the exact review that supplied its sources.
use super::*;
use crate::design::{PosterActions, PromptPress};
use diffz_core::review_details::description::{
    Access, Block, Failure, Passage, Picture, Source, VideoPrompt, blocks, blocks_for_artifact,
};
use gpui_kit::{ClickEvent, KeyDownEvent, KeyboardButton, SharedString, Window};

#[cfg(test)]
#[derive(Default)]
pub(crate) struct OpenedReviews(pub std::cell::RefCell<Vec<String>>);
#[cfg(test)]
impl gpui_kit::Global for OpenedReviews {}

pub(crate) struct Description {
    pub parts: Vec<Part>,
    /// None until projection finishes. Values are part indices, not URLs.
    pub pictures: Option<Vec<usize>>,
    pub visible: Vec<usize>,
    pub visible_videos: Vec<ImageKey>,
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
    Image(Box<Occurrence>),
}

impl Part {
    fn text_only(&self) -> bool {
        match self {
            Self::Prose(parts) => parts.iter().all(|part| matches!(part, Section::Text(_))),
            Self::Image(_) => false,
        }
    }
}

pub(crate) enum Section {
    Text(SharedString),
    Video {
        offset: usize,
        name: String,
        focus: FocusHandle,
        press: PromptPress,
        poster: Option<Box<PosterOffer>>,
    },
}

pub(crate) struct PosterOffer {
    pub name: String,
    pub actions: PosterActions,
    pub prompt: VideoPrompt,
}

pub(crate) struct Occurrence {
    // Keep the original byte span alongside the surrounding Markdown headings.
    pub picture: Picture,
    pub focus: FocusHandle,
    pub source_focus: FocusHandle,
    pub access: Access,
    pub consent: bool,
    pub press: PromptPress,
    // Decoded dimensions survive texture eviction, so the list doesn't jump.
    pub natural: Option<(u32, u32)>,
}

impl Occurrence {
    pub fn name(&self) -> &str {
        let alt = self.picture.alt.trim();
        if alt.is_empty() { "Image" } else { alt }
    }

    pub fn title(&self, number: usize) -> String {
        let name = self.name();
        match self.picture.caption {
            Some(side)
                if name == "Image" || name.trim_end_matches(':').eq_ignore_ascii_case(side) =>
            {
                format!("{number}. {side}")
            }
            Some(side) => format!("{number}. {side} · {name}"),
            None => format!("{number}. {name}"),
        }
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
            artifact_body: None,
        })
    }
}

pub(crate) enum Projected {
    Prose(Vec<Passage>, Vec<VideoPrompt>),
    Image {
        picture: Picture,
        access: Access,
        in_evidence: bool,
    },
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

pub(crate) struct ArtifactMedia {
    pub number: u64,
    pub version: u64,
    pub body: Arc<str>,
    pub epoch: u64,
    pub description: Description,
}

impl MediaView {
    pub fn project_description(
        &self,
        snapshot: Arc<Snapshot>,
        services: Arc<dyn WorkbenchServices>,
        cx: &App,
    ) -> gpui_kit::Task<Vec<Projected>> {
        let slots = self.slots.clone();
        cx.background_executor()
            .spawn(async move { project(&snapshot, &*services, &slots).await })
    }

    pub fn project_artifact(
        &self,
        snapshot: Arc<Snapshot>,
        body: Arc<str>,
        services: Arc<dyn WorkbenchServices>,
        cx: &App,
    ) -> gpui_kit::Task<Vec<Projected>> {
        cx.background_executor().spawn(async move {
            let mut projected = Vec::new();
            for block in blocks_for_artifact(&snapshot, &body) {
                projected.push(match block {
                    Block::Text(text) => Projected::Prose(vec![Passage::Text(text)], vec![]),
                    Block::WithVideos(parts) => Projected::Prose(parts, vec![]),
                    Block::Image(picture) => {
                        let access =
                            services.artifact_image_access(&snapshot, &body, &picture.source);
                        Projected::Image {
                            picture,
                            access,
                            in_evidence: false,
                        }
                    }
                });
            }
            projected
        })
    }
}

async fn project(
    snapshot: &Arc<Snapshot>,
    services: &dyn WorkbenchServices,
    slots: &DecodeSlots,
) -> Vec<Projected> {
    let mut projected = Vec::new();
    for block in blocks(snapshot) {
        projected.push(match block {
            Block::Text(text) => Projected::Prose(vec![Passage::Text(text)], vec![]),
            Block::WithVideos(parts) => {
                let mut prompts = Vec::new();
                for part in &parts {
                    let Passage::Video { source, .. } = part else {
                        continue;
                    };
                    // Only discovery needs a slot. Hold it through reap even if
                    // the window drops the task before publication.
                    if services.needs_video_discovery(snapshot, source) {
                        slots
                            .run(|| {
                                if !slots.shutdown.cancelled() {
                                    services.discover_video_decoder(&slots.shutdown);
                                }
                            })
                            .await;
                    }
                    if let Some(prompt) = services.video_prompt(snapshot, source)
                        && prompt.source == *source
                    {
                        prompts.push(prompt);
                    }
                }
                Projected::Prose(parts, prompts)
            }
            Block::Image(picture) => {
                let access = services.description_access(snapshot, &picture.source);
                // Keep extensionless attachments, but not explicit movie links
                // written in image syntax. This does not change Markdown rendering.
                let in_evidence = picture.source.address(snapshot).is_some_and(|address| {
                    let filename = address
                        .split(['?', '#'])
                        .next()
                        .unwrap_or_default()
                        .strip_prefix("https://")
                        .and_then(|url| url.rsplit_once('/'))
                        .map_or("", |(_, name)| name);
                    const MOVIES: &[&str] = &[
                        "mp4", "webm", "mov", "avi", "mkv", "flv", "wmv", "m4v", "mpeg", "mpg",
                        "ogv", "3gp", "m2ts", "mpe",
                    ];
                    !filename.rsplit_once('.').is_some_and(|(_, ext)| {
                        MOVIES.iter().any(|format| ext.eq_ignore_ascii_case(format))
                    })
                });
                Projected::Image {
                    picture,
                    access,
                    in_evidence,
                }
            }
        });
    }
    projected
}

impl Description {
    pub fn new() -> Self {
        Self {
            parts: Vec::new(),
            pictures: None,
            visible: Vec::new(),
            visible_videos: Vec::new(),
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

    pub fn interrupt_posters(&self) {
        for offer in self.posters() {
            offer.actions.interrupt();
        }
    }

    pub(super) fn interrupt(&mut self) {
        self.keys.armed = None;
        self.interrupt_posters();
        self.pointer_down = None;
        self.exposure += 1;
    }
}

impl PictureKeys {
    /// Even an unmarked second down must not arm GPUI's click on release.
    /// Track the whole window, but only suppress clicks on our own controls.
    pub fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, focused: bool) {
        let button = PictureKeys::button(&event.keystroke.key);
        // A matching repeat may continue a disclosed press, never start one.
        if !event.is_held || self.armed != button || event.keystroke.modifiers.modified() {
            self.armed = None;
        }
        if let Some(button) = button
            && !event.is_held
            && std::mem::replace(self.held(button), true)
            && focused
        {
            window.prevent_default();
        }
    }

    pub fn key_up(&mut self, key: &str, window: &mut Window, focused: bool) {
        let armed = self.armed.take();
        if let Some(button) = PictureKeys::button(key) {
            *self.held(button) = false;
            if armed != Some(button) && focused {
                window.prevent_default();
            }
        }
    }
}

impl Description {
    pub fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, movie: bool) {
        self.keys
            .key_down(event, window, movie || self.action_focused(window));
        if movie && self.keys.enter && self.keys.space {
            window.prevent_default();
        }
        // Loading changes the actions on the very same card. Don't let an
        // overlapping key turn either pending press into a different action.
        if self.keys.enter
            && self.keys.space
            && self.posters().any(|offer| {
                offer.actions.load.is_focused(window)
                    || offer.actions.open.is_focused(window)
                    || offer.actions.view.is_focused(window)
            })
        {
            self.keys.armed = None;
            window.prevent_default();
            self.interrupt_posters();
        }
    }

    pub fn action_focused(&self, window: &Window) -> bool {
        self.any_action(|focus| focus.is_focused(window))
    }

    pub fn posters(&self) -> impl Iterator<Item = &PosterOffer> {
        self.parts
            .iter()
            .flat_map(|part| match part {
                Part::Prose(sections) => sections.as_slice(),
                Part::Image(_) => &[],
            })
            .filter_map(|section| match section {
                Section::Video {
                    poster: Some(offer),
                    ..
                } => Some(offer.as_ref()),
                _ => None,
            })
    }

    fn any_action(&self, matches: impl Fn(&FocusHandle) -> bool) -> bool {
        self.parts.iter().any(|part| match part {
            Part::Image(p) => matches(&p.focus),
            Part::Prose(sections) => sections.iter().any(|s| match s {
                Section::Video {
                    poster: Some(p), ..
                } => {
                    matches(&p.actions.open) || matches(&p.actions.load) || matches(&p.actions.view)
                }
                Section::Video { focus, .. } => matches(focus),
                Section::Text(_) => false,
            }),
        })
    }

    pub fn owns_focus(&self, handle: &FocusHandle) -> bool {
        self.any_action(|focus| focus == handle)
            || self
                .parts
                .iter()
                .any(|part| matches!(part, Part::Image(p) if p.source_focus == *handle))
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
        self.pictures = Some(
            parts
                .iter()
                .enumerate()
                .filter_map(|(i, part)| {
                    matches!(
                        part,
                        Projected::Image {
                            in_evidence: true,
                            ..
                        }
                    )
                    .then_some(i)
                })
                .collect(),
        );
        self.parts = parts
            .into_iter()
            .map(|part| match part {
                Projected::Prose(parts, prompts) => Part::Prose(
                    parts
                        .into_iter()
                        .map(|s| match s {
                            Passage::Text(text) => Section::Text(text.into()),
                            Passage::Video {
                                offset,
                                name,
                                source,
                            } => Section::Video {
                                poster: prompts.iter().find(|p| p.source == source).map(|p| {
                                    Box::new(PosterOffer {
                                        name: name.clone(),
                                        actions: PosterActions::new(cx),
                                        prompt: p.clone(),
                                    })
                                }),
                                offset,
                                name,
                                focus: cx.focus_handle(),
                                press: PromptPress::default(),
                            },
                        })
                        .collect(),
                ),
                Projected::Image {
                    picture, access, ..
                } => Part::Image(Box::new(Occurrence {
                    picture,
                    access,
                    focus: cx.focus_handle(),
                    source_focus: cx.focus_handle(),
                    consent: false,
                    press: Default::default(),
                    natural: None,
                })),
            })
            .collect();
    }

    /// Keep the same number at the destination. In prose a unique alt already
    /// identifies its picture, but repeated names and side labels need context.
    pub fn number(&self, index: usize, evidence: bool) -> Option<usize> {
        let pictures = self.pictures.as_ref()?;
        let p = self.image(index)?;
        if evidence
            || p.picture.caption.is_some()
            || pictures
                .iter()
                .any(|&i| i != index && self.image(i).is_some_and(|other| other.name() == p.name()))
        {
            return pictures.iter().position(|&i| i == index).map(|i| i + 1);
        }
        None
    }

    pub fn pair(&self, index: usize) -> Option<[usize; 2]> {
        let indices = self.pictures.as_ref()?;
        indices.windows(2).find_map(|pair| {
            let [before, after] = [pair[0], pair[1]];
            (pair.contains(&index)
                && self.image(before)?.picture.paired_before
                && self.parts[before + 1..after].iter().all(Part::text_only))
            .then_some([before, after])
        })
    }

    pub fn image(&self, index: usize) -> Option<&Occurrence> {
        match self.parts.get(index)? {
            Part::Image(p) => Some(p),
            _ => None,
        }
    }
}

impl MediaView {
    /// An offscreen partner may not have a texture yet. Only a known refusal
    /// or failure rules out comparison, both in the hint and on activation.
    pub fn available_pair(&self, index: usize) -> Option<[usize; 2]> {
        let description = self.description.as_ref()?;
        description.pair(index).filter(|pair| {
            pair.iter().all(|&i| {
                description
                    .image(i)
                    .is_some_and(|p| p.access != Access::Blocked)
                    && matches!(
                        self.image_state(i),
                        None | Some(ImageState::Pending | ImageState::Ready(_))
                    )
            })
        })
    }

    pub fn approved_pair(&self, index: usize) -> Option<[usize; 2]> {
        let description = self.description.as_ref()?;
        self.available_pair(index).filter(|pair| {
            pair.iter()
                .all(|&i| description.image(i).is_some_and(Occurrence::allowed))
        })
    }

    /// Interrupt presses and withdraw viewport-driven picture demand before
    /// the queue advances. Keep approved posters and viewer pins.
    pub fn suspend_panel(&mut self) {
        self.interrupt_file_press();
        self.suspend_description();
        self.suspend_artifact();
    }

    /// A different panel replaces the old contents rather than covering them.
    pub fn leave_panel(&mut self) {
        self.suspend_panel();
        if let Some(store) = &mut self.store {
            store.forget_panel();
        }
    }

    pub fn interrupt_file_press(&mut self) {
        self.file_exposure += 1;
        self.file_keys.armed = None;
        self.file_press.interrupt();
        for press in &self.copy_press {
            press.interrupt();
        }
    }

    pub fn suspend_description(&mut self) {
        let Some(description) = &mut self.description else {
            return;
        };
        description.interrupt();
        if !description.visible.is_empty() || !description.visible_videos.is_empty() {
            description.visible.clear();
            description.visible_videos.clear();
            if let Some(store) = &mut self.store {
                store.suspend_description_panel();
            }
        }
    }

    pub fn suspend_artifact(&mut self) {
        let Some(artifact) = &mut self.artifact_media else {
            return;
        };
        artifact.description.interrupt();
        if !artifact.description.visible.is_empty() {
            artifact.description.visible.clear();
            if let Some(store) = &mut self.store {
                store.suspend_artifact_panel();
            }
        }
    }

    pub fn clear_artifact_media(&mut self) {
        self.artifact_epoch += 1;
        if matches!(self.viewer, Some(ViewerAt::Artifact(..))) {
            self.viewer = None;
        }
        if self.artifact_media.take().is_some()
            && let Some(store) = &mut self.store
        {
            store.clear_artifact();
        }
    }

    pub fn artifact_panel_jobs(&mut self, epoch: u64, visible: Vec<usize>) -> Vec<Job> {
        let (Some(artifact), Some(store)) = (&mut self.artifact_media, &mut self.store) else {
            return Vec::new();
        };
        if artifact.epoch != epoch {
            return Vec::new();
        }
        artifact.description.visible = visible.clone();
        store.show_artifact(epoch, visible)
    }

    pub fn artifact_picture_preview(
        &self,
        epoch: u64,
        i: usize,
    ) -> Option<crate::design::PicturePreview> {
        let store = self.store.as_ref()?;
        let key = ImageKey::Artifact(epoch, i);
        let ready = store.ready(&key)?;
        Some(crate::design::PicturePreview {
            image: ready.image.clone(),
            facts: ready.facts,
            preview: ready.preview,
            note: ready.note(),
            presentation: Some(store.presentation(&key)),
        })
    }

    pub fn artifact_image_state(&self, epoch: u64, i: usize) -> Option<&ImageState> {
        self.store.as_ref()?.state(&ImageKey::Artifact(epoch, i))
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
        match key {
            ImageKey::Description(i) => {
                let mut read = self.description.as_ref()?.image(*i)?.read()?;
                read.artifact_body = None;
                Some(read)
            }
            ImageKey::Artifact(epoch, i) => {
                let artifact = self.artifact_media.as_ref()?;
                if artifact.epoch != *epoch {
                    return None;
                }
                let mut read = artifact.description.image(*i)?.read()?;
                read.artifact_body = Some(artifact.body.clone());
                Some(read)
            }
            _ => None,
        }
    }
}

pub(super) struct Read {
    source: Source,
    prompt: Option<Access>,
    artifact_body: Option<Arc<str>>,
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
        let result = match self.artifact_body {
            Some(body) => services.read_artifact_image(
                snapshot,
                &body,
                &self.source,
                self.prompt,
                job.cancel.clone(),
            ),
            None => services.read_description_image(
                snapshot,
                &self.source,
                self.prompt,
                job.cancel.clone(),
            ),
        };
        match result {
            Ok(bytes) => decode(bytes, job, Budget::default(), false),
            Err(Failure::Cancelled) => Outcome::Cancelled,
            Err(reason) => Outcome::Failed(reason.to_string()),
        }
    }
}
