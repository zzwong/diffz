"""Offline checks for the file icon recipe and its checked-in output."""

import importlib.util
import io
from pathlib import Path
import re
import tarfile
import tempfile
import unittest
from xml.parsers.expat import ExpatError

SCRIPT = Path(__file__).resolve().parents[1] / "generate-file-icons.py"
spec = importlib.util.spec_from_file_location("file_icons", SCRIPT)
icons = importlib.util.module_from_spec(spec)
spec.loader.exec_module(icons)


def archive(*entries):
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w") as tar:
        for name, kind in entries:
            info = tarfile.TarInfo(name)
            info.type = kind
            tar.addfile(info)
    return raw.getvalue()


class ArchiveTests(unittest.TestCase):
    def test_integrity_before_decompression(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "icons.tgz"
            path.write_bytes(b"not even gzip")
            with self.assertRaisesRegex(ValueError, "SHA-512"):
                icons.generate(path)
            path.write_bytes(bytes(512 * 1024 + 1))
            with self.assertRaisesRegex(ValueError, "oversized"):
                icons.generate(path)

    def test_only_unique_plain_members_under_package(self):
        entry = ("package/icons/test.svg", tarfile.REGTYPE)
        get = icons.members(archive(entry))
        with self.assertRaisesRegex(ValueError, "missing"):
            get(icons.MANIFEST, 100)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            icons.members(archive(entry, entry))
        for name in ("/icons/a", "package/../a", "package//a", "package/./a", r"package/dir\a"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                icons.members(archive((name, tarfile.REGTYPE)))
        for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.DIRTYPE, tarfile.FIFOTYPE):
            with self.subTest(kind=kind), self.assertRaises(ValueError):
                icons.members(archive((entry[0], kind)))

    def test_duplicate_manifest_or_rule(self):
        with self.assertRaisesRegex(ValueError, "duplicate"):
            icons.unique([("csv", "table"), ("csv", "document")])


def svg(body):
    return f'<svg xmlns="{icons.SVG_NS}" viewBox="0 0 24 24">{body}</svg>'.encode()


class ArtworkTests(unittest.TestCase):
    def test_only_inert_geometry(self):
        icons.validate_svg(svg('<g transform="scale(.5)"><circle cx="5" cy="5" r="2" fill="#112233"/></g>'))
        path = '<path d="M1 1h5v5z"/>'
        for other in (
            '<image href="outside.png"/>', '<text>caption</text>', '<foreignObject/>',
            '<script/>', '<animate/>', '<set/>', '<use href="#a"/>', '<a/>', '<unknown/>',
            '<style/>', '<?xml-stylesheet href="a"?>', '<!DOCTYPE svg>', '<g>text</g>',
            '<g fill="url(#a)"/>', '<g fill="url(https://example.org)"/>',
            '<g fill="&#35;112233"/>', '<g transform="scale(1e999)"/>', '<g onload="x"/>',
            '<g xmlns="other"/>', '<g style="fill:red"/>', '<g surprise="1"/>',
            '<path d="M0 0" href="file:///a"/>', '<path d="M0 0" d="M1 1"/>',
            '<path d="M0 0L9999999999 0"/>', '<g>' * 6 + '</g>' * 6,
        ):
            with self.subTest(other=other), self.assertRaises((ValueError, ExpatError)):
                icons.validate_svg(svg(path + other))
        for data in (svg(path) + bytes(icons.MAX_SVG),
                     b'<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///a">]>' + svg(path)):
            with self.assertRaises(ValueError):
                icons.validate_svg(data)
        for key in icons.FLAT:
            with self.assertRaisesRegex(ValueError, "unreviewed"):
                icons.artwork(key, svg(path))

    def test_bundled_files_mapping_and_notices_agree(self):
        files = sorted(icons.ICONS.glob("file*.svg"))
        names = sorted(p.name for p in files)
        data = (icons.ICONS / "file-icons.rs").read_text()
        self.assertEqual(names, sorted(k + ".svg" for k in re.findall(r'=> "(file[\w-]*)"', data)))
        sources = (icons.ICONS / "SOURCES.md").read_text()
        self.assertIn(icons.INTEGRITY, sources)
        rows = re.findall(r"^`(file[\w-]*\.svg)` \| `package/icons/[^`]+` \| MIT$", sources, re.M)
        self.assertEqual(names, sorted(rows))
        notices = icons.NOTICES.read_text()
        self.assertEqual(names, sorted(re.findall(r"`(file[\w-]*\.svg)`", notices)))
        self.assertIn((icons.ICONS / "LICENSE-Material").read_text(), notices)
        for path in files:
            with self.subTest(path=path.name):
                icons.validate_svg(icons.read(path, icons.MAX_SVG))


if __name__ == "__main__":
    unittest.main()
