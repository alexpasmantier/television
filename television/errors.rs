use crate::tui::{Tui, TuiMode};
use anyhow::Result;
use std::io::IsTerminal;
use std::panic;
use tracing::error;

#[cfg(windows)]
fn enable_vt_for_stdout() -> bool {
    use std::sync::OnceLock;

    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        winapi_util::console::Console::stdout()
            .and_then(|mut console| {
                console.set_virtual_terminal_processing(true)
            })
            .is_ok()
    })
}

#[cfg(windows)]
fn enable_vt_for_stderr() -> bool {
    use std::sync::OnceLock;

    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        winapi_util::console::Console::stderr()
            .and_then(|mut console| {
                console.set_virtual_terminal_processing(true)
            })
            .is_ok()
    })
}

fn is_clicolor_forced(clicolor_force: Option<&str>) -> bool {
    clicolor_force.is_some_and(|v| !v.is_empty() && v != "0")
}

pub(crate) fn should_colorize_stream(
    is_terminal: bool,
    vt_enabled: bool,
    no_color: Option<&str>,
    clicolor: Option<&str>,
    clicolor_force: Option<&str>,
) -> bool {
    if is_clicolor_forced(clicolor_force) {
        return true;
    }
    if no_color.is_some_and(|v| !v.is_empty()) {
        return false;
    }
    if clicolor == Some("0") {
        return false;
    }
    is_terminal && vt_enabled
}

/// Enables virtual terminal processing on Windows consoles so ANSI color codes
/// emitted outside the TUI render properly instead of appearing as raw escape
/// sequences, and disables `colored` stdout styling if the Windows console
/// does not support virtual terminal processing.
pub fn init_cli_colors() {
    #[cfg(windows)]
    {
        let stdout_vt = enable_vt_for_stdout();
        let _ = enable_vt_for_stderr();
        if std::io::stdout().is_terminal()
            && !stdout_vt
            && !is_clicolor_forced(
                std::env::var("CLICOLOR_FORCE").ok().as_deref(),
            )
        {
            colored::control::set_override(false);
        }
    }
}

/// Returns whether ANSI color codes should be emitted to `stderr`.
pub fn should_colorize_stderr() -> bool {
    #[cfg(windows)]
    let vt_enabled = enable_vt_for_stderr();
    #[cfg(not(windows))]
    let vt_enabled = true;

    should_colorize_stream(
        std::io::stderr().is_terminal(),
        vt_enabled,
        std::env::var("NO_COLOR").ok().as_deref(),
        std::env::var("CLICOLOR").ok().as_deref(),
        std::env::var("CLICOLOR_FORCE").ok().as_deref(),
    )
}

fn format_unknown_channel_error(channel: &str, colorize: bool) -> String {
    if colorize {
        format!(
            "Channel not found: \x1b[31m{channel}\x1b[0m\n\nTry running \x1b[34mtv update-channels [--force]\x1b[0m to update the channel list.\n\nSee \x1b[34mtv --help\x1b[0m for more information."
        )
    } else {
        format!(
            "Channel not found: {channel}\n\nTry running tv update-channels [--force] to update the channel list.\n\nSee tv --help for more information."
        )
    }
}

pub fn init() -> Result<()> {
    init_cli_colors();

    panic::set_hook(Box::new(move |panic_info| {
        // Clean up the terminal
        if let Ok(mut t) = Tui::new(std::io::stderr(), &TuiMode::Fullscreen)
            && let Err(err) = t.exit()
        {
            error!("Unable to exit terminal: {:?}", err);
        }

        // In release builds, use human-panic to generate a friendly crash report:
        #[cfg(not(debug_assertions))]
        {
            use human_panic::{handle_dump, metadata, print_msg};
            let meta = metadata!();
            let file_path = handle_dump(&meta, panic_info);
            print_msg(file_path, &meta).expect(
                "human-panic: printing error message to console failed",
            );
        }

        // In debug builds, use better-panic for a more detailed dev stacktrace:
        #[cfg(debug_assertions)]
        {
            better_panic::Settings::auto()
                .most_recent_first(false)
                .lineno_suffix(true)
                .verbosity(better_panic::Verbosity::Full)
                .create_panic_handler()(panic_info);
        }

        std::process::exit(1);
    }));

    Ok(())
}

pub fn cli_parsing_error_exit(message: &str) -> ! {
    eprintln!("Error parsing CLI arguments: {message}\n");
    std::process::exit(1);
}

pub fn unknown_channel_exit(channel: &str) -> ! {
    eprintln!(
        "{}",
        format_unknown_channel_error(channel, should_colorize_stderr())
    );
    std::process::exit(1);
}

pub fn os_error_exit(message: &str) -> ! {
    eprintln!("OS error: {message}\n");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_should_colorize_stream_requires_tty_and_vt() {
        assert!(should_colorize_stream(true, true, None, None, None));
        assert!(!should_colorize_stream(false, true, None, None, None));
        assert!(!should_colorize_stream(true, false, None, None, None));
        assert!(!should_colorize_stream(false, false, None, None, None));
    }

    #[test]
    fn test_should_colorize_stream_respects_env_vars() {
        // NO_COLOR disables color when non-empty; empty string is ignored per no-color.org
        assert!(!should_colorize_stream(true, true, Some("1"), None, None));
        assert!(!should_colorize_stream(true, true, Some("0"), None, None));
        assert!(should_colorize_stream(true, true, Some(""), None, None));

        // CLICOLOR=0 disables color; CLICOLOR=1 still requires TTY and VT
        assert!(!should_colorize_stream(true, true, None, Some("0"), None));
        assert!(should_colorize_stream(true, true, None, Some("1"), None));
        assert!(!should_colorize_stream(false, true, None, Some("1"), None));
        assert!(!should_colorize_stream(true, false, None, Some("1"), None));

        // CLICOLOR_FORCE overrides TTY, VT, NO_COLOR, and CLICOLOR when non-empty and != "0"
        assert!(should_colorize_stream(
            false,
            false,
            Some("1"),
            Some("0"),
            Some("1")
        ));
        assert!(!should_colorize_stream(false, false, None, None, Some("0")));
        assert!(!should_colorize_stream(false, false, None, None, Some("")));
    }

    #[test]
    fn test_format_unknown_channel_error_plain_and_colored() {
        let plain = format_unknown_channel_error("missing_ch", false);
        assert!(plain.contains("Channel not found: missing_ch"));
        assert!(plain.contains("tv update-channels [--force]"));
        assert!(plain.contains("tv --help"));
        assert!(!plain.contains("\x1b["));

        let colored = format_unknown_channel_error("missing_ch", true);
        assert!(colored.contains("\x1b[31mmissing_ch\x1b[0m"));
        assert!(
            colored.contains("\x1b[34mtv update-channels [--force]\x1b[0m")
        );
        assert!(colored.contains("\x1b[34mtv --help\x1b[0m"));
    }
}
