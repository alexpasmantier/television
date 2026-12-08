use std::{
    cmp::Ordering,
    sync::Arc,
    time::{Duration, Instant},
};

use ansi_to_tui::IntoText;
use anyhow::{Context, Result};
use parking_lot::Mutex;
use ratatui::text::Text;
use tokio::process::Command as TokioCommand;
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender},
    task::spawn,
    time::timeout,
};
use tracing::{debug, trace, warn};

use crate::{
    channels::{
        entry::Entry,
        prototypes::{CommandSpec, Template},
    },
    previewer::cache::Cache,
    utils::{
        command::shell_command,
        strings::{
            EMPTY_STRING, ReplaceNonPrintableConfig,
            replace_non_printable_bulk,
        },
    },
};

mod cache;
pub mod state;

pub struct Config {
    request_max_age: Duration,
    job_timeout: Duration,
}

pub const DEFAULT_REQUEST_MAX_AGE: Duration = Duration::from_millis(1000);
pub const DEFAULT_JOB_TIMEOUT: Duration = Duration::from_millis(3000);

impl Default for Config {
    fn default() -> Self {
        Self {
            request_max_age: DEFAULT_REQUEST_MAX_AGE,
            job_timeout: DEFAULT_JOB_TIMEOUT,
        }
    }
}

#[allow(
    clippy::large_enum_variant,
    reason = "requests are almost exclusively preview jobs"
)]
#[derive(PartialEq, Eq)]
pub enum Request {
    Preview(Ticket),
    Shutdown,
    CycleCommand,
}

impl PartialOrd for Request {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Request {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            // Shutdown/Cycle signals always have priority
            (Self::Shutdown | Self::CycleCommand, _) => Ordering::Greater,
            (_, Self::Shutdown | Self::CycleCommand) => Ordering::Less,
            // Otherwise fall back to ticket recency comparison
            (Self::Preview(t1), Self::Preview(t2)) => t1.cmp(t2),
        }
    }
}

#[derive(PartialEq, Eq)]
pub struct Ticket {
    entry: Entry,
    timestamp: Instant,
    query: Option<String>,
}

impl PartialOrd for Ticket {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ticket {
    fn cmp(&self, other: &Self) -> Ordering {
        // more recent tickets rank higher so that `max()` picks the newest request
        self.timestamp.cmp(&other.timestamp)
    }
}

impl Ticket {
    pub fn new(entry: Entry) -> Self {
        Self {
            entry,
            timestamp: Instant::now(),
            query: None,
        }
    }

    pub fn with_query(mut self, query: Option<String>) -> Self {
        self.query = query;
        self
    }

    fn age(&self) -> Duration {
        Instant::now().duration_since(self.timestamp)
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Preview {
    pub entry_raw: String,
    pub query: Option<String>,
    pub formatted_command: String,
    pub title: String,
    // NOTE: this does couple the previewer with ratatui but allows
    // to only parse ansi text once and reuse it in the UI.
    // Shared behind an `Arc` so that the cache, the previewer and the
    // render context never deep-copy the parsed text.
    pub content: Arc<Text<'static>>,
    pub target_line: Option<u16>,
    pub total_lines: u16,
    pub footer: Option<String>,
    pub preview_index: usize,
    pub preview_count: usize,
}

const DEFAULT_PREVIEW_TITLE: &str = "Select an entry to preview";

impl Default for Preview {
    fn default() -> Self {
        Self {
            entry_raw: EMPTY_STRING.to_string(),
            query: None,
            formatted_command: EMPTY_STRING.to_string(),
            title: DEFAULT_PREVIEW_TITLE.to_string(),
            content: Arc::new(Text::from(EMPTY_STRING)),
            target_line: None,
            total_lines: 1,
            footer: None,
            preview_index: 0,
            preview_count: 1,
        }
    }
}

impl Preview {
    #[allow(clippy::too_many_arguments)]
    fn new(
        entry_raw: String,
        formatted_command: String,
        title: &str,
        displayable_content: Arc<Text<'static>>,
        line_number: Option<u16>,
        total_lines: u16,
        footer: Option<String>,
        preview_index: usize,
        preview_count: usize,
    ) -> Self {
        Self {
            entry_raw,
            query: None,
            formatted_command,
            title: title.to_string(),
            content: displayable_content,
            target_line: line_number,
            total_lines,
            footer,
            preview_index,
            preview_count,
        }
    }
}

pub struct Previewer {
    config: Config,
    requests_tx: UnboundedSender<Request>,
    requests_rx: UnboundedReceiver<Request>,
    last_job_entry: Option<Entry>,
    last_job_query: Option<String>,
    command: CommandSpec,
    /// The current cycle index for commands with multiple variants.
    cycle_index: usize,
    title_template: Option<Template>,
    footer_template: Option<Template>,
    offset_expr: Option<Template>,
    results: UnboundedSender<Preview>,
    cache: Option<Arc<Mutex<Cache>>>,
}

impl Previewer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        command: &CommandSpec,
        offset_expr: Option<Template>,
        title_template: Option<Template>,
        footer_template: Option<Template>,
        config: Config,
        requests_rx: UnboundedReceiver<Request>,
        requests_tx: UnboundedSender<Request>,
        results_tx: UnboundedSender<Preview>,
        cache: bool,
    ) -> Self {
        let cache = if cache {
            Some(Arc::new(Mutex::new(Cache::default())))
        } else {
            None
        };
        Self {
            config,
            requests_tx,
            requests_rx,
            last_job_entry: None,
            last_job_query: None,
            command: command.clone(),
            cycle_index: 0,
            title_template,
            footer_template,
            offset_expr,
            results: results_tx,
            cache,
        }
    }

    pub async fn run(mut self) {
        let mut buffer = Vec::with_capacity(32);
        loop {
            let num = self.requests_rx.recv_many(&mut buffer, 32).await;
            if num > 0 {
                debug!("Previewer received {num} request(s)!");
                // only keep the newest request
                match buffer.drain(..).max().unwrap() {
                    Request::Preview(ticket) => {
                        if ticket.age() > self.config.request_max_age {
                            debug!("Preview request is stale, skipping");
                            continue;
                        }
                        let results_handle = self.results.clone();
                        self.last_job_entry = Some(ticket.entry.clone());
                        self.last_job_query = ticket.query.clone();
                        let preview_command = self.command.clone();
                        let cache = self.cache.clone();
                        let offset_expr = self.offset_expr.clone();
                        let title_template = self.title_template.clone();
                        let footer_template = self.footer_template.clone();
                        let job = spawn(try_preview_with_query(
                            preview_command,
                            self.cycle_index,
                            title_template,
                            footer_template,
                            offset_expr,
                            ticket.entry,
                            results_handle,
                            cache,
                            ticket.query,
                        ));
                        let abort_handle = job.abort_handle();
                        match timeout(self.config.job_timeout, job).await {
                            Ok(Ok(Ok(()))) => {
                                trace!("Preview job completed successfully");
                            }
                            Ok(Ok(Err(e))) => warn!(
                                "Failed to generate preview for entry '{}': {}",
                                &self.last_job_entry.clone().unwrap().raw,
                                e
                            ),
                            Ok(Err(join_err)) => {
                                warn!(
                                    "Preview join error for '{}': {}",
                                    self.last_job_entry.clone().unwrap().raw,
                                    join_err
                                );
                            }
                            Err(_) => {
                                warn!(
                                    "Preview job for '{}' timed out after {:?}, aborting",
                                    self.last_job_entry.clone().unwrap().raw,
                                    self.config.job_timeout
                                );
                                // Cancel the detached task. Combined with
                                // `kill_on_drop(true)` on the preview command,
                                // this also kills the spawned child process.
                                abort_handle.abort();
                            }
                        }
                    }
                    Request::CycleCommand => {
                        trace!("Cycling preview command.");
                        self.cycle_command();
                    }
                    Request::Shutdown => {
                        trace!(
                            "Received shutdown signal, breaking out of the previewer loop."
                        );
                        break;
                    }
                }
            } else {
                trace!(
                    "Preview request channel closed and no messages left, breaking out of the previewer loop."
                );
                break;
            }
        }
    }

    pub fn cycle_command(&mut self) {
        self.cycle_index = (self.cycle_index + 1) % self.command.inner.len();
        // re-request preview for the last entry if any
        if let Some(entry) = &self.last_job_entry {
            let _ = self.requests_tx.send(Request::Preview(
                Ticket::new(entry.clone())
                    .with_query(self.last_job_query.clone()),
            ));
        }
    }
}

fn sanitize_text(text: &mut Text<'static>) {
    text.lines.iter_mut().for_each(|line| {
        // replace non-printable characters
        line.spans.iter_mut().for_each(|span| {
            span.content = replace_non_printable_bulk(
                &span.content,
                &ReplaceNonPrintableConfig::default(),
            )
            .0
            .into_owned()
            .into();
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn build_preview_from_text(
    formatted_command: &str,
    entry: &Entry,
    text: Arc<Text<'static>>,
    title_template: Option<&Template>,
    footer_template: Option<&Template>,
    offset_expr: Option<&Template>,
    preview_index: usize,
    preview_count: usize,
) -> Result<Preview> {
    let total_lines = u16::try_from(text.lines.len()).unwrap_or(0);

    // try to extract a line number from the offset expression if provided
    let line_number = if let Some(offset_expr) = offset_expr.as_ref() {
        let offset_str = offset_expr.format(&entry.raw)?;
        offset_str.parse::<u16>().ok()
    } else {
        None
    };

    let title = if let Some(title_template) = title_template.as_ref() {
        title_template.format(&entry.raw)?
    } else {
        entry.display().to_string()
    };
    let footer = if let Some(footer_template) = footer_template.as_ref() {
        Some(footer_template.format(&entry.raw)?)
    } else {
        None
    };

    Ok(Preview::new(
        entry.raw.clone(),
        formatted_command.to_string(),
        &title,
        text,
        line_number,
        total_lines,
        footer,
        preview_index,
        preview_count,
    ))
}

#[allow(clippy::too_many_arguments)]
pub async fn try_preview(
    command: CommandSpec,
    cycle_index: usize,
    title_template: Option<Template>,
    footer_template: Option<Template>,
    offset_expr: Option<Template>,
    entry: Entry,
    results_handle: UnboundedSender<Preview>,
    cache: Option<Arc<Mutex<Cache>>>,
) -> Result<()> {
    try_preview_with_query(
        command,
        cycle_index,
        title_template,
        footer_template,
        offset_expr,
        entry,
        results_handle,
        cache,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn try_preview_with_query(
    command: CommandSpec,
    cycle_index: usize,
    title_template: Option<Template>,
    footer_template: Option<Template>,
    offset_expr: Option<Template>,
    entry: Entry,
    results_handle: UnboundedSender<Preview>,
    cache: Option<Arc<Mutex<Cache>>>,
    query: Option<String>,
) -> Result<()> {
    let preview_count = command.inner.len();
    let formatted_command =
        command.get_nth(cycle_index).template().format(&entry.raw)?;

    let cache_key = serde_json::to_string(&(&formatted_command, &query))?;

    // Check if the entry is already cached
    if let Some(cache) = &cache
        && let Some(text) = cache.lock().get(&cache_key)
    {
        trace!("Preview for command '{}' found in cache", formatted_command);
        let mut preview = build_preview_from_text(
            &formatted_command,
            &entry,
            text,
            title_template.as_ref(),
            footer_template.as_ref(),
            offset_expr.as_ref(),
            cycle_index,
            preview_count,
        )?;
        preview.query = query;
        results_handle.send(preview).with_context(
            || "Failed to send cached preview result to main thread.",
        )?;
        return Ok(());
    }

    debug!("Executing preview command: {}", &formatted_command);
    let shell_cmd = shell_command(
        &formatted_command,
        command.interactive,
        &command.env,
        command.shell,
    );

    let mut tokio_command = TokioCommand::from(shell_cmd);
    // Ensure the child process is killed if this task is dropped/aborted
    tokio_command.kill_on_drop(true);
    if let Some(query) = &query {
        tokio_command.env("TV_QUERY", query);
    }
    let child = tokio_command.output().await?;

    let mut text = if child.status.success() {
        child
            .stdout
            .into_text()
            .unwrap_or_else(|_| Text::from(EMPTY_STRING))
    } else {
        child
            .stderr
            .into_text()
            .unwrap_or_else(|_| Text::from(EMPTY_STRING))
    };

    sanitize_text(&mut text);

    let text = Arc::new(text);
    if let Some(cache) = &cache {
        cache.lock().insert(&cache_key, &text);
    }
    let mut preview = build_preview_from_text(
        &formatted_command,
        &entry,
        text,
        title_template.as_ref(),
        footer_template.as_ref(),
        offset_expr.as_ref(),
        cycle_index,
        preview_count,
    )?;
    preview.query = query;
    results_handle
        .send(preview)
        .with_context(|| "Failed to send preview result to main thread.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview_request(name: &str, age_ms: u64) -> Request {
        Request::Preview(Ticket {
            entry: Entry::new(name.to_string()),
            query: None,
            timestamp: Instant::now()
                .checked_sub(Duration::from_millis(age_ms))
                .unwrap(),
        })
    }

    #[test]
    fn newest_preview_request_wins() {
        let newest = [
            preview_request("old", 300),
            preview_request("new", 0),
            preview_request("mid", 100),
        ]
        .into_iter()
        .max()
        .unwrap();

        assert!(matches!(newest, Request::Preview(t) if t.entry.raw == "new"));
    }

    #[test]
    fn control_requests_outrank_previews() {
        let max = [preview_request("entry", 0), Request::Shutdown]
            .into_iter()
            .max()
            .unwrap();

        assert!(matches!(max, Request::Shutdown));
    }
}

#[cfg(all(test, unix))]
mod query_tests;
