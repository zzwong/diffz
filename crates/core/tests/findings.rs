use diffz_core::{
    domain::{LocalCapture, LocalRepository, Side, Snapshot},
    findings::{MAX_BYTES, Report, check},
    patch::{ParseLimits, parse_patch},
};
use serde_json::{Value, json};

fn sample() -> Value {
    serde_json::from_str(include_str!("fixtures/findings.json")).unwrap()
}

fn snapshot() -> Snapshot {
    let input = sample();
    let mut snapshot = Snapshot::with_origin(
        "Retry".into(),
        parse_patch(
            include_bytes!("fixtures/findings.patch"),
            ParseLimits::default(),
        )
        .unwrap(),
        None,
        vec![],
        "git:relay".into(),
    );
    snapshot.local = Some(LocalRepository {
        root: "/example/relay".into(),
        capture: LocalCapture::Compare,
        base: Some(input["base"].as_str().unwrap().into()),
    });
    snapshot.local_head = Some(input["head"].as_str().unwrap().into());
    snapshot
}

fn read(value: &Value) -> Result<Report, &'static str> {
    check(&snapshot(), &serde_json::to_vec(value).unwrap())
}

#[test]
fn exact_sides_and_renames_use_the_listed_path() {
    let r = read(&sample()).unwrap();
    assert!(!r.complete);
    assert_eq!(r.tool, "API check");
    assert!(r.coverage.contains("Downstream"));
    assert!(r.mismatch.is_none());
    let rows = r.findings;
    let targets: Vec<_> = rows
        .iter()
        .filter_map(|f| f.target.as_ref())
        .map(|t| (t.path.as_str(), t.side, t.start, t.end))
        .collect();
    assert_eq!(
        targets,
        [
            ("src/retry.rs", Side::Right, 3, 3),
            ("src/defaults.rs", Side::Left, 1, 1),
            ("src/retry.rs", Side::Left, 2, 3),
        ]
    );
    assert!(rows[1].reason.unwrap().contains("outside"));
    assert!(rows[2].reason.unwrap().contains("head"));
    assert!(rows[5].reason.unwrap().contains("Missing"));
    assert!(
        rows.iter()
            .all(|f| f.target.is_some() != f.reason.is_some())
    );
}

#[test]
fn stale_identity_suppresses_every_target_even_with_matching_text() {
    for (key, replacement) in [
        ("repository", "/example/other".to_string()),
        ("base", "a".repeat(40)),
        ("head", "d".repeat(40)),
    ] {
        let mut input = sample();
        input[key] = json!(replacement);
        let report = read(&input).unwrap();
        assert!(report.mismatch.is_some());
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.reason == report.mismatch && f.target.is_none())
        );
    }
    let mut input = sample();
    input["findings"] = json!([]);
    let report = read(&input).unwrap();
    assert!(!report.complete && !report.coverage.is_empty());
    let mut s = snapshot();
    s.local.as_mut().unwrap().capture = LocalCapture::Changes;
    assert!(check(&s, &serde_json::to_vec(&input).unwrap()).is_err());
}

#[test]
fn never_bridge_a_gap_guess_a_side_or_trim_evidence() {
    for (index, field, value) in [
        (0, "end", json!(11)),
        (0, "selected_text", json!("pub attempts: u8,")),
        (0, "start", Value::Null),
        (0, "side", Value::Null),
        (0, "path", Value::Null),
        (0, "path", json!("src/options.rs")),
        (3, "side", json!("Right")),
        (4, "path", json!("src/retry.rs")),
    ] {
        let mut input = sample();
        if field == "end" {
            input["findings"][index]["selected_text"] = Value::Null;
        }
        input["findings"][index][field] = value;
        let r = read(&input).unwrap();
        assert!(r.findings[index].target.is_none(), "{field}");
        assert!(r.findings[index].reason.is_some());
    }
}

#[test]
fn malformed_and_oversized_inputs_have_no_partial_result() {
    for (key, value) in [
        ("path", json!("../client.rs")),
        ("path", json!("/src/client.rs")),
        ("path", json!("C:\\src\\client.rs")),
        ("path", json!("https://example.org")),
        ("title", json!("x".repeat(257))),
        ("explanation", json!("x".repeat(8193))),
        ("head", json!("HEAD")),
        ("start", json!(0)),
        ("end", json!(2)),
        ("end", json!(u32::MAX)),
        ("side", json!("both")),
        ("target", json!({})),
        ("command", json!("foo")),
    ] {
        let mut value_in = sample();
        value_in["findings"][0][key] = value;
        assert!(read(&value_in).is_err(), "{key}");
    }
    let mut input = sample();
    let positional = json!([
        1,
        "Example",
        "/example/relay",
        input["base"],
        input["head"],
        true,
        "All",
        []
    ]);
    assert!(read(&positional).is_err());
    input["findings"] = json!([["Title", "Explanation", null, null, null, null, null, null]]);
    assert!(read(&input).is_err());
    let mut input = sample();
    input["findings"] = Value::Array(vec![input["findings"][0].clone(); 257]);
    assert!(read(&input).unwrap_err().contains("256"));
    assert!(
        check(&snapshot(), &vec![b' '; MAX_BYTES + 1])
            .unwrap_err()
            .contains("MiB")
    );
    let raw = include_str!("fixtures/findings.json");
    for invalid in [
        raw.replacen("1,", "1, \"version\": 1,", 1),
        raw.replace(
            "\"API check\"",
            &format!("{}0{}", "[".repeat(500), "]".repeat(500)),
        ),
        raw.replace("\"version\": 1", "\"version\": 2"),
    ] {
        assert!(check(&snapshot(), invalid.as_bytes()).is_err());
    }
}
