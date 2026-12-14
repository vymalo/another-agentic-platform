//! What the activator adds to an answer of a released service (`docs/extensions/release-channels-v1.md`): the **echo** of
//! rule 3 in the metadata of the task, and the **params** of the card. Both are pure functions over bytes; the router decides
//! when to call them.

use std::pin::Pin;

use aap_ports::{RELEASE_CHANNELS_URI, ReleaseMap};
use axum::body::Bytes;
use futures::{Stream, StreamExt};
use serde_json::{Map, Value, json};

use crate::StreamEnded;

/// The description a card gives the extension when the agent did not declare it itself.
const DESCRIPTION: &str = "Select a release channel or an exact revision of this agent.";

/// What a request that was routed to a revision says back: what the caller asked for and the revision that served it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Echo {
    /// `None` when the caller named no release and got the default channel: the key is then left out.
    pub requested: Option<String>,
    pub revision: String,
}

impl Echo {
    fn value(&self) -> Value {
        let mut m = Map::new();
        if let Some(r) = &self.requested {
            m.insert("requested".to_owned(), json!(r));
        }
        m.insert("revision".to_owned(), json!(self.revision));
        Value::Object(m)
    }
}

/// Whether a request starts a task, so that its answer is the one to echo into: `message:send` and `message:stream` of the HTTP
/// binding, and `message/send`, `message/stream`, `SendMessage` and `SendStreamingMessage` of JSON-RPC. The answer of a
/// `GetTask` is not the answer of a request that picked a revision, so it carries no echo.
pub(crate) fn starts_task(path: &str, body: &[u8]) -> bool {
    let path = path.split('?').next().unwrap_or(path);
    if path.ends_with("/message:send") || path.ends_with("/message:stream") {
        return true;
    }
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|d| d.get("method").and_then(Value::as_str).map(str::to_owned))
        .is_some_and(|m| {
            matches!(
                m.as_str(),
                "message/send" | "message/stream" | "SendMessage" | "SendStreamingMessage"
            )
        })
}

/// Whether the answer is one document of JSON, or a stream of server-sent events, or neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Json,
    Events,
    Other,
}

pub(crate) fn kind_of(content_type: Option<&str>) -> Kind {
    let essence = content_type
        .and_then(|c| c.split(';').next())
        .map(|c| c.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if essence == "text/event-stream" {
        Kind::Events
    } else if essence == "application/json" || essence.ends_with("+json") {
        Kind::Json
    } else {
        Kind::Other
    }
}

/// Put the echo in the metadata of the task (or message, or status or artifact update) that `doc` carries, under the extension's
/// URI. An answer that is an error is left alone, and so is a `metadata` that is not an object (the agent's, not ours to
/// replace). Returns whether the echo went in.
fn put(doc: &mut Value, echo: &Echo) -> bool {
    if doc.get("error").is_some() {
        return false;
    }
    // JSON-RPC wraps the answer in `result`; the HTTP binding of 1.0 wraps it in one of these members.
    let root = if doc.get("result").is_some_and(Value::is_object) {
        &mut doc["result"]
    } else {
        doc
    };
    let key = ["task", "message", "statusUpdate", "artifactUpdate"]
        .into_iter()
        .find(|k| root.get(k).is_some_and(Value::is_object));
    let target = match key {
        Some(k) => &mut root[k],
        None => root,
    };
    let Some(object) = target.as_object_mut() else {
        return false;
    };
    let metadata = object.entry("metadata").or_insert(Value::Null);
    if metadata.is_null() {
        *metadata = Value::Object(Map::new());
    }
    let Some(metadata) = metadata.as_object_mut() else {
        return false;
    };
    metadata.insert(RELEASE_CHANNELS_URI.to_owned(), echo.value());
    true
}

/// The echo in one JSON answer. A body that is not JSON is the agent's own and is returned as it came.
pub(crate) fn echo_json(body: &[u8], echo: &Echo) -> Vec<u8> {
    let Ok(mut doc) = serde_json::from_slice::<Value>(body) else {
        return body.to_vec();
    };
    if put(&mut doc, echo) {
        serde_json::to_vec(&doc).unwrap_or_else(|_| body.to_vec())
    } else {
        body.to_vec()
    }
}

/// One server-sent event with the echo in its JSON `data`. An event with no `data`, or whose data is not JSON, is unchanged:
/// the comments, `id:` and `event:` lines stay as they were, and several `data:` lines become one.
fn echo_event(event: &[u8], echo: &Echo) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(event) else {
        return event.to_vec();
    };
    let crlf = text.contains("\r\n");
    let eol = if crlf { "\r\n" } else { "\n" };
    let body = text.trim_end_matches(['\r', '\n']);
    let lines: Vec<&str> = body.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let data: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.strip_prefix("data:"))
        .map(|d| d.strip_prefix(' ').unwrap_or(d))
        .collect();
    if data.is_empty() {
        return event.to_vec();
    }
    let Ok(mut doc) = serde_json::from_str::<Value>(&data.join("\n")) else {
        return event.to_vec();
    };
    if !put(&mut doc, echo) {
        return event.to_vec();
    }
    let Ok(json) = serde_json::to_string(&doc) else {
        return event.to_vec();
    };
    let mut out = String::new();
    let mut wrote = false;
    for line in lines {
        if line.starts_with("data:") {
            if !wrote {
                out.push_str("data: ");
                out.push_str(&json);
                out.push_str(eol);
                wrote = true;
            }
        } else {
            out.push_str(line);
            out.push_str(eol);
        }
    }
    // The blank line that ends the event.
    out.push_str(eol);
    out.into_bytes()
}

/// Where the first event ends in `buf`: the index just after the blank line, whichever line ending it used.
fn event_end(buf: &[u8]) -> Option<usize> {
    let lf = buf.windows(2).position(|w| w == b"\n\n").map(|i| i + 2);
    let crlf = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

type Chunks = Pin<Box<dyn Stream<Item = Result<Bytes, StreamEnded>> + Send>>;

/// The echo in every event of a server-sent stream. An event is held until it is whole (so the echo can go into its JSON); one
/// longer than `cap` ends the stream, as an agent that fails would. Events pass in order and none is dropped, and what is left
/// of an event that never ended is passed on as it came.
pub(crate) fn echo_events(
    inner: impl Stream<Item = Result<Bytes, StreamEnded>> + Send + 'static,
    echo: Echo,
    cap: usize,
) -> impl Stream<Item = Result<Bytes, StreamEnded>> + Send + 'static {
    let inner: Chunks = Box::pin(inner);
    futures::stream::unfold(Some((inner, Vec::<u8>::new())), move |state| {
        let echo = echo.clone();
        async move {
            let (mut inner, mut buf) = state?;
            loop {
                // Every whole event first.
                let mut out: Vec<u8> = Vec::new();
                while let Some(end) = event_end(&buf) {
                    let event: Vec<u8> = buf.drain(..end).collect();
                    out.extend_from_slice(&echo_event(&event, &echo));
                }
                if !out.is_empty() {
                    return Some((Ok(Bytes::from(out)), Some((inner, buf))));
                }
                if buf.len() > cap {
                    return Some((Err(StreamEnded("event too large")), None));
                }
                match inner.next().await {
                    Some(Ok(chunk)) => buf.extend_from_slice(&chunk),
                    Some(Err(e)) => return Some((Err(e), None)),
                    None => {
                        return (!buf.is_empty()).then(|| (Ok(Bytes::from(buf)), None));
                    }
                }
            }
        }
    })
}

/// The card with the extension's params: `service`, `defaultChannel`, `channels` and `revisions` (newest first, each `{name}`).
/// The entry the agent declared keeps its `description` and `required`; its `params` are replaced, because the channels are
/// the control plane's to say. A card that is not a JSON object is the agent's own and is returned as it came. `createdAt` of a
/// revision is not given: the control plane does not record it (see the extension page).
pub(crate) fn card_with_params(card: &[u8], service: &str, map: &ReleaseMap) -> Vec<u8> {
    let Ok(mut doc) = serde_json::from_slice::<Value>(card) else {
        return card.to_vec();
    };
    let Some(root) = doc.as_object_mut() else {
        return card.to_vec();
    };
    let params = json!({
        "service": service,
        "defaultChannel": map.default_channel(),
        "channels": map.channels(),
        "revisions": map.revisions().iter().map(|r| json!({ "name": r })).collect::<Vec<_>>(),
    });
    let capabilities = root
        .entry("capabilities")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(capabilities) = capabilities.as_object_mut() else {
        return card.to_vec();
    };
    let extensions = capabilities
        .entry("extensions")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(extensions) = extensions.as_array_mut() else {
        return card.to_vec();
    };
    let declared = extensions.iter_mut().find(|e| {
        e.get("uri")
            .and_then(Value::as_str)
            .is_some_and(|u| u == RELEASE_CHANNELS_URI)
    });
    match declared.and_then(Value::as_object_mut) {
        Some(entry) => {
            entry.insert("params".to_owned(), params);
        }
        None => extensions.push(json!({
            "uri": RELEASE_CHANNELS_URI,
            "description": DESCRIPTION,
            "required": false,
            "params": params,
        })),
    }
    serde_json::to_vec(&doc).unwrap_or_else(|_| card.to_vec())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn echo() -> Echo {
        Echo {
            requested: Some("staging".to_owned()),
            revision: "coder-r2".to_owned(),
        }
    }

    fn at(doc: &Value) -> &Value {
        &doc["metadata"][RELEASE_CHANNELS_URI]
    }

    #[test]
    fn the_echo_goes_in_the_task_of_each_shape() {
        for (doc, path) in [
            (json!({"id": "t"}), ""),
            (json!({"result": {"id": "t"}}), "/result"),
            (json!({"task": {"id": "t"}}), "/task"),
            (json!({"message": {"role": "agent"}}), "/message"),
            (
                json!({"result": {"statusUpdate": {"x": 1}}}),
                "/result/statusUpdate",
            ),
        ] {
            let out: Value =
                serde_json::from_slice(&echo_json(doc.to_string().as_bytes(), &echo())).unwrap();
            assert_eq!(
                out.pointer(path).map(at),
                Some(&json!({"requested": "staging", "revision": "coder-r2"})),
                "{doc}"
            );
        }
    }

    #[test]
    fn no_requested_key_when_nothing_was_asked() {
        let e = Echo {
            requested: None,
            revision: "coder-r1".to_owned(),
        };
        let out: Value = serde_json::from_slice(&echo_json(b"{\"id\":\"t\"}", &e)).unwrap();
        assert_eq!(at(&out), &json!({"revision": "coder-r1"}));
    }

    #[test]
    fn an_error_a_foreign_metadata_and_a_non_json_body_are_left_alone() {
        for body in [
            &br#"{"error":{"code":-1}}"#[..],
            br#"{"id":"t","metadata":"x"}"#,
            b"not json",
        ] {
            assert_eq!(echo_json(body, &echo()), body);
        }
    }

    #[test]
    fn an_existing_metadata_keeps_its_other_keys() {
        let out: Value = serde_json::from_slice(&echo_json(
            br#"{"id":"t","metadata":{"keep":1,"https://agents.vymalo.com/a2a/extensions/release-channels/v1":{"revision":"liar"}}}"#,
            &echo(),
        ))
        .unwrap();
        assert_eq!(out["metadata"]["keep"], 1);
        assert_eq!(
            at(&out),
            &json!({"requested": "staging", "revision": "coder-r2"})
        );
    }

    #[test]
    fn an_event_keeps_its_other_lines_and_its_line_ending() {
        let out = echo_event(
            b"id: 7\r\nevent: x\r\ndata: {\"result\":{\"id\":\"t\"}}\r\n\r\n",
            &echo(),
        );
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("id: 7\r\nevent: x\r\ndata: "), "{text}");
        assert!(text.ends_with("\r\n\r\n"));
        let data = text.lines().find_map(|l| l.strip_prefix("data: ")).unwrap();
        let doc: Value = serde_json::from_str(data).unwrap();
        assert_eq!(
            doc["result"]["metadata"][RELEASE_CHANNELS_URI]["revision"],
            "coder-r2"
        );
    }

    #[test]
    fn an_event_with_no_json_is_unchanged() {
        for e in [
            &b": keep-alive\n\n"[..],
            b"data: hello\n\n",
            b"event: end\n\n",
        ] {
            assert_eq!(echo_event(e, &echo()), e);
        }
    }

    #[test]
    fn multi_line_data_becomes_one_line() {
        let out = echo_event(b"data: {\"id\":\ndata: \"t\"}\n\n", &echo());
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.matches("data:").count(), 1, "{text}");
    }

    #[tokio::test]
    async fn an_event_split_across_chunks_is_echoed_whole_and_in_order() {
        let chunks: Vec<Result<Bytes, StreamEnded>> = [
            "data: {\"id\":",
            "\"a\"}\n\ndata: {\"id\":\"b\"}\n",
            "\ndata: tail",
        ]
        .into_iter()
        .map(|c| Ok(Bytes::from(c)))
        .collect();
        let out: Vec<u8> = echo_events(futures::stream::iter(chunks), echo(), 1024)
            .map(|c| c.unwrap().to_vec())
            .collect::<Vec<_>>()
            .await
            .concat();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.matches("coder-r2").count(), 2, "{text}");
        assert!(text.find("\"a\"").unwrap() < text.find("\"b\"").unwrap());
        assert!(text.ends_with("data: tail"), "{text}");
    }

    #[tokio::test]
    async fn an_event_over_the_cap_ends_the_stream() {
        let chunks: Vec<Result<Bytes, StreamEnded>> = vec![Ok(Bytes::from(vec![b'a'; 64]))];
        let items: Vec<_> = echo_events(futures::stream::iter(chunks), echo(), 16)
            .collect()
            .await;
        assert_eq!(items.len(), 1);
        assert!(items[0].is_err());
    }

    #[test]
    fn the_card_gets_the_params_and_keeps_the_agents_description() {
        let map = ReleaseMap::new(
            "production",
            std::collections::BTreeMap::from([("production".to_owned(), "coder-r1".to_owned())]),
            vec!["coder-r2".to_owned(), "coder-r1".to_owned()],
        )
        .unwrap();
        let plain = card_with_params(br#"{"name":"coder"}"#, "coder", &map);
        let plain: Value = serde_json::from_slice(&plain).unwrap();
        let ext = &plain["capabilities"]["extensions"][0];
        assert_eq!(ext["uri"], RELEASE_CHANNELS_URI);
        assert_eq!(ext["required"], false);
        assert_eq!(ext["params"]["service"], "coder");
        assert_eq!(ext["params"]["defaultChannel"], "production");
        assert_eq!(ext["params"]["channels"], json!({"production": "coder-r1"}));
        assert_eq!(
            ext["params"]["revisions"],
            json!([{"name": "coder-r2"}, {"name": "coder-r1"}])
        );

        let own = format!(
            r#"{{"capabilities":{{"extensions":[{{"uri":"other"}},{{"uri":"{RELEASE_CHANNELS_URI}","description":"mine","params":{{"stale":1}}}}]}}}}"#
        );
        let own: Value =
            serde_json::from_slice(&card_with_params(own.as_bytes(), "coder", &map)).unwrap();
        let exts = own["capabilities"]["extensions"].as_array().unwrap();
        assert_eq!(exts.len(), 2);
        assert_eq!(exts[1]["description"], "mine");
        assert!(exts[1]["params"].get("stale").is_none());
        assert_eq!(card_with_params(b"not json", "coder", &map), b"not json");
    }
}
