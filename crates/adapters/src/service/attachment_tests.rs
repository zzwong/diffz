mod video;
use super::*;
use crate::{fake_cli::write_executable, github::attachments::Client};
use diffz_core::review_details::description::{self, Access, Block, Failure, Source};
use std::{
    fs,
    io::Read,
    process::Command,
    time::{Duration, Instant},
};

const ENTRY: &str =
    "https://github.com/user-attachments/assets/12345678-1234-4234-8234-123456789011";
const OUTSIDE: &str = "https://images.example.org/a.png";
const FIRST: &str = "https://private-user-images.githubusercontent.com/a?jwt=DEMO_REDIRECT";
const SECOND: &str = "https://user-images.githubusercontent.com/b";
// A 1 × 1 RGB PNG with an invented marker in a tEXt chunk.
const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\x90wS\xde\
    \0\0\0\x12tEXtLabel\0DEMO_PAYLOAD\x16~it\0\0\0\x0cIDATx\x9cc`p\x98\0\0\x01\x14\0\xd1\xfftk\x01\
    \0\0\0\0IEND\xaeB`\x82";

// The tools get no scenario settings from the environment. They record labels only.
const TOOL: &str = r#"#!/usr/bin/python3 -I
import sys, os, pathlib, time
root = pathlib.Path(__file__).parent
# An unexpected call must be visible even when the service expects a failed read.
def unexpected(kind, value, trace):
    if kind != BrokenPipeError:  # The aggregate cap can close the pipe mid-response.
        with (root/'calls').open('a') as log: print('unexpected',file=log)
sys.excepthook = unexpected
# The system Python launcher can add variables even to an empty environment.
# Compare names only. Never record inherited values or tool arguments.
if sys.argv[1:] == ['--empty-environment']:
    (root/'environment').write_text('\n'.join(sorted(os.environ)))
    sys.exit(0)
assert set(os.environ) == set((root/'environment').read_text().splitlines())
if sys.argv[1:] == ['--check-environment']:
    sys.exit(0)
"#;
const RESOLVER: &str = r#"
assert sys.argv[1:-1] in (['ahosts'], ['-q','host','-a','name'])
i = (root/'calls').read_text().count('dns') + 1 if (root/'calls').exists() else 1
expected, _ = (root/f'expect{i}').read_text().splitlines()
assert sys.argv[-1] == expected.split('/')[2] + '.'
with (root/'calls').open('a') as log: print('dns',file=log)
if (root/'stall-dns').exists(): time.sleep(15)
for ip in (root/'answers').read_text().split():
    print('ip_address: '+ip if sys.platform=='darwin' else ip+' STREAM')
"#;
const CURL: &str = r#"
args = sys.argv[1:]
url = sys.stdin.read()
i = (root/'calls').read_text().count('curl') + 1
expected, allowance = (root/f'expect{i}').read_text().splitlines()
assert url == f'url = "{expected}"\n'
name = expected.split('/')[2]
assert args == ['--disable','--silent','--globoff','--http1.1','--proto','=https','--proxy','','--noproxy','*',
    '--max-redirs','0','--raw','--header','Accept-Encoding: identity','--connect-timeout','5',
    '--speed-limit','1','--speed-time','5','--max-time','20','--max-filesize',allowance,
    '--resolve',name+':443:93.184.216.34','--dump-header','/dev/stderr','--config','-']
with (root/'calls').open('a') as log: print('curl',file=log)
if (root/'stall').exists():
    sys.stdout.buffer.write(b'partial'); sys.stdout.flush(); (root/'partial').touch(); time.sleep(15)
if (root/'error').exists():
    print(url+'DEMO_ERROR',file=sys.stderr); sys.exit(1)
sys.stderr.buffer.write((root/f'head{i}').read_bytes())
sys.stdout.buffer.write((root/f'body{i}').read_bytes())
"#;
const GH: &str = r#"#!/usr/bin/python3 -I
import pathlib, json, sys
root = pathlib.Path(__file__).parent
endpoint = sys.argv[-1].split('?')[0]
assert 'application/vnd.github.html' not in ' '.join(sys.argv)
base = 'a'*40
raw = None
if endpoint == 'user': data = {'login':'demo'}
elif endpoint.endswith('/pulls/7'):
    diff = 'Accept: application/vnd.github.diff' in sys.argv
    if (root/('diff-failure' if diff else 'metadata-failure')).exists():
        print((root/'description').read_text(),file=sys.stderr); sys.exit(1)
    if diff:
        raw = 'diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n'
    else:
        data = {'number':7,'title':'Preview','base':{'sha':base,'repo':{'id':1,'name':'demo','owner':{'login':'acme'}}},
                'head':{'sha':'b'*40},'body':(root/'description').read_text(),'state':'open','changed_files':1}
elif '/compare/' in endpoint: data = {'merge_base_commit':{'sha':base}}
elif endpoint.endswith('/files'): data = [{'filename':'f','changes':2}]
elif endpoint.endswith(('/reviews','/comments')): data = []
else: data = {'check_runs':[], 'workflow_runs':[], 'statuses':[]}
sys.stdout.write('HTTP/1.1 200 OK\r\n\r\n'+(raw or json.dumps(data)))
"#;

struct Fixture {
    services: Services,
    dir: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut services = Services::new(&root.join("state"), false).unwrap();
        write_executable(&root.join("gh"), GH);
        write_executable(&root.join("dns"), &format!("{TOOL}{RESOLVER}"));
        write_executable(&root.join("curl"), &format!("{TOOL}{CURL}"));
        let clean = Command::new(root.join("dns"))
            .arg("--empty-environment")
            .env_clear()
            .current_dir("/")
            .status()
            .unwrap();
        assert!(clean.success());
        services.gh_reader = Some(Arc::new(GithubReader::new(root.join("gh"))));
        services.register(
            Arc::new(GithubProvider::new(services.gh_reader.clone())),
            false,
        );
        services.attachments = Client {
            resolver: root.join("dns"),
            curl: root.join("curl"),
        };
        fs::write(root.join("answers"), "93.184.216.34").unwrap();
        Self { services, dir }
    }
    fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        fs::write(self.dir.path().join(path), data).unwrap();
    }
    fn open(&self, body: &str) -> Arc<Snapshot> {
        self.write("description", body);
        Arc::new(
            self.services
                .open(
                    OpenRequest::Remote {
                        provider: ProviderId::GITHUB,
                        address: "acme/demo#7".into(),
                    },
                    Cancellation::default(),
                )
                .unwrap()
                .snapshot,
        )
    }
    fn briefing(&self) -> String {
        let home = self
            .services
            .home_pr_briefing(&ProviderId::GITHUB, "acme/demo", 7, Cancellation::default())
            .unwrap();
        assert_eq!(home.summary.number, 7);
        home.body_excerpt
    }
    fn expect(&self, hops: &[(&str, usize)]) {
        for (i, (url, mib)) in hops.iter().enumerate() {
            self.write(
                &format!("expect{}", i + 1),
                format!("{url}\n{}", mib * 1024 * 1024),
            );
        }
    }
    fn reply(&self, i: usize, head: &str, body: &[u8]) {
        self.write(&format!("head{i}"), format!("HTTP/1.1 {head}\r\n\r\n"));
        self.write(&format!("body{i}"), body);
    }
    fn image(&self, i: usize) {
        self.reply(
            i,
            &format!(
                "200 OK\r\nContent-Type: image/png\r\nContent-Length: {}",
                IMAGE.len()
            ),
            IMAGE,
        );
    }
    fn redirect(&self, i: usize, url: &str) {
        self.reply(i, &format!("302 Found\r\nLocation: {url}"), b"");
    }
    fn calls(&self) -> String {
        fs::read_to_string(self.dir.path().join("calls")).unwrap_or_default()
    }
    fn read(
        &self,
        current: &Arc<Snapshot>,
        source: &Source,
        load: Option<Access>,
    ) -> std::result::Result<Vec<u8>, Failure> {
        self.services
            .read_description_image(current, source, load, Cancellation::default())
    }
}
fn sources(current: &Arc<Snapshot>) -> Vec<Source> {
    description::blocks(current)
        .into_iter()
        .filter_map(|b| match b {
            Block::Image(p) => Some(p.source),
            _ => None,
        })
        .collect()
}

#[test]
fn only_explicit_load_for_this_review_occurrence_and_displayed_host_starts_dns() {
    let f = Fixture::new();
    let s = f.open(&format!(
        "![a]({OUTSIDE})\n\n![b]({OUTSIDE})\n\n![c]({ENTRY})"
    ));
    let src = sources(&s);
    let load = || f.services.description_access(&s, &src[0]);
    assert!(matches!(load(), Access::Load{ host, .. } if host == "images.example.org"));
    assert_eq!(f.read(&s, &src[0], None), Err(Failure::ConsentRequired));
    assert_eq!(
        f.read(&s, &src[1], Some(load())),
        Err(Failure::ConsentRequired)
    );
    assert_eq!(
        f.read(
            &s,
            &src[0],
            Some(Access::Load {
                source: src[0].clone(),
                host: "elsewhere.example.org".into()
            })
        ),
        Err(Failure::ConsentRequired)
    );
    let reopened = Arc::new((*s).clone());
    assert_eq!(
        f.read(&reopened, &src[0], Some(load())),
        Err(Failure::Blocked)
    );
    assert_eq!(
        f.read(&reopened, &sources(&reopened)[0], Some(load())),
        Err(Failure::ConsentRequired)
    );
    assert_eq!(
        f.services.description_access(&s, &src[2]),
        Access::Attachment
    );
    assert!(f.calls().is_empty());
    f.expect(&[(OUTSIDE, 16), (OUTSIDE, 16)]);
    f.image(1);
    assert!(f.read(&s, &src[0], Some(load())).is_ok());
    f.redirect(2, FIRST);
    assert_eq!(f.read(&s, &src[0], Some(load())), Err(Failure::Redirect));
    assert_eq!(f.calls(), "dns\ncurl\ndns\ncurl\n");
}

#[test]
fn fake_tools_reject_an_extra_environment_variable() {
    let fixture = Fixture::new();
    for name in ["dns", "curl"] {
        let mut tool = Command::new(fixture.dir.path().join(name));
        tool.arg("--check-environment").env_clear().current_dir("/");
        assert!(tool.status().unwrap().success());
        assert!(
            !tool
                .env("DIFFZ_TEST_EXTRA", "1")
                .status()
                .unwrap()
                .success()
        );
    }
    assert_eq!(fixture.calls(), "unexpected\nunexpected\n");
}

#[test]
fn fake_hops_reject_a_different_host_path_or_allowance_without_logging_arguments() {
    let other = ENTRY.replace("9011", "9012");
    for (url, mib, calls) in [
        (OUTSIDE, 16, "unexpected\n"),
        (other.as_str(), 16, "dns\nunexpected\n"),
        (ENTRY, 15, "dns\nunexpected\n"),
    ] {
        let f = Fixture::new();
        let s = f.open(&format!("![a]({ENTRY})"));
        f.expect(&[(url, mib)]);
        f.image(1);
        assert_eq!(f.read(&s, &sources(&s)[0], None), Err(Failure::Unavailable));
        assert_eq!(f.calls(), calls);
    }
}

#[test]
fn validates_every_hop_and_rejects_mixed_resolution_before_connect() {
    let f = Fixture::new();
    let s = f.open(&format!("![a]({ENTRY})"));
    let read = || f.read(&s, &sources(&s)[0], None);
    f.expect(&[
        (ENTRY, 16),
        (ENTRY, 16),
        (FIRST, 16),
        (ENTRY, 16),
        (FIRST, 16),
        (SECOND, 16),
        ("https://user-images.githubusercontent.com/b/c", 16),
        (ENTRY, 16),
    ]);
    f.redirect(1, OUTSIDE);
    assert_eq!(read(), Err(Failure::Redirect));
    assert_eq!(f.calls(), "dns\ncurl\n");
    f.redirect(2, FIRST);
    f.redirect(3, "https://user-images.githubusercontent.com.example.org/b");
    assert_eq!(read(), Err(Failure::Redirect));
    assert_eq!(f.calls(), "dns\ncurl\n".repeat(3));
    f.redirect(4, FIRST);
    f.redirect(5, SECOND);
    f.redirect(6, &format!("{SECOND}/c"));
    f.redirect(7, &format!("{SECOND}/d"));
    assert_eq!(read(), Err(Failure::Redirect));
    assert_eq!(f.calls(), "dns\ncurl\n".repeat(7));
    f.write("answers", "93.184.216.34\n::1");
    assert_eq!(read(), Err(Failure::Blocked));
    assert_eq!(f.calls(), "dns\ncurl\n".repeat(7) + "dns\n");
}

fn check_description(f: &Fixture, body: &str, safe: &str) -> Arc<Snapshot> {
    let s = f.open(body);
    let home = f.briefing();
    let db = rusqlite::Connection::open(f.dir.path().join("state/review.sqlite3")).unwrap();
    let packed: Vec<u8> = db
        .query_row("SELECT data FROM snapshots", [], |r| r.get(0))
        .unwrap();
    let mut json = String::new();
    flate2::read::ZlibDecoder::new(&packed[..])
        .read_to_string(&mut json)
        .unwrap();
    let stored: Snapshot = serde_json::from_str(&json).unwrap();
    let resumed = f
        .services
        .open(OpenRequest::Resume(s.id.clone()), Cancellation::default())
        .unwrap()
        .snapshot;
    for text in [&home, &json] {
        assert!(!text.contains("DEMO_") && !text.contains("data:image"));
    }
    assert_eq!(home, safe);
    for snapshot in [s.as_ref(), &stored, &resumed] {
        assert!(snapshot.verify_identity());
        assert_eq!(snapshot.id, s.id);
        assert_eq!(snapshot.overview.description.as_deref(), Some(safe));
    }
    assert!(f.calls().is_empty());
    s
}

#[test]
fn withheld_thumbnails_keep_demo_links_in_home_storage_and_resume() {
    let f = Fixture::new();
    let body = "[![Watch the demo](https://private-user-images.githubusercontent.com/1/thumb.png?jwt=X)](https://example.com/demo)";
    let safe = "[[Image unavailable]](https://example.com/demo)";
    let reference = format!("[![Preview]({FIRST})][demo]\n\n[demo]: https://example.com/demo");
    let saved = check_description(
        &f,
        &format!("{body}\n\n{reference}"),
        &format!("{safe}\n\n[[Image unavailable]][demo]\n\n[demo]: https://example.com/demo"),
    );
    fs::remove_file(f.dir.path().join("gh")).unwrap();
    let resumed = f
        .services
        .open(
            OpenRequest::Resume(saved.id.clone()),
            Cancellation::default(),
        )
        .unwrap();
    let expected = format!("{safe}\n\n{safe}\n\n[demo]: https://example.com/demo");
    assert!(
        matches!(&description::blocks(&Arc::new(resumed.snapshot))[..], [Block::Text(t)] if t == &expected)
    );
    assert!(f.calls().is_empty());
}

#[test]
fn withheld_reference_destinations_survive_storage_and_offline_resume() {
    use crate::github::description::for_storage;
    use description::Passage;
    use diffz_core::review_details::visible_markdown;

    let image = "![Still](https://example.org/preview.png?jwt=X)";
    let video = "https://github.com/user-attachments/assets/sample.mp4";
    let guide = "https://example.org/guide";
    for (id, middle, title) in [
        (
            "guide",
            "<!-- comment -->[guide]: https://example.org/other",
            " \"Guide <!--version-->\"",
        ),
        ("guide<!--r-->", "[guide]: https://example.org/other", ""),
        ("guide", video, " \"Guide <!--version-->\""),
    ] {
        let f = Fixture::new();
        let raw = format!("[{image}][{id}]\n\n{middle}\n\n[{id}]: {guide}{title}");
        let safe = raw.replace(image, "[Image unavailable]");
        let saved = check_description(&f, &raw, &safe);
        assert_eq!(for_storage(&safe), safe);
        fs::remove_file(f.dir.path().join("gh")).unwrap();
        let resumed = f
            .services
            .open(
                OpenRequest::Resume(saved.id.clone()),
                Cancellation::default(),
            )
            .unwrap();
        let label = format!("[[Image unavailable]]({guide})\n\n");
        let tail = format!(
            "\n\n[guide]: {guide}{}",
            title.replace("<!--version-->", "")
        );
        let expected = format!(
            "{label}{}{tail}",
            middle.trim_start_matches("<!-- comment -->")
        );
        for snapshot in [saved, Arc::new(resumed.snapshot)] {
            let body = snapshot.overview.description.as_deref().unwrap();
            assert_eq!(body, safe);
            assert_eq!(visible_markdown(body), expected);
            let blocks = description::blocks(&snapshot);
            if middle == video {
                assert!(
                    matches!(&blocks[..], [Block::WithVideos(p)] if matches!(&p[..],
                    [Passage::Text(t), Passage::Video { name, .. }, Passage::Text(end)]
                    if t == &label && name == "sample.mp4" && end == &tail))
                );
            } else {
                assert!(matches!(&blocks[..], [Block::Text(t)] if t == &expected));
            }
        }
        assert!(f.calls().is_empty());
    }
}

#[test]
fn signed_demo_wrappers_do_not_survive_with_the_thumbnail() {
    let f = Fixture::new();
    let wrapper = "https://example.com/demo?jwt=DEMO_WRAP";
    let raw = format!(
        "[![Preview]({FIRST})]({wrapper})\n\n[![Watch]({FIRST})][demo]\n\n[demo]: {wrapper}\n\n\
         [See\nhttps://github.com/user-attachments/assets/shot.png?jwt=DEMO_SHOT\nhere]({wrapper})"
    );
    let line = "[Image unavailable] [Image unavailable]";
    let safe =
        format!("{line}\n\n{line}\n\n\n\nSee\n[Image unavailable]\nhere [Image unavailable]");
    let saved = check_description(&f, &raw, &safe);
    assert!(matches!(&description::blocks(&saved)[..], [Block::Text(t)] if t == &safe));
}

#[test]
fn withheld_autolink_wrappers_in_home_sqlite_and_resume() {
    let image = "https://private-user-images.githubusercontent.com/1/thumb.png?jwt=X";
    let demo = "https://example.com/demo";
    let wrapper = format!("{demo}?jwt=DEMO_WRAP");
    let body = format!(
        "[Watch <{image}>]({wrapper})\n\n[Watch <{image}>][demo]\n\n[demo]: {wrapper}\n\n\
         [Watch <{image}>]({demo})\n\n[Watch <{image}>][guide]\n\n[guide]: {demo}"
    );
    let hidden = "Watch [Image unavailable] [Image unavailable]";
    let label = "[Watch [Image unavailable]]";
    let safe =
        format!("{hidden}\n\n{hidden}\n\n\n\n{label}({demo})\n\n{label}[guide]\n\n[guide]: {demo}");
    let saved = check_description(&Fixture::new(), &body, &safe);
    let expected = safe.replace(&format!("{label}[guide]"), &format!("{label}({demo})"));
    assert!(matches!(&description::blocks(&saved)[..], [Block::Text(t)] if t == &expected));
}

#[test]
fn withheld_caption_filenames_after_offline_resume() {
    let f = Fixture::new();
    let clip = "https://github.com/user-attachments/assets/_demo_.mp4";
    let guide = "https://example.com/guide";
    let body = format!(
        "[Caption\n<{clip}>\n![Still]({FIRST})]({guide})\n\n\
         [Caption\n{clip}\n![Still]({FIRST})]({guide}?jwt=DEMO_WRAP)\n\n{clip}"
    );
    let saved = f.open(&body);
    fs::remove_file(f.dir.path().join("gh")).unwrap();
    let resumed = f
        .services
        .open(
            OpenRequest::Resume(saved.id.clone()),
            Cancellation::default(),
        )
        .unwrap();
    let literal = clip.replace(':', "\\:").replace('_', "\\_");
    let expected = format!(
        "[Caption\n{literal}\n[Image unavailable]]({guide})\n\n\
         Caption\n{literal}\n[Image unavailable] [Image unavailable]\n\n"
    );
    for snapshot in [saved, Arc::new(resumed.snapshot)] {
        assert!(
            matches!(&description::blocks(&snapshot)[..], [Block::WithVideos(p)]
            if matches!(&p[..], [description::Passage::Text(t), description::Passage::Video { name, .. }] if t == &expected && name == "_demo_.mp4"))
        );
    }
    assert!(f.calls().is_empty());
}

#[test]
fn nested_destinations_stay_out_of_home_and_inflated_snapshots() {
    let f = Fixture::new();
    let body = format!(
        "![Toolbar ![Preview](data:image/png;base64,DEMO_INLINE)]({ENTRY})\n\n\
         ![Grid ![Preview]({FIRST})]({OUTSIDE})"
    );
    let safe = format!(
        "![Toolbar [Image unavailable]]({ENTRY})\n\n![Grid [Image unavailable]]({OUTSIDE})"
    );
    let s = check_description(&f, &body, &safe);
    assert!(sources(&s).is_empty());
}

#[test]
fn code_labels_and_examples_in_home_and_inflated_snapshots_require_media_evidence() {
    let f = Fixture::new();
    let docs = "`https://docs.example.org/grammar?%74oken=comma`";
    let body = format!(
        "See [`{FIRST}`]({FIRST}) and [`Grid`]({FIRST}).\n\n\
         Example: {docs} and `{OUTSIDE}?%74oken=DEMO_FILE`."
    );
    let safe = format!(
        "See [Image unavailable] and `Grid` [Image unavailable].\n\n\
         Example: {docs} and [Image unavailable]."
    );
    check_description(&f, &body, &safe);
}

#[test]
fn only_root_images_qualify_for_attachment_access_after_html_wrappers() {
    let f = Fixture::new();
    let mut body = String::new();
    for (open, close) in [
        ("<blockquote>", "</blockquote>"),
        ("<ul>\n<li>", "</li>\n</ul>"),
        ("<CENTER>", "</center>"),
        ("<custom-view data-x='>'>", "</custom-view>"),
        ("<section><!-- </section> -->", "</section>"),
        ("<div/>", "</div>"),
        ("<div></aside>", "</div>"),
        ("<div><details></div></details>", "</div>"),
    ] {
        body.push_str(&format!(
            "{open}\n\n![Nested]({ENTRY})\n\n<img width='3' height='4' src='{ENTRY}'>\n\n{close}\n\n"
        ));
    }
    let controls = format!(
        "<hr><br/><!-- <div> -->\n\n`<blockquote>`\n\n![Root]({ENTRY})\n\n<img width='3' height='4' src='{ENTRY}'>"
    );
    body.push_str(&controls);
    body.push_str(&format!("\n\n<aside>\n\n![Unclosed]({ENTRY})"));
    let s = f.open(&body);
    assert_eq!(s.overview.description.as_deref(), Some(body.as_str()));
    let grants: Vec<_> = description::blocks(&s)
        .into_iter()
        .filter_map(|block| match block {
            Block::Image(p) => Some((p.span.start, f.services.description_access(&s, &p.source))),
            Block::Text(_) | Block::WithVideos(_) => None,
        })
        .collect();
    assert_eq!(
        grants,
        [
            (body.find("![Root]").unwrap(), Access::Attachment),
            (body.rfind("<img").unwrap(), Access::Attachment),
        ]
    );
    assert!(f.calls().is_empty());
}

#[test]
fn mixed_media_stays_inert_in_home_description_and_inflated_snapshots() {
    let f = Fixture::new();
    let prose = "See [comma](https://docs.example.org/grammar?token=comma) and [period][dot].\n\n[dot]: https://docs.example.org/grammar?token=period";
    let body = format!(
        "{prose}\n\nWait!![Chart]({FIRST})(before saving).\n\n\
        <picture><source media='(dark)' srcset='{OUTSIDE}?sig=DEMO_DARK 2x'><img src='light.png'></picture>\n\n\
        <a href='{OUTSIDE}?token=DEMO_FULL'>Full <img src='thumb.png'></a>\n\n\
        <p align='center'>![Inline](data:image/png;base64,DEMO_CENTER)</p>\n\nAfter."
    );
    let safe = format!(
        "{prose}\n\nWait! [Image unavailable] (before saving).\n\n\
        <picture>[Image unavailable]<img src='light.png'></picture>\n\n\
        <a>Full <img src='thumb.png'></a> [Image unavailable]\n\n\
        <p align='center'>[Image unavailable]</p>\n\nAfter."
    );
    let s = check_description(&f, &body, &safe);
    let preview =
        diffz_core::review_details::visible_markdown(s.overview.description.as_deref().unwrap());
    assert_eq!(
        preview,
        safe.replace("<img src='light.png'>", "[image]")
            .replace("<img src='thumb.png'>", "[image]")
    );
    let parts = description::blocks(&s);
    let [Block::Text(text)] = parts.as_slice() else {
        panic!("unexpected media grant")
    };
    assert!(text.contains("Wait! [Image unavailable] (before saving)."));
    assert!(text.contains("[period](https://docs.example.org/grammar?token=period)"));
    assert!(f.calls().is_empty());
}

#[test]
fn home_keeps_labels_and_never_shows_generated_markdown_escapes() {
    let f = Fixture::new();
    let definition = "[Image unavailable]: https://docs.example.org/help";
    let raw = format!(
        "Read [**the guide**](data:image/png,DEMO) and [the chart][c].\n\n[c]: {FIRST}\n\n{definition}"
    );
    let s = f.open(&raw);
    assert_eq!(
        f.briefing(),
        format!(
            "Read **the guide** [Image unavailable] and the chart [Image unavailable].\n\n\n\n{definition}"
        )
    );
    let expected = r"Read **the guide** \[Image unavailable\] and the chart \[Image unavailable\].";
    let description = s.overview.description.as_deref().unwrap();
    assert_eq!(description, format!("{expected}\n\n\n\n{definition}"));
    assert_eq!(
        diffz_core::review_details::visible_markdown(description),
        description
    );
    assert!(sources(&s).is_empty() && f.calls().is_empty());
}

#[test]
fn split_video_tokens_are_withheld_before_home_storage_and_resume() {
    let f = Fixture::new();
    let url = "https://user-images.githubusercontent.com/42/demo.mp4";
    let private = url.replace("https://", "https://demo_name:DEMO_PRIVATE@");
    let example = format!("<details>\n\n{url}?raw=1\n\n</details>");
    let body = format!(
        "{private}\n\n\u{a0}{private}?jwt=DEMO_SIGNED!\u{2003}\n\n{url}?raw=1\u{a0}\n\n{example}\n\n<pre>\n{private}\n</pre>\n\n{url}"
    );
    let safe = format!(
        "Video unavailable\n\n\u{a0}Video unavailable\u{2003}\n\nVideo unavailable\u{a0}\n\n{example}\n\n<pre>\nVideo unavailable\n</pre>\n\n{url}"
    );
    let s = check_description(&f, &body, &safe);
    let mut legacy = (*s).clone();
    legacy.overview.description = Some(body);
    for review in [s, Arc::new(legacy)] {
        let parts = description::blocks(&review);
        assert!(
            matches!(&parts[..], [Block::WithVideos(p)] if matches!(&p[..], [description::Passage::Text(t), description::Passage::Video { .. }] if t == safe.strip_suffix(url).unwrap()))
        );
    }
    assert!(f.calls().is_empty());
}

#[test]
fn decorated_uploads_are_withheld_in_home_sqlite_resume_and_legacy_prose() {
    let f = Fixture::new();
    let clip = "https://user-images.githubusercontent.com/42/river.mp4";
    let private = clip.replace("https://", "https://demo_name:DEMO_PRIVATE@");
    let body = format!(
        "{private}&nbsp;\n\n{private}<\n\n&#160;{}&#xA0;\n\n{clip}?raw=1<\n\n{clip}<\n\n{clip}?name=a&nbsp;b\n\n{private}?jwt=a&#32;b\n\nFinal.",
        private.to_ascii_uppercase()
    );
    let safe = format!("{}Final.", "Video unavailable\n\n".repeat(7));
    let s = check_description(&f, &body, &safe);
    fs::remove_file(f.dir.path().join("gh")).unwrap();
    let mut legacy = f
        .services
        .open(OpenRequest::Resume(s.id.clone()), Cancellation::default())
        .unwrap()
        .snapshot;
    assert!(
        matches!(&description::blocks(&Arc::new(legacy.clone()))[..], [Block::Text(t)] if t == &safe)
    );
    legacy.overview.description = Some(body);
    assert!(matches!(&description::blocks(&Arc::new(legacy))[..], [Block::Text(t)] if t == &safe));
    assert!(f.calls().is_empty());
}

#[test]
fn invisible_padding_is_inert_in_home_storage_resume_and_legacy_prose() {
    let clip = "https://user-images.githubusercontent.com/42/river.mp4";
    let private = clip.replace("https://", "https://demo_name:DEMO_PRIVATE@");
    for (first, second) in [(clip, private.as_str()), (private.as_str(), clip)] {
        let f = Fixture::new();
        let suffix = if first == clip { "" } else { "&nbsp;" };
        let body = format!(
            "\u{feff}{first}{suffix}\n\n\u{200b}{second}&nbsp;\n\n\
             &nbsp; {clip} &#32;\n\n&#x200b; \u{200e} {private}?name=a&nbsp;b &nbsp;\n\nDone."
        );
        let safe = format!("{}Done.", "Video unavailable\n\n".repeat(4));
        let saved = check_description(&f, &body, &safe);
        let mut legacy = (*saved).clone();
        legacy.overview.description = Some(body);
        for review in [saved, Arc::new(legacy)] {
            assert!(matches!(&description::blocks(&review)[..], [Block::Text(t)] if t == &safe));
        }
        assert!(f.calls().is_empty());
    }
}

#[test]
fn gfm_upload_boundaries_agree_in_home_storage_resume_and_legacy_prose() {
    let f = Fixture::new();
    let clip = "https://user-images.githubusercontent.com/42/river.mp4";
    let private = clip.replace("https://", "https://demo_name:DEMO_PRIVATE@");
    let encoded = private.replacen('h', "&#104;", 1);
    let prose =
        format!("&#0000000032; {clip}\n\n{clip} &#0000000032;\n\n<{clip}> and [watch]({clip}).");
    let body = format!(
        "&lt;\u{200b}{private}&gt;\n\n&lt;&#8203;{private}&gt;\n\n\
         &lt;\u{200b}{clip}&gt;\n\n&lt;&#8203;{clip}&gt;\n\n{encoded}\n\n{prose}"
    );
    let safe = format!("{}{prose}", "Video unavailable\n\n".repeat(5));
    let saved = check_description(&f, &body, &safe);
    fs::remove_file(f.dir.path().join("gh")).unwrap();
    let mut review = f
        .services
        .open(
            OpenRequest::Resume(saved.id.clone()),
            Cancellation::default(),
        )
        .unwrap()
        .snapshot;
    assert!(
        matches!(&description::blocks(&Arc::new(review.clone()))[..], [Block::Text(t)] if t == &safe)
    );
    review.overview.description = Some(body);
    assert!(matches!(&description::blocks(&Arc::new(review))[..], [Block::Text(t)] if t == &safe));
    assert!(f.calls().is_empty());
}

#[test]
fn saved_video_projects_without_metadata_or_transport() {
    let f = Fixture::new();
    let url = "https://user-images.githubusercontent.com/42/demo.mp4";
    let credentials = url.replace("https://", "https://demo:DEMO_PRIVATE@");
    let s = f.open(&format!("{url}\n\n{url}?jwt=DEMO_SIGNED\n\n{credentials}\n\n{url}?\n\n{url}?raw=1&name=DEMO_PRIVATE!\n\nRead [**notes**]({url}?jwt=DEMO_SIGNED) here."));
    let expected = format!(
        "{url}{}\n\nRead **notes** Video unavailable here.",
        "\n\nVideo unavailable".repeat(4)
    );
    assert_eq!(f.briefing(), expected);
    assert_eq!(s.overview.description.as_deref(), Some(expected.as_str()));
    fs::remove_file(f.dir.path().join("gh")).unwrap();
    let saved = Arc::new(
        f.services
            .open(OpenRequest::Resume(s.id.clone()), Cancellation::default())
            .unwrap()
            .snapshot,
    );
    assert_eq!(saved.overview.description, s.overview.description);
    assert!(
        !saved
            .overview
            .description
            .as_ref()
            .unwrap()
            .contains("DEMO_SIGNED")
    );
    let parts = description::blocks(&saved);
    let [Block::WithVideos(prose)] = parts.as_slice() else {
        panic!("expected a video")
    };
    assert!(
        matches!(prose.as_slice(), [description::Passage::Video { name, .. }, description::Passage::Text(_)] if name == "demo.mp4")
    );
    let target = saved.remote.as_ref().unwrap();
    assert_eq!(
        f.services
            .provider(&target.provider)
            .unwrap()
            .reopen_address(target),
        "https://github.com/acme/demo/pull/7"
    );
    assert!(sources(&saved).is_empty());
    assert!(f.calls().is_empty());
}

#[test]
fn storage_only_contains_stable_markdown_and_legacy_resume_does_not_rewrite() {
    let f = Fixture::new();
    let stable = format!(
        "Before é\n\n![a]({ENTRY})\n\n<img width='1' height='2' src='{OUTSIDE}'>\n\n`metadata:,value` [notes](data:text/plain,hello) [help](https://docs.example.org/?policy=retention) ![policy]({OUTSIDE}?policy=public)"
    );
    let raw = format!(
        "{stable}\n\n![secret]({FIRST})\n\n![photo](data:image/png;base64,DEMO_INLINE)\n\n\
         First ![Poster](https://example.org/author's-chart.png?signature=DEMO_TITLE \"Caption\") and \
         ![text](data:image/svg+xml,%3Csvg%3E(x)DEMO_SVG%3C/svg%3E) Last\n\n\
         Inline <img alt='a > b' src=\"{OUTSIDE}?width=2&amp;sig=DEMO_HTML\"> and ![Grid][] or ![chart][grid].\n\n\
         [Grid]: <{OUTSIDE}?signature=DEMO_REF> \"chart\"\n\nAfter"
    );
    let s = f.open(&raw);
    let safe = format!(
        "{stable}\n\n[Image unavailable]\n\n[Image unavailable]\n\n\
        First [Image unavailable] and [Image unavailable] Last\n\n\
        Inline [Image unavailable] and [Image unavailable] or [Image unavailable].\n\n\n\nAfter"
    );
    assert_eq!(f.briefing(), safe);
    assert_eq!(s.overview.description.as_deref(), Some(safe.as_str()));
    assert!(s.verify_identity());
    assert!(f.calls().is_empty());
    f.expect(&[
        (ENTRY, 16),
        (FIRST, 16),
        (SECOND, 16),
        (ENTRY, 16),
        (FIRST, 16),
        (ENTRY, 16),
    ]);
    f.redirect(1, FIRST);
    f.redirect(2, SECOND);
    f.image(3);
    let read = || f.read(&s, &sources(&s)[0], None);
    let bytes = read().unwrap();
    let decoded =
        diffz_core::media::decode(&bytes, &Default::default(), &Cancellation::default()).unwrap();
    assert_eq!(decoded.rgba, [0, 64, 144, 255]);
    f.redirect(4, FIRST);
    f.reply(5, "403 Forbidden", b"DEMO_ERROR");
    let err = read().unwrap_err();
    assert_eq!(err, Failure::Permission);
    f.write("error", "");
    let failure = read().unwrap_err();
    assert_eq!(failure, Failure::Unavailable);
    assert_eq!(f.calls(), "dns\ncurl\n".repeat(6));
    let db = rusqlite::Connection::open(f.dir.path().join("state/review.sqlite3")).unwrap();
    let packed = || {
        db.query_row("SELECT data FROM snapshots", [], |r| r.get::<_, Vec<u8>>(0))
            .unwrap()
    };
    let mut json = String::new();
    flate2::read::ZlibDecoder::new(&packed()[..])
        .read_to_string(&mut json)
        .unwrap();
    let stored: Snapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(stored.overview.description.as_deref(), Some(safe.as_str()));
    let visible = |s: &Arc<Snapshot>| {
        description::blocks(s)
            .into_iter()
            .filter_map(|part| match part {
                Block::Text(t) => Some(t),
                Block::Image(_) | Block::WithVideos(_) => None,
            })
            .collect::<String>()
    };
    assert_eq!(visible(&s).matches("[Image unavailable]").count(), 7);
    assert_eq!(
        diffz_core::review_details::visible_markdown(&safe)
            .matches("[Image unavailable]")
            .count(),
        7
    );
    f.write("metadata-failure", "");
    let metadata = f
        .services
        .open(
            OpenRequest::Remote {
                provider: ProviderId::GITHUB,
                address: "acme/demo#7".into(),
            },
            Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(
        metadata.to_string(),
        "GitHub pull request metadata unavailable."
    );
    let diagnostics = format!(
        "{} {err:?} {err} {failure:?} {failure} {metadata}",
        f.calls()
    );
    for marker in [
        "DEMO_",
        "user-images.githubusercontent.com",
        "data:image",
        "PNG",
    ] {
        assert!(!json.contains(marker) && !diagnostics.contains(marker));
    }
    let resume = || {
        f.services
            .open(OpenRequest::Resume(s.id.clone()), Cancellation::default())
            .unwrap()
            .snapshot
    };
    assert_eq!(resume().overview.description, Some(safe));
    let mut legacy = (*s).clone();
    legacy.overview.description = Some(raw.clone());
    f.services.store.put_snapshot(&legacy).unwrap();
    let before = packed();
    assert_eq!(resume().overview.description, Some(raw));
    assert_eq!(packed(), before);
}

#[test]
fn diff_failure_identifies_the_representation_without_echoing_stderr() {
    let f = Fixture::new();
    f.write("description", "DEMO_ERROR");
    f.write("diff-failure", "");
    let error = f
        .services
        .open(
            OpenRequest::Remote {
                provider: ProviderId::GITHUB,
                address: "acme/demo#7".into(),
            },
            Cancellation::default(),
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "GitHub pull request diff unavailable.");
    assert!(f.calls().is_empty());
}

#[test]
fn only_the_literal_asset_route_on_a_github_dot_com_pr_is_automatic() {
    let f = Fixture::new();
    let s = f.open(&format!("![a]({ENTRY})"));
    let blocked = |review: Snapshot| {
        let current = Arc::new(review);
        assert_eq!(
            f.read(&current, &sources(&current)[0], None),
            Err(Failure::Blocked)
        );
    };
    let mut other = (*s).clone();
    other.remote.as_mut().unwrap().compare = Some(CompareRefs {
        base: "a".into(),
        head: "b".into(),
        direct: false,
    });
    blocked(other);
    let mut other = (*s).clone();
    other.remote.as_mut().unwrap().repository.host = "github.example.org".into();
    blocked(other);
    let mut other = (*s).clone();
    other.remote.as_mut().unwrap().provider = ProviderId::GITLAB;
    blocked(other);
    let mut other = (*s).clone();
    other.remote = None;
    blocked(other);
    for raw in [
        format!("{ENTRY}?a"),
        format!("{OUTSIDE}?policy=public"),
        format!("{OUTSIDE}?x-amz-meta-name=example"),
        format!("{ENTRY}/"),
        ENTRY.replace("assets/", "assets/x"),
        ENTRY.replace("1234-", "ABCD-"),
        FIRST.into(),
        SECOND.into(),
    ] {
        let mut other = (*s).clone();
        other.overview.description = Some(format!("![a]({raw})"));
        blocked(other);
    }
    assert!(f.calls().is_empty());
}

#[test]
fn pipe_limits_apply_across_hops() {
    let f = Fixture::new();
    let s = f.open(&format!("![a]({ENTRY})"));
    let read = || f.read(&s, &sources(&s)[0], None);
    f.expect(&[(ENTRY, 16), (FIRST, 16), (ENTRY, 16), (FIRST, 7)]);
    let large = "x".repeat(17 * 1024);
    f.reply(
        1,
        &format!("302 Found\r\nX-Demo: {large}\r\nLocation: {FIRST}"),
        b"",
    );
    f.reply(
        2,
        &format!("302 Found\r\nX-Demo: {large}\r\nLocation: {SECOND}"),
        b"",
    );
    assert_eq!(read(), Err(Failure::Unavailable));
    assert_eq!(f.calls(), "dns\ncurl\n".repeat(2));
    let body = vec![1; 9 * 1024 * 1024];
    f.reply(3, &format!("302 Found\r\nLocation: {FIRST}"), &body);
    f.reply(4, &format!("302 Found\r\nLocation: {SECOND}"), &body);
    assert_eq!(read(), Err(Failure::Unavailable));
    assert_eq!(f.calls(), "dns\ncurl\n".repeat(4));
}

#[test]
fn cancellation_stops_blocked_dns_and_partial_body_reads() {
    for (flag, count) in [("stall-dns", 1), ("stall", 2)] {
        let f = Fixture::new();
        f.expect(&[(ENTRY, 16)]);
        f.write(flag, "");
        let s = f.open(&format!("![a]({ENTRY})"));
        let cancel = Cancellation::default();
        let start = Instant::now();
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                f.services
                    .read_description_image(&s, &sources(&s)[0], None, cancel.clone())
            });
            while f.calls().lines().count() < count
                || (flag == "stall" && !f.dir.path().join("partial").exists())
            {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
            cancel.cancel();
            assert_eq!(reader.join().unwrap(), Err(Failure::Cancelled));
            assert!(start.elapsed() < Duration::from_secs(6));
        });
    }
}

#[test]
fn artifact_attachment_follows_github_s3_redirect_and_blocks_direct_s3() {
    const DIRECT_S3: &str =
        "https://github-production-user-asset-6210df.s3.amazonaws.com/6979793/2b73adb5.png";
    const S3_REDIRECT: &str = "https://github-production-user-asset-6210df.s3.amazonaws.com/6979793/2b73adb5.png?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIA%2F20261220%2Fus-east-1%2Fs3%2Faws4_request&response-content-type=image%2Fpng";
    let f = Fixture::new();
    let s = f.open("Description without images");
    let body: Arc<str> = Arc::from(format!(
        "![Shot]({ENTRY})\n\n![DirectS3]({DIRECT_S3})\n\n![PctS3]({S3_REDIRECT})"
    ));
    let parsed: Vec<Source> =
        diffz_core::review_details::description::blocks_for_artifact(&s, &body)
            .into_iter()
            .filter_map(|b| match b {
                Block::Image(p) => Some(p.source),
                _ => None,
            })
            .collect();
    // Percent-encoded S3 URL is rejected at Markdown parse time; only ENTRY and DIRECT_S3 parse.
    assert_eq!(parsed.len(), 2);

    // Attachment URL is admitted; direct S3 host URL is blocked by policy.
    assert_eq!(
        f.services.artifact_image_access(&s, &body, &parsed[0]),
        Access::Attachment
    );
    assert_eq!(
        f.services.artifact_image_access(&s, &body, &parsed[1]),
        Access::Blocked
    );

    // Wrong body rejects even identical bytes.
    let other_body: Arc<str> = Arc::from(body.as_ref());
    assert_eq!(
        f.services
            .artifact_image_access(&s, &other_body, &parsed[0]),
        Access::Blocked
    );

    // Redirect from github.com/user-attachments/assets/<uuid> to S3 (with %2F query params) succeeds.
    f.expect(&[(ENTRY, 16), (S3_REDIRECT, 16)]);
    f.redirect(1, S3_REDIRECT);
    f.reply(
        2,
        &format!(
            "200 OK\r\nContent-Type: image/png\r\nContent-Length: {}",
            IMAGE.len()
        ),
        IMAGE,
    );
    let bytes = f
        .services
        .read_artifact_image(&s, &body, &parsed[0], None, Cancellation::default())
        .unwrap();
    assert_eq!(bytes, IMAGE);
}
