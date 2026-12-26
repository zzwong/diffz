//! On-demand GitHub pull request artifacts: lazy loading, revision history,
//! bounded textual diff, guarded Markdown media provenance, inert HTML view +
//! canonical GitHub link, caching, and cancellation on Home / review switches.
use super::{Panel, Workbench, conversation::Load, rich_ownership_test::rooted_workbench};
use crate::{commands::Command, media::OpenedReviews, review_panels::ContextKind};
use diffz_core::{
    domain::*,
    export::ContextExport,
    patch::parse_patch,
    pr_artifacts::{
        ArtifactDetailPage, ArtifactKind, ArtifactList, ArtifactSummary, ArtifactVersion,
    },
    provider::*,
    review::*,
    review_details::description::{Access, Failure, Source},
};
use gpui_kit::{Entity, TestAppContext, VisualTestContext, px, size, test::TestWindowExt};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

const HEAD_OID: &str = "268cf8f341b0240054f124680bfa29ac6a8a3ada";
const PREV_OID: &str = "5599a57e3d8c3eb4985e8e2e87c2167e947f3d76";
const ATTACHMENT_URL: &str =
    "https://github.com/user-attachments/assets/2b73adb5-237f-4bbe-86a2-92e0720cc09a";
const EXTERNAL_URL: &str = "https://cdn.example.org/walkthrough.png";

fn tiny_png() -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, 2, 2);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().unwrap();
    w.write_image_data(&[255u8; 16]).unwrap();
    drop(w);
    out
}

fn github_snapshot(pr: u64, head: &str) -> Snapshot {
    let patch = parse_patch(
        b"diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n",
        Default::default(),
    )
    .unwrap();
    Snapshot::with_origin(
        format!("PR #{pr}"),
        patch,
        Some(RemoteTarget {
            provider: ProviderId::GITHUB,
            repository: RepositoryKey {
                host: "github.com".into(),
                id: 1,
                owner: "org".into(),
                name: "repo".into(),
            },
            account: "reviewer".into(),
            pr,
            target_tip: "base".into(),
            comparison_base: "base".into(),
            head: head.into(),
            open: true,
            draft: false,
            merged: false,
            pending_review: false,
            compare: None,
            entire: None,
        }),
        vec![],
        format!("gh-pr-{pr}-{head}"),
    )
}

fn local_snapshot() -> Snapshot {
    let patch = parse_patch(
        b"diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n",
        Default::default(),
    )
    .unwrap();
    Snapshot::with_origin("Local".into(), patch, None, vec![], "local-1".into())
}

struct ArtifactTestServices {
    list_reply: Mutex<Result<ArtifactList, String>>,
    detail_replies: Mutex<HashMap<(u64, u32), Result<ArtifactDetailPage, String>>>,
    list_reads: AtomicUsize,
    detail_reads: AtomicUsize,
    image_reads: Mutex<Vec<String>>,
    image_bytes: Vec<u8>,
}

impl ArtifactTestServices {
    fn sample() -> Self {
        let md_v3 = format!(
            "# Visual Walkthrough\n\nUpdated capture for current head.\n\n![Shot]({ATTACHMENT_URL})\n\n![External]({EXTERNAL_URL})\n"
        );
        let md_v2 = "# Visual Walkthrough\n\nSecond capture on previous commit.\n".to_string();
        let md_v1 = "# Visual Walkthrough\n\nInitial capture on previous commit.\n".to_string();
        let html_body = "<!doctype html><html><body><script>alert('xss')</script><h1>Interactive</h1></body></html>";

        let md_summary = ArtifactSummary {
            id: 101,
            number: 1,
            kind: ArtifactKind::Generic,
            name: "visual-walkthrough.md".into(),
            body: Some(Arc::from(md_v3.as_str())),
            body_bytes: md_v3.len(),
            body_truncated: false,
            commit_oid: Some(HEAD_OID.into()),
            creator: Some("alice".into()),
            updated_by: Some("alice".into()),
            created_at: "2026-12-19T03:00:00Z".into(),
            updated_at: "2026-12-19T03:15:00Z".into(),
        };
        let html_summary = ArtifactSummary {
            id: 102,
            number: 5,
            kind: ArtifactKind::EmbeddedHtml,
            name: "Visual Diff".into(),
            body: Some(Arc::from(html_body)),
            body_bytes: 1_066_770,
            body_truncated: true,
            commit_oid: Some(PREV_OID.into()),
            creator: Some("github-actions[bot]".into()),
            updated_by: Some("github-actions[bot]".into()),
            created_at: "2026-12-19T02:00:00Z".into(),
            updated_at: "2026-12-19T02:30:00Z".into(),
        };

        let mut details = HashMap::new();
        details.insert(
            (1, 1),
            Ok(ArtifactDetailPage {
                artifact: md_summary.clone(),
                versions: vec![
                    ArtifactVersion {
                        version: 3,
                        name: "visual-walkthrough.md".into(),
                        body: Some(Arc::from(md_v3.as_str())),
                        body_bytes: md_v3.len(),
                        body_truncated: false,
                        commit_oid: Some(HEAD_OID.into()),
                        actor: Some("alice".into()),
                        created_at: "2026-12-19T03:15:00Z".into(),
                    },
                    ArtifactVersion {
                        version: 2,
                        name: "visual-walkthrough.md".into(),
                        body: Some(Arc::from(md_v2.as_str())),
                        body_bytes: md_v2.len(),
                        body_truncated: false,
                        commit_oid: Some(PREV_OID.into()),
                        actor: Some("alice".into()),
                        created_at: "2026-12-19T03:10:00Z".into(),
                    },
                ],
                page: 1,
                has_next_page: true,
            }),
        );
        details.insert(
            (1, 2),
            Ok(ArtifactDetailPage {
                artifact: md_summary.clone(),
                versions: vec![ArtifactVersion {
                    version: 1,
                    name: "visual-walkthrough.md".into(),
                    body: Some(Arc::from(md_v1.as_str())),
                    body_bytes: md_v1.len(),
                    body_truncated: false,
                    commit_oid: Some(PREV_OID.into()),
                    actor: Some("alice".into()),
                    created_at: "2026-12-19T03:00:00Z".into(),
                }],
                page: 2,
                has_next_page: false,
            }),
        );
        details.insert(
            (5, 1),
            Ok(ArtifactDetailPage {
                artifact: html_summary.clone(),
                versions: vec![
                    ArtifactVersion {
                        version: 2,
                        name: "Visual Diff".into(),
                        body: Some(Arc::from(html_body)),
                        body_bytes: 1_066_770,
                        body_truncated: true,
                        commit_oid: Some(PREV_OID.into()),
                        actor: Some("github-actions[bot]".into()),
                        created_at: "2026-12-19T02:30:00Z".into(),
                    },
                    ArtifactVersion {
                        version: 1,
                        name: "Visual Diff".into(),
                        body: Some(Arc::from(html_body)),
                        body_bytes: 900_000,
                        body_truncated: true,
                        commit_oid: None,
                        actor: Some("github-actions[bot]".into()),
                        created_at: "2026-12-19T02:00:00Z".into(),
                    },
                ],
                page: 1,
                has_next_page: false,
            }),
        );

        Self {
            list_reply: Mutex::new(Ok(ArtifactList {
                items: vec![md_summary, html_summary],
                truncated: false,
            })),
            detail_replies: Mutex::new(details),
            list_reads: AtomicUsize::new(0),
            detail_reads: AtomicUsize::new(0),
            image_reads: Mutex::new(Vec::new()),
            image_bytes: tiny_png(),
        }
    }
}

impl WorkbenchServices for ArtifactTestServices {
    fn pr_artifacts(
        &self,
        _: &RemoteTarget,
        _: Cancellation,
    ) -> Result<ArtifactList, ServiceError> {
        self.list_reads.fetch_add(1, Ordering::SeqCst);
        self.list_reply
            .lock()
            .unwrap()
            .clone()
            .map_err(ServiceError::from)
    }

    fn pr_artifact_detail(
        &self,
        _: &RemoteTarget,
        number: u64,
        page: u32,
        _: Cancellation,
    ) -> Result<ArtifactDetailPage, ServiceError> {
        self.detail_reads.fetch_add(1, Ordering::SeqCst);
        self.detail_replies
            .lock()
            .unwrap()
            .get(&(number, page))
            .cloned()
            .unwrap_or_else(|| Err("missing detail fixture".into()))
            .map_err(ServiceError::from)
    }

    fn artifact_image_access(
        &self,
        current: &Arc<Snapshot>,
        body: &Arc<str>,
        source: &Source,
    ) -> Access {
        match source.artifact_address(current, body) {
            Some(url) if url == ATTACHMENT_URL => Access::Attachment,
            Some(url) if url == EXTERNAL_URL => Access::Load {
                host: "cdn.example.org".into(),
                source: source.clone(),
            },
            _ => Access::Blocked,
        }
    }

    fn read_artifact_image(
        &self,
        current: &Arc<Snapshot>,
        body: &Arc<str>,
        source: &Source,
        load: Option<Access>,
        _: Cancellation,
    ) -> Result<Vec<u8>, Failure> {
        let url = source
            .artifact_address(current, body)
            .ok_or(Failure::Blocked)?
            .to_string();
        match self.artifact_image_access(current, body, source) {
            Access::Attachment => {
                self.image_reads.lock().unwrap().push(url);
                Ok(self.image_bytes.clone())
            }
            prompt @ Access::Load { .. } if load.as_ref() == Some(&prompt) => {
                self.image_reads.lock().unwrap().push(url);
                Ok(self.image_bytes.clone())
            }
            Access::Load { .. } => Err(Failure::ConsentRequired),
            Access::Blocked => Err(Failure::Blocked),
        }
    }

    fn open(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        panic!("unexpected open")
    }
    fn preview(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        Ok(Opened {
            snapshot: github_snapshot(396, HEAD_OID),
            drafts: vec![],
            view: SavedView::default(),
        })
    }
    fn save_draft(&self, _: Draft) -> Result<u64, ServiceError> {
        panic!("unexpected write")
    }
    fn discard_draft(&self, _: DraftId, _: u64) -> Result<(), ServiceError> {
        Ok(())
    }
    fn save_view(&self, _: &SnapshotId, _: SavedView) -> Result<(), ServiceError> {
        Ok(())
    }
    fn recent(&self) -> Result<Vec<RecentSession>, ServiceError> {
        Ok(vec![])
    }
    fn prepare(
        &self,
        _: &SnapshotId,
        _: Vec<Draft>,
        _: Verdict,
        _: String,
    ) -> Result<PreparedReview, ServiceError> {
        panic!("unexpected prepare")
    }
    fn publish(&self, _: PreparedReview) -> Result<OutboxEntry, ServiceError> {
        panic!("unexpected publish")
    }
    fn outbox(&self) -> Result<Vec<OutboxEntry>, ServiceError> {
        Ok(vec![])
    }
    fn reconcile(&self, _: OperationId) -> Result<OutboxEntry, ServiceError> {
        panic!("unexpected reconcile")
    }
    fn export(&self, _: ContextExport, _: PathBuf) -> Result<(), ServiceError> {
        panic!("unexpected export")
    }
    fn writes_enabled(&self) -> bool {
        false
    }
    fn fresh_id(&self) -> String {
        "artifact-test".into()
    }
}

fn settle(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    window.render_frame(cx);
    window.render_frame(cx);
}

fn setup(
    services: Arc<ArtifactTestServices>,
    snapshot: Snapshot,
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (app, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(1400.), px(900.)));
    visual.update(|window, cx| {
        window.activate_window();
        cx.set_global(OpenedReviews::default());
        app.update(cx, |a, cx| {
            a.services = services;
            a.inspector_visible = true;
            a.install(
                Opened {
                    snapshot,
                    drafts: vec![],
                    view: SavedView::default(),
                },
                vec![],
                cx,
            );
        });
    });
    visual.run_until_parked();
    visual.update(settle);
    (app, visual)
}

#[gpui_kit::test]
fn show_artifacts_is_unavailable_outside_github_pull_requests(cx: &mut TestAppContext) {
    let mut gitlab = github_snapshot(396, HEAD_OID);
    gitlab.remote.as_mut().unwrap().provider = ProviderId::GITLAB;
    let mut compare = github_snapshot(0, HEAD_OID);
    compare.remote.as_mut().unwrap().compare = Some(CompareRefs {
        base: "main".into(),
        head: "topic".into(),
        direct: false,
    });
    for (snapshot, home) in [
        (local_snapshot(), false),
        (gitlab, false),
        (compare, false),
        (github_snapshot(396, HEAD_OID), true),
    ] {
        let services = Arc::new(ArtifactTestServices::sample());
        let (app, visual) = setup(services.clone(), snapshot, cx);
        visual.update(|window, cx| {
            app.update(cx, |a, cx| {
                a.command(Command::Inspector, window, cx);
                if home {
                    a.enter_home(window, cx);
                }
                a.command(Command::Palette, window, cx);
                a.palette_input.update(cx, |input, cx| {
                    input.set_value("Show Artifacts", window, cx)
                });
                assert!(a.palette_matches(cx).is_empty());
                assert!(a.command_blocked(Command::ShowArtifacts).is_some());
                a.command(Command::Cancel, window, cx);
                a.command(Command::ShowArtifacts, window, cx);
                assert!(!a.inspector_visible);
                assert_ne!(a.context_kind, ContextKind::Artifacts);
            });
        });
        visual.run_until_parked();
        assert_eq!(services.list_reads.load(Ordering::SeqCst), 0);
    }
}

#[gpui_kit::test]
fn show_artifacts_from_palette_opens_and_focuses_the_overview_and_loads_once(
    cx: &mut TestAppContext,
) {
    let services = Arc::new(ArtifactTestServices::sample());
    let (app, visual) = setup(services.clone(), github_snapshot(396, HEAD_OID), cx);
    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.command(Command::Inspector, window, cx);
            assert!(!a.inspector_visible);
            a.command(Command::Palette, window, cx);
            a.palette_input.update(cx, |input, cx| {
                input.set_value("Show Artifacts", window, cx)
            });
        });
        settle(window, cx);
        assert!(matches!(app.read(cx).artifacts.list, Load::NotLoaded));
        window.press("enter", cx);
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        settle(window, cx);
        let a = app.read(cx);
        assert_eq!(a.panel, Panel::None);
        assert!(a.inspector_visible);
        assert_eq!(a.context_kind, ContextKind::Artifacts);
        assert!(a.context_selector.is_focused(window));
        assert!(matches!(a.artifacts.list, Load::Loaded(_)));
    });
    assert_eq!(services.list_reads.load(Ordering::SeqCst), 1);
    assert_eq!(services.detail_reads.load(Ordering::SeqCst), 1);
}

#[gpui_kit::test]
fn artifacts_tab_only_appears_for_github_prs_and_loads_lazily(cx: &mut TestAppContext) {
    let services = Arc::new(ArtifactTestServices::sample());
    let (app, visual) = setup(services.clone(), local_snapshot(), cx);
    visual.update(|_, cx| {
        let kinds = app.read(cx).available_kinds();
        assert!(!kinds.contains(&ContextKind::Artifacts));
    });

    visual.update(|_, cx| {
        app.update(cx, |a, cx| {
            a.install(
                Opened {
                    snapshot: github_snapshot(396, HEAD_OID),
                    drafts: vec![],
                    view: SavedView::default(),
                },
                vec![],
                cx,
            );
        });
    });
    visual.run_until_parked();
    visual.update(settle);

    visual.update(|_, cx| {
        let a = app.read(cx);
        assert!(a.available_kinds().contains(&ContextKind::Artifacts));
        assert!(matches!(a.artifacts.list, Load::NotLoaded));
    });
    assert_eq!(services.list_reads.load(Ordering::SeqCst), 0);

    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.choose_kind(ContextKind::Artifacts, window, cx);
        });
    });
    visual.run_until_parked();
    visual.update(settle);

    assert_eq!(services.list_reads.load(Ordering::SeqCst), 1);
    assert_eq!(services.detail_reads.load(Ordering::SeqCst), 1);
    visual.update(|_, cx| {
        let a = app.read(cx);
        assert_eq!(a.artifacts.selected_number, Some(1));
        assert_eq!(a.artifacts.selected_version, Some(3));
        assert_eq!(a.kind_count(ContextKind::Artifacts), Some(2));
    });
}

#[gpui_kit::test]
fn activating_an_artifact_reaches_its_revisions_below_a_long_list(cx: &mut TestAppContext) {
    let services = Arc::new(ArtifactTestServices::sample());
    {
        let mut reply = services.list_reply.lock().unwrap();
        let items = &mut reply.as_mut().unwrap().items;
        for number in 10..24 {
            items.push(ArtifactSummary {
                number,
                ..items[0].clone()
            });
        }
        let mut details = services.detail_replies.lock().unwrap();
        let page = details.get_mut(&(1, 1)).unwrap().as_mut().unwrap();
        page.versions[1].commit_oid = Some(HEAD_OID.into());
    }
    let (app, visual) = setup(services.clone(), github_snapshot(396, HEAD_OID), cx);
    visual.simulate_resize(size(px(640.), px(560.)));
    visual.update(|w, cx| app.update(cx, |a, cx| a.choose_kind(ContextKind::Artifacts, w, cx)));
    visual.run_until_parked();
    visual.update(|w, cx| {
        settle(w, cx);
        assert!(!w.find(("artifact-detail", 1u64)).visible());
        w.click(("artifact-row", 1u64), cx);
        settle(w, cx);
        let detail = w.find(("artifact-detail", 1u64));
        assert!(detail.visible());
        assert_eq!(detail.label(), Some("#1 visual-walkthrough.md"));
        assert_eq!(detail.focused(), Some(true));
        w.press("tab", cx);
        let first = w.find(("artifact-rev-btn", 3u64));
        let next = w.find(("artifact-rev-btn", 2u64));
        assert_eq!(first.focused(), Some(true));
        assert_eq!(first.bounds().top(), next.bounds().top());
        w.press("tab", cx);
        w.press("enter", cx);
        assert_eq!(app.read(cx).artifacts.selected_version, Some(2));
    });
    assert_eq!(services.detail_reads.load(Ordering::SeqCst), 1);
}

#[gpui_kit::test]
fn artifacts_revisions_shared_sha_pagination_and_bounded_diff(cx: &mut TestAppContext) {
    let services = Arc::new(ArtifactTestServices::sample());
    let (app, visual) = setup(services.clone(), github_snapshot(396, HEAD_OID), cx);

    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.choose_kind(ContextKind::Artifacts, window, cx);
        });
    });
    visual.run_until_parked();
    visual.update(settle);

    // Select v2 explicitly, then load page 2 (which adds v1 with same SHA as v2).
    visual.update(|_, cx| {
        app.update(cx, |a, cx| {
            a.select_artifact_version(2, cx);
            a.load_more_artifact_versions(cx);
        });
    });
    visual.run_until_parked();
    visual.update(settle);

    visual.update(|_, cx| {
        let a = app.read(cx);
        // Explicit historical selection preserved across pagination.
        assert_eq!(a.artifacts.selected_version, Some(2));
        let Load::Loaded(detail) = &a.artifacts.detail else {
            panic!("expected loaded detail");
        };
        assert_eq!(
            detail
                .versions
                .iter()
                .map(|v| v.version)
                .collect::<Vec<_>>(),
            vec![3, 2, 1]
        );
        assert!(!detail.has_next_page);
    });

    // Toggle textual diff comparing v1 to v2.
    visual.update(|_, cx| {
        app.update(cx, |a, cx| {
            a.artifacts.compare_previous = true;
            cx.notify();
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        settle(window, cx);
        let summary = window
            .find(("artifact-diff-summary", 2u64))
            .label()
            .unwrap()
            .to_owned();
        assert!(summary.contains("Comparing v1 to v2"), "{summary}");
    });
}

#[gpui_kit::test]
fn embedded_html_artifact_shows_inert_source_and_opens_canonical_url(cx: &mut TestAppContext) {
    let services = Arc::new(ArtifactTestServices::sample());
    let (app, visual) = setup(services.clone(), github_snapshot(396, HEAD_OID), cx);

    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.choose_kind(ContextKind::Artifacts, window, cx);
        });
    });
    visual.run_until_parked();
    visual.update(settle);

    visual.update(|_, cx| {
        app.update(cx, |a, cx| {
            a.select_artifact(5, cx);
        });
    });
    visual.run_until_parked();
    visual.update(settle);

    // Select older version v1 to confirm historical caveat & inert source render.
    visual.update(|_, cx| {
        app.update(cx, |a, cx| {
            a.select_artifact_version(1, cx);
            a.artifacts.show_html_source = true;
            cx.notify();
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        settle(window, cx);
        let historical = window
            .find(("artifact-html-historical", 5u64))
            .label()
            .unwrap()
            .to_owned();
        assert!(
            historical.contains("latest revision"),
            "unexpected historical note: {historical}"
        );
        assert!(window.try_find(("artifact-html-source", 5u64)).is_some());

        window.click("artifact-open-github", cx);
        settle(window, cx);
    });
    visual.run_until_parked();

    visual.update(|_, cx| {
        let opened = cx.global::<OpenedReviews>().0.borrow();
        assert_eq!(
            opened.as_slice(),
            ["https://github.com/org/repo/pull/396/artifacts/5"]
        );
    });
}

#[gpui_kit::test]
fn artifact_images_auto_load_attachments_and_require_consent_for_external_hosts(
    cx: &mut TestAppContext,
) {
    let services = Arc::new(ArtifactTestServices::sample());
    let (app, visual) = setup(services.clone(), github_snapshot(396, HEAD_OID), cx);

    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.choose_kind(ContextKind::Artifacts, window, cx);
        });
    });
    visual.run_until_parked();
    visual.update(settle);
    visual.run_until_parked();
    visual.update(settle);

    // Only the GitHub attachment should have auto-loaded once, not cdn.example.org.
    assert_eq!(
        services.image_reads.lock().unwrap().as_slice(),
        [ATTACHMENT_URL]
    );

    let (att_idx, ext_idx) = visual.update(|_, cx| {
        let media = app
            .read(cx)
            .media
            .artifact_media
            .as_ref()
            .expect("artifact media projected");
        let att = media
            .description
            .parts
            .iter()
            .enumerate()
            .find_map(|(i, p)| match p {
                crate::media::Part::Image(occ) if occ.access == Access::Attachment => Some(i),
                _ => None,
            })
            .expect("attachment image occurrence");
        let ext = media
            .description
            .parts
            .iter()
            .enumerate()
            .find_map(|(i, p)| match p {
                crate::media::Part::Image(occ) if matches!(occ.access, Access::Load { .. }) => {
                    Some(i)
                }
                _ => None,
            })
            .expect("external image occurrence");
        (att, ext)
    });

    // Clicking the ready attachment screenshot opens the fitted image viewer,
    // and Escape closes it and returns focus to the card.
    visual.update(|window, cx| {
        window.click(("description-image", att_idx), cx);
        settle(window, cx);
        assert!(matches!(
            app.read(cx).media.viewer,
            Some(crate::media::ViewerAt::Artifact(_, idx)) if idx == att_idx
        ));
        assert!(app.read(cx).media.viewer_focus.is_focused(window));
        app.update(cx, |a, cx| a.close_viewer(window, cx));
        settle(window, cx);
        assert!(app.read(cx).media.viewer.is_none());
    });

    // An interrupted pointer press across a menu dismissal must NOT authorize external load.
    let ext_center = visual.update(|window, _| {
        window
            .find(("description-action", ext_idx))
            .bounds()
            .center()
    });
    visual.simulate_mouse_down(ext_center, gpui_kit::MouseButton::Left, Default::default());
    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.toggle_context_menu(window, cx);
            a.toggle_context_menu(window, cx);
        });
        settle(window, cx);
    });
    visual.simulate_mouse_up(ext_center, gpui_kit::MouseButton::Left, Default::default());
    visual.run_until_parked();
    assert_eq!(
        services.image_reads.lock().unwrap().as_slice(),
        [ATTACHMENT_URL]
    );

    // An uninterrupted click on the Load button grants consent and fetches cdn.example.org.
    visual.update(|window, cx| {
        window.click(("description-action", ext_idx), cx);
        settle(window, cx);
    });
    visual.run_until_parked();
    visual.update(settle);

    assert_eq!(
        services.image_reads.lock().unwrap().as_slice(),
        [ATTACHMENT_URL, EXTERNAL_URL]
    );
}

#[gpui_kit::test]
fn comparison_mode_suspends_hidden_images_and_discloses_prefix_truncation(cx: &mut TestAppContext) {
    let services = Arc::new(ArtifactTestServices::sample());
    let shared: String = (0..diffz_core::pr_artifacts::MAX_DIFF_SIDE_LINES)
        .map(|i| format!("shared line {i}\n"))
        .collect();
    let v2_long = format!("{shared}tail-v2\n");
    let v1_long = format!("{shared}tail-v1\n");

    let (app, visual) = setup(services.clone(), github_snapshot(396, HEAD_OID), cx);
    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.choose_kind(ContextKind::Artifacts, window, cx);
        });
    });
    visual.run_until_parked();
    visual.update(settle);
    visual.run_until_parked();

    // Verify rendered mode has active visible artifact image demand.
    visual.update(|_, cx| {
        let media = app
            .read(cx)
            .media
            .artifact_media
            .as_ref()
            .expect("artifact media");
        assert!(!media.description.visible.is_empty());
    });

    // Entering comparison mode withdraws hidden image demand.
    visual.update(|window, cx| {
        app.update(cx, |a, cx| a.toggle_artifact_compare(cx));
        settle(window, cx);
        let media = app
            .read(cx)
            .media
            .artifact_media
            .as_ref()
            .expect("artifact media");
        assert!(media.description.visible.is_empty());
    });

    // Replace loaded versions with >400-line bodies differing only after line 400.
    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            if let Load::Loaded(detail) = &mut a.artifacts.detail {
                detail.versions[0].body = Some(Arc::from(v2_long.as_str()));
                detail.versions[0].body_bytes = v2_long.len();
                detail.versions[1].body = Some(Arc::from(v1_long.as_str()));
                detail.versions[1].body_bytes = v1_long.len();
            }
            cx.notify();
        });
        settle(window, cx);
        let notice = window
            .find(("artifact-diff-truncated-identical", 3u64))
            .label()
            .unwrap()
            .to_owned();
        assert!(notice.contains("later lines were not compared"), "{notice}");
    });
}

#[gpui_kit::test]
fn artifact_error_shows_warning_and_home_preserves_loaded_artifacts(cx: &mut TestAppContext) {
    let services = Arc::new(ArtifactTestServices::sample());
    *services.list_reply.lock().unwrap() = Err(
        "Pull request artifacts are not available for this pull request or GitHub host.".into(),
    );
    let (app, visual) = setup(services.clone(), github_snapshot(402, HEAD_OID), cx);

    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.choose_kind(ContextKind::Artifacts, window, cx);
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        settle(window, cx);
        let status = window.find("artifacts-status").label().unwrap().to_owned();
        assert!(status.contains("not available"), "{status}");
    });

    // Now succeed on retry, go Home, and return: loaded list should survive without refetching.
    *services.list_reply.lock().unwrap() = Ok(ArtifactList {
        items: vec![],
        truncated: false,
    });
    visual.update(|_, cx| {
        app.update(cx, |a, cx| {
            a.load_artifacts(true, cx);
        });
    });
    visual.run_until_parked();
    assert_eq!(services.list_reads.load(Ordering::SeqCst), 2);

    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.enter_home(window, cx);
            a.showing_home = false;
            cx.notify();
        });
    });
    visual.run_until_parked();
    visual.update(settle);
    // No extra fetch after returning from Home when list was already loaded.
    assert_eq!(services.list_reads.load(Ordering::SeqCst), 2);
}

#[gpui_kit::test]
fn trimmed_predecessor_clears_comparison_mode_and_projects_markdown(cx: &mut TestAppContext) {
    let services = Arc::new(ArtifactTestServices::sample());
    let (app, visual) = setup(services.clone(), github_snapshot(396, HEAD_OID), cx);

    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.choose_kind(ContextKind::Artifacts, window, cx);
        });
    });
    visual.run_until_parked();
    visual.update(settle);

    // Load page 2 (adds v1), then simulate v1's body having been trimmed by budget.
    visual.update(|_, cx| {
        app.update(cx, |a, cx| {
            a.load_more_artifact_versions(cx);
        });
    });
    visual.run_until_parked();
    visual.update(|_, cx| {
        app.update(cx, |a, cx| {
            if let Load::Loaded(detail) = &mut a.artifacts.detail
                && let Some(v1) = detail.versions.iter_mut().find(|v| v.version == 1)
            {
                v1.body = None;
                v1.body_truncated = true;
            }
            a.toggle_artifact_compare(cx);
            assert!(a.artifacts.compare_previous);
            // Switching to v2 whose predecessor v1 lacks a body must clear compare mode.
            a.select_artifact_version(2, cx);
            assert!(!a.artifacts.compare_previous);
        });
    });
    visual.run_until_parked();
    visual.update(settle);
    visual.run_until_parked();

    visual.update(|_, cx| {
        let a = app.read(cx);
        assert!(!a.artifacts.compare_previous);
        let media = a
            .media
            .artifact_media
            .as_ref()
            .expect("v2 markdown should project after compare mode clears");
        assert_eq!(media.version, 2);
        assert!(!media.description.parts.is_empty());
    });
}

#[gpui_kit::test]
fn manual_external_load_syncs_visible_demand_and_refresh_recovers_viewer_focus(
    cx: &mut TestAppContext,
) {
    let services = Arc::new(ArtifactTestServices::sample());
    // Replace v3 with ONLY an external image so `description.visible` starts empty.
    let ext_only = format!("# External Only\n\n![External]({EXTERNAL_URL})\n");
    {
        let mut details = services.detail_replies.lock().unwrap();
        if let Some(Ok(page)) = details.get_mut(&(1, 1)) {
            page.versions[0].body = Some(Arc::from(ext_only.as_str()));
            page.versions[0].body_bytes = ext_only.len();
        }
    }

    let (app, visual) = setup(services.clone(), github_snapshot(396, HEAD_OID), cx);
    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.choose_kind(ContextKind::Artifacts, window, cx);
        });
    });
    visual.run_until_parked();
    visual.update(settle);
    visual.run_until_parked();

    let ext_idx = visual.update(|_, cx| {
        let media = app
            .read(cx)
            .media
            .artifact_media
            .as_ref()
            .expect("artifact media");
        assert!(media.description.visible.is_empty());
        media
            .description
            .parts
            .iter()
            .enumerate()
            .find_map(|(i, p)| match p {
                crate::media::Part::Image(occ) if matches!(occ.access, Access::Load { .. }) => {
                    Some(i)
                }
                _ => None,
            })
            .expect("external image")
    });

    // Approving the external image records it in `description.visible` immediately,
    // so entering comparison mode before the next layout withdraws it cleanly.
    visual.update(|window, cx| {
        window.click(("description-action", ext_idx), cx);
        let media = app
            .read(cx)
            .media
            .artifact_media
            .as_ref()
            .expect("artifact media");
        assert!(media.description.visible.contains(&ext_idx));
        app.update(cx, |a, cx| a.toggle_artifact_compare(cx));
        let media = app
            .read(cx)
            .media
            .artifact_media
            .as_ref()
            .expect("artifact media");
        assert!(media.description.visible.is_empty());
    });

    // Leave comparison mode, let the approved image decode, open the artifact viewer,
    // and verify a same-snapshot refresh returns focus to `context_selector`.
    visual.update(|window, cx| {
        app.update(cx, |a, cx| a.toggle_artifact_compare(cx));
        settle(window, cx);
    });
    visual.run_until_parked();
    visual.update(settle);
    visual.run_until_parked();

    visual.update(|window, cx| {
        window.click(("description-image", ext_idx), cx);
        settle(window, cx);
        assert!(matches!(
            app.read(cx).media.viewer,
            Some(crate::media::ViewerAt::Artifact(_, idx)) if idx == ext_idx
        ));
        assert!(app.read(cx).media.viewer_focus.is_focused(window));
        let id = app.read(cx).active.as_ref().unwrap().snapshot.id.clone();
        app.update(cx, |a, cx| {
            a.open(OpenRequest::Resume(id), true, cx);
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        settle(window, cx);
        assert!(app.read(cx).media.viewer.is_none());
        assert!(app.read(cx).context_selector.is_focused(window));
    });
}
