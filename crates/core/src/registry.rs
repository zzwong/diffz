use crate::{
    annotation::{self, Annotation, Annotator},
    domain::Snapshot,
    extension::{self, Extension, ExtensionLanguage, ExtensionThemes, Installed},
    lens::{self, Lens, Report},
    palette,
    revisions::{FileClaim, Request},
    syntax::Span,
};
use std::{
    env,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

pub const HIGHLIGHT_LIMIT: usize = 256 * 1024;

pub trait LanguageProvider: Send + Sync {
    /// May the reader request colors for an adjacent file before selection?
    fn allows_prefetch(&self, _language: &str) -> bool {
        false
    }
    /// Optional provisional colors for the beginning of a large hunk.
    fn preview(
        &self,
        _path: &str,
        _hunk: &crate::patch::Hunk,
        _side: crate::domain::Side,
        _cancel: &AtomicUsize,
    ) -> Option<Vec<(u32, Vec<Span>)>> {
        None
    }
    fn claim(&self, path: &str) -> Option<(&str, u8)>;
    fn highlight(&self, path: &str, source: &str, cancel: &AtomicUsize) -> Option<Vec<Vec<Span>>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeEntry {
    pub label: String,
    pub reference: String,
    pub path: PathBuf,
}

pub trait ThemeSource: Send + Sync {
    fn list(&self) -> Vec<ThemeEntry>;
    fn resolve(&self, reference: &str) -> Option<ThemeEntry>;
}

#[derive(Default, Clone)]
pub struct Registry {
    languages: Vec<Arc<dyn LanguageProvider>>,
    themes: Vec<Arc<dyn ThemeSource>>,
    extensions: Vec<(Extension, Vec<Arc<ExtensionLanguage>>)>,
    problems: Vec<String>,
    annotators: Vec<Arc<dyn Annotator>>,
    file_claims: Vec<Arc<dyn FileClaim>>,
    lenses: Vec<Arc<dyn Lens>>,
    #[cfg(feature = "wasm")]
    components: Vec<Arc<crate::component::CodeAnnotator>>,
}

impl Registry {
    pub fn builtin() -> Self {
        let mut registry = Self::default();
        registry.add_language(Arc::new(crate::syntax::BuiltinGrammars));
        registry.add_annotator(Arc::new(annotation::DiffCheck));
        registry.add_lens(Arc::new(lens::permissions::Permissions));
        for kind in [
            lens::Patch::Noise(vec![]),
            lens::Patch::Moves,
            lens::Patch::Provenance,
        ] {
            registry.add_lens(Arc::new(kind));
        }
        for claim in lens::model::CLAIMS {
            registry.add_file_claim(Arc::new(lens::model::Claim(claim.0)));
        }
        registry.add_theme_source(Arc::new(palette::OmarchyCurrent));
        registry.add_theme_source(Arc::new(palette::ThemeDirectories(palette::theme_dirs())));
        registry
    }

    pub fn set_generated_paths(&mut self, patterns: Vec<String>) {
        if let Some(noise) = self.lenses.iter_mut().find(|l| l.spec().id == "noise") {
            *noise = Arc::new(lens::Patch::Noise(patterns));
        }
    }

    pub fn installed() -> Self {
        let mut registry = Self::builtin();
        registry.add_extensions(extension::discover(&extension::extension_dirs()));
        registry
    }

    pub fn add_extensions(&mut self, installed: Installed) {
        self.problems.extend(installed.problems);
        let mut themes = vec![];
        for ext in installed.extensions {
            let languages: Vec<_> = ext
                .languages
                .iter()
                .map(|l| Arc::new(ExtensionLanguage::new(l)))
                .collect();
            for language in &languages {
                self.languages.push(language.clone());
            }
            themes.extend(ext.themes.iter().cloned());
            for (id, path) in &ext.annotators {
                #[cfg(feature = "wasm")]
                {
                    let annotator = Arc::new(crate::component::CodeAnnotator::new(
                        id.clone(),
                        path.clone(),
                        Default::default(),
                    ));
                    self.components.push(annotator.clone());
                    self.annotators.push(annotator);
                }
                #[cfg(not(feature = "wasm"))]
                self.problems.push(format!(
                    "{id}: this diffz was built without WebAssembly support ({})",
                    path.display()
                ));
            }
            self.extensions.push((ext, languages));
        }
        if !themes.is_empty() {
            self.add_theme_source(Arc::new(ExtensionThemes(themes)));
        }
    }

    pub fn extensions(&self) -> impl Iterator<Item = &Extension> {
        self.extensions.iter().map(|(ext, _)| ext)
    }

    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    pub fn check_extensions(&self) -> Vec<String> {
        let mut out = vec![];
        for (ext, languages) in &self.extensions {
            for (language, provider) in ext.languages.iter().zip(languages) {
                if let Err(e) = provider.check() {
                    out.push(format!("{}: {}: {e}", ext.id, language.name));
                }
            }
        }
        #[cfg(feature = "wasm")]
        for component in &self.components {
            if let Err(e) = component.compile() {
                out.push(format!("{}: {e}", component.id()));
            }
        }
        out
    }

    pub fn add_annotator(&mut self, annotator: Arc<dyn Annotator>) {
        self.annotators.push(annotator);
    }

    pub fn annotate(
        &self,
        snapshot: &Snapshot,
        cancel: &crate::provider::Cancellation,
    ) -> (Vec<Annotation>, Vec<String>) {
        let mut found = vec![];
        let mut problems = vec![];
        for annotator in &self.annotators {
            if cancel.cancelled() {
                break;
            }
            match annotator.annotate(snapshot, cancel) {
                Ok(list) => {
                    let (total, before) = (list.len(), found.len());
                    found.extend(
                        list.into_iter()
                            .filter(|a| annotation::in_snapshot(snapshot, &a.anchor)),
                    );
                    let dropped = total - (found.len() - before);
                    if dropped > 0 {
                        problems.push(format!(
                            "{}: {} outside this review",
                            annotator.id(),
                            crate::plural::count(dropped, "annotation points", "annotations point")
                        ));
                    }
                }
                Err(e) => problems.push(format!("{}: {e}", annotator.id())),
            }
        }
        (found, problems)
    }

    pub fn add_file_claim(&mut self, claim: Arc<dyn FileClaim>) {
        self.file_claims.push(claim);
    }

    /// The changed files each lens with a file half wants read from `snapshot`. A lens that
    /// claims none of them makes no request.
    pub fn file_requests(&self, snapshot: &Snapshot) -> Vec<Request> {
        self.file_claims
            .iter()
            .map(|claim| Request::new(claim.as_ref(), snapshot))
            .filter(|request| !request.files.is_empty())
            .collect()
    }

    pub fn add_lens(&mut self, lens: Arc<dyn Lens>) {
        self.lenses.push(lens);
    }

    pub fn lenses(&self) -> impl Iterator<Item = &dyn Lens> {
        self.lenses.iter().map(|l| l.as_ref())
    }

    /// Runs every lens's patch half, one report per lens in registration order. Switched-off
    /// lenses run too, so switching one on needs no second run.
    pub fn project(
        &self,
        snapshot: &Snapshot,
        cancel: &crate::provider::Cancellation,
    ) -> Vec<Report> {
        self.project_within(snapshot, cancel, lens::ROW_CAP)
    }

    /// Runs the patch half of one lens by id, or `None` when no such lens is registered.
    pub fn project_lens(
        &self,
        id: &str,
        snapshot: &Snapshot,
        cancel: &crate::provider::Cancellation,
    ) -> Option<Report> {
        let rows = lens::rows(snapshot);
        self.lenses
            .iter()
            .find(|l| l.spec().id == id)
            .map(|l| lens::run(l.as_ref(), snapshot, rows, lens::ROW_CAP, cancel))
    }

    fn project_within(
        &self,
        snapshot: &Snapshot,
        cancel: &crate::provider::Cancellation,
        cap: usize,
    ) -> Vec<Report> {
        if self.lenses.is_empty() {
            return vec![];
        }
        let rows = lens::rows(snapshot);
        let mut reports = vec![];
        for l in &self.lenses {
            if cancel.cancelled() {
                break;
            }
            reports.push(lens::run(l.as_ref(), snapshot, rows, cap, cancel));
        }
        reports
    }

    pub fn add_language(&mut self, provider: Arc<dyn LanguageProvider>) {
        self.languages.push(provider);
    }

    pub fn add_theme_source(&mut self, source: Arc<dyn ThemeSource>) {
        self.themes.push(source);
    }

    fn language(&self, path: &str) -> Option<(&dyn LanguageProvider, &str)> {
        let mut best: Option<(&dyn LanguageProvider, &str, u8)> = None;
        for provider in &self.languages {
            if let Some((name, priority)) = provider.claim(path)
                && best.is_none_or(|(_, _, p)| priority > p)
            {
                best = Some((provider.as_ref(), name, priority));
            }
        }
        best.map(|(provider, name, _)| (provider, name))
    }

    pub fn preview_highlights(
        &self,
        path: &str,
        hunk: &crate::patch::Hunk,
        side: crate::domain::Side,
        cancel: &AtomicUsize,
    ) -> Option<Vec<(u32, Vec<Span>)>> {
        self.language(path)?.0.preview(path, hunk, side, cancel)
    }

    pub fn can_prefetch_highlights(&self, path: &str) -> bool {
        self.language(path)
            .is_some_and(|(provider, language)| provider.allows_prefetch(language))
    }

    pub fn language_name(&self, path: &str) -> Option<&str> {
        self.language(path).map(|(_, name)| name)
    }

    pub fn highlight(&self, path: &str, source: &str, cancel: &AtomicUsize) -> Vec<Vec<Span>> {
        let count = source.bytes().filter(|b| *b == b'\n').count() + 1;
        if source.len() > HIGHLIGHT_LIMIT || cancel.load(Ordering::Relaxed) != 0 {
            return vec![vec![]; count];
        }
        self.language(path)
            .and_then(|(provider, _)| provider.highlight(path, source, cancel))
            .unwrap_or_else(|| vec![vec![]; count])
    }

    pub fn themes(&self) -> Vec<ThemeEntry> {
        let mut out: Vec<ThemeEntry> = Vec::new();
        for source in &self.themes {
            for entry in source.list() {
                if !out.iter().any(|e| e.reference == entry.reference) {
                    out.push(entry);
                }
            }
        }
        out
    }

    pub fn resolve_theme(&self, reference: &str) -> Option<ThemeEntry> {
        if reference.starts_with('~') || reference.contains('/') {
            return theme_at_path(reference);
        }
        self.themes.iter().find_map(|s| s.resolve(reference))
    }
}

fn theme_at_path(reference: &str) -> Option<ThemeEntry> {
    let path = match reference.strip_prefix('~') {
        Some(rest) => {
            let home = PathBuf::from(env::var_os("HOME")?);
            if rest.is_empty() {
                home
            } else {
                home.join(rest.trim_start_matches('/'))
            }
        }
        None => PathBuf::from(reference),
    };
    let file = if path.is_dir() {
        crate::theme::theme_file(&path)?
    } else {
        path
    };
    if !file.is_file() {
        return None;
    }
    let reference_path = Path::new(reference);
    let dir = if reference_path
        .file_name()
        .is_some_and(|n| n == "colors.toml" || n == "theme.toml")
    {
        reference_path.parent().unwrap_or(reference_path)
    } else {
        reference_path
    };
    let label = dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(String::from)
        .unwrap_or_else(|| reference.to_string());
    Some(ThemeEntry {
        label,
        reference: reference.to_string(),
        path: file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(&'static str, u8);
    impl LanguageProvider for Fixed {
        fn claim(&self, path: &str) -> Option<(&str, u8)> {
            path.ends_with(".x").then_some((self.0, self.1))
        }
        fn highlight(&self, _: &str, source: &str, _: &AtomicUsize) -> Option<Vec<Vec<Span>>> {
            let token = crate::syntax::Token::Keyword;
            Some(
                source
                    .split('\n')
                    .map(|l| {
                        vec![Span {
                            bytes: 0..l.len(),
                            token,
                        }]
                    })
                    .collect(),
            )
        }
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn only_the_selected_provider_can_opt_into_prefetch() {
        let mut registry = Registry::builtin();
        assert!(registry.can_prefetch_highlights("a.RS"));
        assert!(!registry.can_prefetch_highlights("a.json"));
        registry.add_language(Arc::new(Fixed("rust", 10)));
        assert!(!registry.can_prefetch_highlights("a.x"));
    }

    #[test]
    fn highest_priority_wins_and_ties_keep_the_first() {
        let mut r = Registry::default();
        r.add_language(Arc::new(Fixed("low", 0)));
        r.add_language(Arc::new(Fixed("high", 5)));
        r.add_language(Arc::new(Fixed("tie", 5)));
        assert_eq!(r.language_name("a.x"), Some("high"));
        assert_eq!(r.language_name("a.y"), None);
    }

    #[test]
    fn highlight_is_plain_when_unclaimed_oversized_or_cancelled() {
        let mut r = Registry::default();
        r.add_language(Arc::new(Fixed("x", 0)));
        let live = AtomicUsize::new(0);
        let plain = |lines: Vec<Vec<Span>>, count: usize| {
            lines.len() == count && lines.iter().all(Vec::is_empty)
        };
        assert_eq!(r.highlight("a.x", "ab\ncd", &live)[1].len(), 1);
        assert!(plain(r.highlight("a.y", "ab\ncd", &live), 2));
        assert!(plain(r.highlight("a.x", "ab", &AtomicUsize::new(1)), 1));
        let big = "a".repeat(HIGHLIGHT_LIMIT + 1);
        assert!(plain(r.highlight("a.x", &big, &live), 1));
    }

    struct Listed(Vec<(&'static str, &'static str)>);
    impl ThemeSource for Listed {
        fn list(&self) -> Vec<ThemeEntry> {
            self.0
                .iter()
                .map(|(label, reference)| ThemeEntry {
                    label: label.to_string(),
                    reference: reference.to_string(),
                    path: PathBuf::from(format!("/{label}")),
                })
                .collect()
        }
        fn resolve(&self, reference: &str) -> Option<ThemeEntry> {
            self.list().into_iter().find(|e| e.reference == reference)
        }
    }

    #[test]
    fn earlier_theme_sources_keep_a_shared_reference() {
        let mut r = Registry::default();
        r.add_theme_source(Arc::new(Listed(vec![("one", "a")])));
        r.add_theme_source(Arc::new(Listed(vec![("two", "a"), ("three", "b")])));
        let labels: Vec<_> = r.themes().into_iter().map(|e| e.label).collect();
        assert_eq!(labels, ["one", "three"]);
        assert_eq!(r.resolve_theme("a").unwrap().label, "one");
        assert_eq!(r.resolve_theme("b").unwrap().label, "three");
        assert_eq!(r.resolve_theme("c"), None);
    }

    struct Stray;
    impl Annotator for Stray {
        fn id(&self) -> &str {
            "stray"
        }
        fn annotate(
            &self,
            s: &Snapshot,
            _: &crate::provider::Cancellation,
        ) -> Result<Vec<Annotation>, String> {
            let at = |path: &str| Annotation {
                anchor: annotation::Anchor::File { path: path.into() },
                severity: annotation::Severity::Info,
                title: "t".into(),
                body: None,
                source: "stray".into(),
            };
            Ok(vec![at(&s.patch.files[0].display_path()), at("elsewhere")])
        }
    }

    #[test]
    fn annotations_outside_the_review_are_dropped_and_counted() {
        let patch = crate::patch::parse_patch(
            b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\n",
            Default::default(),
        )
        .unwrap();
        let s = Snapshot::new("t".into(), patch, None, vec![]);
        let mut r = Registry::default();
        r.add_annotator(Arc::new(Stray));
        let (found, problems) = r.annotate(&s, &Default::default());
        assert_eq!(found.len(), 1);
        assert_eq!(problems, ["stray: 1 annotation points outside this review"]);
    }

    struct Flagger;
    impl Lens for Flagger {
        fn spec(&self) -> lens::Spec {
            lens::Spec {
                id: "flagger",
                title: "Flagger",
                limits: "Test rules only.",
            }
        }
        fn marks(
            &self,
            s: &Snapshot,
            _: &crate::provider::Cancellation,
        ) -> Result<Option<lens::Found>, String> {
            let flag = |path: &str, line| {
                lens::Mark::Flag(Annotation {
                    anchor: annotation::Anchor::Lines {
                        path: path.into(),
                        side: crate::domain::Side::Right,
                        start: line,
                        end: line,
                    },
                    severity: annotation::Severity::Warning,
                    title: "flagged".into(),
                    body: None,
                    source: "anything".into(),
                })
            };
            let path = s.patch.files[0].display_path();
            Ok(Some(lens::Found {
                summary: "1 line flagged".into(),
                marks: vec![flag(&path, 1), flag(&path, 9), flag("elsewhere", 1)],
            }))
        }
    }

    struct Absent;
    impl Lens for Absent {
        fn spec(&self) -> lens::Spec {
            lens::Spec {
                id: "absent",
                title: "Absent",
                limits: "",
            }
        }
        fn marks(
            &self,
            _: &Snapshot,
            _: &crate::provider::Cancellation,
        ) -> Result<Option<lens::Found>, String> {
            Ok(None)
        }
    }

    struct Broken;
    impl Lens for Broken {
        fn spec(&self) -> lens::Spec {
            lens::Spec {
                id: "broken",
                title: "Broken",
                limits: "",
            }
        }
        fn marks(
            &self,
            _: &Snapshot,
            _: &crate::provider::Cancellation,
        ) -> Result<Option<lens::Found>, String> {
            Err("no".into())
        }
    }

    fn one_line() -> Snapshot {
        let patch = crate::patch::parse_patch(
            b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\n",
            Default::default(),
        )
        .unwrap();
        Snapshot::new("t".into(), patch, None, vec![])
    }

    #[test]
    fn a_lens_flag_carries_the_lens_id_and_strays_are_dropped_and_counted() {
        let mut r = Registry::default();
        r.add_lens(Arc::new(Flagger));
        r.add_lens(Arc::new(Absent));
        r.add_lens(Arc::new(Broken));
        let reports = r.project(&one_line(), &Default::default());
        let [flagger, absent, broken] = &reports[..] else {
            panic!("one report per lens: {reports:?}");
        };
        assert_eq!(flagger.state, lens::State::Ready);
        assert_eq!(flagger.summary, "1 line flagged");
        assert_eq!(flagger.limits, ["Test rules only."]);
        let flags: Vec<_> = flagger.flags().collect();
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].source, "flagger");
        assert!(flags[0].anchor.covers(crate::domain::Side::Right, 1));
        assert_eq!(
            flagger.problems,
            ["flagger: 2 flags point outside this review"]
        );
        assert_eq!(absent.state, lens::State::NotApplicable);
        assert_eq!(broken.state, lens::State::Failed("no".into()));
        assert!(absent.marks.is_empty() && broken.marks.is_empty());
    }

    #[test]
    fn a_lens_over_the_row_cap_returns_no_marks_and_names_the_limit() {
        let mut r = Registry::default();
        r.add_lens(Arc::new(Flagger));
        let s = one_line();
        assert_eq!(lens::rows(&s), 2);
        let [report] = &r.project_within(&s, &Default::default(), 1)[..] else {
            panic!("one report");
        };
        assert_eq!(report.state, lens::State::Ready);
        assert!(report.marks.is_empty());
        assert_eq!(
            report.limits,
            [
                "Test rules only.",
                "Runs on changes of up to 1 diff rows. This change has 2."
            ]
        );
        let [report] = &r.project_within(&s, &Default::default(), 2)[..] else {
            panic!("one report");
        };
        assert_eq!(report.marks.len(), 1);
    }

    #[test]
    fn no_lens_runs_after_cancellation() {
        let mut r = Registry::default();
        r.add_lens(Arc::new(Flagger));
        let cancel = crate::provider::Cancellation::default();
        cancel.cancel();
        assert!(r.project(&one_line(), &cancel).is_empty());
    }
}
