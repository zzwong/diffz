//! Icons bundled with diffz itself; they are served before anything gpui-kit bundles, so
//! toolbar glyphs keep one visual style, never dropping into mismatching text fonts.
use gpui_kit::component::Icon;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

// Generate both sides of the asset lookup from one list. Masks and colour
// tiles must address the same bytes, regardless of the selected file name.
macro_rules! app_icons {
    ($($icon:ident => $stem:literal,)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum AppIcon { $($icon,)+ }

        impl AppIcon {
            pub const ALL: &[Self] = &[$(Self::$icon,)+];

            pub fn path(self) -> &'static str {
                match self {
                    $(Self::$icon => concat!("icons/diffz/", $stem, ".svg"),)+
                }
            }

            pub(crate) fn bytes(path: &str) -> Option<&'static [u8]> {
                match path {
                    $(concat!("icons/diffz/", $stem, ".svg") =>
                        Some(include_bytes!(concat!("../icons/", $stem, ".svg"))),)+
                    _ => None,
                }
            }
        }
    };
}

macro_rules! file_icons {
    ($($files:tt)*) => {
        app_icons! {
            WrapText => "wrap-text",
            Columns2 => "columns-2",
            Rows2 => "rows-2",
            MessageSquare => "message-square",
            ArrowUp => "arrow-up",
            ArrowDown => "arrow-down",
            ArrowLeft => "arrow-left",
            ArrowRight => "arrow-right",
            ArrowUpRight => "arrow-up-right",
            ArrowDownRight => "arrow-down-right",
            CornerDownLeft => "corner-down-left",
            $($files)*
        }
    };
}

include!("../icons/file-icons.rs");

fn lookup(table: &[(&str, AppIcon)], key: &str) -> Option<AppIcon> {
    let i = table.binary_search_by_key(&key, |&(name, _)| name).ok()?;
    Some(table[i].1)
}

impl AppIcon {
    pub fn for_path(path: &str) -> Self {
        // Tree rows carry RepoPath::display strings. Only '/' separates Git
        // path segments; backslashes can be literals or escaped bytes.
        let path = path.to_ascii_lowercase();
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", &path));
        if let Some((_, ext)) = name.rsplit_once('.') {
            for &(dir, suffix, icon) in PATHS {
                if suffix == ext
                    && parent
                        .strip_suffix(dir)
                        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('/'))
                {
                    return icon;
                }
            }
        }
        if let Some(icon) = lookup(FILE_STEMS, name) {
            return icon;
        }
        for &(prefix, suffix, nonempty, icon) in PATTERNS {
            if let Some(span) = name
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix(suffix))
                && (!nonempty || !span.is_empty())
            {
                return icon;
            }
        }
        // Walking back from the end makes the last hit the longest suffix.
        // Include the dot of hidden files but never search every dot in a long name.
        name.rmatch_indices('.')
            .take(SUFFIX_DEPTH)
            .filter_map(|(dot, _)| lookup(FILE_SUFFIXES, &name[dot + 1..]))
            .last()
            .unwrap_or(FALLBACK)
    }
}

impl From<AppIcon> for Icon {
    fn from(icon: AppIcon) -> Icon {
        Icon::default().path(icon.path())
    }
}
// The component bundle only includes the glyphs used by Kit itself.
gpui_kit::assets::icon_assets!(
    ReaderIcons,
    [
        House,
        Clock,
        Command,
        GitPullRequest,
        GitBranch,
        GitCompare,
        Layers,
        Box,
        List,
        SquareCheck,
        FolderGit,
        FileDiff,
        GitCommitHorizontal,
    ]
);

/// Asset source for the app: diffz's icons win, gpui-kit's fill in the rest.
pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = AppIcon::bytes(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        let comment_icon: Option<&'static [u8]> = match path {
            "icons/diffz/comment-heading.svg" => {
                Some(include_bytes!("../icons/comment-heading.svg"))
            }
            "icons/diffz/comment-bold.svg" => Some(include_bytes!("../icons/comment-bold.svg")),
            "icons/diffz/comment-italic.svg" => Some(include_bytes!("../icons/comment-italic.svg")),
            "icons/diffz/comment-quote.svg" => Some(include_bytes!("../icons/comment-quote.svg")),
            "icons/diffz/comment-inline-code.svg" => {
                Some(include_bytes!("../icons/comment-inline-code.svg"))
            }
            "icons/diffz/comment-code-block.svg" => {
                Some(include_bytes!("../icons/comment-code-block.svg"))
            }
            "icons/diffz/comment-link.svg" => Some(include_bytes!("../icons/comment-link.svg")),
            "icons/diffz/comment-bulleted.svg" => {
                Some(include_bytes!("../icons/comment-bulleted.svg"))
            }
            "icons/diffz/comment-numbered.svg" => {
                Some(include_bytes!("../icons/comment-numbered.svg"))
            }
            "icons/diffz/comment-checklist.svg" => {
                Some(include_bytes!("../icons/comment-checklist.svg"))
            }
            _ => None,
        };
        if let Some(bytes) = comment_icon {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = ReaderIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ReaderIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_app_icon_resolves_to_an_svg() {
        for icon in AppIcon::ALL {
            let bytes = Assets
                .load(icon.path())
                .unwrap()
                .unwrap_or_else(|| panic!("{}", icon.path()));
            assert!(bytes.starts_with(b"<svg"), "{}", icon.path());
        }
    }
    #[test]
    fn reader_icons_are_bundled() {
        use gpui_kit::assets::IconName::*;
        for icon in [
            House,
            Clock,
            Command,
            GitPullRequest,
            GitBranch,
            GitCompare,
            Layers,
            Box,
            List,
            SquareCheck,
            FolderGit,
            FileDiff,
            GitCommitHorizontal,
            Square,
            Eye,
            EyeOff,
            Inbox,
            PanelRight,
            Ellipsis,
        ] {
            let path = icon.path();
            assert!(Assets.load(&path).unwrap().is_some(), "{path}");
        }
    }
    #[test]
    fn kit_icons_still_load() {
        assert!(Assets.load("icons/check.svg").unwrap().is_some());
    }
    #[test]
    fn comment_icons_resolve_to_svg() {
        for name in [
            "heading",
            "bold",
            "italic",
            "quote",
            "inline-code",
            "code-block",
            "link",
            "bulleted",
            "numbered",
            "checklist",
        ] {
            let path = format!("icons/diffz/comment-{name}.svg");
            assert!(Assets.load(&path).unwrap().is_some(), "{path}");
        }
    }

    #[test]
    fn generated_tables_resolve_and_cover_the_notices() {
        for table in [FILE_STEMS, FILE_SUFFIXES] {
            assert!(table.windows(2).all(|w| w[0].0 < w[1].0));
        }
        for &(name, expected) in FILE_STEMS {
            assert_eq!(AppIcon::for_path(name), expected, "{name}");
        }
        for &(suffix, expected) in FILE_SUFFIXES {
            assert_eq!(
                AppIcon::for_path(&format!("a.{suffix}")),
                expected,
                "{suffix}"
            );
        }
        let sources = include_str!("../icons/SOURCES.md");
        for icon in AppIcon::ALL {
            let name = icon.path().strip_prefix("icons/diffz/").unwrap();
            if name.starts_with("file") {
                let row = format!("`{name}` | `package/icons/");
                assert_eq!(
                    sources
                        .lines()
                        .filter(|line| line.starts_with(&row) && line.ends_with(" | MIT"))
                        .count(),
                    1,
                    "{name}"
                );
                assert_eq!(
                    Assets.load(icon.path()).unwrap().unwrap().as_ref(),
                    AppIcon::bytes(icon.path()).unwrap()
                );
            }
        }
    }

    #[test]
    fn paths_beat_names_and_variants_beat_suffixes() {
        for (name, expected) in [
            (".github/workflows/README.yml", FileGithubActions),
            ("sub/.GitHub/Workflows/compose.YAML", FileGithubActions),
            (".github/workflows/.gitlab-ci.yml", FileGithubActions),
            ("not.github/workflows/ci.yaml", FileYaml),
            (".github/workflows/nested/ci.yml", FileYaml),
            (".github/workflows-copy/ci.yml", FileYaml),
            (".github/workflows/ci.json", FileJson),
            (r".github\workflows\ci.yml", FileYaml),
            (r"dir\Cargo.toml", FileToml),
            ("docs/CoMpOsE.yMl", FileDocker),
            ("compose.yaml", FileDocker),
            ("docker-compose.yml", FileDocker),
            ("docker-compose.yaml", FileDocker),
            (".gitlab-ci.yml", FileGitlab),
            ("other.gitlab-ci.yml", FileYaml),
            ("pnpm-lock.yaml", FilePnpm),
            ("YARN.lock", FileYarn),
            ("docs/data.csv", FileTable),
            ("data.TSV", FileTable),
            ("foo.wasm", FileWebassembly),
            ("foo.wat", FileWebassembly),
            ("foo.bar.d.TS", FileTypescriptDef),
            ("foo.d.mts", FileTypescriptDef),
            (".d.cts", FileTypescriptDef),
            ("d.ts", FileTypescript),
            ("readme.d.ts", FileMarkdown),
            (".env.tf.json", FileTerraform),
            (".env.csv", FileSettings),
            (".Rs", FileRust),
            (".gitignore", FileGit),
            ("requirements-.txt", FileMarkdown),
            ("requirements.ñ.in", FilePython),
            ("Cargο.toml", FileToml), // Greek omicron is not ASCII o.
            ("a.ts.", File),
            ("wasm", File),
            (".unknown", File),
            ("", File),
        ] {
            assert_eq!(AppIcon::for_path(name), expected, "{name}");
        }
    }

    #[test]
    fn display_escapes_do_not_create_path_segments() {
        use diffz_core::domain::RepoPath;
        for (bytes, expected) in [
            (
                b"\xff/.github/workflows/build.YML".as_slice(),
                FileGithubActions,
            ),
            (b"\xff.github/workflows/build.yaml", FileYaml),
            (b"dir/\xff.d.TS", FileTypescriptDef),
            (b"\tCargo.toml", FileToml),
            (b"file.\xff", File),
        ] {
            let path = RepoPath::new(bytes.to_vec()).unwrap();
            assert_eq!(AppIcon::for_path(&path.display()), expected);
        }
    }

    #[test]
    fn file_paths_select_editor_file_identities() {
        for (expected, paths) in [
            (
                "icons/diffz/file-rust.svg",
                ["src/lib.rs", "Cargo.toml", "Cargo.lock"].as_slice(),
            ),
            (
                "icons/diffz/file-javascript.svg",
                ["src/lib.js", "src/lib.mjs", "src/lib.cjs"].as_slice(),
            ),
            ("icons/diffz/file-react.svg", ["src/App.jsx"].as_slice()),
            (
                "icons/diffz/file-typescript.svg",
                [
                    "src/lib.ts",
                    "src/lib.mts",
                    "src/lib.cts",
                    "tsconfig.json",
                    "tsconfig.base.JSON",
                ]
                .as_slice(),
            ),
            ("icons/diffz/file-react-ts.svg", ["src/App.tsx"].as_slice()),
            ("icons/diffz/file-json.svg", ["src/data.json"].as_slice()),
            ("icons/diffz/file-python.svg", ["src/main.py"].as_slice()),
            (
                "icons/diffz/file-go.svg",
                ["cmd/main.go", "go.mod", "go.sum"].as_slice(),
            ),
            (
                "icons/diffz/file-c.svg",
                ["src/main.c", "include/main.h"].as_slice(),
            ),
            (
                "icons/diffz/file-cpp.svg",
                ["src/main.cpp", "src/main.cc", "include/main.hpp"].as_slice(),
            ),
            ("icons/diffz/file-java.svg", ["src/Main.java"].as_slice()),
            (
                "icons/diffz/file-ruby.svg",
                ["lib/app.rb", "Gemfile", "Gemfile.lock", "Rakefile"].as_slice(),
            ),
            (
                "icons/diffz/file-shell.svg",
                [
                    "scripts/build.sh",
                    "scripts/build.bash",
                    "scripts/build.zsh",
                    "packaging/arch/PKGBUILD",
                ]
                .as_slice(),
            ),
            ("icons/diffz/file-toml.svg", ["config/app.toml"].as_slice()),
            (
                "icons/diffz/file-yaml.svg",
                ["config/app.yaml", "config/app.yml"].as_slice(),
            ),
            (
                "icons/diffz/file-html.svg",
                ["web/index.html", "web/index.htm"].as_slice(),
            ),
            ("icons/diffz/file-css.svg", ["web/style.css"].as_slice()),
            (
                "icons/diffz/file-elixir.svg",
                ["lib/app.ex", "lib/app.exs", "lib/app.heex", "mix.exs"].as_slice(),
            ),
            (
                "icons/diffz/file-gleam.svg",
                ["src/app.gleam", "gleam.toml"].as_slice(),
            ),
            (
                "icons/diffz/file-markdown.svg",
                [
                    "docs/guide.md",
                    "docs/guide.markdown",
                    "docs/guide.mdx",
                    "README",
                ]
                .as_slice(),
            ),
            (
                "icons/diffz/file-handlebars.svg",
                [
                    "templates/page.hbs",
                    "templates/page.handlebars",
                    "templates/page.mustache",
                ]
                .as_slice(),
            ),
            (
                "icons/diffz/file-image.svg",
                [
                    "assets/logo.png",
                    "assets/logo.jpg",
                    "assets/logo.jpeg",
                    "assets/logo.gif",
                    "assets/logo.svg",
                    "assets/logo.webp",
                ]
                .as_slice(),
            ),
            (
                "icons/diffz/file-diff.svg",
                ["changes.patch", "changes.diff"].as_slice(),
            ),
            (
                "icons/diffz/file-database.svg",
                ["data/query.sql", "data/app.sqlite"].as_slice(),
            ),
            ("icons/diffz/file-pdf.svg", ["docs/guide.pdf"].as_slice()),
            ("icons/diffz/file-xml.svg", ["config/schema.xml"].as_slice()),
            (
                "icons/diffz/file-archive.svg",
                ["releases/app.zip", "releases/app.tar.gz"].as_slice(),
            ),
            (
                "icons/diffz/file-audio.svg",
                ["media/song.mp3", "media/song.wav"].as_slice(),
            ),
            (
                "icons/diffz/file-video.svg",
                ["media/demo.mp4", "media/demo.webm"].as_slice(),
            ),
            (
                "icons/diffz/file-font.svg",
                ["fonts/Inter.ttf", "fonts/Inter.woff2"].as_slice(),
            ),
            (
                "icons/diffz/file-license.svg",
                ["LICENSE", "LICENSE.txt", "COPYING", "COPYING.md"].as_slice(),
            ),
            (
                "icons/diffz/file-makefile.svg",
                ["Makefile", "GNUmakefile"].as_slice(),
            ),
            (
                "icons/diffz/file-docker.svg",
                ["Dockerfile", "Dockerfile.dev", "Containerfile.prod"].as_slice(),
            ),
            (
                "icons/diffz/file-git.svg",
                [".gitignore", ".gitattributes", ".gitmodules"].as_slice(),
            ),
            (
                "icons/diffz/file-github-actions.svg",
                [".github/workflows/ci.yml", ".github/workflows/RELEASE.YAML"].as_slice(),
            ),
            (
                "icons/diffz/file-npm.svg",
                ["package.json", "package-lock.json", "npm-shrinkwrap.json"].as_slice(),
            ),
            (
                "icons/diffz/file-settings.svg",
                [".env", ".env.local", ".editorconfig"].as_slice(),
            ),
            ("icons/diffz/file-lock.svg", ["tmp/session.lock"].as_slice()),
            (
                "icons/diffz/file-terraform.svg",
                [
                    "infra/.terraform.lock.hcl",
                    "infra/config.tf.json",
                    "infra/variables.tfvars.json",
                    "infra/state.tfstate.backup",
                ]
                .as_slice(),
            ),
            ("icons/diffz/file-csharp.svg", ["src/App.csproj"].as_slice()),
            (
                "icons/diffz/file-visual-studio.svg",
                ["src/App.sln", "src/App.slnf", "src/App.slnx"].as_slice(),
            ),
            ("icons/diffz/file-fsharp.svg", ["src/App.fsproj"].as_slice()),
            (
                "icons/diffz/file-visual-basic.svg",
                ["src/App.vbproj"].as_slice(),
            ),
            ("icons/diffz/file-cpp.svg", ["src/App.vcxproj"].as_slice()),
            (
                "icons/diffz/file-maven.svg",
                ["mvnw", "mvnw.cmd"].as_slice(),
            ),
            (
                "icons/diffz/file-dart.svg",
                ["pubspec.yaml", "pubspec.lock"].as_slice(),
            ),
            (
                "icons/diffz/file-r.svg",
                ["analysis/report.rproj"].as_slice(),
            ),
            (
                "icons/diffz/file-erlang.svg",
                ["rebar.config", "rebar.lock"].as_slice(),
            ),
            (
                "icons/diffz/file-haskell.svg",
                [
                    "cabal.project",
                    "cabal.project.local",
                    "stack.yaml",
                    "stack.yaml.lock",
                    "package.yaml",
                    "package.cabal",
                ]
                .as_slice(),
            ),
            ("icons/diffz/file-nix.svg", ["flake.lock"].as_slice()),
            ("icons/diffz/file-elixir.svg", ["mix.lock"].as_slice()),
            (
                "icons/diffz/file-python.svg",
                [
                    "pyproject.toml",
                    "Pipfile",
                    "Pipfile.lock",
                    "poetry.lock",
                    "requirements.txt",
                    "requirements-dev.txt",
                    "requirements",
                ]
                .as_slice(),
            ),
            (
                "icons/diffz/file-csharp.svg",
                ["src/Program.cs", "src/Program.csx"].as_slice(),
            ),
            (
                "icons/diffz/file-fsharp.svg",
                ["src/Program.fs", "src/Program.fsx"].as_slice(),
            ),
            (
                "icons/diffz/file-visual-basic.svg",
                ["src/Module.vb"].as_slice(),
            ),
            (
                "icons/diffz/file-objective-c.svg",
                ["Sources/App.m", "Sources/App.mm"].as_slice(),
            ),
            (
                "icons/diffz/file-swift.svg",
                ["Sources/App.swift"].as_slice(),
            ),
            (
                "icons/diffz/file-kotlin.svg",
                ["src/Main.kt", "src/Main.kts"].as_slice(),
            ),
            (
                "icons/diffz/file-scala.svg",
                ["src/Main.scala", "src/Build.sc"].as_slice(),
            ),
            ("icons/diffz/file-php.svg", ["public/index.php"].as_slice()),
            ("icons/diffz/file-lua.svg", ["scripts/init.lua"].as_slice()),
            (
                "icons/diffz/file-perl.svg",
                ["scripts/build.pl", "lib/Module.pm"].as_slice(),
            ),
            (
                "icons/diffz/file-r.svg",
                ["analysis/report.r", "analysis/report.Rmd"].as_slice(),
            ),
            ("icons/diffz/file-dart.svg", ["lib/main.dart"].as_slice()),
            (
                "icons/diffz/file-haskell.svg",
                ["src/Main.hs", "src/Main.lhs"].as_slice(),
            ),
            ("icons/diffz/file-zig.svg", ["src/main.zig"].as_slice()),
            ("icons/diffz/file-nim.svg", ["src/main.nim"].as_slice()),
            (
                "icons/diffz/file-ocaml.svg",
                ["lib/main.ml", "lib/main.mli"].as_slice(),
            ),
            (
                "icons/diffz/file-erlang.svg",
                ["src/app.erl", "src/app.hrl"].as_slice(),
            ),
            (
                "icons/diffz/file-clojure.svg",
                [
                    "src/app.clj",
                    "src/app.cljs",
                    "src/app.cljc",
                    "data/app.edn",
                ]
                .as_slice(),
            ),
            ("icons/diffz/file-vue.svg", ["web/App.vue"].as_slice()),
            ("icons/diffz/file-svelte.svg", ["web/App.svelte"].as_slice()),
            ("icons/diffz/file-astro.svg", ["web/index.astro"].as_slice()),
            (
                "icons/diffz/file-graphql.svg",
                ["schema.graphql", "schema.gql", ".graphqlconfig"].as_slice(),
            ),
            (
                "icons/diffz/file-proto.svg",
                ["api/service.proto"].as_slice(),
            ),
            (
                "icons/diffz/file-terraform.svg",
                ["infra/main.tf", "infra/variables.tfvars"].as_slice(),
            ),
            ("icons/diffz/file-hcl.svg", ["infra/config.hcl"].as_slice()),
            (
                "icons/diffz/file-prisma.svg",
                ["db/schema.prisma", "prisma.yml", "prisma.config.ts"].as_slice(),
            ),
            (
                "icons/diffz/file-jupyter.svg",
                ["notebooks/analysis.ipynb"].as_slice(),
            ),
            (
                "icons/diffz/file-gradle.svg",
                [
                    "build.gradle",
                    "build.gradle.kts",
                    "settings.gradle",
                    "settings.gradle.kts",
                    "gradle.properties",
                    "gradlew",
                    "gradlew.bat",
                    "gradle-wrapper.properties",
                ]
                .as_slice(),
            ),
            (
                "icons/diffz/file-maven.svg",
                ["pom.xml", "maven.config", "jvm.config"].as_slice(),
            ),
            (
                "icons/diffz/file-cmake.svg",
                [
                    "CMakeLists.txt",
                    "CMakeCache.txt",
                    "CMakePresets.json",
                    "build/tool.cmake",
                ]
                .as_slice(),
            ),
            (
                "icons/diffz/file-meson.svg",
                [
                    "meson.build",
                    "meson_options.txt",
                    "meson.options",
                    "wrap/project.wrap",
                ]
                .as_slice(),
            ),
            (
                "icons/diffz/file-nix.svg",
                ["flake.nix", "shell.nix"].as_slice(),
            ),
            (
                "icons/diffz/file-asciidoc.svg",
                ["docs/guide.ad", "docs/guide.adoc", "docs/guide.asciidoc"].as_slice(),
            ),
            (
                "icons/diffz/file.svg",
                ["src/example", "src/example.bin"].as_slice(),
            ),
        ] {
            for path in paths {
                assert_eq!(
                    AppIcon::for_path(path).path(),
                    expected,
                    "unexpected icon for {path}"
                );
            }
        }
        assert_eq!(
            AppIcon::for_path("config/requirements.yml").path(),
            "icons/diffz/file-yaml.svg"
        );
        assert_eq!(
            AppIcon::for_path("config/requirements.json").path(),
            "icons/diffz/file-json.svg"
        );
    }
}
