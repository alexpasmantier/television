//! This module tests the inner `App` struct of the `television` crate
//! by running it in headless mode and sending actions to it programmatically.

use std::{collections::HashSet, path::PathBuf, time::Duration};

use rustc_hash::FxHashSet;
use television::{
    action::Action,
    app::App,
    cable::Cable,
    channels::{entry::Entry, prototypes::ChannelPrototype},
    cli::{ChannelCli, PostProcessedCli},
    config::{default_config_from_file, layers::ConfigLayers},
};
use tokio::{
    task::JoinHandle,
    time::{sleep, timeout},
};

/// Whether we are running under CI, where everything is slower and more
/// contended.
fn is_ci() -> bool {
    std::env::var("TV_CI").is_ok()
}

/// Delay between user-input actions sent to the app. On CI this is bumped
/// so the matcher has time to process each char before the next one lands.
fn input_delay() -> Duration {
    if is_ci() {
        Duration::from_millis(300)
    } else {
        Duration::from_millis(100)
    }
}

/// Overall timeout for a test to complete. Scaled up on CI to absorb
/// parallel-load jitter.
fn default_timeout() -> Duration {
    if is_ci() {
        Duration::from_millis(5000)
    } else {
        Duration::from_millis(1000)
    }
}

/// Sets up an app with a file channel and default config.
///
/// Returns a tuple containing the app's `JoinHandle` and the action channel's
/// sender.
///
/// The app is started in a separate task and can be interacted with by sending
/// actions to the action channel.
fn setup_app(
    channel_prototype: Option<ChannelPrototype>,
    select_1: bool,
    exact: bool,
) -> (
    JoinHandle<television::app::AppOutput>,
    tokio::sync::mpsc::UnboundedSender<Action>,
) {
    let target_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/headless/target_dir");
    std::env::set_current_dir(&target_dir).unwrap();

    let chan: ChannelPrototype = channel_prototype
        .unwrap_or(ChannelPrototype::new("files", "find . -type f | sort"));
    let mut config = default_config_from_file().unwrap();
    // this speeds up the tests
    config.application.tick_rate = 100;
    // for test history and frecency
    config.application.data_dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/tv-test-data");

    let layered_config = ConfigLayers::new(
        config,
        chan,
        PostProcessedCli {
            channel: ChannelCli {
                select_1,
                exact,
                ..ChannelCli::default()
            },
            ..PostProcessedCli::default()
        },
    );
    let mut app = App::new(
        layered_config,
        Cable::from_prototypes(vec![
            ChannelPrototype::new("files", "find . -type f"),
            ChannelPrototype::new("dirs", "find . -type d"),
            ChannelPrototype::new("env", "printenv"),
        ]),
    );

    // retrieve the app's action channel handle to send a quit action
    let tx = app.action_tx.clone();

    // start the app in a separate task
    let f = tokio::spawn(async move { app.run_headless().await.unwrap() });

    // let the app spin up
    std::thread::sleep(input_delay());

    (f, tx)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_does_quit() {
    let (f, tx) = setup_app(None, false, false);

    // send a quit action to the app
    tx.send(Action::Quit).unwrap();

    // assert that the app quits within a default timeout
    sleep(default_timeout()).await;
    assert!(f.is_finished());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_starts_normally() {
    let (f, _) = setup_app(None, false, false);

    // assert that the app is still running after the default timeout
    sleep(default_timeout()).await;
    assert!(!f.is_finished());

    f.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_basic_search() {
    let (f, tx) = setup_app(None, false, false);

    // send actions to the app
    for c in "file1".chars() {
        tx.send(Action::AddInputChar(c)).unwrap();
        sleep(input_delay()).await;
    }
    tx.send(Action::ConfirmSelection).unwrap();

    // check the output with a timeout
    let output = timeout(default_timeout(), f)
        .await
        .expect("app did not finish within the default timeout")
        .unwrap();

    assert!(output.selected_entries.is_some());
    assert_eq!(
        &output.selected_entries.unwrap().drain().next().unwrap().raw,
        "./file1.txt"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_basic_search_multiselect() {
    let (f, tx) = setup_app(None, false, false);

    // send actions to the app
    for c in "file".chars() {
        tx.send(Action::AddInputChar(c)).unwrap();
        sleep(input_delay()).await;
    }

    // select both files
    tx.send(Action::ToggleSelection).unwrap();
    tx.send(Action::SelectNextEntry).unwrap();
    sleep(input_delay()).await;
    tx.send(Action::ToggleSelection).unwrap();
    sleep(input_delay()).await;
    tx.send(Action::ConfirmSelection).unwrap();

    // check the output with a timeout
    let output = timeout(default_timeout(), f)
        .await
        .expect("app did not finish within the default timeout")
        .unwrap();

    assert!(output.selected_entries.is_some());
    assert_eq!(
        output
            .selected_entries
            .as_ref()
            .unwrap()
            .iter()
            .map(|e| &e.raw)
            .collect::<HashSet<_>>(),
        HashSet::from([
            &"./file1.txt".to_string(),
            &"./file2.txt".to_string()
        ])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_exact_search_multiselect() {
    let (f, tx) = setup_app(None, false, true);

    // send actions to the app
    for c in "fie".chars() {
        tx.send(Action::AddInputChar(c)).unwrap();
    }

    tx.send(Action::ConfirmSelection).unwrap();

    // check the output with a timeout
    let output = timeout(default_timeout(), f)
        .await
        .expect("app did not finish within the default timeout")
        .unwrap();

    let selected_entries = output.selected_entries.clone();
    assert!(selected_entries.is_some());
    // should contain a single entry with the prompt
    assert!(!selected_entries.as_ref().unwrap().is_empty());
    assert_eq!(selected_entries.unwrap().drain().next().unwrap().raw, "fie");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_exact_search_positive() {
    let (f, tx) = setup_app(None, false, true);

    // send actions to the app
    for c in "file".chars() {
        tx.send(Action::AddInputChar(c)).unwrap();
        sleep(input_delay()).await;
    }

    // select both files
    tx.send(Action::ToggleSelection).unwrap();
    tx.send(Action::SelectNextEntry).unwrap();
    sleep(input_delay()).await;
    tx.send(Action::ToggleSelection).unwrap();
    sleep(input_delay()).await;
    tx.send(Action::ConfirmSelection).unwrap();

    // check the output with a timeout
    let output = timeout(default_timeout(), f)
        .await
        .expect("app did not finish within the default timeout")
        .unwrap();

    assert!(output.selected_entries.is_some());
    assert_eq!(
        output
            .selected_entries
            .as_ref()
            .unwrap()
            .iter()
            .map(|e| &e.raw)
            .collect::<HashSet<_>>(),
        HashSet::from([
            &"./file1.txt".to_string(),
            &"./file2.txt".to_string()
        ])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_toggle_selection() {
    let (f, tx) = setup_app(None, false, false);

    // select the first file
    tx.send(Action::ToggleSelection).unwrap();
    sleep(input_delay()).await;

    tx.send(Action::ConfirmSelection).unwrap();
    sleep(input_delay()).await;

    // check the output with a timeout
    let output = timeout(default_timeout(), f)
        .await
        .expect("app did not finish within the default timeout")
        .unwrap();

    assert!(output.selected_entries.is_some());
    assert_eq!(
        &output.selected_entries.unwrap().drain().next().unwrap().raw,
        "./file1.txt"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_toggle_selection_all() {
    let (f, tx) = setup_app(None, false, false);

    // select the first file
    tx.send(Action::ToggleSelectionAll).unwrap();
    sleep(input_delay()).await;

    tx.send(Action::ConfirmSelection).unwrap();
    sleep(input_delay()).await;

    // check the output with a timeout
    let output = timeout(default_timeout(), f)
        .await
        .expect("app did not finish within the default timeout")
        .unwrap();

    assert!(output.selected_entries.is_some());
    let expected = FxHashSet::from_iter(vec![
        Entry::new("./file1.txt".to_string()),
        Entry::new("./file2.txt".to_string()),
    ]);
    assert_eq!(output.selected_entries.unwrap(), expected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_exits_when_select_1_and_only_one_result() {
    let prototype = ChannelPrototype::new("some_channel", "echo file1.txt");
    let (f, _tx) = setup_app(Some(prototype), true, false);

    // Note: When select_1 is enabled in headless mode, the app automatically
    // generates tick events, loads the channel, and exits when there's exactly
    // one result. No manual tick sending is needed.
    let output = timeout(default_timeout(), f)
        .await
        .expect("app did not finish within the default timeout")
        .unwrap();

    assert!(output.selected_entries.is_some());
    assert_eq!(
        &output.selected_entries.unwrap().drain().next().unwrap().raw,
        "file1.txt"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn test_app_does_not_exit_when_select_1_and_more_than_one_result() {
    let prototype =
        ChannelPrototype::new("some_channel", "echo 'file1.txt\nfile2.txt'");
    let (f, _tx) = setup_app(Some(prototype), true, false);

    // Note: When select_1 is enabled in headless mode, the app automatically
    // generates tick events and loads the channel. With more than one result,
    // the app should NOT auto-exit and keep running.

    // check that the app is still running after the default timeout
    let output = timeout(default_timeout(), f).await;

    assert!(output.is_err());
}

#[test]
fn test_unknown_channel_stderr_color_controls() {
    let bin = env!("CARGO_BIN_EXE_tv");
    let temp = tempfile::tempdir().expect("failed to create temp dir");
    let config_file = temp.path().join("config.toml");
    std::fs::write(&config_file, "").expect("failed to write empty config");
    let cable_dir = temp.path().join("cable");
    std::fs::create_dir(&cable_dir).expect("failed to create cable dir");

    let base_cmd = || {
        let mut cmd = std::process::Command::new(bin);
        cmd.arg("--config-file")
            .arg(&config_file)
            .arg("--cable-dir")
            .arg(&cable_dir)
            .arg("channel_does_not_exist")
            .current_dir(temp.path())
            .env_remove("NO_COLOR")
            .env_remove("CLICOLOR")
            .env_remove("CLICOLOR_FORCE");
        cmd
    };

    // Piped stderr should not emit raw ANSI escape sequences by default.
    let plain = base_cmd().output().expect("failed to execute tv");
    assert_eq!(plain.status.code(), Some(1));
    let plain_err = String::from_utf8_lossy(&plain.stderr);
    assert!(plain_err.contains("Channel not found: channel_does_not_exist"));
    assert!(!plain_err.contains("\x1b["));

    // NO_COLOR disables ANSI sequences on stderr.
    let no_color = base_cmd()
        .env("NO_COLOR", "1")
        .output()
        .expect("failed to execute tv");
    assert_eq!(no_color.status.code(), Some(1));
    let no_color_err = String::from_utf8_lossy(&no_color.stderr);
    assert!(!no_color_err.contains("\x1b["));

    // CLICOLOR_FORCE=1 forces ANSI sequences even when stderr is piped.
    let forced = base_cmd()
        .env("CLICOLOR_FORCE", "1")
        .output()
        .expect("failed to execute tv");
    assert_eq!(forced.status.code(), Some(1));
    let forced_err = String::from_utf8_lossy(&forced.stderr);
    assert!(forced_err.contains("\x1b[31mchannel_does_not_exist\x1b[0m"));
    assert!(
        forced_err.contains("\x1b[34mtv update-channels [--force]\x1b[0m")
    );
    assert!(forced_err.contains("\x1b[34mtv --help\x1b[0m"));
}
