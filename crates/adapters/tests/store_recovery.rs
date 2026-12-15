use diffz_adapters::store::Store;
use diffz_core::{
    domain::*,
    home::{HomeSettings, LaunchBehavior},
    patch::{ParseLimits, parse_patch},
    review_details::{BlameRead, Blamed, releases_key},
};
fn snapshot() -> Snapshot {
    Snapshot::new(
        "test".into(),
        parse_patch(
            b"diff --git a/a.md b/a.md\n--- a/a.md\n+++ b/a.md\n@@ -1 +1 @@\n-old\n+new\n",
            ParseLimits::default(),
        )
        .unwrap(),
        None,
        vec![],
    )
}
fn draft(s: &Snapshot) -> Draft {
    Draft {
        id: DraftId("d".into()),
        snapshot: s.id.clone(),
        file: s.patch.files[0].id.clone(),
        side: Side::Right,
        start_line: 1,
        line: 1,
        file_level: false,
        body: "keep me".into(),
        version: 2,
        saved_version: 0,
        published: false,
    }
}
#[test]
fn restart_preserves_draft() {
    let d = tempfile::tempdir().unwrap();
    let s = snapshot();
    {
        let db = Store::open(d.path()).unwrap();
        db.put_snapshot(&s).unwrap();
        assert_eq!(db.save_draft(draft(&s)).unwrap(), 2);
    }
    let db = Store::open(d.path()).unwrap();
    let ds = db.drafts(&s.id).unwrap();
    assert_eq!(ds[0].body, "keep me");
    assert!(ds[0].is_saved());
}
#[test]
fn stale_save_cannot_overwrite_new() {
    let d = tempfile::tempdir().unwrap();
    let db = Store::open(d.path()).unwrap();
    let s = snapshot();
    db.put_snapshot(&s).unwrap();
    db.save_draft(draft(&s)).unwrap();
    let mut old = draft(&s);
    old.version = 1;
    old.body = "stale".into();
    assert!(db.save_draft(old).is_err());
    assert_eq!(db.drafts(&s.id).unwrap()[0].body, "keep me");
}
#[test]
fn same_version_different_body_is_rejected() {
    let d = tempfile::tempdir().unwrap();
    let db = Store::open(d.path()).unwrap();
    let s = snapshot();
    db.put_snapshot(&s).unwrap();
    db.save_draft(draft(&s)).unwrap();
    let mut bad = draft(&s);
    bad.body = "different".into();
    assert!(db.save_draft(bad).is_err());
}
#[test]
fn one_writer_only() {
    let d = tempfile::tempdir().unwrap();
    let _a = Store::open(d.path()).unwrap();
    assert!(Store::open(d.path()).is_err());
}
#[test]
fn forged_snapshot_identity_is_rejected() {
    let d = tempfile::tempdir().unwrap();
    let db = Store::open(d.path()).unwrap();
    let mut s = snapshot();
    s.id = SnapshotId("spoof".into());
    assert!(db.put_snapshot(&s).is_err());
}
#[test]
fn settings_are_global_and_survive_restart() {
    let d = tempfile::tempdir().unwrap();
    {
        let db = Store::open(d.path()).unwrap();
        assert_eq!(db.settings().unwrap(), Settings::default());
        db.save_settings(&Settings {
            split: true,
            wrap: Some(false),
            font_size: 15.0,
            dark: false,
            theme: Some("tokyo-night".into()),
            file_icon_color: FileIconColor::Never,
            motion: Motion::Natural,
            rich: false,
            rich_inline: false,
            saved_replies: Vec::new(),
            lenses_off: ["flagger".to_string()].into(),
            ..Default::default()
        })
        .unwrap();
    }
    let db = Store::open(d.path()).unwrap();
    let s = db.settings().unwrap();
    assert!(s.split && !s.dark);
    assert_eq!(s.wrap, Some(false));
    assert_eq!(s.font_size, 15.0);
    assert_eq!(s.theme, Some("tokyo-night".into()));
    assert_eq!(s.file_icon_color, FileIconColor::Never);
    assert_eq!(s.motion, Motion::Natural);
    assert!(s.lenses_off.contains("flagger"));
}

#[test]
fn missing_or_unknown_choices_default_only_their_own_setting_across_restart() {
    use FileIconColor::{Always, Never, Selected};
    use LaunchBehavior::{AlwaysHome, HomeAfter24h, ResumeLast};

    for (color, launch, motion, expected_color, expected_launch) in [
        (
            Some("future"),
            Some("resume_last"),
            None,
            Selected,
            ResumeLast,
        ),
        (Some("never"), Some("future"), None, Never, AlwaysHome),
        (None, Some("home_after24h"), None, Selected, HomeAfter24h),
        (Some("always"), None, None, Always, AlwaysHome),
        (
            Some("never"),
            Some("resume_last"),
            Some("future"),
            Never,
            ResumeLast,
        ),
    ] {
        let mut data = serde_json::json!({
            "theme": "ocean", "rich": false, "home": {"show_gitlab": false}
        });
        if let Some(color) = color {
            data["file_icon_color"] = color.into();
        }
        if let Some(launch) = launch {
            data["home"]["launch"] = launch.into();
        }
        if let Some(motion) = motion {
            data["motion"] = motion.into();
        }
        let dir = tempfile::tempdir().unwrap();
        let db = Store::open(dir.path()).unwrap();
        rusqlite::Connection::open(dir.path().join("review.sqlite3"))
            .unwrap()
            .execute(
                "INSERT INTO settings(key,data) VALUES('reader',?1)",
                [data.to_string()],
            )
            .unwrap();
        let mut settings = db.settings().unwrap();
        assert_eq!(
            settings,
            Settings {
                theme: Some("ocean".into()),
                rich: false,
                file_icon_color: expected_color,
                motion: Motion::Snappy,
                home: HomeSettings {
                    show_gitlab: false,
                    launch: expected_launch,
                    ..Default::default()
                },
                ..Default::default()
            },
            "{data}"
        );
        settings.split = true;
        db.save_settings(&settings).unwrap();
        drop(db);
        assert_eq!(
            Store::open(dir.path()).unwrap().settings().unwrap(),
            settings
        );
    }
}

#[test]
fn blame_rows_leave_snapshot_blob_unchanged_and_survive_restart() {
    let d = tempfile::tempdir().unwrap();
    let s = snapshot();
    let key = releases_key(&s.overview.releases);
    let mut found = BlameRead::new();
    found.insert(
        "a.md".into(),
        Some(vec![Blamed {
            start: 1,
            end: 1,
            release: 0,
            commit: "abc".into(),
        }]),
    );
    found.insert("unavailable.md".into(), None);
    {
        let db = Store::open(d.path()).unwrap();
        db.put_snapshot(&s).unwrap();
        let conn = rusqlite::Connection::open(d.path().join("review.sqlite3")).unwrap();
        let before: Vec<u8> = conn
            .query_row("SELECT data FROM snapshots WHERE id=?1", [&s.id.0], |r| {
                r.get(0)
            })
            .unwrap();
        db.save_blame(&s.id, &key, &found).unwrap();
        let after: Vec<u8> = conn
            .query_row("SELECT data FROM snapshots WHERE id=?1", [&s.id.0], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(after, before);
    }
    let db = Store::open(d.path()).unwrap();
    let loaded = db.snapshot(&s.id).unwrap();
    assert_eq!(
        loaded.overview.blame["a.md"].as_ref().unwrap()[0].commit,
        "abc"
    );
    assert!(!loaded.overview.blame.contains_key("unavailable.md"));
    db.save_blame(&s.id, "stale-release-list", &found).unwrap();
    assert_eq!(db.snapshot(&s.id).unwrap().overview.blame.len(), 1);
    db.put_snapshot(&s).unwrap();
    assert!(db.snapshot(&s.id).unwrap().overview.blame.is_empty());
}

#[test]
fn embedded_blame_from_an_older_database_remains_readable() {
    let d = tempfile::tempdir().unwrap();
    let mut s = snapshot();
    s.overview.blame.insert(
        "a.md".into(),
        Some(vec![Blamed {
            start: 1,
            end: 1,
            release: 0,
            commit: "legacy".into(),
        }]),
    );
    let db = Store::open(d.path()).unwrap();
    db.put_snapshot(&s).unwrap();
    assert_eq!(
        db.snapshot(&s.id).unwrap().overview.blame["a.md"]
            .as_ref()
            .unwrap()[0]
            .commit,
        "legacy"
    );
}

#[test]
fn repeated_edits_recheck_draft_identity_and_external_snapshot_changes() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(dir.path()).unwrap();
    let s = snapshot();
    db.put_snapshot(&s).unwrap();
    let mut edit = draft(&s);
    db.save_draft(edit.clone()).unwrap();
    edit.version += 1;
    edit.body = "revised".into();
    db.save_draft(edit.clone()).unwrap();
    edit.version += 1;
    let mut changed = edit.clone();
    changed.file_level = true;
    assert!(db.save_draft(changed).is_err());
    let mut changed = edit.clone();
    changed.line += 1;
    assert!(db.save_draft(changed).is_err());
    let mut changed = edit.clone();
    changed.published = true;
    assert!(db.save_draft(changed).is_err());
    let other = rusqlite::Connection::open(dir.path().join("review.sqlite3")).unwrap();
    other
        .execute("UPDATE snapshots SET data='{}' WHERE id=?1", [&s.id.0])
        .unwrap();
    assert!(db.save_draft(edit.clone()).is_err());
    assert_eq!(db.drafts(&s.id).unwrap()[0].version, edit.version - 1);
    db.put_snapshot(&s).unwrap();
    assert_eq!(db.save_draft(edit.clone()).unwrap(), edit.version);
}

#[test]
fn discarded_draft_cannot_authorize_an_invalid_new_range() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(dir.path()).unwrap();
    let s = snapshot();
    db.put_snapshot(&s).unwrap();
    let mut d = draft(&s);
    db.save_draft(d.clone()).unwrap();
    db.discard_draft(&d.id, d.version).unwrap();
    d.start_line = 2;
    d.line = 2;
    d.version += 1;
    assert!(db.save_draft(d).is_err());
    assert!(db.drafts(&s.id).unwrap().is_empty());
}

#[test]
fn first_save_after_resume_detects_external_damage_even_after_view_save() {
    let dir = tempfile::tempdir().unwrap();
    let s = snapshot();
    Store::open(dir.path()).unwrap().put_snapshot(&s).unwrap();
    let db = Store::open(dir.path()).unwrap();
    let loaded = db.snapshot(&s.id).unwrap();
    rusqlite::Connection::open(dir.path().join("review.sqlite3"))
        .unwrap()
        .execute("UPDATE snapshots SET data='{}' WHERE id=?1", [&s.id.0])
        .unwrap();
    db.show_recent(&s.id).unwrap();
    db.save_view(&s.id, &Default::default()).unwrap();
    assert!(db.save_draft(draft(&loaded)).is_err());
    assert!(db.drafts(&s.id).unwrap().is_empty());
}

#[test]
fn unindexable_rows_still_use_the_frozen_patch() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(dir.path()).unwrap();
    let mut patch = snapshot().patch;
    let rows = patch.files[0].hunks[0].rows.make_mut();
    let mut extra = rows[1].clone();
    extra.set_new_line(Some(3));
    rows.push(extra);
    let s = Snapshot::new("gap".into(), patch, None, vec![]);
    db.put_snapshot(&s).unwrap();
    let mut d = draft(&s);
    d.line = 3;
    assert!(db.save_draft(d.clone()).is_err());
    d.start_line = 3;
    db.save_draft(d).unwrap();
}

#[test]
fn pruning_before_first_save_invalidates_the_location() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(dir.path()).unwrap();
    let s = snapshot();
    db.put_snapshot(&s).unwrap();
    assert_eq!(db.prune(0).unwrap(), 1);
    assert!(db.save_draft(draft(&s)).is_err());
    db.put_snapshot(&s).unwrap();
    db.save_draft(draft(&s)).unwrap();
}
