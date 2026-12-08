use super::*;
use crate::{
    cli::{ChannelCli, GlobalCli, PostProcessedCli},
    config::Config,
    frecency::Frecency,
};

fn television(
    preview: &str,
    query: bool,
) -> (Television, UnboundedReceiver<Action>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let prototype =
        ChannelPrototype::new("query-test", "printf 'alpha-beta\\n'");
    let cli = PostProcessedCli {
        channel: ChannelCli {
            preview_command: Some(Template::parse(preview).unwrap()),
            preview_query: query,
            cache_preview: Some(true),
            ..Default::default()
        },
        global: GlobalCli {
            no_remote: true,
            ..Default::default()
        },
    };
    let (tx, rx) = unbounded_channel();
    let tv = Television::new(
        tx,
        ConfigLayers::new(Config::default(), prototype, cli),
        Cable::from_prototypes(vec![]),
        Arc::new(Frecency::new(100, dir.path())),
    );
    (tv, rx, dir)
}

async fn wait_preview(tv: &mut Television, entry: &Entry, query: &str) {
    tokio::time::timeout(Duration::from_secs(7), async {
        loop {
            tv.update_preview_state(&Some(entry.clone())).unwrap();
            if tv.preview_state.preview.query.as_deref() == Some(query) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn query_preview_refreshes_same_entry_clears_and_rejects_stale_results()
{
    let (mut tv, _rx, _dir) =
        television("printf 'query:%s' \"$TV_QUERY\"", true);
    let entry = Entry::new("alpha-beta".into());
    for query in ["alpha", "beta", "alpha", ""] {
        tv.set_pattern(query);
        wait_preview(&mut tv, &entry, query).await;
        assert_eq!(
            tv.preview_state.preview.content.to_string(),
            format!("query:{query}")
        );
    }
    tv.set_pattern("beta");
    let (_, receiver) = tv.preview_handles.as_mut().unwrap();
    // Replace the worker channel to deterministically deliver a late result.
    let (tx, rx) = unbounded_channel();
    *receiver = rx;
    tx.send(Preview {
        entry_raw: entry.raw.clone(),
        query: Some("alpha".into()),
        content: Arc::new(ratatui::text::Text::from("STALE")),
        ..Preview::default()
    })
    .unwrap();
    tv.update_preview_state(&Some(entry)).unwrap();
    assert_ne!(tv.preview_state.preview.content.to_string(), "STALE");
}

#[tokio::test]
async fn query_preview_retries_expired_request_and_resets_dwell_at_no_entry() {
    let (mut tv, _rx, _dir) = television("printf fixed", true);
    let entry = Entry::new("alpha-beta".into());
    tv.set_pattern("beta");
    // Model a request discarded by the serial worker as too old.
    tv.query_preview_request = Some((
        entry.raw.clone(),
        "beta".into(),
        std::time::Instant::now()
            .checked_sub(Duration::from_secs(5))
            .unwrap(),
    ));
    wait_preview(&mut tv, &entry, "beta").await;
    assert_eq!(tv.preview_state.preview.content.to_string(), "fixed");
    tv.update_preview_state(&None).unwrap();
    assert!(tv.query_preview_observed.is_none());
    tv.update_preview_state(&Some(entry)).unwrap();
    assert!(tv.query_preview_request.is_none());
}

#[tokio::test]
async fn default_preview_does_not_refresh_on_query_change() {
    let (mut tv, _rx, _dir) = television("printf fixed", false);
    let entry = Entry::new("alpha-beta".into());
    tokio::time::timeout(Duration::from_secs(5), async {
        while tv.preview_state.preview.entry_raw.is_empty() {
            tv.update_preview_state(&Some(entry.clone())).unwrap();
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let content = tv.preview_state.preview.content.clone();
    tv.set_pattern("beta");
    tv.update_preview_state(&Some(entry)).unwrap();
    assert_eq!(tv.preview_state.preview.query, None);
    assert!(Arc::ptr_eq(&content, &tv.preview_state.preview.content));
}

#[tokio::test]
async fn channel_options_and_cli_overrides_are_independent() {
    let prototype: ChannelPrototype = toml::from_str(
        r#"
[metadata]
name = "query-test"
[source]
command = "true"
query = true
[preview]
command = "true"
query = false
"#,
    )
    .unwrap();
    let cli = PostProcessedCli {
        channel: ChannelCli {
            preview_query: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let config = ConfigLayers::new(Config::default(), prototype, cli).merge();
    assert!(config.channel_source_query);
    assert!(config.channel_preview_query);
    assert!(!config.no_sort);
    assert!(config.channel_frecency);
}

#[tokio::test]
async fn query_preview_cycle_rejects_previous_command_result() {
    let (mut tv, _rx, _dir) = television("printf first", true);
    let entry = Entry::new("alpha-beta".into());
    tv.set_pattern("alpha");
    wait_preview(&mut tv, &entry, "alpha").await;
    // Isolate application-side cycle validation from worker scheduling.
    tv.query_preview_index = 1;
    let (_, receiver) = tv.preview_handles.as_mut().unwrap();
    let (tx, rx) = unbounded_channel();
    *receiver = rx;
    tx.send(Preview {
        entry_raw: entry.raw.clone(),
        query: Some("alpha".into()),
        preview_index: 0,
        content: Arc::new(ratatui::text::Text::from("STALE")),
        ..Preview::default()
    })
    .unwrap();
    tv.update_preview_state(&Some(entry)).unwrap();
    assert_ne!(tv.preview_state.preview.content.to_string(), "STALE");
}
