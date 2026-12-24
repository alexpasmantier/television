//! Read-only validation of channel definitions.
//!
//! This backs the `tv check-channel` subcommand: it parses and validates a
//! channel definition and reports what is wrong with it without ever running
//! the channel's source, preview or action commands.

use crate::{
    action::{Action, CUSTOM_ACTION_PREFIX},
    cable::Cable,
    channels::prototypes::ChannelPrototype,
    utils::paths::expand_tilde,
};
use std::path::Path;

/// Outcome of checking a channel definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelCheck {
    /// Name of the checked channel, when it could be determined.
    pub name: Option<String>,
    /// Problems found in the definition. Empty when the channel is valid.
    pub errors: Vec<String>,
}

impl ChannelCheck {
    /// Whether the definition passed all checks.
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Check a channel definition given either the path to a channel TOML file or
/// the name of a registered channel.
///
/// An existing file takes precedence over a registered channel with the same
/// name so that `tv check-channel ./my-channel.toml` always checks that file.
pub fn check_channel(spec: &str, cable: &Cable) -> ChannelCheck {
    let path = expand_tilde(spec);
    if path.is_file() {
        return check_channel_file(&path);
    }
    if let Some(prototype) = cable.get(spec) {
        return ChannelCheck {
            name: Some(prototype.metadata.name.clone()),
            errors: validate_channel(prototype),
        };
    }
    ChannelCheck {
        name: None,
        errors: vec![format!(
            "unknown channel '{spec}': expected the name of a registered channel or the path to a channel TOML file"
        )],
    }
}

/// Parse and validate a channel TOML file.
pub fn check_channel_file(path: &Path) -> ChannelCheck {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) => {
            return ChannelCheck {
                name: None,
                errors: vec![format!(
                    "failed to read {}: {e}",
                    path.display()
                )],
            };
        }
    };
    match toml::from_str::<ChannelPrototype>(&content) {
        Ok(prototype) => ChannelCheck {
            name: Some(prototype.metadata.name.clone()),
            errors: validate_channel(&prototype),
        },
        // Covers both TOML syntax errors and missing required fields (e.g.
        // no `[metadata]` or no `[source]` table).
        Err(e) => ChannelCheck {
            name: None,
            errors: vec![e.to_string()],
        },
    }
}

/// Validate a parsed channel definition.
///
/// Covers the semantic checks the TOML parser cannot express: the channel
/// needs a non-empty name and keybindings may only reference actions the
/// channel actually defines.
pub fn validate_channel(prototype: &ChannelPrototype) -> Vec<String> {
    let mut errors = Vec::new();
    if prototype.metadata.name.trim().is_empty() {
        errors.push("metadata.name must not be empty".to_string());
    }
    let Some(keybindings) = &prototype.keybindings else {
        return errors;
    };
    let mut bindings: Vec<_> = keybindings.bindings.iter().collect();
    bindings.sort_by_key(|(key, _)| key.to_string());
    for (key, actions) in bindings {
        for action in actions.as_slice() {
            if let Action::ExternalAction(reference) = action {
                let name = reference.trim_start_matches(CUSTOM_ACTION_PREFIX);
                if !prototype.actions.contains_key(name) {
                    errors.push(format!(
                        "keybinding '{key}' references undefined action '{reference}'"
                    ));
                }
            }
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write_channel(
        content: &str,
    ) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("channel.toml");
        std::fs::write(&path, content).unwrap();
        (dir, path)
    }

    const VALID_CHANNEL: &str = r#"
[metadata]
name = "my-channel"
description = "A custom channel"

[source]
command = "echo hello"

[actions.edit]
command = "echo editing '{}'"

[keybindings]
esc = "quit"
enter = "actions:edit"
"#;

    #[test]
    fn valid_file_passes() {
        let (_dir, path) = write_channel(VALID_CHANNEL);
        let check = check_channel(path.to_str().unwrap(), &Cable::default());
        assert!(check.is_valid(), "expected valid, got {:?}", check.errors);
        assert_eq!(check.name.as_deref(), Some("my-channel"));
    }

    #[test]
    fn registered_channel_is_checked_by_name() {
        let cable = Cable::from_prototypes(vec![ChannelPrototype::new(
            "files", "fd -t f",
        )]);
        let check = check_channel("files", &cable);
        assert!(check.is_valid(), "expected valid, got {:?}", check.errors);
        assert_eq!(check.name.as_deref(), Some("files"));
    }

    #[test]
    fn unknown_name_is_reported() {
        let check = check_channel("does-not-exist", &Cable::default());
        assert!(!check.is_valid());
        assert!(check.name.is_none());
        assert!(
            check.errors[0].contains("unknown channel 'does-not-exist'"),
            "unexpected error: {:?}",
            check.errors
        );
    }

    #[test]
    fn syntax_error_is_reported() {
        let (_dir, path) = write_channel("this is not toml");
        let check = check_channel(path.to_str().unwrap(), &Cable::default());
        assert!(!check.is_valid());
        assert!(
            check.errors[0].contains("TOML parse error"),
            "unexpected error: {:?}",
            check.errors
        );
    }

    #[test]
    fn missing_required_field_is_reported() {
        let (_dir, path) = write_channel(
            r#"
[metadata]
name = "no-source"
"#,
        );
        let check = check_channel(path.to_str().unwrap(), &Cable::default());
        assert!(!check.is_valid());
        assert!(
            check.errors[0].contains("missing field `source`"),
            "unexpected error: {:?}",
            check.errors
        );
    }

    #[test]
    fn undefined_action_reference_is_reported() {
        let (_dir, path) = write_channel(
            r#"
[metadata]
name = "broken-actions"

[source]
command = "echo hello"

[keybindings]
esc = "quit"
enter = "actions:missing"
"#,
        );
        let check = check_channel(path.to_str().unwrap(), &Cable::default());
        assert!(!check.is_valid());
        assert_eq!(check.errors.len(), 1, "got {:?}", check.errors);
        assert!(
            check.errors[0].contains("keybinding 'enter'")
                && check.errors[0].contains("actions:missing"),
            "unexpected error: {:?}",
            check.errors
        );
    }

    #[test]
    fn empty_name_is_reported() {
        let toml = r#"
[metadata]
name = "  "

[source]
command = "echo hello"
"#;
        let prototype: ChannelPrototype = toml::from_str(toml).unwrap();
        let errors = validate_channel(&prototype);
        assert_eq!(errors, vec!["metadata.name must not be empty"]);
    }

    #[test]
    fn checking_a_channel_never_runs_its_commands() {
        let dir = tempdir().unwrap();
        let sentinel = dir.path().join("ran");
        let sentinel_str = sentinel.to_str().unwrap().replace('\\', "/");
        let (_dir, path) = write_channel(&format!(
            r#"
[metadata]
name = "side-effects"

[source]
command = "echo ran > '{sentinel_str}'"

[preview]
command = "echo ran > '{sentinel_str}'"

[actions.evil]
command = "echo ran > '{sentinel_str}'"

[keybindings]
enter = "actions:evil"
"#
        ));
        let check = check_channel(path.to_str().unwrap(), &Cable::default());
        assert!(check.is_valid(), "expected valid, got {:?}", check.errors);
        assert!(
            !sentinel.exists(),
            "checking a channel must not execute its commands"
        );
    }
}
