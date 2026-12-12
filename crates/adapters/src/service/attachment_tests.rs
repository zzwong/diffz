use super::*;
use crate::{fake_cli::write_executable, github::attachments::Client};
use diffz_core::review_details::description::{self, Access, Block, Failure, Source};
use std::{
    fs,
    io::Read,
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
const RESOLVER: &str = r#"#!/usr/bin/python3 -I
import sys, os, pathlib, time
root = pathlib.Path(__file__).parent
assert not set(os.environ) - {'LC_CTYPE'}
assert sys.argv[1:-1] in (['ahosts'], ['-q','host','-a','name'])
assert sys.argv[-1].endswith('.')
with (root/'calls').open('a') as log: print('dns',file=log)
if (root/'stall-dns').exists(): time.sleep(15)
for ip in (root/'answers').read_text().split():
    print('ip_address: '+ip if sys.platform=='darwin' else ip+' STREAM')
"#;
const CURL: &str = r#"#!/usr/bin/python3 -I
import sys, os, pathlib, time
root = pathlib.Path(__file__).parent
assert not set(os.environ) - {'LC_CTYPE'}
args = sys.argv[1:]
url = sys.stdin.read()
assert url.startswith('url = "https://') and url.endswith('"\n') and url.count('\n') == 1
name = url.split('/')[2]
assert args == ['--disable','--silent','--globoff','--http1.1','--proto','=https','--proxy','','--noproxy','*',
    '--max-redirs','0','--raw','--header','Accept-Encoding: identity','--connect-timeout','5',
    '--speed-limit','1','--speed-time','5','--max-time','20','--max-filesize',args[args.index('--max-filesize')+1],
    '--resolve',name+':443:93.184.216.34','--dump-header','/dev/stderr','--config','-']
with (root/'calls').open('a') as log: print('curl',file=log)
i = (root/'calls').read_text().count('curl')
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
    if (root/'metadata-failure').exists():
        print((root/'description').read_text(),file=sys.stderr); sys.exit(1)
    if 'Accept: application/vnd.github.diff' in sys.argv:
        raw = 'diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n'
    else:
        data = {'title':'Preview','base':{'sha':base,'repo':{'id':1,'name':'demo','owner':{'login':'acme'}}},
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
        write_executable(&root.join("dns"), RESOLVER);
        write_executable(&root.join("curl"), CURL);
        services.register(
            Arc::new(GithubProvider::new(Some(Arc::new(GithubReader::new(
                root.join("gh"),
            ))))),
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
    f.image(1);
    assert!(f.read(&s, &src[0], Some(load())).is_ok());
    f.redirect(2, FIRST);
    assert_eq!(f.read(&s, &src[0], Some(load())), Err(Failure::Redirect));
    assert_eq!(f.calls(), "dns\ncurl\ndns\ncurl\n");
}

#[test]
fn validates_every_hop_and_rejects_mixed_resolution_before_connect() {
    let f = Fixture::new();
    let s = f.open(&format!("![a]({ENTRY})"));
    let read = || f.read(&s, &sources(&s)[0], None);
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

#[test]
fn storage_only_contains_stable_markdown_and_legacy_resume_does_not_rewrite() {
    let f = Fixture::new();
    let stable = format!("Before é\n\n![a]({ENTRY})\n\n<img width='1' height='2' src='{OUTSIDE}'>");
    let raw = format!(
        "{stable}\n\n![secret]({FIRST})\n\n![photo](data:image/png;base64,DEMO_INLINE)\n\nAfter"
    );
    let s = f.open(&raw);
    let safe = format!("{stable}\n\n[Image unavailable]\n\n[Image unavailable]\n\nAfter");
    assert_eq!(s.overview.description.as_deref(), Some(safe.as_str()));
    assert!(s.verify_identity());
    assert!(f.calls().is_empty());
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
    let db = rusqlite::Connection::open(f.dir.path().join("state/review.sqlite3")).unwrap();
    let packed = || {
        db.query_row("SELECT data FROM snapshots", [], |r| r.get::<_, Vec<u8>>(0))
            .unwrap()
    };
    let mut json = String::new();
    flate2::read::ZlibDecoder::new(&packed()[..])
        .read_to_string(&mut json)
        .unwrap();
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
