#!/usr/bin/env python3
"""Regenerate the built-in file icons offline. See crates/ui/icons/README.md."""

import argparse
import base64
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import stat
import tarfile
import tomllib
from xml.parsers import expat

ROOT = Path(__file__).resolve().parents[1]
ICONS = ROOT / "crates/ui/icons"
NOTICES = ROOT / "THIRD_PARTY_NOTICES.md"
RULES = Path(__file__).with_name("file-icons.toml")
VERSION = "5.41.0"
REGISTRY = "https://registry.npmjs.org/material-icon-theme"
ARCHIVE = f"{REGISTRY}/-/material-icon-theme-{VERSION}.tgz"
# dist.integrity and gitHead at https://registry.npmjs.org/material-icon-theme/5.41.0
INTEGRITY = "sha512-IRjOqhhqX0ELmXCVMvNcnLmvE/ARlSTfTF7OtiFQWQSMcD9F0uZSZY/5og+CphDZaIbifITHpNIOldiev7/NYw=="
COMMIT = "fc676cab6b20f7db908c22bebc518a51349bf8e0"
MANIFEST = "package/dist/material-icons.json"
MAX_SVG = 8192


def require(ok, message):
    if not ok:
        raise ValueError(message)


def read(path, limit):
    def regular(p, flags):
        return os.open(p, flags | os.O_NOFOLLOW | os.O_NONBLOCK)

    with open(path, "rb", opener=regular) as f:
        require(stat.S_ISREG(os.fstat(f.fileno()).st_mode), f"not a regular file: {path}")
        data = f.read(limit + 1)
    require(len(data) <= limit, f"oversized input: {path}")
    return data


def verified_tar(path):
    data = read(path, 512 * 1024)
    digest = base64.b64encode(hashlib.sha512(data).digest()).decode("ascii")
    require("sha512-" + digest == INTEGRITY, "material-icon-theme SHA-512 mismatch")
    limit = 4 * 1024 * 1024
    with gzip.GzipFile(fileobj=io.BytesIO(data)) as f:
        raw = f.read(limit + 1)
    require(len(raw) <= limit, "oversized tar")
    return raw


def members(raw):
    # Inspect plain headers only. Never interpret links, sparse files, extended
    # headers or archive-owned names as filesystem paths.
    index = {}
    pos = 0
    while raw[pos:pos + 512] != bytes(512):
        require(pos + 512 <= len(raw) and len(index) < 1600, "invalid tar length")
        header = tarfile.TarInfo.frombuf(raw[pos:pos + 512], "ascii", "strict")
        name = header.name
        require(header.type == tarfile.REGTYPE and not header.linkname, "not a plain file")
        require(re.fullmatch(r"package/(?:[\w.-]+/)*[\w.-]+", name, re.ASCII)
                and not {".", ".."}.intersection(name.split("/")), "unsafe member name")
        require(name not in index, f"duplicate member: {name}")
        pos += 512
        require(0 <= header.size <= len(raw) - pos, "invalid member length")
        index[name] = (pos, header.size)
        pos += (header.size + 511) // 512 * 512
    require(len(raw) - pos >= 1024 and not any(raw[pos:]), "unexpected trailing data")

    def get(name, limit):
        require(name in index, f"missing member: {name}")
        start, size = index[name]
        require(size <= limit, f"oversized member: {name}")
        return raw[start:start + size]

    return get


NUMBER = r"-?(?:[0-9]{1,4}(?:\.[0-9]{1,8})?|\.[0-9]{1,8})"
SVG_NS = "http://www.w3.org/2000/svg"
ATTRS = {
    "svg": {"xmlns", "viewBox", "xml:space", "fill"},
    "g": {"fill", "transform", "stroke-width"},
    "path": {"fill", "transform", "d"},
    "circle": {"fill", "transform", "cx", "cy", "r"},
}


def validate_svg(data):
    require(0 < len(data) <= MAX_SVG and data.isascii() and data.startswith(b"<svg "), "invalid SVG")
    # Exclude declarations, processing instructions, entities and alternate encodings
    # before the XML parser sees them. Keep accepted upstream bytes unchanged.
    require(not any(s in data for s in (b"<!", b"<?", b"&", b"\0")), "unsafe XML")
    stack = []
    shapes = 0

    def start(tag, attrs):
        nonlocal shapes
        require(tag in ATTRS and attrs.keys() <= ATTRS[tag],
                f"unsupported SVG element or attribute: {tag}")
        require(len(stack) < 5 and (not stack or stack[-1] in ("svg", "g")), "invalid SVG nesting")
        require((tag == "svg") == (not stack), "invalid SVG root")
        stack.append(tag)
        if tag == "svg":
            require(attrs.get("xmlns") == SVG_NS, "invalid SVG namespace")
            require(attrs.get("xml:space", "preserve") == "preserve", "invalid xml:space")
            box = attrs.get("viewBox", "").split()
            require(len(box) == 4 and all(re.fullmatch(NUMBER, n) for n in box)
                    and all(1 <= float(n) <= 4096 for n in box[2:]), "invalid viewBox")
        if tag == "path":
            path = attrs.get("d", "")
            require(re.fullmatch(r"[Mm] *[-.0-9][0-9., +MmZzLlHhVvCcSsQqTtAa-]+", path)
                    and not re.search(r"[0-9]{9}", path), "invalid path data")
            shapes += 1
        if tag == "circle":
            require({"cx", "cy", "r"} <= attrs.keys(), "missing circle geometry")
            shapes += 1
        for key in attrs.keys() & {"cx", "cy", "r", "stroke-width"}:
            require(re.fullmatch(NUMBER, attrs[key]), "invalid dimension")
        if "fill" in attrs:
            require(re.fullmatch(r"none|#[a-fA-F0-9]{6}", attrs["fill"]), "invalid fill")
        if "transform" in attrs:
            transform = re.fullmatch(rf"(translate|scale|rotate)\(({NUMBER})(?: ({NUMBER}))?\)",
                                     attrs["transform"])
            require(transform, "invalid transform")
            kind, x, y = transform.groups()
            if kind == "scale":
                require(all(0.01 <= abs(float(n)) <= 10 for n in (x, y or x)), "invalid scale")
            if kind == "rotate":
                require(y is None, "invalid rotation")

    def text(value):
        require(not value.strip(), "unexpected SVG text")

    parser = expat.ParserCreate()
    parser.StartElementHandler = start
    parser.EndElementHandler = lambda tag: stack.pop()
    parser.CharacterDataHandler = text
    parser.Parse(data, True)
    require(0 < shapes <= 64, "invalid shape count")


# These two exact originals use gradient references. Take only their single path's
# coordinates and a solid stop colour. Do not admit gradients or URLs to the grammar.
FLAT = {
    "kotlin": ("94583b191f9a789872fa733c70d9ad3e0a8ad81fdafd4c2cda02063b0efe2500", "#d500f9"),
    "maven": ("93f742e09e3081982537cb23dcd2bd4c41c6e916bedbf4a5443ee99700fc1865", "#d32f2f"),
}


def artwork(key, data):
    if key in FLAT:
        digest, fill = FLAT[key]
        require(hashlib.sha256(data).hexdigest() == digest, f"unreviewed gradient: {key}")
        coords = data.split(b' d="')[1].split(b'"')[0].decode("ascii")
        data = (f'<svg xmlns="{SVG_NS}" viewBox="0 0 24 24">'
                f'<path fill="{fill}" d="{coords}"/></svg>').encode("ascii")
    if key == "toml":
        # One asset serves both skins. Keep the previous T, which is legible
        # on both, rather than the pale T intended only for dark surfaces.
        require(data.count(b'fill="#cfd8dc"') == 1, "unexpected TOML artwork")
        data = data.replace(b'fill="#cfd8dc"', b'fill="#78909c"') + b"\n"
    validate_svg(data)
    return data


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate key: {key}")
        result[key] = value
    return result


def mapping(rules, manifest):
    def group(name, upstream=None):
        pairs = [(key, icon) for icon, keys in rules[name].items() for key in keys.split()]
        if upstream:
            pairs.extend((key, manifest[upstream][key]) for key in rules["upstream"][name].split())
        return unique(pairs)

    names = group("names", "fileNames")
    suffixes = group("suffixes", "fileExtensions")
    patterns = group("patterns")
    paths = unique(((folder, ext), rule["icon"]) for folder, rule in rules["paths"].items()
                   for ext in rule["suffixes"].split())
    icons = {"file": "document"}
    keys = {key for group in (names, suffixes, patterns, paths) for key in group.values()}
    for key in sorted(keys):
        require(re.fullmatch("[a-z][a-z0-9-]*", key), "unsafe icon key")
        icons[f"file-{key}"] = rules["aliases"].get(key, key)

    def variant(stem):
        return stem.title().replace("-", "")

    lines = ["// Generated by scripts/generate-file-icons.py. Edit scripts/file-icons.toml instead.",
             "file_icons! {"]
    for stem in icons:
        lines.append(f'    {variant(stem)} => "{stem}",')
    lines.extend(["}", "", "use AppIcon::*;", "const FALLBACK: AppIcon = File;"])
    depth = max(key.count(".") + 1 for key in suffixes)
    lines.append(f"const SUFFIX_DEPTH: usize = {depth};")

    def table(name, types, rows):
        lines.append(f"\nconst {name}: &[({types}, AppIcon)] = &[")
        for parts, icon in rows:
            for part in parts:
                require(isinstance(part, bool) or re.fullmatch(r"[a-z0-9._+/-]*", part), f"invalid rule: {part}")
            args = ", ".join(map(json.dumps, parts))
            lines.append(f'    ({args}, File{variant(icon)}),')
        lines.append("];")

    def spans():
        for key, icon in patterns.items():
            require(key.count("*") == 1 and "?" not in key.replace("?*", ""), "invalid pattern")
            prefix, suffix = key.split("*")
            yield (prefix.removesuffix("?"), suffix, prefix.endswith("?")), icon

    table("PATHS", "&str, &str", sorted(paths.items()))
    table("FILE_STEMS", "&str", [((key,), names[key]) for key in sorted(names)])
    table("PATTERNS", "&str, &str, bool", spans())
    table("FILE_SUFFIXES", "&str", [((key,), suffixes[key]) for key in sorted(suffixes)])
    return icons, ("\n".join(lines) + "\n").encode()


def generate(archive):
    get = members(verified_tar(archive))
    manifest = json.loads(get(MANIFEST, 512 * 1024), object_pairs_hook=unique)
    rules = tomllib.loads(read(RULES, 32768).decode())
    icons, table = mapping(rules, manifest)
    output = {ICONS / "file-icons.rs": table}
    license_text = get("package/LICENSE", 4096)
    output[ICONS / "LICENSE-Material"] = license_text
    source = f"https://github.com/material-extensions/vscode-material-icon-theme/tree/{COMMIT}"
    intro = f"""The file icons in `crates/ui/icons` come from [Material Icon Theme {VERSION}]({source}) under the MIT license.
Product names and logos belong to their respective owners. Their use identifies files and does not imply endorsement.
Kotlin and Maven use solid fills instead of gradients. TOML uses a blue-grey letter on both skins.
"""
    sources = [
        "# File icon sources", "", intro,
        f"[Archive]({ARCHIVE}) · [Registry metadata]({REGISTRY}/{VERSION}) · [License](LICENSE-Material)",
        "", f"`{INTEGRITY}`", "", "Bundled file | Archive member | License", "--- | --- | ---",
    ]
    for stem, key in icons.items():
        require(re.fullmatch("[a-z][a-z0-9_-]*", key), "unsafe upstream key")
        require(manifest["iconDefinitions"][key]["iconPath"] == f"./../icons/{key}.svg", "unexpected icon path")
        member = f"package/icons/{key}.svg"
        output[ICONS / f"{stem}.svg"] = artwork(key, get(member, MAX_SVG))
        sources.append(f"`{stem}.svg` | `{member}` | MIT")
    output[ICONS / "SOURCES.md"] = ("\n".join(sources) + "\n").encode()
    before, marker, after = read(NOTICES, 65536).decode().partition("## Material Icon Theme\n")
    require(marker and "\n## " not in after, "expected a final Material Icon Theme section")
    inventory = "\n".join(f"- `{stem}.svg` from `icons/{key}.svg`" for stem, key in icons.items())
    output[NOTICES] = (before + marker + "\n" + intro + "\n" + inventory + "\n\n").encode() + license_text
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help=ARCHIVE)
    parser.add_argument("--check", action="store_true", help="compare without writing")
    args = parser.parse_args()
    output = generate(args.archive)
    extra = set(ICONS.glob("file*.svg")) - output.keys()
    require(not extra, f"remove obsolete icons: {extra}")
    changed = []
    for path, data in output.items():
        require(not path.is_symlink(), f"unexpected symlink: {path}")
        if not path.exists() or read(path, 65536) != data:
            changed.append(str(path.relative_to(ROOT)))
            if not args.check:
                path.write_bytes(data)
    count = sum(path.suffix == ".svg" for path in output)
    print(f"{VERSION}: {count} icons, changed files: {len(changed)}", *changed, sep="\n")
    if args.check and changed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
