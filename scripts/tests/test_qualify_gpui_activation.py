import copy
import importlib.util
import json
from pathlib import Path
import shutil
import tempfile
import tomllib
import unittest
from unittest.mock import patch


SPEC = importlib.util.spec_from_file_location("qualification", Path(__file__).parents[1] / "qualify-gpui-activation.py")
qualification = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(qualification)


class VendorStagingTests(unittest.TestCase):
    def setUp(self):
        self.repo = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.linux = self.repo / "vendor/gpui_platform_linux"
        self.linux.mkdir(parents=True)
        (self.linux / "Cargo.toml").write_text('[package]\nname = "gpui_platform_linux"\n')
        shutil.copyfile(Path(__file__).resolve().parents[2] / "rust-toolchain.toml", self.repo / "rust-toolchain.toml")
        (self.repo / "Cargo.lock").write_text('version = 4\npackage = []\n')

    def write_manifest(self, renderer_path):
        sections = (
            '[patch.crates-io]\n'
            'gpui_platform_linux = { path = "vendor/gpui_platform_linux" }\n'
            f'renderer = {{ path = "{renderer_path}", package = "gpui_renderer_wgpu" }}\n'
            'gpui = { git = "https://example.com/gpui", rev = "pinned" }\n'
            '[profile.dev]\ndebug = 1\n'
        )
        (self.repo / "Cargo.toml").write_text('[workspace]\nmembers = []\n\n' + sections)
        return tomllib.loads(sections)

    def test_stages_both_patches_but_only_linux_is_a_member(self):
        relative = Path("vendor/rendering/gpui_renderer_wgpu")
        renderer = self.repo / relative
        (renderer / "src").mkdir(parents=True)
        (renderer / "Cargo.toml").write_text('[package]\nname = "gpui_renderer_wgpu"\n')
        (renderer / "src/lib.rs").write_text('// renderer source\n')
        sections = self.write_manifest("vendor/unused/../rendering/gpui_renderer_wgpu")

        class MetadataReached(Exception):
            pass

        def check_staging(argv, cwd, env, *, capture=False):
            if argv[-2:] == ["rustc", "-vV"]:
                return "host: test-host\n"
            self.assertEqual(argv[3:5], ["cargo", "metadata"])
            staged_manifest = tomllib.loads((cwd / "Cargo.toml").read_text())
            self.assertEqual(staged_manifest, sections | {
                "workspace": {
                    "resolver": "2", "members": ["vendor/gpui_platform_linux"], "exclude": [relative.as_posix()],
                },
            })
            files = (self.linux.relative_to(self.repo) / "Cargo.toml", relative / "Cargo.toml", relative / "src/lib.rs")
            for file in files:
                self.assertEqual((cwd / file).read_bytes(), (self.repo / file).read_bytes())
            raise MetadataReached

        with patch.object(qualification, "run", side_effect=check_staging):
            with self.assertRaises(MetadataReached):
                qualification.qualify(self.repo)

    def test_offline_metadata_keeps_path_dependency_outside_workspace(self):
        renderer = self.repo / "vendor/rendering/gpui_renderer_wgpu"
        for crate in (self.linux, renderer):
            (crate / "src").mkdir(parents=True)
            (crate / "src/lib.rs").touch()
        (renderer / "Cargo.toml").write_text(
            '[package]\nname = "gpui_renderer_wgpu"\nversion = "0.1.0"\nedition = "2021"\n')
        (self.linux / "Cargo.toml").write_text(
            '[package]\nname = "gpui_platform_linux"\nversion = "0.1.0"\nedition = "2021"\n'
            '[dependencies]\ngpui_renderer_wgpu = { path = "../rendering/gpui_renderer_wgpu" }\n'
            '[features]\nwayland = []\nx11 = []\ntest-support = []\n')
        (self.repo / "Cargo.toml").write_text(
            '[workspace]\nmembers = []\n\n'
            '[patch.crates-io]\n'
            'gpui_platform_linux = { path = "vendor/gpui_platform_linux" }\n'
            'gpui_renderer_wgpu = { path = "vendor/rendering/gpui_renderer_wgpu" }\n'
            '[profile.dev]\ndebug = 1\n')

        class MetadataReached(Exception):
            pass

        real_run = qualification.run

        def check_metadata(argv, cwd, env, *, capture=False):
            if argv[-2:] == ["rustc", "-vV"]:
                return real_run(argv, cwd, env, capture=capture)
            self.assertEqual(argv[3:5], ["cargo", "metadata"])
            self.assertIn("--offline", argv)
            metadata = json.loads(real_run(argv, cwd, env, capture=capture))
            ids = {package["name"]: package["id"] for package in metadata["packages"]}
            linux = ids["gpui_platform_linux"]
            self.assertEqual(metadata["workspace_members"], [linux])
            linux_node = next(node for node in metadata["resolve"]["nodes"] if node["id"] == linux)
            self.assertIn(ids["gpui_renderer_wgpu"], linux_node["dependencies"])
            raise MetadataReached

        with patch.object(qualification, "run", side_effect=check_metadata):
            with self.assertRaises(MetadataReached):
                qualification.qualify(self.repo)

    def test_rejects_paths_outside_vendor_before_running_commands(self):
        outside = self.repo / "vendor-other"
        outside.mkdir()
        (self.repo / "vendor/escape").symlink_to(outside, target_is_directory=True)
        for path in ("vendor-other", "vendor/../vendor-other", str(outside), "vendor/escape"):
            with self.subTest(path=path):
                self.write_manifest(path)
                with patch.object(qualification, "run") as run:
                    with self.assertRaisesRegex(RuntimeError, "Unstaged path patch: renderer"):
                        qualification.qualify(self.repo)
                    run.assert_not_called()

    def test_rejects_vendor_root_and_non_directories(self):
        (self.repo / "vendor/file").touch()
        for path in ("vendor", "vendor/file", "vendor/missing"):
            with self.subTest(path=path):
                self.write_manifest(path)
                with patch.object(qualification, "run") as run:
                    with self.assertRaisesRegex(RuntimeError, "Unstaged path patch: renderer"):
                        qualification.qualify(self.repo)
                    run.assert_not_called()

    def test_declared_dependencies_reads_table_and_string_specs(self):
        crate = self.repo / "vendor/strings"
        crate.mkdir(parents=True)
        (crate / "Cargo.toml").write_text(
            '[package]\nname = "strings"\n'
            '[dependencies]\nplain = "1"\naliased = { package = "real-alias", version = "1" }\n'
            '[dev-dependencies]\ndevdep = "1"\n'
            '[build-dependencies]\nbuilddep = { version = "1" }\n'
            '[target.\'cfg(unix)\'.dependencies]\ntargetdep = "1"\n'
            '[target.\'cfg(windows)\'.dev-dependencies]\n'
            'targetdev = { package = "target-real", version = "1" }\n'
        )
        other = self.repo / "vendor/other"
        other.mkdir(parents=True)
        (other / "Cargo.toml").write_text('[package]\nname = "other"\n')
        declared = qualification.declared_dependencies(
            self.repo, [Path("vendor/strings"), Path("vendor/other")]
        )
        self.assertEqual(
            declared,
            {
                "other": set(),
                "strings": {
                    "plain",
                    "real-alias",
                    "devdep",
                    "builddep",
                    "targetdep",
                    "target-real",
                },
            },
        )


class LockedGraphTests(unittest.TestCase):
    def setUp(self):
        self.seed = {"version": 4, "package": [
            {"name": "app", "version": "1.0"},
            {"name": "dependency", "version": "2.0", "source": "registry+https://index.crates.io", "checksum": "abc"},
        ]}

    def test_app_pruning_preserves_dependency_identity(self):
        qualification.verify_lock(self.seed, {"version": 4, "package": [self.seed["package"][1]]})

    def test_changed_version_checksum_or_source_is_rejected(self):
        for field, value in (("version", "2.1"), ("checksum", "changed"), ("source", "git+https://example.com")):
            with self.subTest(field=field):
                candidate = copy.deepcopy(self.seed)
                candidate["package"][1][field] = value
                with self.assertRaises(RuntimeError):
                    qualification.verify_lock(self.seed, candidate)

    def test_new_dependency_is_rejected(self):
        candidate = copy.deepcopy(self.seed)
        candidate["package"].append({"name": "new", "version": "1.0"})
        with self.assertRaises(RuntimeError):
            qualification.verify_lock(self.seed, candidate)

    def test_new_dependency_edge_is_rejected(self):
        candidate = copy.deepcopy(self.seed)
        candidate["package"][0]["dependencies"] = ["dependency"]
        with self.assertRaises(RuntimeError):
            qualification.verify_lock(self.seed, candidate)

    def test_declared_dependency_edge_is_allowed_but_new_packages_are_rejected(self):
        candidate = copy.deepcopy(self.seed)
        candidate["package"][0]["dependencies"] = ["dependency"]
        qualification.verify_lock(self.seed, candidate, {"app": {"dependency"}})
        candidate["package"].append({"name": "new", "version": "1.0"})
        with self.assertRaisesRegex(RuntimeError, "Qualification changed a locked package"):
            qualification.verify_lock(
                self.seed, candidate, {"app": {"dependency"}, "new": {"dependency"}}
            )

    def test_pruned_edge_and_version_shorthand_are_allowed(self):
        self.seed["package"][0]["dependencies"] = ["dependency 2.0"]
        candidate = copy.deepcopy(self.seed)
        candidate["package"][0]["dependencies"] = ["dependency"]
        qualification.verify_lock(self.seed, candidate)
        candidate["package"][0]["dependencies"] = []
        qualification.verify_lock(self.seed, candidate)

    def test_changed_unused_patch_revision_is_rejected(self):
        self.seed["patch"] = {"unused": [{"name": "fork", "version": "1.0", "source": "git+https://example.com?rev=one#one"}]}
        candidate = copy.deepcopy(self.seed)
        candidate["patch"]["unused"][0]["source"] = "git+https://example.com?rev=two#two"
        with self.assertRaises(RuntimeError):
            qualification.verify_lock(self.seed, candidate)

    def test_transitive_opposite_backend_is_rejected(self):
        metadata = {
            "workspace_members": ["linux"],
            "packages": [{"id": "linux", "name": "gpui_platform_linux"}, {"id": "core", "name": "gpui"}],
            "resolve": {"nodes": [
                {"id": "linux", "features": ["wayland"], "deps": [{"pkg": "core"}]},
                {"id": "core", "features": ["wayland", "x11"], "deps": []},
            ]},
        }
        with self.assertRaises(RuntimeError):
            qualification.verify_features(metadata, "wayland")
        metadata["resolve"]["nodes"][1]["features"] = ["wayland"]
        qualification.verify_features(metadata, "wayland")


if __name__ == "__main__":
    unittest.main()
