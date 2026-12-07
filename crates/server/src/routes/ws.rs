//! Forwarding a server-side stream to a websocket client.

use std::fmt::Display;

use axum::extract::ws::{Message, WebSocket};
use futures_util::{Sink, SinkExt, Stream, StreamExt};

/// Send everything `stream` produces to the client, until either side is done.
///
/// The client going away has to be noticed *while waiting on the stream*, not
/// just on the next send: most of these streams go quiet for long stretches (a
/// project nobody touches, the process list of a finished attempt, the log of
/// an execution that has stopped producing output), and a handler that only
/// finds out on its next send keeps the socket open — one file descriptor per
/// abandoned connection — until the server restarts. With the default limit of
/// 1024 descriptors, ordinary use eventually stops the server accepting
/// connections at all.
pub async fn forward_to_client<S, E>(socket: WebSocket, stream: S, label: &str)
where
    S: Stream<Item = Result<Message, E>> + Unpin,
    E: Display,
{
    let (sender, receiver) = socket.split();
    forward(sender, receiver, stream, label).await;
}

/// [`forward_to_client`], over any message sink and source, so it can be
/// tested without a real socket.
async fn forward<Tx, Rx, S, E>(mut sender: Tx, mut receiver: Rx, mut stream: S, label: &str)
where
    Tx: Sink<Message> + Unpin,
    Rx: Stream<Item = Result<Message, axum::Error>> + Unpin,
    S: Stream<Item = Result<Message, E>> + Unpin,
    E: Display,
{
    loop {
        tokio::select! {
            item = stream.next() => match item {
                Some(Ok(msg)) => {
                    if sender.send(msg).await.is_err() {
                        break; // client disconnected
                    }
                }
                Some(Err(e)) => {
                    tracing::error!("{label} stream error: {e}");
                    break;
                }
                None => break,
            },
            // Client->server messages carry nothing these endpoints use, but
            // they have to be read: that is how pings get answered and how a
            // close (or a dropped connection) is seen at all.
            incoming = receiver.next() => match incoming {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    let _ = sender.close().await;
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures_channel::mpsc;
    use futures_util::StreamExt;

    use super::*;

    type Incoming = Result<Message, axum::Error>;

    struct Harness {
        /// Messages the client would receive.
        sent: mpsc::UnboundedReceiver<Message>,
        /// What the client sends.
        client: mpsc::UnboundedSender<Incoming>,
        /// What the server-side stream produces.
        source: mpsc::UnboundedSender<Result<Message, String>>,
        task: tokio::task::JoinHandle<()>,
    }

    fn start() -> Harness {
        let (sink, sent) = mpsc::unbounded::<Message>();
        let (client, receiver) = mpsc::unbounded::<Incoming>();
        let (source, stream) = mpsc::unbounded::<Result<Message, String>>();
        let task = tokio::spawn(async move { forward(sink, receiver, stream, "test").await });
        Harness {
            sent,
            client,
            source,
            task,
        }
    }

    async fn finishes(task: tokio::task::JoinHandle<()>) -> bool {
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .is_ok()
    }

    fn text(s: &str) -> Message {
        Message::Text(s.to_string().into())
    }

    #[tokio::test]
    async fn forwards_what_the_stream_produces() {
        let mut h = start();

        h.source.unbounded_send(Ok(text("one"))).unwrap();
        h.source.unbounded_send(Ok(text("two"))).unwrap();

        assert_eq!(h.sent.next().await, Some(text("one")));
        assert_eq!(h.sent.next().await, Some(text("two")));
    }

    #[tokio::test]
    async fn stops_when_the_client_goes_away_while_the_stream_is_quiet() {
        // The leak: nothing more to send, so nothing ever tried to send, so
        // nobody noticed the client had gone.
        let h = start();

        drop(h.client);

        assert!(finishes(h.task).await);
    }

    #[tokio::test]
    async fn stops_when_the_client_closes() {
        let h = start();

        h.client.unbounded_send(Ok(Message::Close(None))).unwrap();

        assert!(finishes(h.task).await);
    }

    #[tokio::test]
    async fn stops_when_the_connection_errors() {
        let h = start();

        h.client
            .unbounded_send(Err(axum::Error::new("connection reset")))
            .unwrap();

        assert!(finishes(h.task).await);
    }

    #[tokio::test]
    async fn keeps_going_through_pings() {
        let mut h = start();

        h.client
            .unbounded_send(Ok(Message::Ping(Vec::new().into())))
            .unwrap();
        h.source.unbounded_send(Ok(text("after"))).unwrap();

        assert_eq!(h.sent.next().await, Some(text("after")));
        assert!(!h.task.is_finished());
    }

    #[tokio::test]
    async fn stops_when_the_stream_ends() {
        let h = start();

        drop(h.source);

        assert!(finishes(h.task).await);
    }

    #[tokio::test]
    async fn stops_on_a_stream_error() {
        let h = start();

        h.source.unbounded_send(Err("boom".to_string())).unwrap();

        assert!(finishes(h.task).await);
    }

    #[tokio::test]
    async fn stops_when_sending_fails() {
        let mut h = start();
        h.sent.close();

        h.source
            .unbounded_send(Ok(text("nobody listening")))
            .unwrap();

        assert!(finishes(h.task).await);
    }
}
