use super::*;
use policy::{host, public, redirect_host};
use response::{Reply, parse};

#[test]
fn stops_between_hops_and_before_an_expired_read() {
    let cancel = Cancellation::default();
    let mut read = Read {
        kind: Kind::Image,
        cancel: &cancel,
        deadline: Instant::now() + Duration::from_secs(1),
        bytes: 100,
        headers: 100,
    };
    let mut calls = 0;
    let initial = "https://github.com/user-attachments/assets/12345678-1234-4234-8234-123456789011";
    let result = walk(&mut read, initial, true, |_, _, _| {
        calls += 1;
        cancel.cancel();
        Ok(Reply::Redirect(
            "https://user-images.githubusercontent.com/a".into(),
        ))
    });
    assert_eq!(result, Err(Failure::Cancelled));
    assert_eq!(calls, 1);
    let fresh = Cancellation::default();
    read.cancel = &fresh;
    read.deadline = Instant::now() - Duration::from_secs(1);
    assert_eq!(
        walk(&mut read, initial, true, |_, _, _| panic!()),
        Err(Failure::Unavailable)
    );
}

#[test]
fn canonical_host_and_resource_only() {
    for name in [
        "localhost",
        "dev.localhost",
        "name.local",
        "intranet",
        "internal.lan",
        "foo.internal",
        "foo.home.arpa",
        "a..org",
        "-example.org",
        "demo.org.",
        "xn--test.org",
        "127.0.0.1",
        "[::1]",
        "0x7f000001",
        "user@github.com",
        "github.com:443",
        "GitHub.com",
        "github%2ecom",
    ] {
        assert!(host(&format!("https://{name}/a")).is_none());
    }
    for raw in [
        "http://example.org/a",
        "https://example.org/./a",
        "https://example.org/a/../b",
        "https://example.org//a",
        "https://example.org/a#b",
        "https://example.org/a?b%0a",
        "https://example.org/a%2fb",
        "https://user-images.githubusercontent.com/a.SVG?jwt=DEMO",
        "https://example.org/\\a",
        "https://example.org/a\n",
        "https://example.org/a\"b",
    ] {
        assert!(host(raw).is_none());
    }
    for name in [
        "github.com",
        "raw.githubusercontent.com",
        "objects.githubusercontent.com",
        "private-user-images.githubusercontent.com.example.org",
        "a.user-images.githubusercontent.com",
        "evil-bucket.s3.amazonaws.com",
    ] {
        assert!(redirect_host(&format!("https://{name}/a")).is_none());
    }
    assert!(redirect_host("https://user-images.githubusercontent.com/path?sig=DEMO").is_some());
    assert!(
        redirect_host(
            "https://github-production-user-asset-6210df.s3.amazonaws.com/6979793/2b73adb5.png?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIA%2F20261220%2Fus-east-1%2Fs3%2Faws4_request&response-content-type=image%2Fpng"
        )
        .is_some()
    );
    assert!(
        redirect_host("https://github-production-user-asset-6210df.s3.amazonaws.com/a?bad=%0a")
            .is_none()
    );
    assert!(
        redirect_host("https://github-production-user-asset-6210df.s3.amazonaws.com/a%2Fb")
            .is_none()
    );
    assert!(
        policy::video_redirect_host(
            "https://github-production-user-asset-6210df.s3.amazonaws.com/a"
        )
        .is_none()
    );
}

#[test]
fn local_special_and_transition_addresses_are_never_pinned() {
    for ip in [
        "0.0.0.0",
        "10.1.2.3",
        "100.64.1.1",
        "127.0.0.1",
        "169.254.1.2",
        "172.16.0.1",
        "192.168.1.1",
        "192.0.2.1",
        "198.18.0.1",
        "203.0.113.1",
        "224.0.0.1",
        "255.255.255.255",
        "::1",
        "::ffff:127.0.0.1",
        "64:ff9b::1",
        "2001:db8::1",
        "2002::1",
        "2620:4f:8000::1",
        "fe80::1",
        "fc00::1",
        "ff02::1",
    ] {
        assert!(!public(ip.parse().unwrap()));
    }
    for ip in ["93.184.216.34", "2606:4700::1"] {
        assert!(public(ip.parse().unwrap()));
    }
}

#[test]
fn rejects_gif_and_webp_even_when_labeled_as_png_or_jpeg() {
    use diffz_core::media::{self, ImageFormat};

    let gif: &[u8] = b"GIF89a\x01\0\x01\0";
    let webp: &[u8] = b"RIFF\x12\0\0\0WEBPVP8L\x05\0\0\0\x2f\0\0\0\0\0";
    for (body, format, mime) in [
        (gif, ImageFormat::Gif, "image/gif"),
        (webp, ImageFormat::WebP, "image/webp"),
    ] {
        assert_eq!(media::facts(body).unwrap().format, format);
        for declared in [mime, "image/png", "image/jpeg"] {
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: {declared}\r\n\r\n",
                body.len()
            );
            assert_eq!(
                parse(headers.as_bytes(), body.to_vec()).err(),
                Some(Failure::Invalid),
                "{format:?} declared as {declared}"
            );
        }
    }
}

#[test]
fn framing_status_type_magic_and_size_must_agree() {
    let jpeg = b"\xff\xd8\xff\xc0\0\x07\x08\0\x02\0\x03";
    let valid = "Content-Length: 11\r\nContent-Type: image/jpeg";
    let reply = |head: &str, bytes: &[u8]| {
        parse(
            format!("HTTP/1.1 {head}\r\n\r\n").as_bytes(),
            bytes.to_vec(),
        )
    };
    let head = format!("200 OK\r\n{valid}");
    assert!(matches!(reply(&head, jpeg), Ok(Reply::Body(_))));
    assert!(reply(&head, b"<html>oops!").is_err());
    assert!(reply(&head, b"\xff\xd8\xff\xc0\0\x07\x08\xff\x02\0\x03").is_err());
    for status in [
        "201 Created",
        "204 No Content",
        "206 Partial",
        "304 Not Modified",
        "404 Missing",
        "500 Error",
        "2000 OK",
        "200",
    ] {
        assert!(reply(&format!("{status}\r\n{valid}"), jpeg).is_err());
    }
    for extra in [
        "Content-Type: image/jpeg",
        "content-length: 11",
        "Content-Encoding: gzip",
        "Transfer-Encoding: chunked",
        "Location: https://example.org/a",
        " folded",
        "Bad : name",
        "\r\nHTTP/1.1 200 OK",
        "Content-Range: bytes 0-10/20",
    ] {
        assert!(reply(&format!("{head}\r\n{extra}"), jpeg).is_err());
    }
    for mime in [
        "image/png",
        "image/svg+xml",
        "image/jpeg; foo",
        "text/html",
        "",
    ] {
        assert!(reply(&head.replace("image/jpeg", mime), jpeg).is_err());
    }
    assert!(reply(&head.replace("11", "12"), jpeg).is_err());
    assert!(reply("302 Found\r\nLocation: one\r\nlocation: two", &[]).is_err());
    assert!(reply("302 Found", &[]).is_err());
}
