use super::*;
use crate::utils::shell::Shell;
use tokio::sync::mpsc::unbounded_channel;

#[tokio::test]
async fn query_preview_cache_and_environment_are_query_specific() {
    let dir = tempfile::tempdir().unwrap();
    let count = dir.path().join("count");
    let mut command = CommandSpec::from(
        Template::parse(
            "printf x >> \"$COUNT_FILE\"; printf '%s' \"$TV_QUERY\"",
        )
        .unwrap(),
    );
    command.shell = Some(Shell::Bash);
    command
        .env
        .insert("COUNT_FILE".into(), count.to_str().unwrap().into());
    command.env.insert("TV_QUERY".into(), "overridden".into());
    let cache = Arc::new(Mutex::new(Cache::default()));
    let (tx, mut rx) = unbounded_channel();
    let hostile = "'\" $(exit 7) `exit 9` ; \\ $HOME\nλ";
    for query in ["alpha", "beta", "alpha", "", hostile] {
        try_preview_with_query(
            command.clone(),
            0,
            None,
            None,
            None,
            Entry::new("same-entry".into()),
            tx.clone(),
            Some(cache.clone()),
            Some(query.into()),
        )
        .await
        .unwrap();
        let result = rx.recv().await.unwrap();
        assert_eq!(result.query.as_deref(), Some(query));
        assert_eq!(result.content.to_string(), query);
        assert_eq!(result.entry_raw, "same-entry");
    }
    assert_eq!(std::fs::read_to_string(count).unwrap(), "xxxx");
}

#[test]
fn identical_content_advances_query_identity_and_render_context() {
    let mut state = state::PreviewState::default();
    for query in ["alpha", "beta"] {
        let preview = Preview {
            query: Some(query.into()),
            ..Preview::default()
        };
        state.update(preview, 0);
        assert_eq!(state.preview.query.as_deref(), Some(query));
        assert_eq!(
            state.for_render_context(10).preview.query.as_deref(),
            Some(query)
        );
    }
}
