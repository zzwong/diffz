# GitHub description images

Opening a review does not request an image. The description still shows links and text. In a new GitHub description, `[Image unavailable]` replaces inline image data and recognized signed destinations before the review is saved. Home filters the same body before taking a text excerpt. Resuming a saved review does not filter or rewrite it. A fresh provider read still updates the snapshot under its existing identity.

## Calling the reader

Use `diffz_core::review_details::description::blocks` on a worker with the current `Arc<Snapshot>`. `Block::Text` is display Markdown, never a request. `Block::Image` gives the original UTF-8 byte range, alt text, optional declared dimensions and a `Source`. Keep the reference only for this open review. Two occurrences of the same URL have distinct references. A new snapshot allocation invalidates the reference even if the snapshot ID stays the same.

Only an entire root paragraph containing one literal Markdown image or a whole quoted `<img>` with `src`, `width`, `height` and optional `alt` can become an image. The parser uses original GFM positions and the same code and hidden-comment handling as the description preview. It does not promote links, bare URLs, code examples, table cells or nested markup. It limits the body to 128 KiB, each candidate to 4096 bytes, alt text to 512 bytes and the result to 32 pictures. Larger bodies get an unavailable preview. Extra occurrences stay in the text.

`WorkbenchServices::description_access` does not resolve names or start a process. It returns:

- `Blocked`: do not offer a read.
- `Attachment`: a caller can request the picture with `read_description_image(current, source, None, cancel)`.
- `Load { host, .. }`: show that exact host and a Load action. Only on activation pass `Some(prompt)` for that occurrence. Never remember consent by host or reuse it on refresh.

The reader checks the current GitHub.com pull request, reference and policy again. Cancel work when replacing a review and discard stale results. The result is encoded bytes or a fixed `Failure`, not a decoded picture. Pass the bytes through `media::decode` with the default budget on the shared decode queue. Do not persist or log the result, the address or response headers. No view calls the reader yet.

## Transport limits

The only automatic route is `https://github.com/user-attachments/assets/<uuid>` with a lowercase 8-4-4-4-12 hex identifier. At most three redirects can go to exactly `private-user-images.githubusercontent.com` or `user-images.githubusercontent.com`. Neither is a starting host. Other public hosts require Load and cannot redirect. The address grammar deliberately rejects noncanonical forms, including escaped bytes, non-ASCII hostnames, userinfo, ports, fragments and dot segments.

Each hop runs the system resolver (`getent ahosts` on Linux, `dscacheutil` on macOS) with a fully qualified name. Every returned address must pass the public-address check. The system curl gets one pinned address with `--resolve` and the original hostname for TLS. The URL goes through stdin, not arguments. Each process starts with an empty environment. Curl reads no user config, follows no redirects itself and receives no credentials, cookies or proxy settings.

The read has 20 seconds across all hops, including DNS. Each lookup has 5 seconds and 8192 output bytes. Curl has a 5-second connection timeout and a 5-second low-speed limit. Headers share 32 KiB and bodies share 16 MiB across responses, including redirects. The limits apply to process output, not TLS overhead. The reader requires one HTTP/1.1 response and a final 200 with an exact Content-Length, no transfer or content encoding, PNG or JPEG MIME matching the file header, at most 8192 pixels on either side and 16 million pixels in total. Full decoding remains a separate check.

## Limits of verification

The tests use invented descriptions and fake command-line tools. They do not verify a live redirect chain, private access, TLS, system DNS behavior or the installed curl version. Authenticated downloads, chunked responses and addresses outside the narrow grammar can fail. The ingest filter recognizes literal data images and common signing parameters, including JWT, AWS, Google and signature or token keys. It is not a general secret scanner. It does not change comments, other providers or old sessions.
