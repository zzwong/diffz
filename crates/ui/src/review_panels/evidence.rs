//! Source links and visible description mats. Only the reader selects files
//! for decoding, so listing a file never grants access to either revision.
use super::{ContextKind, PanelList};
use crate::{
    app::Workbench,
    design::{ListRow, SPACE_8, card, list_row, note, panel_empty, panel_loading, section_heading},
    media::{Description, projects_description},
    theme::{Ground, Skin},
};
use diffz_core::{domain::FileId, patch::FileChange};
use gpui_kit::{prelude::*, *};
use std::sync::Arc;

fn file_source(i: usize, path: String, current: bool, skin: Skin) -> ListRow {
    list_row(("file-source", i), path, skin)
        .path()
        .on(Ground::Raised)
        .role(Role::Button)
        .detail("Show in Diff")
        .current(current)
}

fn picture_source(i: usize, title: String, skin: Skin) -> ListRow {
    list_row(("picture-source", i), title, skin)
        .on(Ground::Raised)
        .role(Role::Button)
        .detail("Show in Description")
}

#[cfg(test)]
pub(crate) fn evidence_rows(skin: Skin) -> [ListRow; 3] {
    [
        picture_source(1, "Screen".into(), skin),
        file_source(
            1,
            "assets/images/new-design/shared/common/screens/wide.png".into(),
            false,
            skin,
        ),
        file_source(
            2,
            "assets/images/new-design/shared/common/screens/compact.png".into(),
            true,
            skin,
        ),
    ]
}

struct Evidence<'a> {
    pictures: &'a [usize],
    files: Vec<(&'a FileChange, &'a FocusHandle)>,
}

impl Evidence<'_> {
    fn count(&self) -> usize {
        self.pictures.len() + self.files.len()
    }
}

impl Workbench {
    fn evidence(&self) -> Option<Evidence<'_>> {
        let active = self.active.as_ref()?;
        let snapshot = &active.snapshot;
        let pictures = if projects_description(snapshot) {
            self.media.description.as_ref()?.pictures.as_deref()?
        } else {
            &[]
        };
        let files = snapshot
            .patch
            .files
            .iter()
            .filter_map(|file| Some((file, active.evidence_files.get(&file.id)?)))
            .collect();
        Some(Evidence { pictures, files })
    }

    pub(super) fn evidence_count(&self) -> Option<usize> {
        Some(self.evidence()?.count())
    }

    pub(super) fn evidence_tab(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(index) = self.evidence() else {
            return vec![
                panel_loading("evidence-loading", "Looking for images…", skin, on)
                    .test_support()
                    .into_any_element(),
            ];
        };
        if index.count() == 0 {
            return vec![
                panel_empty("evidence-empty", "This review has no images.", skin, on)
                    .test_support()
                    .into_any_element(),
            ];
        }
        let active = self.active.as_ref().unwrap();
        let list = &active.evidence_list;
        let mut out = Vec::new();
        if !index.pictures.is_empty()
            && let Some(description) = &self.media.description
        {
            out.push(
                section_heading("evidence-description", "Description", skin)
                    .first()
                    .count(index.pictures.len().to_string())
                    .into_any_element(),
            );
            out.push(self.description_blocks(description, list, window, cx));
        }
        if !index.files.is_empty() {
            out.push(
                section_heading("evidence-files", "Changed files", skin)
                    .when(out.is_empty(), |h| h.first())
                    .count(index.files.len().to_string())
                    .into_any_element(),
            );
            let mut files = card("evidence-file-list", "Changed files", skin);
            for (i, (file, focus)) in index.files.into_iter().enumerate() {
                let id = file.id.clone();
                let snapshot = Arc::downgrade(&active.snapshot);
                let row = file_source(
                    i,
                    file.display_path(),
                    active.view.selected_file.as_ref() == Some(&file.id),
                    skin,
                )
                .focus_handle(focus)
                .on_click(cx.listener(move |app, _, window, cx| {
                    if app
                        .active
                        .as_ref()
                        .is_some_and(|a| snapshot.ptr_eq(&Arc::downgrade(&a.snapshot)))
                    {
                        app.show_evidence_file(id.clone(), window, cx);
                    }
                }));
                files = files.row(
                    list.item(("evidence-file", i), row)
                        .destination(focus, false)
                        .focus_list_when_hidden(),
                );
            }
            out.push(files.into_any_element());
        }
        out
    }

    pub(super) fn evidence_card(
        &self,
        description: &Description,
        i: usize,
        title: String,
        list: &PanelList,
        item: super::scroll::PanelItem,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let skin = self.skin();
        let p = description.image(i).unwrap();
        let pair = self.media.available_pair(i);
        let focus = p.focus.clone();
        let row = picture_source(i, title.clone(), skin)
            .focus_handle(&p.source_focus)
            .on_click(cx.listener(move |app, _, window, cx| {
                if app
                    .media
                    .description
                    .as_ref()
                    .and_then(|d| d.image(i))
                    .is_some_and(|p| p.focus == focus)
                {
                    app.choose_kind(ContextKind::Description, window, cx);
                    if let (Some(active), Some(description)) = (&app.active, &app.media.description)
                    {
                        active
                            .description_list
                            .reveal
                            .set(Some((focus.downgrade(), description.exposure)));
                    }
                    focus.focus(window, cx);
                }
            }));
        card(("evidence-card", i), title, skin)
            .frame()
            .flex_shrink_0()
            .child(
                list.item(("evidence-source", i), row)
                    .focus_list_when_hidden(),
            )
            .child(div().px(SPACE_8).pb(SPACE_8).child(item))
            .when(pair.is_some_and(|[before, _]| before == i), |d| {
                let hint = if self.media.approved_pair(i).is_some() {
                    "Open either image to compare both."
                } else {
                    "Choose Load for each external image. Open either image to compare both."
                };
                d.child(
                    note(("pair-hint", i), hint, skin, Ground::Raised)
                        .test_support()
                        .px(SPACE_8)
                        .pb(SPACE_8),
                )
            })
    }

    fn show_evidence_file(&mut self, id: FileId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.browser.visible_files.contains(&id) {
            self.browser.hide_reviewed = false;
            self.release_filter = None;
            self.filter_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.filter_files(cx);
        }
        if self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.file(&id))
            .is_some_and(|file| self.browser.expand_for(file))
        {
            self.filter_files(cx);
        }
        self.browser.reveal(&id);
        self.select_file(id, cx);
        self.media.compare_scroll.set_offset(Default::default());
        // Leaving a comparison can restore both preferred widths before the
        // next paint. Test the space left by the destination, not the old file.
        self.layout_panels(window);
        if !self.has_disclosure_room(window) {
            self.command(crate::commands::Command::Inspector, window, cx);
        }
        self.diff_focus.focus(window, cx);
    }
}
