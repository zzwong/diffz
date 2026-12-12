//! A projection lives only as long as the exact review that supplied its sources.
use super::*;
use crate::review_panels::PanelList;
use diffz_core::review_details::description::{Access, Block, Failure, Picture, Source, blocks};
use gpui_kit::SharedString;
use std::sync::RwLock;

pub(crate) struct Description {
    pub list: PanelList,
    pub parts: Vec<Part>,
    pub visible: Vec<usize>,
}

pub(crate) enum Part {
    Text(SharedString),
    Image(Occurrence),
}

pub(crate) struct Occurrence {
    // Keep the original byte span alongside the surrounding Markdown headings.
    pub picture: Picture,
    pub focus: FocusHandle,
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
    Text(String),
    Image(Picture, Access),
}

pub(crate) fn project(
    snapshot: &Arc<Snapshot>,
    services: &dyn WorkbenchServices,
) -> Vec<Projected> {
    blocks(snapshot)
        .into_iter()
        .map(|block| match block {
            Block::Text(text) => Projected::Text(text),
            Block::Image(picture) => {
                let access = services.description_access(snapshot, &picture.source);
                Projected::Image(picture, access)
            }
        })
        .collect()
}

impl Description {
    pub fn new(cx: &App) -> Self {
        Self {
            list: PanelList::new(cx),
            parts: Vec::new(),
            visible: Vec::new(),
        }
    }

    pub fn install(&mut self, parts: Vec<Projected>, cx: &App) {
        self.parts = parts
            .into_iter()
            .map(|part| match part {
                Projected::Text(text) => Part::Text(text.into()),
                Projected::Image(picture, access) => Part::Image(Occurrence {
                    picture,
                    access,
                    focus: cx.focus_handle(),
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
    pub fn panel_jobs(&mut self, visible: Vec<usize>) -> Vec<Job> {
        let (Some(description), Some(store)) = (&mut self.description, &mut self.store) else {
            return Vec::new();
        };
        description.visible = visible;
        store.show_description(description.visible.clone())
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
        transport: &RwLock<()>,
    ) -> Outcome {
        let response = {
            let _running = transport.read().expect("transport barrier");
            if job.cancel.cancelled() {
                return Outcome::Cancelled;
            }
            services.read_description_image(snapshot, &self.source, self.prompt, job.cancel.clone())
        };
        match response {
            Ok(bytes) => decode(bytes, job, Budget::default(), false),
            Err(Failure::Cancelled) => Outcome::Cancelled,
            Err(reason) => Outcome::Failed(reason.to_string()),
        }
    }
}
