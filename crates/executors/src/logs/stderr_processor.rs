//! Standard stderr log processor for executors
//!
//! Uses `PlainTextLogProcessor` with a 2-second `latency_threshold` to split stderr streams into entries.
//! Each entry is normalized as `ErrorMessage` and emitted as JSON patches to the message store.
//!
//! Example:
//! ```rust,ignore
//! normalize_stderr_logs(msg_store.clone(), EntryIndexProvider::new());
//! ```
//!
use std::{sync::Arc, time::Duration};

use futures::{StreamExt, future};
use workspace_utils::{log_msg::LogMsg, msg_store::MsgStore, stream_lines::LinesStreamExt};

use super::{
    NormalizedEntry, NormalizedEntryError, NormalizedEntryType,
    plain_text_processor::PlainTextLogProcessor,
};
use crate::logs::utils::EntryIndexProvider;

/// Standard stderr log normalizer that uses PlainTextLogProcessor to stream error logs.
///
/// Splits stderr output into discrete entries based on a latency threshold (2s) to group
/// related lines into a single error entry. Each entry is normalized as an `ErrorMessage`
/// and emitted as JSON patches for downstream consumption (e.g., UI or log aggregation).
///
/// # Options
/// - `latency_threshold`: 2 seconds to separate error messages based on time gaps.
/// - `normalized_entry_producer`: maps each chunk into an `ErrorMessage` entry.
///
/// # Use case
/// Intended for executor stderr streams, grouping multi-line errors into cohesive entries
/// instead of emitting each line separately.
///
/// # Arguments
/// * `msg_store` - the message store providing a stream of stderr chunks and accepting patches.
/// * `entry_index_provider` - provider of incremental entry indices for patch ordering.
///
/// Runs as a task of its own, racing the stdout normalizer for entry indices.
/// That is fine while output trickles in live, but when a finished log is
/// replayed in one go the stderr task reaches its few chunks first and they
/// land at the top of the conversation. Normalizers that can, should feed
/// stderr through [`stderr_log_processor`] in their own loop instead.
pub fn normalize_stderr_logs(msg_store: Arc<MsgStore>, entry_index_provider: EntryIndexProvider) {
    tokio::spawn(async move {
        let mut stderr = msg_store.stderr_chunked_stream();
        let mut processor = stderr_log_processor(entry_index_provider);

        while let Some(Ok(chunk)) = stderr.next().await {
            for patch in processor.process(chunk) {
                msg_store.push_patch(patch);
            }
        }
    });
}

/// The processor [`normalize_stderr_logs`] uses: stderr chunks become
/// `ErrorMessage` entries, split where output pauses for 2 seconds.
pub fn stderr_log_processor(entry_index_provider: EntryIndexProvider) -> PlainTextLogProcessor {
    PlainTextLogProcessor::builder()
        .normalized_entry_producer(Box::new(|content: String| NormalizedEntry {
            timestamp: None,
            entry_type: NormalizedEntryType::ErrorMessage {
                error_type: NormalizedEntryError::Other,
            },
            content: strip_ansi_escapes::strip_str(&content),
            metadata: None,
        }))
        .time_gap(Duration::from_secs(2)) // Break messages if they are 2 seconds apart
        .index_provider(entry_index_provider)
        .build()
}

/// The agent's stdout as lines, for an executor's normalizer loop, with stderr
/// normalized inline — at the point it appears in the log — by `stderr`.
///
/// Use this instead of [`MsgStore::stdout_lines_stream`] plus
/// [`normalize_stderr_logs`]: a separate stderr task takes entry indices in a
/// race with the stdout loop, and when a finished log is replayed all at once
/// it wins, putting stderr at the top of the conversation. Here a stderr chunk
/// is only reached once the lines before it have been handed to the loop (the
/// line splitter pulls the next chunk only when it has no complete line left),
/// so entries keep the order they were produced in.
pub fn stdout_lines_with_inline_stderr(
    msg_store: Arc<MsgStore>,
    mut stderr: PlainTextLogProcessor,
) -> futures::stream::BoxStream<'static, std::io::Result<String>> {
    let store = msg_store.clone();
    msg_store
        .history_plus_stream()
        .take_while(|res| future::ready(!matches!(res, Ok(LogMsg::Finished))))
        .filter_map(move |res| {
            let out = match res {
                Ok(LogMsg::Stdout(s)) => Some(Ok(s)),
                Ok(LogMsg::Stderr(s)) => {
                    for patch in stderr.process(s) {
                        store.push_patch(patch);
                    }
                    None
                }
                _ => None,
            };
            future::ready(out)
        })
        .lines()
}

#[cfg(test)]
mod tests {
    use workspace_utils::log_msg::LogMsg;

    use super::*;

    /// A finished log replayed in one go, the way a conversation is rebuilt
    /// once its run is over: stderr written after the agent's output must be
    /// numbered after it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn inline_stderr_keeps_its_place_in_a_replayed_log() {
        let store = Arc::new(MsgStore::new());
        for i in 0..2000 {
            store.push_stdout(format!("line {i}\n"));
        }
        store.push_stderr("Stopped: the agent produced no output.");
        store.push_finished();

        let index = EntryIndexProvider::start_from(&store);
        let mut lines =
            stdout_lines_with_inline_stderr(store.clone(), stderr_log_processor(index.clone()));
        // Stand-in for an executor's loop: one entry per stdout line.
        let mut last_stdout_index = 0;
        while let Some(Ok(_line)) = lines.next().await {
            last_stdout_index = index.next();
            tokio::task::yield_now().await;
        }

        let stderr_index = store
            .get_history()
            .iter()
            .find_map(|msg| match msg {
                LogMsg::JsonPatch(patch) => patch.iter().find_map(|op| match op {
                    json_patch::PatchOperation::Add(add) => add
                        .path
                        .as_str()
                        .strip_prefix("/entries/")
                        .and_then(|n| n.parse::<usize>().ok()),
                    _ => None,
                }),
                _ => None,
            })
            .expect("stderr was normalized");
        assert_eq!(last_stdout_index, 1999);
        assert!(
            stderr_index > last_stdout_index,
            "stderr entry {stderr_index} placed before the last stdout entry {last_stdout_index}"
        );
    }

    #[tokio::test]
    async fn yields_every_stdout_line_in_order() {
        let store = Arc::new(MsgStore::new());
        store.push_stdout("a\nb");
        store.push_stderr("oops\n");
        store.push_stdout("c\n");
        store.push_finished();

        let index = EntryIndexProvider::test_new();
        let lines: Vec<String> =
            stdout_lines_with_inline_stderr(store, stderr_log_processor(index))
                .filter_map(|l| future::ready(l.ok()))
                .collect()
                .await;
        assert_eq!(lines, vec!["a", "bc"]);
    }
}
