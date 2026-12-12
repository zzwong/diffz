# GitHub description images

In a GitHub.com pull request, Description shows standalone PNG and JPEG screenshots between paragraphs. A visible GitHub attachment loads automatically. For other supported hosts the card names the host and waits for Load. If scrolling cuts off the host or the button, the first press only brings them into view. Press Load again with both fully visible to request that picture. Click a picture or press Enter to see it fitted to the window. Esc returns to the picture. Inline and table images stay text or links.

The panel requests only pictures that intersect its scroll clip. Closing the panel, covering it with a dialog, menu or fitted viewer, or switching away from the window cancels pending panel requests. The viewer keeps its picture. When the panel returns to the foreground, it requests only the pictures now in view. A press interrupted by an overlay cannot grant permission. Switching or refreshing the review clears consent and invalidates outstanding work, even at the same head. The file pair and description share two read and decode slots and a 192 MiB texture budget including borders. If retiring offscreen pictures is not enough, a notice replaces a preview rather than requesting it repeatedly.

In a new GitHub description, `[Image unavailable]` replaces inline image data and recognized signed destinations before the review is saved. Home filters the same body before taking a text excerpt. Resuming a saved review does not filter or rewrite it. A fresh provider read still updates the snapshot under its existing identity.

The filter uses original Markdown spans and the first matching reference definition. It replaces a sensitive image or alternate source, including its title or attributes, and removes sensitive definitions. It checks `src`, `srcset`, links around thumbnails and Markdown images inside HTML even when the reader cannot display them. These checks never authorize an image read.

A signing parameter on a documentation link does not make it an image, even if the author encodes the key or puts the URL in backticks. The filter checks the image context, known attachment addresses and image file extensions. It keeps a separate label but withholds a label that repeats the signed image address. Both previews keep unavailable text separate from Markdown punctuation when they hide comments. Home shows plain brackets even when a reference definition requires escapes in the saved Markdown. Non-image data links and literal Markdown examples stay intact.

The filter checks nested images in the original source because the parser omits them from the outer image’s alt text. It exposes one layer per pass, up to eight passes. At that limit it checks inline destinations together and can replace the remaining nested image as a unit.

## Calling the reader

Use `diffz_core::review_details::description::blocks` on a worker with the current `Arc<Snapshot>`. `Block::Text` is display Markdown, never a request. `Block::Image` gives the original UTF-8 byte range, alt text, optional declared dimensions and a `Source`. Keep the reference only for this open review. Two occurrences of the same URL have distinct references. A new snapshot allocation invalidates the reference even if the snapshot ID stays the same.

Only an entire root paragraph containing one literal Markdown image or a whole quoted `<img>` with `src`, `width`, `height` and optional `alt` can become an image. The parser uses original GFM positions and the same code and hidden-comment handling as the description preview. It does not promote links, bare URLs, code examples, table cells or nested labels. Blank lines do not end an HTML wrapper. Only a matching closing tag ends a non-void element. It limits the body to 128 KiB, each candidate to 4096 bytes, alt text to 512 bytes and the result to 32 pictures. Larger bodies get an unavailable preview. Extra occurrences stay in the text.

The projection resolves reference links before splitting the text. Inline and table images can become text links, including HTML sources with escaped query separators. An enclosing link keeps its own destination. Generated markup can add at most 128 KiB of link expansion. The projection checks the resulting Markdown for image resources before returning it. If a block still contains an image, it shows an unavailable preview instead. These checks do not grant access.

`WorkbenchServices::description_access` does not resolve names or start a process. It returns:

- `Blocked`: do not offer a read.
- `Attachment`: a caller can request the picture with `read_description_image(current, source, None, cancel)`.
- `Load { host, .. }`: show that exact host and a Load action. Only on activation pass `Some(prompt)` for that occurrence. Never remember consent by host or reuse it on refresh.

The reader checks the current GitHub.com pull request, reference and policy again. Cancel work when replacing a review and discard stale results. The result is encoded bytes or a fixed `Failure`, not a decoded picture. Pass the bytes through `media::decode` with the default budget on the shared decode queue. Do not persist or log the result, the address or response headers. The Description panel supplies the prompt only for an occurrence the reader has activated.

## Transport limits

The only automatic route is `https://github.com/user-attachments/assets/<uuid>` with a lowercase 8-4-4-4-12 hex identifier. At most three redirects can go to exactly `private-user-images.githubusercontent.com` or `user-images.githubusercontent.com`. Neither is a starting host. Other public hosts require Load and cannot redirect. The address grammar deliberately rejects noncanonical forms, including escaped bytes, non-ASCII hostnames, userinfo, ports, fragments and dot segments.

Each hop runs the system resolver (`getent ahosts` on Linux, `dscacheutil` on macOS) with a fully qualified name. Every returned address must pass the public-address check. The system curl gets one pinned address with `--resolve` and the original hostname for TLS. The URL goes through stdin, not arguments. Each process starts with an empty environment. Curl reads no user config, follows no redirects itself and receives no credentials, cookies or proxy settings.

The read has 20 seconds across all hops, including DNS. Each lookup has 5 seconds and 8192 output bytes. Curl has a 5-second connection timeout and a 5-second low-speed limit. Headers share 32 KiB and bodies share 16 MiB across responses, including redirects. The limits apply to process output, not TLS overhead. The reader requires one HTTP/1.1 response and a final 200 with an exact Content-Length, no transfer or content encoding, PNG or JPEG MIME matching the file header, at most 8192 pixels on either side and 16 million pixels in total. Full decoding remains a separate check.

## Limits of verification

The tests use invented descriptions and fake command-line tools. They do not verify a live redirect chain, private access, TLS, system DNS behavior or the installed curl version. Authenticated downloads, chunked responses and addresses outside the narrow grammar can fail. The ingest filter recognizes embedded image destinations and common signing parameters, including JWT, AWS and Google signatures and explicit signature or token values. It is not a general secret scanner. It does not change comments, other providers or old sessions.
