//! What the brain server reads and writes as the old interface did, so that its programs go on working: how the REST server reads and
//! answers, as [`OldFormats`] says, the two old edit calls of cortical areas, which the brain server worker turns into the genome's
//! edit, and the old names of connectivity rules, which it turns into the current ones, also in a change that is to be repeated. Nothing
//! else depends on it

mod agent_plates;
mod area_edits;
mod area_words;
mod body_and_query;
mod changes;
mod connection_info;
mod form;
mod genome_file;
mod genome_upload;
mod old_genomes;
mod in_properties;
mod old_leak;
mod old_rule_names;
mod own_calls;
mod refusals;
pub mod registration;
mod repeated_changes;
mod replies;
mod requests;

pub use agent_plates::AgentPlateRequestCategory;
#[cfg(test)]
pub(crate) use agent_plates::{EditIoPlateScopeFeagiRequestMessageError, EditIoPlatesMoveFeagiRequestMessageError, UnlockPlateError};
pub use area_edits::OldAreaEditRequestCategory;
pub(crate) use own_calls::{create_old_calls, old_call_configurables, OldCallRequesters, OldCallsWork};
#[cfg(test)]
pub(crate) use own_calls::create_old_calls_to;
#[cfg(test)]
pub use area_edits::{EditCorticalAreaFeagiRequestMessage as OldAreaEditMessage, OldAreaEditRequests, OldAreaEditResponses};

use super::request_agents::RegisteredAgentsRequestCategory;
use crate::basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiRequestCategory, FeagiRequestPayloadDecoder};
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_interop::transport::rest::server::server_basis::{ReadError, RestForm, RestReply, SentRequest};
use serde::de::DeserializeOwned;

/// The old forms of the REST server
pub struct OldFormats {
    /// Asked for what an old call leaves out
    agents: FeagiCategoryRequester<RegisteredAgentsRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
}

impl OldFormats {
    pub fn new(agents: FeagiCategoryRequester<RegisteredAgentsRequestCategory, FeagiRequestResponseChannelsAllocBackend>) -> Self {
        Self { agents }
    }
}

pub(crate) use genome_upload::OldUploads;

/// How the old interface read and wrote the calls of a category. As it is, a category takes requests in the old
/// way, and writes replies as its messages say
pub trait OldCalls: FeagiRequestCategory {
    fn read(call: Self::PathMatch, sent: SentRequest<'_>) -> Result<Self::RequestEnum, ReadError<Self::ResponseEnum>> {
        as_sent::<Self>(call, sent)
    }

    /// `read`, for a category that has to ask FEAGI for what its old calls leave out
    async fn read_asking(
        _forms: &OldFormats,
        call: Self::PathMatch,
        sent: SentRequest<'_>,
    ) -> Result<Self::RequestEnum, ReadError<Self::ResponseEnum>> {
        Self::read(call, sent)
    }

    fn write(response: Self::ResponseEnum) -> RestReply<Self::ResponseEnum> {
        RestReply::AsMessage(response)
    }

    fn body_limit(_call: &Self::PathMatch) -> Option<(usize, &'static str)> {
        None
    }
}

impl<Category: OldCalls> RestForm<Category> for OldFormats {
    async fn read(&self, call: Category::PathMatch, sent: SentRequest<'_>) -> Result<Category::RequestEnum, ReadError<Category::ResponseEnum>> {
        <Category as OldCalls>::read_asking(self, call, sent).await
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
