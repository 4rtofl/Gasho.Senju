// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! Reading what the Gasho server sends. The protocol's types drop a message with a field they do not know
//! (`deny_unknown_fields`); gasho-senju does nothing such a message says, but answers a command it could not read, by
//! the `requestId` it finds in the raw JSON, so that the session is not left waiting.
use gasho_protocol::HubToSenju;

#[derive(Debug, PartialEq)]
pub enum Incoming {
    Message(HubToSenju),
    /// A command that did not read: answered with `refused.kind: "unsupported"`.
    Unreadable {
        request_id: String,
        why: String,
    },
    /// An update that did not read: answered with `ok: false`.
    UnreadableUpdate {
        request_id: String,
        why: String,
    },
    /// An ask for the log that did not read: answered with `reason: "unsupported"`, or dropped when it cannot be
    /// answered. Apart from [`Incoming::Dropped`], as it is not to be told in the log.
    UnreadableLogGet {
        request_id: Option<String>,
    },
    /// Anything else that did not read: dropped.
    Dropped(String),
}

pub fn read(text: &str) -> Incoming {
    let why = match serde_json::from_str::<HubToSenju>(text) {
        Ok(m) => return Incoming::Message(m),
        Err(e) => e.to_string(),
    };
    let Ok(raw) = serde_json::from_str::<serde_json::Value>(text) else {
        return Incoming::Dropped(format!("not JSON: {why}"));
    };
    match (
        raw.get("type").and_then(|t| t.as_str()),
        raw.get("requestId").and_then(|r| r.as_str()),
    ) {
        (Some("screen.request"), Some(id)) if !id.is_empty() => Incoming::Unreadable {
            request_id: id.to_string(),
            why,
        },
        (Some("update"), Some(id)) if !id.is_empty() => Incoming::UnreadableUpdate {
            request_id: id.to_string(),
            why,
        },
        (Some("log.get"), id) => Incoming::UnreadableLogGet {
            request_id: id.filter(|id| !id.is_empty()).map(str::to_string),
        },
        (t, _) => Incoming::Dropped(format!("{}: {why}", t.unwrap_or("a message without a type"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gasho_protocol::ScreenCommand;

    #[test]
    fn a_command_reads() {
        let m = read(
            r#"{"type":"screen.request","requestId":"r1","session":{"machine":"m","sessionId":"s"},
                "command":{"type":"click","x":1,"y":2}}"#,
        );
        let Incoming::Message(HubToSenju::ScreenRequest {
            request_id, command, ..
        }) = m
        else {
            panic!("read as {m:?}")
        };
        assert_eq!(request_id, "r1");
        assert!(matches!(command, ScreenCommand::Click { .. }));
    }

    #[test]
    fn a_command_with_a_field_not_known_is_answered_by_its_request_id() {
        let m = read(
            r#"{"type":"screen.request","requestId":"r2","session":{"machine":"m","sessionId":"s"},
                "command":{"type":"click","x":1,"y":2,"pressure":0.5}}"#,
        );
        let Incoming::Unreadable { request_id, why } = m else {
            panic!("read as {m:?}")
        };
        assert_eq!(request_id, "r2");
        assert!(why.contains("pressure"), "{why}");
        // A field not known on the request itself, too.
        assert!(matches!(
            read(
                r#"{"type":"screen.request","requestId":"r3","session":{"machine":"m","sessionId":"s"},"command":{"type":"screenshot"},"deadline":1}"#
            ),
            Incoming::Unreadable { .. }
        ));
    }

    #[test]
    fn an_update_reads_and_one_with_a_field_not_known_is_answered_by_its_request_id() {
        assert_eq!(
            read(r#"{"type":"update","requestId":"u1","version":"1.2.3"}"#),
            Incoming::Message(HubToSenju::Update {
                request_id: "u1".into(),
                version: "1.2.3".into()
            })
        );
        // The Gasho server gives no URL: an update with one is not done.
        let m = read(r#"{"type":"update","requestId":"u2","version":"1.2.3","url":"http://elsewhere/"}"#);
        let Incoming::UnreadableUpdate { request_id, why } = m else {
            panic!("read as {m:?}")
        };
        assert_eq!(request_id, "u2");
        assert!(why.contains("url"), "{why}");
    }

    #[test]
    fn an_ask_for_the_log_with_a_field_not_known_is_answered_by_its_request_id() {
        assert!(matches!(
            read(r#"{"type":"log.get","requestId":"l1","limit":10}"#),
            Incoming::Message(HubToSenju::LogGet { .. })
        ));
        assert_eq!(
            read(r#"{"type":"log.get","requestId":"l2","limit":10,"path":"/etc/passwd"}"#),
            Incoming::UnreadableLogGet {
                request_id: Some("l2".into())
            }
        );
    }

    /// Not [`Incoming::Dropped`], which is told in the log: whoever reads the log would fill it.
    #[test]
    fn an_ask_for_the_log_that_cannot_be_answered_is_known_as_one() {
        for m in [
            r#"{"type":"log.get","limit":10}"#,
            r#"{"type":"log.get","requestId":7,"limit":10}"#,
            r#"{"type":"log.get","requestId":"","path":"/etc/passwd"}"#,
        ] {
            assert_eq!(read(m), Incoming::UnreadableLogGet { request_id: None }, "{m}");
        }
    }

    #[test]
    fn a_type_not_known_reads_as_unrecognized_and_anything_else_is_dropped() {
        assert_eq!(
            read(r#"{"type":"something.new"}"#),
            Incoming::Message(HubToSenju::Unrecognized)
        );
        // A message without fields of its own says nothing more with others: it reads as it is.
        assert_eq!(
            read(r#"{"type":"something.new","x":1}"#),
            Incoming::Message(HubToSenju::Unrecognized)
        );
        assert_eq!(
            read(r#"{"type":"welcome","extra":1}"#),
            Incoming::Message(HubToSenju::Welcome)
        );
        assert!(matches!(read("{oops"), Incoming::Dropped(_)));
        assert!(matches!(
            read(r#"{"type":"screen.request","command":{}}"#),
            Incoming::Dropped(_)
        ));
    }
}
