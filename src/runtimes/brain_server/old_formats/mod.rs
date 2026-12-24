//! What the brain server reads and writes as the old interface did, so that its programs go on working: how the REST server reads and
//! answers, as [`OldFormats`] says, and the two old edit calls of cortical areas, which the brain server worker turns into the genome's
//! edit. Nothing else depends on it

mod area_edits;
mod area_words;
mod body_and_query;
mod changes;
mod circuit_size;
mod connection_info;
mod form;
mod genome_file;
mod genome_upload;
mod old_genomes;
mod refusals;
pub mod registration;
mod replies;
mod requests;

pub use area_edits::{answer as answer_old_area_edit, CorticalAreas, OldAreaEditRequestCategory};
#[cfg(test)]
pub use area_edits::{EditCorticalAreaFeagiRequestMessage as OldAreaEditMessage, OldAreaEditRequests, OldAreaEditResponses};

use feagi_basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiRequestCategory, FeagiRequestPayloadDecoder};
use feagi_interop::transport::rest::server::server_basis::{ReadError, RestForm, RestReply, SentRequest};
use serde::de::DeserializeOwned;

/// The old forms of the REST server
pub struct OldFormats;

pub(crate) use circuit_size::circuit_size;
pub(crate) use genome_upload::{GenomeUploadRequestCategory, GenomeUploadRequests, OldUploads};
#[cfg(test)]
pub(crate) use genome_upload::CreateUploadFeagiRequestMessage;

/// How the old interface read and wrote the calls of a category. As it is, a category takes requests in the old
/// way, and writes replies as its messages say
pub trait OldCalls: FeagiRequestCategory {
    fn read(call: Self::PathMatch, sent: SentRequest<'_>) -> Result<Self::RequestEnum, ReadError<Self::ResponseEnum>> {
        as_sent::<Self>(call, sent)
    }

    fn write(response: Self::ResponseEnum) -> RestReply<Self::ResponseEnum> {
        RestReply::AsMessage(response)
    }

    fn body_limit(_call: &Self::PathMatch) -> Option<(usize, &'static str)> {
        None
    }
}

impl<Category: OldCalls> RestForm<Category> for OldFormats {
    fn read(call: Category::PathMatch, sent: SentRequest<'_>) -> Result<Category::RequestEnum, ReadError<Category::ResponseEnum>> {
        <Category as OldCalls>::read(call, sent)
    }

    fn write(response: Category::ResponseEnum) -> RestReply<Category::ResponseEnum> {
        <Category as OldCalls>::write(response)
    }

    fn body_limit(call: &Category::PathMatch) -> Option<(usize, &'static str)> {
        <Category as OldCalls>::body_limit(call)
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
