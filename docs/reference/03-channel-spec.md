# Channel Specification

Complete reference for channel TOML configuration files.

## File Location

Channels are stored as `.toml` files in:
- **Linux/macOS**: `~/.config/television/cable/`
- **Windows**: `%LocalAppData%\television\config\cable\`
- **Custom**: Set via `$TELEVISION_CONFIG/cable/` or `--cable-dir`

## High-Level Structure

```toml
# Top-level keys must come before the first table
watch = 0.0  # Reload interval in seconds (0 = disabled)

[metadata]
# Channel identification and requirements

[source]
# What to search through

[preview]
# How to preview entries

[ui]
# UI customization

[keybindings]
# Key mappings

[actions.NAME]
# Custom action definitions
```

## [metadata]

Channel identification and documentation.

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `name` | string | Yes | Unique channel identifier |
| `description` | string | No | Human-readable description |
| `requirements` | string[] | No | Required external tools (checked at runtime) |

**Example:**
```toml
[metadata]
name = "files"
description = "Browse and select files"
requirements = ["fd", "bat"]
```

## [source]

Defines what data the channel searches through.

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `command` | string, string[], `{name, run}`, or array thereof | Yes | Command(s) that produce entries. Entries may be bare strings or `{ name = "...", run = "..." }` tables; names appear in the results panel header when cycling |
| `query` | boolean | No | Reload on input changes and delegate matching to the command via `TV_QUERY` (default: false) |
| `ansi` | boolean | No | Parse ANSI escape codes (default: false) |
| `display` | string | No | Template for display (incompatible with `ansi = true`) |
| `output` | string | No | Template for final output |
| `entry_delimiter` | string | No | Custom entry delimiter (default: newline) |
| `no_sort` | boolean | No | Preserve original source order, disabling match-quality sorting and frecency (default: false) |
| `frecency` | boolean | No | Enable frecency-based ranking for this channel (default: true). See [Frecency Sorting](../advanced/02-tips-and-tricks.md#frecency-sorting) |
| `shell` | string | No | Shell used to run the command: `bash`, `zsh`, `fish`, `powershell`, `cmd`, `nu` (default: detected from the environment) |
| `env` | table | No | Environment variables for the command |
| `interactive` | boolean | No | Run the command in an interactive shell (`-i`), so shell rc files and aliases are loaded (default: false) |

`shell`, `env` and `interactive` are also accepted in `[preview]` and `[actions.NAME]`.

### Single Source Command

```toml
[source]
command = "fd -t f"
```

### Multiple Source Commands (Cycling)

```toml
[source]
command = ["fd -t f", "fd -t f -H", "fd -t f -H -I"]
# Press Ctrl+S to cycle between commands
```

### Named Source Commands

When using multiple source commands, you can give each one a display name by
writing entries as `{ name, run }` tables instead of bare strings. The name
replaces the generic "Results" label in the results panel header, making it
easy to see which source is active. Named and unnamed entries can be mixed
within the same array.

```toml
[source]
command = [
    { name = "Default", run = "fd -t f" },
    { name = "Hidden",  run = "fd -t f -H" },
    { name = "All",     run = "fd -t f -H -I" },
]
```

### With ANSI Colors

```toml
[source]
command = "git log --oneline --color=always"
ansi = true
output = "{strip_ansi|split: :0}"  # Clean output
```

### Display Template

```toml
[source]
command = "docker ps --format '{{.ID}}\\t{{.Names}}\\t{{.Status}}'"
display = "{split:\\t:1} ({split:\\t:2})"  # Show: name (status)
output = "{split:\\t:0}"  # Output: container ID
```

### Watch Mode

`watch` is a top-level key, not part of `[source]`:

```toml
watch = 2.0  # Reload every 2 seconds

[source]
command = "docker ps"
```

### Query-aware Source Commands

Set `source.query = true` (or pass `--source-query`) to let an external command
perform matching. Television passes the complete current input in the `TV_QUERY`
process environment, including an empty string at startup or when input is cleared.
The input remains visible, but Television does not fuzzy-filter the returned rows
again. Existing `no_sort` and `frecency` settings still control their ordering.

```toml
[source]
command = 'exec my-search-helper'
query = true
no_sort = true
frecency = false
```

The helper reads `TV_QUERY` as data, for example `printf '%s\n' "$TV_QUERY"` in
Bash. Television supplies it directly in the child environment, overriding any
configured or inherited value; it is never substituted into the command template.
Do not `eval` it or construct shell code from it in the helper.

Requests are debounced for 120 ms. A changed query immediately invalidates old
candidates and selection and cancels the previous source. Query-aware commands
must terminate: stdout and stderr are buffered in memory, and stdout is published after a successful exit. Empty
stdout means zero candidates, and a failed command leaves no candidates (its exit
status is logged). Reload, watch and source cycling use the current query.
One-shot stdin sources cannot use `--source-query`.

Television cancels directly spawned source processes on replacement/exit. Helpers
should `exec` their search program or manage their own descendants; this is not a
process-tree supervisor.

### Custom Delimiter

```toml
[source]
command = "find . -print0"
entry_delimiter = "\0"  # Null-byte separated
```

## [preview]

Defines how to preview entries.

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `command` | string or string[] | No | Preview command template(s) |
| `env` | table | No | Environment variables for preview |
| `shell` | string | No | Shell used to run the command (see `[source]`) |
| `interactive` | boolean | No | Run in an interactive shell (see `[source]`) |
| `offset` | string | No | Template to extract line offset |
| `query` | boolean | No | Refresh on input changes and supply `TV_QUERY` (default: false) |
| `cached` | boolean | No | Cache preview output per entry (default: true) |

Preview panel header and footer templates are set in `[ui.preview_panel]`, not here.

### Basic Preview

```toml
[preview]
command = "bat -n --color=always '{}'"
```

### Multiple Preview Commands (Cycling)

```toml
[preview]
command = ["bat -n --color=always '{}'", "cat '{}'", "xxd '{}' | head -100"]
# Press Ctrl+F to cycle between preview commands
```

### Query-aware Previews

Set `preview.query = true` (or pass `--preview-query`) to refresh when the input
changes even if the selected entry is unchanged. The command receives the exact
input in `TV_QUERY` using the same environment-only transport as query-aware
sources. The two options are independent.

```toml
[preview]
command = 'my-preview-helper {}'
query = true
cached = true
```

Query-aware previews wait for 120 ms of stable selection/input. Their cache keys
include the command and query, and late results for another entry, query or preview
command are discarded. Failed, expired or timed-out requests can be retried while
the selection remains unchanged. Entry templates, preview timeout and normal
preview caching remain available. With `query = false`, previews keep their
existing selection-driven behaviour.

### With Environment Variables

```toml
[preview]
command = "bat -n --color=always '{}'"
env = { BAT_THEME = "ansi" }
```

### With Line Offset

```toml
# Entry format: "file.txt:42:content"
[preview]
command = "bat -H '{split:\\::1}' --color=always '{split:\\::0}'"
offset = "{split:\\::1}"  # Scroll to line 42
```

### With Header/Footer

```toml
[preview]
command = "bat -n --color=always '{}'"

[ui.preview_panel]
header = "File: {}"
footer = "Size: $(stat -c%s '{}')"
```

## [ui]

Customize the user interface.

### Top-Level Options

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `ui_scale` | integer (0-100) | 100 | Percentage of terminal to use |
| `layout` | string | "landscape" | "landscape" or "portrait" |

```toml
[ui]
ui_scale = 80
layout = "portrait"
```

Input bar position, header and prompt are set in `[ui.input_bar]` (see below).

### [ui.preview_panel]

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `size` | integer (0-100) | 50 | Preview panel size percentage |
| `header` | string | - | Header template |
| `footer` | string | - | Footer template |
| `scrollbar` | boolean | false | Show scrollbar |
| `border_type` | string | "none" | "none", "plain", "rounded", "thick" |
| `padding` | table | all 0 | Panel padding |
| `word_wrap` | boolean | false | Wrap long lines |
| `hidden` | boolean | false | Hide by default |

```toml
[ui.preview_panel]
size = 60
header = "{}"
scrollbar = true
border_type = "rounded"
padding = { left = 1, right = 1 }
hidden = false
```

### [ui.results_panel]

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `border_type` | string | "none" | Border style |
| `padding` | table | all 0 | Panel padding |

```toml
[ui.results_panel]
border_type = "plain"
padding = { top = 1, bottom = 1 }
```

### [ui.input_bar]

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `position` | string | "top" | "top" or "bottom" |
| `header` | string | "" | Input bar header text (empty: not rendered) |
| `prompt` | string | "" | Input prompt string (empty: not rendered) |
| `border_type` | string | "none" | Border style |
| `padding` | table | all 0 | Bar padding |

```toml
[ui.input_bar]
position = "bottom"
header = "Search files:"
prompt = ">> "
border_type = "rounded"
padding = { left = 2, right = 2 }
```

### [ui.status_bar]

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `hidden` | boolean | false | Hide by default |

```toml
[ui.status_bar]
hidden = false
```

### [ui.help_panel]

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `show_categories` | boolean | true | Group by category |
| `hidden` | boolean | true | Hide by default |
| `disabled` | boolean | false | Completely disable |

```toml
[ui.help_panel]
show_categories = true
hidden = true
disabled = false
```

### [ui.remote_control]

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `show_channel_descriptions` | boolean | true | Show descriptions |
| `sort_alphabetically` | boolean | true | Alphabetical sort |
| `disabled` | boolean | false | Disable feature |

```toml
[ui.remote_control]
show_channel_descriptions = true
sort_alphabetically = true
disabled = false
```

## [keybindings]

Custom key mappings for this channel.

| Field | Type | Description |
|-------|------|-------------|
| `shortcut` | string | Global shortcut to switch to this channel |
| `<key>` | string or string[] | Action (or list of actions run in sequence) bound to this key |

```toml
[keybindings]
shortcut = "f1"  # Press F1 to switch to this channel

# Override defaults
ctrl-j = "select_next_entry"
ctrl-r = ["reload_source", "go_to_input_start"]

# Trigger custom actions
ctrl-e = "actions:edit"
ctrl-o = "actions:open"
```

## [actions.NAME]

Define custom actions that can be triggered by keybindings.

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `description` | string | No | Action description |
| `command` | string | Yes | Command template |
| `mode` | string | No | "fork" (default) or "execute" |
| `separator` | string | No | Multi-select join character (default: " ") |
| `shell` | string | No | Shell used to run the command (see `[source]`) |
| `env` | table | No | Environment variables for the command |
| `interactive` | boolean | No | Run in an interactive shell (see `[source]`) |

### Fork Mode (Return to tv)

```toml
[actions.view]
description = "View file in less"
command = "less '{}'"
mode = "fork"
```

### Execute Mode (Replace tv)

```toml
[actions.edit]
description = "Edit in nvim"
command = "nvim '{}'"
mode = "execute"
```

### Multi-Select with Custom Separator

```toml
[actions.delete]
description = "Delete selected files"
command = "rm {}"
mode = "fork"
separator = " "  # Files joined with spaces
```

## Complete Example

```toml
[metadata]
name = "docker-containers"
description = "Manage Docker containers"
requirements = ["docker"]

[source]
command = [
    { name = "Running", run = "docker ps --format '{{.ID}}\\t{{.Names}}\\t{{.Status}}'" },
    { name = "All",     run = "docker ps -a --format '{{.ID}}\\t{{.Names}}\\t{{.Status}}'" },
]
display = "{split:\\t:1} | {split:\\t:2}"
output = "{split:\\t:0}"

[preview]
command = "docker inspect '{split:\\t:0}' | jq ."

[ui]
layout = "landscape"
[ui.preview_panel]
size = 55
header = "Container: {split:\\t:1}"

[keybindings]
shortcut = "f5"
ctrl-l = "actions:logs"
ctrl-x = "actions:stop"
ctrl-a = "actions:attach"

[actions.logs]
description = "View container logs"
command = "docker logs -f '{split:\\t:0}'"
mode = "fork"

[actions.stop]
description = "Stop container"
command = "docker stop '{split:\\t:0}'"
mode = "fork"

[actions.attach]
description = "Attach to container"
command = "docker exec -it '{split:\\t:0}' /bin/sh"
mode = "execute"
```

## Template Syntax

Templates use the [string-pipeline](https://docs.rs/string_pipeline) syntax. Common patterns:

| Pattern | Description |
|---------|-------------|
| `{}` | Entire entry |
| `{0}`, `{1}` | Positional fields (split on whitespace) |
| `{split:DELIM:INDEX}` | Split on custom delimiter |
| `{strip_ansi}` | Remove ANSI codes |
| `{trim}` | Remove whitespace |
| `{upper}`, `{lower}` | Case conversion |

For complete template documentation, see [Template System](../advanced/01-template-system.md).

## See Also

- [Creating your first channel](../getting-started/03-first-channel.md)
- [Template system](../advanced/01-template-system.md)
- [Actions reference](./02-actions.md)
