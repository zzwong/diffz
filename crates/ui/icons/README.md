# Built-in file icons

Edit [file-icons.toml](../../../scripts/file-icons.toml), not `file-icons.rs`.
The recipe selects a few names and suffixes from Material Icon Theme's manifest.
The other groups keep diffz's own associations. An alias pairs a stable diffz
asset name with a different upstream key. The generated tables use the idea
of file stems, suffixes and icon keys from Zed, with path and variant rules
for diffz. The app never loads an icon theme or SVG from the review.

Match the displayed Git path with ASCII case folded. Only `/` separates
components. In order:

1. Match the immediate parent directory on complete segments and the last
   extension. For example, `.github/workflows/compose.yml` is a workflow,
   even in a subtree, but `.github/workflows/examples/compose.yml` is not.
2. Match the whole basename, including any leading dot.
3. Match basename variants in declaration order. Each has one variable
   span: `*` allows an empty span, `?*` requires a nonempty one.
4. Use the longest matching dot suffix, including on hidden files. For
   example, `app.d.ts` and `.d.ts` match `d.ts`, but `d.ts` matches `ts`.
5. Use the document icon.

## Regenerate

Use Python 3.11 or newer on Linux or macOS. Save the [5.41.0 archive](https://registry.npmjs.org/material-icon-theme/-/material-icon-theme-5.41.0.tgz) outside the checkout. Do not unpack or install it.
From the repository root, with `archive` set to that file:

```sh
python3 -I scripts/generate-file-icons.py "$archive"
python3 -I scripts/generate-file-icons.py --check "$archive"
python3 -I -B scripts/tests/test_file_icons.py
cargo test --locked -p diffz-ui --lib -- icons:: design::file_icon::
```

The script checks SHA-512 before decompression and reads only the manifest,
license and selected SVG members. It keeps inert geometry and solid fills.
For the two originals with gradients it checks their individual digests and
copies only path coordinates into new solid shapes. Both skins share the
same artwork, so the recipe uses the `pnpm_light` grid and keeps the TOML
letter blue-grey for visibility on both surfaces. The SVG check rejects
references, including local ones. Cargo uses the checked-in output directly.

For a new release, check `dist.integrity`, `dist.tarball` and `gitHead` in the
[version metadata](https://registry.npmjs.org/material-icon-theme/5.41.0)
before updating the constants. Review every changed rule, both mask and
colour artwork on both skins, [SOURCES.md](SOURCES.md), `LICENSE-Material`
and the packaged list in `THIRD_PARTY_NOTICES.md`. Commit them together.
