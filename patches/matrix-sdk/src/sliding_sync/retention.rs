//! Caelum patch: asks for message retention (MSC1763) by both of its names.
//!
//! Synapse knows the state event as `m.room.retention` only. A
//! `StateEventType` reads that name, but always writes
//! `org.matrix.msc1763.retention`, so the server would not find it.

use bytes::BufMut;
use http::HeaderValue;
use ruma::{
    api::{
        Metadata, OutgoingBody, OutgoingRequest, client::sync::sync_events::msc4186,
        error::IntoHttpError, path_builder::PathBuilder,
    },
    exports::http,
};

/// How a request has it among the state it requires. No room ID or other
/// text in it can look like this, as the quotes would be escaped.
const ASKED: &str = r#"["org.matrix.msc1763.retention",""]"#;
const ASKED_BY_BOTH: &str = r#"["org.matrix.msc1763.retention",""],["m.room.retention",""]"#;

/// A sync request that asks for both names wherever it asks for one.
#[derive(Clone, Debug)]
pub(super) struct Request(pub(super) msc4186::Request);

impl Metadata for Request {
    const METHOD: http::Method = msc4186::Request::METHOD;
    const RATE_LIMITED: bool = msc4186::Request::RATE_LIMITED;
    type Authentication = <msc4186::Request as Metadata>::Authentication;
    type PathBuilder = <msc4186::Request as Metadata>::PathBuilder;
    const PATH_BUILDER: Self::PathBuilder = msc4186::Request::PATH_BUILDER;
}

impl OutgoingRequest for Request {
    type Body = Body<<msc4186::Request as OutgoingRequest>::Body>;
    type EndpointError = <msc4186::Request as OutgoingRequest>::EndpointError;
    type IncomingResponse = <msc4186::Request as OutgoingRequest>::IncomingResponse;

    fn try_into_http_request_inner(
        self,
        base_url: &str,
        path_builder_input: <Self::PathBuilder as PathBuilder>::Input<'_>,
    ) -> Result<http::Request<Self::Body>, IntoHttpError> {
        Ok(self.0.try_into_http_request_inner(base_url, path_builder_input)?.map(Body))
    }
}

pub(super) struct Body<B>(B);

impl<B: OutgoingBody> OutgoingBody for Body<B> {
    type Error = B::Error;

    fn content_type(&self) -> Option<HeaderValue> {
        self.0.content_type()
    }

    fn try_into_buf<T: Default + BufMut + AsRef<[u8]>>(self) -> Result<T, Self::Error> {
        let json = self.0.try_into_buf::<Vec<u8>>()?;
        let mut buf = T::default();
        match std::str::from_utf8(&json) {
            Ok(json) => buf.put_slice(json.replace(ASKED, ASKED_BY_BOTH).as_bytes()),
            Err(_) => buf.put_slice(&json),
        }
        Ok(buf)
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use ruma::{api::SupportedVersions, assign, events::StateEventType, owned_room_id};

    use super::*;

    #[test]
    fn test_retention_is_asked_for_by_both_names() {
        let mut request = msc4186::Request::new();
        request.room_subscriptions.insert(
            owned_room_id!("!a:example.org"),
            assign!(msc4186::request::RoomSubscription::default(), {
                required_state: vec![
                    (StateEventType::RoomRetention, String::new()),
                    (StateEventType::RoomName, String::new()),
                ],
            }),
        );
        let versions = SupportedVersions::from_parts(&["v1.11".to_owned()], &Default::default());
        let request = Request(request)
            .try_into_http_request_inner("https://example.org", Cow::Owned(versions))
            .unwrap();
        let body: Vec<u8> = request.into_body().try_into_buf().unwrap_or_default();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body["room_subscriptions"]["!a:example.org"]["required_state"],
            serde_json::json!([
                ["org.matrix.msc1763.retention", ""],
                ["m.room.retention", ""],
                ["m.room.name", ""],
            ])
        );
    }
}
