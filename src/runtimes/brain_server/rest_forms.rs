//! How the brain server reads and writes REST without the old interface: every call as its message says, except that the
//! body of an upload is the file itself

use core::convert::Infallible;
use core::future::pending;
use crate::runtimes::brain_server::request_agents::{AgentInputRequestCategory, AgentRegistrationRequestCategory, RegisteredAgentsRequestCategory};
use crate::runtimes::brain_server::request_network::NetworkRequestCategory;
use crate::runtimes::brain_server::request_system::SystemRequestCategory;
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiRequestCategory};
use crate::basis::feagi_message::request::feagi_request_message_grouping::NNull;
use crate::basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;
use crate::feagi_genome::genome_worker::genome_load::MAX_GENOME_FILE_BYTES;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome::FeagiGenomeRequestCategory;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::GenomeFileRequestCategory;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_upload::{
    CreateAmalgamationByPayloadFeagiRequestMessage, CreateAmalgamationByUploadFeagiRequestMessage, CreateUploadFeagiRequestMessage,
    CreateUploadFileFeagiRequestMessage, GenomeUploadPathMatch, GenomeUploadRequestCategory, GenomeUploadRequests, GenomeUploadResponses,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::neuroplasticity::NeuroplasticityRequestCategory;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::requests::category_structs::GenomeManagerRequesters;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_interop::transport::rest::server::server_basis::{ReadError, Refusal, RestForm, RestReply, SentRequest, WriteRefusal};

const TOO_LARGE: &str = r#"{"error":"FileTooLarge","message":"The file is larger than the limit of 64 MB. The brain is unchanged"}"#;

/// There are no calls that only the old interface had
pub(crate) type OldCallRequesters = NNull;

pub(crate) struct OldCallsWork;

pub(crate) fn create_old_calls(_genome: &GenomeManagerRequesters<FeagiRequestResponseChannelsAllocBackend>) -> (OldCallRequesters, OldCallsWork) {
    (NNull, OldCallsWork)
}

pub(crate) fn old_call_configurables() {}

impl OldCallsWork {
    pub(crate) async fn answer(self) -> Infallible {
        pending().await
    }
}

/// The current forms of the brain server
pub struct CurrentForms;

impl CurrentForms {
    /// As the old forms are made. Nothing is left out of a current call, so FEAGI is not asked for anything
    pub fn new(_agents: FeagiCategoryRequester<RegisteredAgentsRequestCategory, FeagiRequestResponseChannelsAllocBackend>) -> Self {
        Self
    }
}

/// How the calls of a category are read
pub trait CurrentCalls: FeagiRequestCategory {
    fn read(call: Self::PathMatch, sent: SentRequest<'_>) -> Result<Self::RequestEnum, ReadError<Self::ResponseEnum>> {
        Self::decode_request(call, sent).ok_or(ReadError::Unreadable)
    }

    fn body_limit(_call: &Self::PathMatch) -> Option<(usize, &'static str)> {
        None
    }
}

impl<Category: CurrentCalls> RestForm<Category> for CurrentForms {
    async fn read(&self, call: Category::PathMatch, sent: SentRequest<'_>) -> Result<Category::RequestEnum, ReadError<Category::ResponseEnum>> {
        <Category as CurrentCalls>::read(call, sent)
    }

    fn write(response: Category::ResponseEnum) -> RestReply<Category::ResponseEnum> {
        RestReply::AsMessage(response)
    }

    fn body_limit(call: &Category::PathMatch) -> Option<(usize, &'static str)> {
        <Category as CurrentCalls>::body_limit(call)
    }
}

impl<Error: FeagiMessageError> WriteRefusal<Error> for CurrentForms {
    fn write(_error: &Error) -> Refusal {
        Refusal::AsMessage { status: 400 }
    }
}

/// What the query of an upload may name
#[derive(Default, serde::Deserialize)]
struct UploadQuery {
    file_name: Option<String>,
    scope: Option<String>,
}

impl CurrentCalls for GenomeUploadRequestCategory {
    fn read(call: GenomeUploadPathMatch, sent: SentRequest<'_>) -> Result<GenomeUploadRequests, ReadError<GenomeUploadResponses>> {
        let file = || sent.body.unwrap_or_default().to_vec();
        let query = || sent.query_as::<UploadQuery>().unwrap_or_default();
        Ok(match call {
            GenomeUploadPathMatch::CreateAmalgamationByPayload(_) => CreateAmalgamationByPayloadFeagiRequestMessage::new(file()).into(),
            GenomeUploadPathMatch::CreateAmalgamationByUpload(_) => CreateAmalgamationByUploadFeagiRequestMessage::new(file()).into(),
            call @ GenomeUploadPathMatch::CreateAmalgamationByFilename(_) => {
                return Self::decode_request(call, sent).ok_or(ReadError::Unreadable)
            }
            GenomeUploadPathMatch::CreateUpload(_) => {
                let UploadQuery { file_name, scope } = query();
                CreateUploadFeagiRequestMessage::new(file(), file_name, scope).into()
            }
            GenomeUploadPathMatch::CreateUploadFile(_) => {
                let UploadQuery { file_name, scope } = query();
                CreateUploadFileFeagiRequestMessage::new(file(), file_name, scope).into()
            }
        })
    }

    fn body_limit(call: &GenomeUploadPathMatch) -> Option<(usize, &'static str)> {
        match call {
            GenomeUploadPathMatch::CreateAmalgamationByFilename(_) => None,
            _ => Some((MAX_GENOME_FILE_BYTES, TOO_LARGE)),
        }
    }
}
impl CurrentCalls for AgentRequestCategory {}
impl CurrentCalls for AgentInputRequestCategory {}
impl CurrentCalls for AgentRegistrationRequestCategory {}
impl CurrentCalls for NetworkRequestCategory {}
impl CurrentCalls for FeagiGenomeRequestCategory {}
impl CurrentCalls for BurstEngineRequestCategory {}
impl CurrentCalls for ConnectomeRequestCategory {}
impl CurrentCalls for CorticalMappingRequestCategory {}
impl CurrentCalls for GenomeRequestCategory {}
impl CurrentCalls for ModulatorRequestCategory {}
impl CurrentCalls for RegionRequestCategory {}
impl CurrentCalls for SystemRequestCategory {}
impl CurrentCalls for RegisteredAgentsRequestCategory {}
impl CurrentCalls for GenomeFileRequestCategory {}
impl CurrentCalls for CorticalAreaRequestCategory {}
impl CurrentCalls for NeuroplasticityRequestCategory {}
impl CurrentCalls for MorphologyRequestCategory {}
