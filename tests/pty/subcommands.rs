//! Subcommands: `--version`, `list-channels`, `check-channel`, `init`.

use std::{io, process::Stdio};

use tempfile::tempdir;

use crate::common::*;

/// Really just a sanity check
#[test]
fn test_version() {
    let pt = phantom();
    let s = tv_with_args(&pt, &["--version"]).start().unwrap();

    s.wait().text("television").until().unwrap();
    s.wait().exit_code(0).until().unwrap();
}

/// Tests the `tv list-channels` command.
///
/// We expect this to list all available channels in the cable directory.
#[test]
fn test_list_channels() {
    let pt = phantom();
    let s = tv_local_config_and_cable_with_args(&pt, &["list-channels"])
        .start()
        .unwrap();

    // Check what's in the cable directory
    let cable_dir_filenames = std::fs::read_dir(DEFAULT_CABLE_DIR)
        .expect("Failed to read cable directory")
        .filter_map(Result::ok)
        .filter_map(|entry| {
            // this is pretty lazy and can be improved later on
            entry.path().extension().and_then(|ext| {
                if ext == "toml" {
                    entry
                        .path()
                        .file_stem()
                        .and_then(|stem| stem.to_str().map(String::from))
                } else {
                    None
                }
            })
        })
        .collect::<Vec<_>>();

    // Checking for the last channel alphabetically ensures the entire list
    // has been printed.
    s.wait()
        .text(cable_dir_filenames.iter().max().unwrap())
        .timeout_ms(wait_timeout_ms())
        .until()
        .unwrap();

    s.wait().exit_code(0).until().unwrap();
}

#[test]
fn test_init_subcommand_generates_completion_script() {
    let pt = phantom();

    // The zsh init script is a few hundred lines — make sure the terminal
    // has enough scrollback to preserve the `#compdef tv` marker on line 1.
    let s = tv_local_config_and_cable_with_args(&pt, &["init", "zsh"])
        .scrollback(1000)
        .start()
        .unwrap();

    s.wait().exit_code(0).until().unwrap();

    let scrollback = s.scrollback(None).unwrap();
    assert!(
        scrollback.contains("compdef"),
        "expected scrollback to contain 'compdef', got:\n{scrollback}"
    );
}

#[test]
fn test_init_subcommand_invalid_shell_errors() {
    let pt = phantom();

    let s = tv_local_config_and_cable_with_args(&pt, &["init", "bogus"])
        .start()
        .unwrap();

    s.wait().text("invalid value").until().unwrap();
}

/// Tests that `tv list-channels` handles broken pipe (EPIPE) gracefully.
///
/// When piping to a command that exits without reading (e.g., `tv list-channels | (exit 0)`),
/// tv should exit cleanly rather than panicking.
#[test]
fn test_list_channels_broken_pipe() -> io::Result<()> {
    let mut child = tv_command()
        .args(LOCAL_CONFIG_AND_CABLE)
        .args(["list-channels"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    // Close the read end of the stdout pipe immediately, causing a broken pipe
    // when tv tries to write its output.
    drop(child.stdout.take());

    let status = child.wait()?;
    assert!(
        status.success(),
        "tv list-channels should handle broken pipe gracefully, but exited with: {status:?}",
    );

    Ok(())
}

/// Tests that `tv init <shell>` handles broken pipe (EPIPE) gracefully.
///
/// When piping to a command that exits without reading (e.g., `tv init zsh | (exit 0)`),
/// tv should exit cleanly rather than panicking.
#[test]
fn test_init_shell_broken_pipe() -> io::Result<()> {
    let mut child = tv_command()
        .args(LOCAL_CONFIG_AND_CABLE)
        .args(["init", "zsh"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    drop(child.stdout.take());

    let status = child.wait()?;
    assert!(
        status.success(),
        "tv init zsh should handle broken pipe gracefully, but exited with: {status:?}",
    );

    Ok(())
}

/// Run `tv` with the repository's local config and cable directory, without a
/// pty, and collect its output.
fn run_tv_with_local_cable(args: &[&str]) -> std::process::Output {
    tv_command()
        .args(LOCAL_CONFIG_AND_CABLE)
        .args(args)
        .output()
        .expect("failed to run tv")
}

/// Tests that `tv check-channel <name>` accepts a valid registered channel.
#[test]
fn test_check_channel_valid_registered_channel() {
    let out = run_tv_with_local_cable(&["check-channel", "files"]);

    assert!(
        out.status.success(),
        "expected success, got {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("channel 'files' is valid"),
        "unexpected stdout: {stdout}"
    );
}

/// Tests that `tv check-channel <file>` accepts a valid channel TOML file.
#[test]
fn test_check_channel_valid_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("my-channel.toml");
    std::fs::write(
        &path,
        r#"
[metadata]
name = "my-channel"

[source]
command = "echo hello"

[actions.edit]
command = "echo editing '{}'"

[keybindings]
enter = "actions:edit"
"#,
    )
    .unwrap();

    let out =
        run_tv_with_local_cable(&["check-channel", path.to_str().unwrap()]);

    assert!(
        out.status.success(),
        "expected success, got {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("channel 'my-channel' is valid"),
        "unexpected stdout: {stdout}"
    );
}

/// Tests that an undefined action reference makes `tv check-channel` fail.
#[test]
fn test_check_channel_invalid_action_reference_exits_nonzero() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("broken.toml");
    std::fs::write(
        &path,
        r#"
[metadata]
name = "broken"

[source]
command = "echo hello"

[keybindings]
enter = "actions:missing"
"#,
    )
    .unwrap();

    let out =
        run_tv_with_local_cable(&["check-channel", path.to_str().unwrap()]);

    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("channel 'broken' is invalid"),
        "unexpected stderr: {stderr}"
    );
    assert!(
        stderr.contains(
            "keybinding 'enter' references undefined action 'actions:missing'"
        ),
        "unexpected stderr: {stderr}"
    );
}

/// Tests that a channel missing a required field makes `tv check-channel`
/// fail.
#[test]
fn test_check_channel_missing_required_field_exits_nonzero() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("no-source.toml");
    std::fs::write(
        &path,
        r#"
[metadata]
name = "no-source"
"#,
    )
    .unwrap();

    let out =
        run_tv_with_local_cable(&["check-channel", path.to_str().unwrap()]);

    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    // The channel name cannot be recovered from a file that fails to parse,
    // so the path is reported instead.
    assert!(
        stderr.contains("is invalid:"),
        "unexpected stderr: {stderr}"
    );
    assert!(
        stderr.contains("missing field `source`"),
        "unexpected stderr: {stderr}"
    );
}

/// Tests that `tv check-channel` never executes the channel's source, preview
/// or action commands.
#[test]
fn test_check_channel_does_not_run_commands() {
    let dir = tempdir().unwrap();
    let sentinel = dir.path().join("ran");
    let path = dir.path().join("side-effects.toml");
    let sentinel_arg = sentinel.display();
    std::fs::write(
        &path,
        format!(
            r#"
[metadata]
name = "side-effects"

[source]
command = "echo ran > '{sentinel_arg}'"

[preview]
command = "echo ran > '{sentinel_arg}'"

[actions.evil]
command = "echo ran > '{sentinel_arg}'"

[keybindings]
enter = "actions:evil"
"#
        ),
    )
    .unwrap();

    let out =
        run_tv_with_local_cable(&["check-channel", path.to_str().unwrap()]);

    assert!(
        out.status.success(),
        "expected success, got {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !sentinel.exists(),
        "checking a channel must not run its source, preview or action commands"
    );
}
