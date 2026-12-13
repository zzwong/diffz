use diffz_adapters::process::{ProcessRequest, Runner};
use diffz_core::provider::Cancellation;
use std::{path::PathBuf, time::Duration};
fn req(code: &str) -> ProcessRequest {
    let mut r = ProcessRequest::new(PathBuf::from("/bin/sh"));
    r.args = vec!["-c".into(), code.into()];
    r.deadline = Duration::from_secs(2);
    r
}
#[test]
fn drains_both_streams() {
    let r = Runner::run(
        req("printf 'abc';printf 'def' >&2"),
        Cancellation::default(),
    )
    .unwrap();
    assert_eq!(r.stdout, b"abc");
    assert_eq!(r.stderr, b"def");
}
#[test]
fn timeout_reaps() {
    let mut request = req("sleep 9");
    request.deadline = Duration::from_millis(300);
    let r = Runner::run(request, Cancellation::default());
    assert!(r.unwrap_err().to_string().contains("deadline"));
}
#[test]
fn cancel_before_spawn() {
    let c = Cancellation::default();
    c.cancel();
    assert!(
        Runner::run(req("exit 0"), c)
            .unwrap_err()
            .to_string()
            .contains("cancel")
    );
}
#[test]
fn output_cap_is_not_truncation() {
    let mut r = req("printf '12345678'");
    r.stdout_limit = 4;
    assert!(
        Runner::run(r, Cancellation::default())
            .unwrap_err()
            .to_string()
            .contains("limit")
    );
}
#[test]
fn stdin_roundtrips() {
    let mut r = req("cat");
    r.stdin = b"line1\nprivate\0data".to_vec();
    assert_eq!(
        Runner::run(r.clone(), Cancellation::default())
            .unwrap()
            .stdout,
        r.stdin
    );
}
#[test]
fn argv_is_not_shell_interpolated() {
    let mut r = ProcessRequest::new(PathBuf::from("/usr/bin/printf"));
    r.args = vec!["%s".into(), "$(touch NEVER_CREATED); *.rs".into()];
    assert_eq!(
        Runner::run(r, Cancellation::default()).unwrap().stdout,
        b"$(touch NEVER_CREATED); *.rs"
    );
}

#[test]
fn closed_pipes_do_not_mean_the_child_exited() {
    let mut request = req("exec 1>&- 2>&-; exec sleep 9");
    request.deadline = Duration::from_millis(150);
    let error = Runner::run(request, Cancellation::default()).unwrap_err();
    assert!(error.to_string().contains("deadline"), "{error}");
}

#[test]
fn cancellation_interrupts_a_blocked_writer() {
    let cancel = Cancellation::default();
    let signal = cancel.clone();
    let mut request = req("exec sleep 9");
    request.stdin = vec![0; 2 * 1024 * 1024];
    let worker = std::thread::spawn(move || Runner::run(request, signal));
    std::thread::sleep(Duration::from_millis(100));
    cancel.cancel();
    let error = worker.join().unwrap().unwrap_err();
    assert!(error.to_string().contains("cancelled"), "{error}");
}

#[test]
fn stderr_overflow_interrupts_a_child_that_keeps_stdout_open() {
    let mut request = req("printf 'too much' >&2; exec sleep 9");
    request.stderr_limit = 2;
    let error = Runner::run(request, Cancellation::default()).unwrap_err();
    assert!(error.to_string().contains("output limit"), "{error}");
}

#[test]
fn an_early_rejection_preserves_the_exit_code_despite_broken_stdin() {
    let mut request = req("exec 0<&-; printf rejected >&2; exit 17");
    request.stdin = vec![0; 2 * 1024 * 1024];
    let result = Runner::run(request, Cancellation::default()).unwrap();
    assert_eq!(result.status.code(), Some(17));
    assert_eq!(result.stderr, b"rejected");
}

#[test]
fn waits_for_both_streams_even_after_the_leader_exits() {
    let result = Runner::run(
        req("(sleep 0.05; printf late; printf warning >&2) & exit 0"),
        Cancellation::default(),
    )
    .unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, b"late");
    assert_eq!(result.stderr, b"warning");
}
