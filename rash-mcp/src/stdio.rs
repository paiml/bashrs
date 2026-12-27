//! The stdio transport of the server: one JSON-RPC message per line.
//!
//! `pmcp::StdioTransport` ends the server at the first line that it cannot read, such as a request
//! with a method that it does not know, and at the end of its input it drops the answers that are
//! not yet written. This one answers such a line with the JSON-RPC error for it and goes on, and at
//! the end of its input it first gives the answers that it owes.

use std::collections::HashSet;
use std::time::Duration;

use pmcp::error::TransportError;
use pmcp::shared::{parse_request, StdioTransport, Transport, TransportMessage};
use pmcp::types::{ClientNotification, JSONRPCRequest, Notification, RequestId};
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// How long the server works on what it owes after its input has ended.
const LAST_ANSWERS: Duration = Duration::from_secs(30);

/// JSON-RPC messages as lines, from `reader` and to a task that writes them.
#[derive(Debug)]
pub struct Lines<R> {
    reader: R,
    /// The start of a line. `receive` can be dropped while it waits for the rest.
    partial: Vec<u8>,
    /// `None` when nothing more is to be written.
    outgoing: Option<UnboundedSender<Vec<u8>>>,
    writer: JoinHandle<()>,
    /// The requests that have no answer yet.
    owed: HashSet<RequestId>,
    /// When to stop waiting for them. Set when the input has ended.
    until: Option<Instant>,
}

/// The transport over stdin and stdout.
#[must_use]
pub fn stdio() -> Lines<BufReader<tokio::io::Stdin>> {
    Lines::new(BufReader::new(tokio::io::stdin()), tokio::io::stdout())
}

impl<R: AsyncBufRead + Unpin> Lines<R> {
    /// Must be called inside a tokio runtime, which runs the task that writes.
    pub fn new(reader: R, writer: impl AsyncWrite + Unpin + Send + 'static) -> Self {
        let (outgoing, lines) = unbounded_channel();
        Self {
            reader,
            partial: Vec::new(),
            outgoing: Some(outgoing),
            writer: tokio::spawn(write_all(lines, writer)),
            owed: HashSet::new(),
            until: None,
        }
    }

    /// The next line without its end, or `None` at the end of the input.
    async fn line(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        self.reader.read_until(b'\n', &mut self.partial).await?;
        let line = std::mem::take(&mut self.partial);
        Ok((!line.is_empty()).then_some(line))
    }

    fn write(&self, message: Vec<u8>) -> pmcp::Result<()> {
        let sent = self.outgoing.as_ref().map(|lines| lines.send(message));
        match sent {
            Some(Ok(())) => Ok(()),
            _ => Err(TransportError::ConnectionClosed.into()),
        }
    }

    /// Write what is still to be written.
    async fn finish(&mut self) {
        self.outgoing = None;
        if !self.writer.is_finished() {
            // An error here is a panic of the writer. Nothing is left to write to.
            let _ = (&mut self.writer).await;
        }
    }

    /// Wait until every request has its answer. `send` runs when this is dropped.
    async fn settle(&mut self) {
        let until = *self
            .until
            .get_or_insert_with(|| Instant::now() + LAST_ANSWERS);
        if !self.owed.is_empty() {
            tokio::time::sleep_until(until).await;
        }
        self.finish().await;
    }

    fn note(&mut self, message: &TransportMessage) {
        match message {
            TransportMessage::Request { id, .. } => {
                self.owed.insert(id.clone());
            }
            // The client does not wait for it any more.
            TransportMessage::Notification(
                Notification::Cancelled(cancelled)
                | Notification::Client(ClientNotification::Cancelled(cancelled)),
            ) => {
                self.owed.remove(&cancelled.request_id);
            }
            _ => {}
        }
    }
}

async fn write_all(mut lines: UnboundedReceiver<Vec<u8>>, mut writer: impl AsyncWrite + Unpin) {
    while let Some(mut line) = lines.recv().await {
        line.push(b'\n');
        // Nobody reads any more. The channel closes, and `send` fails.
        if writer.write_all(&line).await.is_err() || writer.flush().await.is_err() {
            return;
        }
    }
}

/// The answer to a line that is not a message for pmcp. `None` for a notification, which never
/// gets one.
fn refusal(line: &[u8]) -> Option<Value> {
    let Ok(message) = serde_json::from_slice::<Value>(line) else {
        return Some(error(&Value::Null, -32700, "Parse error: not JSON"));
    };
    if message.get("method").is_some() && message.get("id").is_none() {
        return None;
    }
    let id = message.get("id").cloned().unwrap_or_default();
    let request = serde_json::from_value::<JSONRPCRequest<Value>>(message);
    // pmcp says "method not found" of a method that it knows, too.
    if request
        .as_ref()
        .is_ok_and(|request| needs_params(&request.method))
    {
        return Some(error(&id, -32602, "Invalid params"));
    }
    let problem = request.map(|request| parse_request(request).err());
    Some(match problem {
        Ok(Some(pmcp::Error::Protocol { code, message, .. })) => error(&id, code.0, &message),
        _ => error(&Value::Null, -32600, "Invalid request"),
    })
}

/// The requests of an MCP client that are not complete without parameters.
fn needs_params(method: &str) -> bool {
    matches!(
        method,
        "initialize"
            | "tools/call"
            | "resources/read"
            | "resources/subscribe"
            | "resources/unsubscribe"
            | "prompts/get"
            | "completion/complete"
            | "logging/setLevel"
    )
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

#[pmcp::async_trait]
impl<R: AsyncBufRead + Unpin + Send + Sync + std::fmt::Debug> Transport for Lines<R> {
    async fn send(&mut self, message: TransportMessage) -> pmcp::Result<()> {
        if let TransportMessage::Response(response) = &message {
            if !self.owed.remove(&response.id) {
                // The client has cancelled the request.
                return Ok(());
            }
        }
        self.write(StdioTransport::serialize_message(&message)?)
    }

    async fn receive(&mut self) -> pmcp::Result<TransportMessage> {
        while self.until.is_none() {
            let Some(line) = self.line().await.map_err(TransportError::from)? else {
                break;
            };
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match StdioTransport::parse_message(&line) {
                Ok(message) => {
                    self.note(&message);
                    return Ok(message);
                }
                Err(_) => {
                    if let Some(answer) = refusal(&line) {
                        self.write(answer.to_string().into_bytes())?;
                    }
                }
            }
        }
        self.settle().await;
        Err(TransportError::ConnectionClosed.into())
    }

    async fn close(&mut self) -> pmcp::Result<()> {
        self.finish().await;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.outgoing.is_some()
    }

    fn transport_type(&self) -> &'static str {
        "stdio"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncReadExt, DuplexStream};

    type Pipe = Lines<BufReader<DuplexStream>>;

    /// A transport, the end that a client writes to and the end that it reads from.
    fn pipe() -> (Pipe, DuplexStream, DuplexStream) {
        let (to_server, input) = duplex(4096);
        let (output, from_server) = duplex(4096);
        (
            Lines::new(BufReader::new(input), output),
            to_server,
            from_server,
        )
    }

    fn ping(id: i64) -> String {
        format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\"}}\n")
    }

    fn pong(id: i64) -> TransportMessage {
        let text = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{}}}}");
        StdioTransport::parse_message(text.as_bytes()).expect("a response")
    }

    async fn is_ping(lines: &mut Pipe, expected: i64) -> bool {
        let received = lines.receive().await.expect("a message");
        matches!(received, TransportMessage::Request { id, .. } if id == RequestId::from(expected))
    }

    async fn all_of(mut from_server: DuplexStream) -> String {
        let mut text = String::new();
        let read = from_server.read_to_string(&mut text).await;
        read.expect("UTF-8");
        text
    }

    #[tokio::test]
    async fn test_1418_a_dropped_receive_loses_nothing() {
        let (mut lines, mut client, _output) = pipe();
        let (start, rest) = (&ping(1)[..20], &ping(1)[20..]);
        client.write_all(start.as_bytes()).await.expect("written");
        let short = Duration::from_millis(20);
        let waited = tokio::time::timeout(short, lines.receive()).await;
        assert!(waited.is_err(), "half a line is no message");
        client.write_all(rest.as_bytes()).await.expect("written");
        assert!(is_ping(&mut lines, 1).await);
    }

    #[tokio::test(start_paused = true)]
    async fn test_1418_the_end_waits_for_the_answers_that_are_owed() {
        let (mut lines, mut client, output) = pipe();
        client.write_all(ping(1).as_bytes()).await.expect("written");
        drop(client);
        assert!(is_ping(&mut lines, 1).await);
        let start = Instant::now();
        let short = Duration::from_secs(20);
        assert!(tokio::time::timeout(short, lines.receive()).await.is_err());
        lines.send(pong(1)).await.expect("sent");
        assert!(lines.is_connected());
        assert!(lines.receive().await.is_err());
        assert_eq!(start.elapsed(), short, "nothing is owed any more");
        assert!(!lines.is_connected());
        assert!(
            lines.send(pong(1)).await.is_ok(),
            "an answer nobody waits for"
        );
        assert!(all_of(output).await.contains("\"id\":1"));
    }

    #[tokio::test(start_paused = true)]
    async fn test_1418_the_end_does_not_wait_for_ever() {
        let (mut lines, mut client, _output) = pipe();
        client.write_all(ping(1).as_bytes()).await.expect("written");
        drop(client);
        assert!(is_ping(&mut lines, 1).await);
        let start = Instant::now();
        // The time counts from the end of the input, however often `receive` is dropped.
        let short = Duration::from_secs(20);
        assert!(tokio::time::timeout(short, lines.receive()).await.is_err());
        assert!(lines.receive().await.is_err());
        assert_eq!(start.elapsed(), LAST_ANSWERS);
    }

    #[tokio::test(start_paused = true)]
    async fn test_1418_a_cancelled_request_gets_no_answer() {
        let (mut lines, mut client, output) = pipe();
        let cancel = "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\
                      \"params\":{\"requestId\":1}}\n";
        let input = ping(1) + &ping(2) + cancel;
        client.write_all(input.as_bytes()).await.expect("written");
        drop(client);
        assert!(is_ping(&mut lines, 1).await && is_ping(&mut lines, 2).await);
        let cancelled = lines.receive().await.expect("a message");
        assert!(matches!(cancelled, TransportMessage::Notification(_)));
        lines.send(pong(1)).await.expect("not sent, and no error");
        lines.send(pong(2)).await.expect("sent");
        let start = Instant::now();
        assert!(lines.receive().await.is_err());
        assert_eq!(start.elapsed(), Duration::ZERO);
        let text = all_of(output).await;
        assert_eq!(text, "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}\n");
    }

    #[tokio::test]
    async fn test_1418_a_client_that_is_gone_ends_the_session() {
        let (mut lines, mut client, output) = pipe();
        drop(output);
        let input: String = (1..=3).map(ping).collect();
        client.write_all(input.as_bytes()).await.expect("written");
        for id in 1..=3 {
            assert!(is_ping(&mut lines, id).await);
        }
        lines.send(pong(1)).await.expect("in the queue");
        (&mut lines.writer).await.expect("the writer has ended");
        assert!(lines.send(pong(2)).await.is_err());
        lines.close().await.expect("closed");
        assert!(!lines.is_connected());
        assert_eq!(lines.transport_type(), "stdio");
    }

    #[test]
    fn test_1418_each_method_that_needs_parameters_says_so() {
        let methods = "initialize tools/call resources/read resources/subscribe \
                       resources/unsubscribe prompts/get completion/complete logging/setLevel";
        for method in methods.split_whitespace() {
            let line = json!({"jsonrpc": "2.0", "id": 1, "method": method}).to_string();
            assert!(StdioTransport::parse_message(line.as_bytes()).is_err());
            let answer = refusal(line.as_bytes()).expect("an answer");
            assert_eq!(answer["error"]["code"], -32602, "{method}");
        }
    }
}
