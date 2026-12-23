//! What the brain server reads and writes as the old interface did, so that its programs go on working. Nothing else
//! depends on it: the REST server reads and answers as the messages say if it is not given [`OldFormats`]

mod authors;
mod body_and_query;
mod refusals;
mod replies;
mod requests;

use feagi_basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiRequestCategory, FeagiRequestPayloadDecoder};
use feagi_genome::genome_worker::genome_server::requests::change_author::ChangeAuthorId;
use feagi_interop::transport::rest::server::server_basis::{ReadError, RestForm, RestReply, SentRequest};
use serde::de::DeserializeOwned;

/// The old forms of the REST server
pub struct OldFormats;

/// How the old interface read and wrote the calls of a category. As it is, a category takes requests in the old
/// way, and writes replies as its messages say
pub trait OldCalls: FeagiRequestCategory {
    fn read(call: Self::PathMatch, sent: SentRequest<'_>) -> Result<Self::RequestEnum, ReadError<Self::ResponseEnum>> {
        as_sent::<Self>(call, sent)
    }

    fn write(response: Self::ResponseEnum) -> RestReply<Self::ResponseEnum> {
        RestReply::AsMessage(response)
    }

    /// Says who asks, in the calls that change the genome
    fn set_author(_request: &mut Self::RequestEnum, _author: Option<ChangeAuthorId>) {}
}

impl<Category: OldCalls> RestForm<Category> for OldFormats {
    fn read(call: Category::PathMatch, sent: SentRequest<'_>) -> Result<Category::RequestEnum, ReadError<Category::ResponseEnum>> {
        // One that can't be an ID is refused, whatever the call
        let author = match sent.agent_id.map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => Some(ChangeAuthorId::new(id).ok_or(ReadError::Unreadable)?),
            None => None,
        };
        let mut request = <Category as OldCalls>::read(call, sent)?;
        Category::set_author(&mut request, author);
        Ok(request)
    }

    fn write(response: Category::ResponseEnum) -> RestReply<Category::ResponseEnum> {
        <Category as OldCalls>::write(response)
    }
}

/// The request of a call whose body has the fields of its message
fn as_sent<Category: FeagiRequestCategory>(
    call: Category::PathMatch,
    sent: SentRequest<'_>,
) -> Result<Category::RequestEnum, ReadError<Category::ResponseEnum>> {
    Category::decode_request(call, OldPayload(sent)).ok_or(ReadError::Unreadable)
}

/// Where the old interface took a payload from
struct OldPayload<'a>(SentRequest<'a>);

impl FeagiRequestPayloadDecoder for OldPayload<'_> {
    fn decode_payload<Payload: DeserializeOwned>(self) -> Option<Payload> {
        let sent = self.0;
        match sent.body {
            // Its DELETE calls name their fields in the query
            None if matches!(sent.method, FeagiMessageEnum::Read | FeagiMessageEnum::Delete) => sent.query_as().or_else(SentRequest::nothing),
            None => SentRequest::nothing(),
            // A call without a payload takes any body, as the old interface never looked at it. A query adds to the
            // fields of a body: its modulator calls name the modulator there
            Some(body) => SentRequest::nothing().or_else(|| {
                if sent.query.0.is_empty() {
                    sent.body_as()
                } else {
                    body_and_query::decode(body, sent.query)
                }
            }),
        }
    }
}
