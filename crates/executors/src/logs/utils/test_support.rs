//! Test helpers for log normalizers: feed a finished raw agent log through a
//! normalizer and read back the conversation it built.
//!
//! Normalizers spawn their own task and return immediately. Rather than
//! sleeping and hoping that task is done, [`run_normalizer`] waits until the
//! task has dropped its handles on the `MsgStore`, which happens exactly when
//! it reaches the end of the (finished) log.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use serde_json::Value;
use workspace_utils::{log_msg::LogMsg, msg_store::MsgStore};

use crate::logs::NormalizedEntry;

/// What a normalizer produced for one raw log.
pub struct NormalizedRun {
    pub store: Arc<MsgStore>,
    /// Every version each entry index went through (add, then each replace),
    /// in order. Removed entries keep their history here.
    pub versions: BTreeMap<usize, Vec<NormalizedEntry>>,
    /// Final state of the conversation, in index order (removed entries gone).
    pub entries: Vec<NormalizedEntry>,
    /// Session ids pushed to the store, in order.
    pub session_ids: Vec<String>,
}

impl NormalizedRun {
    /// Final entries whose serialized `entry_type.type` equals `kind`
    /// (e.g. `"assistant_message"`, `"tool_use"`).
    pub fn of_type(&self, kind: &str) -> Vec<&NormalizedEntry> {
        self.entries
            .iter()
            .filter(|e| entry_kind(e) == kind)
            .collect()
    }
}

/// The serialized tag of an entry's type, e.g. `"tool_use"`.
pub fn entry_kind(entry: &NormalizedEntry) -> String {
    serde_json::to_value(&entry.entry_type)
        .ok()
        .and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
}

/// Push `lines` as stdout (one line each), finish the log, run `normalize`
/// on it and wait for it to finish.
pub async fn run_normalizer<S, F>(lines: &[S], normalize: F) -> NormalizedRun
where
    S: AsRef<str>,
    F: FnOnce(Arc<MsgStore>),
{
    let store = Arc::new(MsgStore::new());
    for line in lines {
        store.push_stdout(format!("{}\n", line.as_ref()));
    }
    store.push_finished();
    run_normalizer_on(store, normalize).await
}

/// Run `normalize` on an already-populated (and finished) `store` and wait
/// for it to finish.
pub async fn run_normalizer_on<F>(store: Arc<MsgStore>, normalize: F) -> NormalizedRun
where
    F: FnOnce(Arc<MsgStore>),
{
    normalize(store.clone());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while Arc::strong_count(&store) > 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "normalizer did not finish within 10s"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    collect(store)
}

fn collect(store: Arc<MsgStore>) -> NormalizedRun {
    let mut versions: BTreeMap<usize, Vec<NormalizedEntry>> = BTreeMap::new();
    let mut current: BTreeMap<usize, NormalizedEntry> = BTreeMap::new();
    let mut session_ids = Vec::new();

    for msg in store.get_history() {
        match msg {
            LogMsg::SessionId(id) => session_ids.push(id),
            LogMsg::JsonPatch(patch) => {
                let ops = serde_json::to_value(&patch).expect("patch serializes");
                for op in ops.as_array().into_iter().flatten() {
                    let Some(index) = op
                        .get("path")
                        .and_then(Value::as_str)
                        .and_then(|p| p.strip_prefix("/entries/"))
                        .and_then(|n| n.parse::<usize>().ok())
                    else {
                        continue;
                    };
                    match op.get("op").and_then(Value::as_str) {
                        Some("remove") => {
                            current.remove(&index);
                        }
                        Some("add") | Some("replace") => {
                            let value = op.get("value").cloned().unwrap_or_default();
                            if value.get("type").and_then(Value::as_str) != Some("NORMALIZED_ENTRY")
                            {
                                continue;
                            }
                            let entry: NormalizedEntry =
                                serde_json::from_value(value["content"].clone())
                                    .expect("normalized entry deserializes");
                            versions.entry(index).or_default().push(entry.clone());
                            current.insert(index, entry);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    NormalizedRun {
        store,
        versions,
        entries: current.into_values().collect(),
        session_ids,
    }
}
