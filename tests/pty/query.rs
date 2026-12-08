//! Query-aware shell commands, independent of any particular data source.
#![cfg(unix)]
use crate::common::*;

#[test]
fn query_source_reload_clear_and_preview() {
    let pt = phantom();
    let s = tv_local_config_and_cable_with_args(&pt, &[
        "--source-command", "if [ \"$TV_QUERY\" != missing ]; then printf 'result-without-query\\n'; fi",
        "--source-query", "--preview-command", "printf 'CONTEXT[%s]' \"$TV_QUERY\"",
        "--preview-query", "--no-sort", "--input", "initial",
    ]).start().unwrap();
    s.wait()
        .text("result-without-query")
        .text("CONTEXT[initial]")
        .until()
        .unwrap();
    s.send().key("ctrl-u").unwrap();
    s.send().type_text("missing").unwrap();
    s.wait().text("0/0").until().unwrap();
    s.send().key("ctrl-u").unwrap();
    s.wait()
        .text("result-without-query")
        .text("CONTEXT[]")
        .until()
        .unwrap();
    s.send().key("enter").unwrap();
    assert_eq!(exit_and_output(&s).trim(), "result-without-query");
}

#[test]
fn query_preview_same_selection_and_clear() {
    let pt = phantom();
    let s = tv_local_config_and_cable_with_args(
        &pt,
        &[
            "--source-command",
            "printf 'alpha-beta\\n'",
            "--preview-command",
            "printf 'CONTEXT[%s]' \"$TV_QUERY\"",
            "--preview-query",
            "--cache-preview",
        ],
    )
    .start()
    .unwrap();
    s.wait().text("CONTEXT[]").until().unwrap();
    s.send().type_text("alpha").unwrap();
    s.wait().text("CONTEXT[alpha]").until().unwrap();
    s.send().key("ctrl-u").unwrap();
    s.send().type_text("beta").unwrap();
    s.wait().text("CONTEXT[beta]").until().unwrap();
    assert_frame_not_contains_any(&s, &["CONTEXT[alpha]"]);
    s.send().key("ctrl-u").unwrap();
    s.wait().text("CONTEXT[]").until().unwrap();
    s.send().key("ctrl-c").unwrap();
    s.wait().exit_code(0).until().unwrap();
}

#[test]
fn query_source_cancelled_during_debounce_is_reaped_on_exit() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("source.sh");
    let pid = dir.path().join("pid");
    std::fs::write(
        &script,
        "printf '%s' \"$$\" > \"$PID_FILE\"; exec sleep 30\n",
    )
    .unwrap();
    let command = format!("exec bash {}", script.display());
    let pt = phantom();
    let s = tv_local_config_and_cable_with_args(
        &pt,
        &["--source-command", &command, "--source-query"],
    )
    .env("PID_FILE", pid.to_str().unwrap())
    .start()
    .unwrap();
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !pid.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let child: i32 = std::fs::read_to_string(pid).unwrap().parse().unwrap();
    s.send().type_text("changed").unwrap();
    s.send().key("ctrl-c").unwrap();
    s.wait().exit_code(0).until().unwrap();
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(2);
    while unsafe { libc::kill(child, 0) } == 0
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        unsafe { libc::kill(child, 0) },
        -1,
        "owned source still alive"
    );
}
