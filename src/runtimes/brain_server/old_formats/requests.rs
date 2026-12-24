//! The other forms of a body that the old interface took. A body not in the old form is read as the message says

use super::{as_sent, replies, OldCalls, OldPayload};
use crate::runtimes::brain_server::request_agents::{
    AgentsWith, ReadAllCapabilitiesFeagiRequestMessage, RegisteredAgentsPathMatch, RegisteredAgentsRequestCategory, RegisteredAgentsRequests,
    RegisteredAgentsResponses,
};
use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiRequestPayloadDecoder;
use feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CorticalAreaIdList, CorticalAreaPathMatch, CorticalAreaRequestCategory, CorticalAreaRequests, CorticalAreaResponses,
    CreateMultiCorticalAreaPropertiesFeagiRequestMessage, DeleteMultiCorticalAreaFeagiRequestMessage,
};
use feagi_genome::genome_worker::genome_server::requests::categories::neuroplasticity::{
    EditQueueDepthFeagiRequestMessage, NeuroplasticityPathMatch, NeuroplasticityRequestCategory, NeuroplasticityRequests, NeuroplasticityResponses,
};
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::{
    EditRenameFeagiRequestMessage, MorphologyPathMatch, MorphologyRequestCategory, MorphologyRequests, MorphologyResponses,
};
use feagi_interop::transport::rest::server::server_basis::{ReadError, RestReply, SentRequest};
use serde::{Deserialize, Deserializer};

impl OldCalls for CorticalAreaRequestCategory {
    fn read(call: CorticalAreaPathMatch, sent: SentRequest<'_>) -> Result<CorticalAreaRequests, ReadError<CorticalAreaResponses>> {
        // A bare list of IDs
        match (&call, sent.body_as::<Vec<CorticalIdentifierBase64>>()) {
            (CorticalAreaPathMatch::DeleteMultiCorticalArea(_), Some(cortical_ids)) => {
                Ok(DeleteMultiCorticalAreaFeagiRequestMessage::new(cortical_ids).into())
            }
            (CorticalAreaPathMatch::CreateMultiCorticalAreaProperties(_), Some(cortical_id_list)) => {
                Ok(CreateMultiCorticalAreaPropertiesFeagiRequestMessage::new(CorticalAreaIdList { cortical_id_list }).into())
            }
            _ => as_sent::<Self>(call, sent),
        }
    }

    fn write(response: CorticalAreaResponses) -> RestReply<CorticalAreaResponses> {
        replies::cortical_area(response)
    }
}

impl OldCalls for NeuroplasticityRequestCategory {
    fn read(call: NeuroplasticityPathMatch, sent: SentRequest<'_>) -> Result<NeuroplasticityRequests, ReadError<NeuroplasticityResponses>> {
        // A bare number
        match (&call, sent.body_as::<i32>()) {
            (NeuroplasticityPathMatch::EditQueueDepth(_), Some(depth)) => Ok(EditQueueDepthFeagiRequestMessage::new(depth).into()),
            _ => as_sent::<Self>(call, sent),
        }
    }

    fn write(response: NeuroplasticityResponses) -> RestReply<NeuroplasticityResponses> {
        replies::neuroplasticity(response)
    }
}

/// The question about what agents do, in the old words
#[derive(Deserialize)]
struct OldCapabilityQuestion {
    agent_type: Option<String>,
    capability: Option<String>,
    include_device_registrations: Option<bool>,
}

impl OldCapabilityQuestion {
    fn message(self) -> ReadAllCapabilitiesFeagiRequestMessage {
        let mut words = self
            .capability
            .iter()
            .flat_map(|words| words.split(','))
            .map(str::trim)
            .filter(|word| !word.is_empty())
            .peekable();
        let mut only = words.peek().is_some().then(AgentsWith::default);
        if let Some(only) = &mut only {
            for word in words {
                only.sensors |= matches!(word, "send_sensor_data" | "sensory");
                only.motors |= matches!(word, "receive_motor_data" | "motor");
            }
        }
        // Every agent's type is unknown, so a question for another type is about none
        if self.agent_type.is_some_and(|kind| kind != "unknown") {
            only = Some(AgentsWith::default());
        }
        ReadAllCapabilitiesFeagiRequestMessage::new(only, self.include_device_registrations)
    }
}

impl OldCalls for RegisteredAgentsRequestCategory {
    fn read(call: RegisteredAgentsPathMatch, sent: SentRequest<'_>) -> Result<RegisteredAgentsRequests, ReadError<RegisteredAgentsResponses>> {
        match call {
            RegisteredAgentsPathMatch::ReadAllCapabilities(_) => OldPayload(sent)
                .decode_payload::<OldCapabilityQuestion>()
                .map(|question| question.message().into())
                .ok_or(ReadError::Unreadable),
            _ => as_sent::<Self>(call, sent),
        }
    }

    fn write(response: RegisteredAgentsResponses) -> RestReply<RegisteredAgentsResponses> {
        replies::registered_agents(response)
    }
}

/// A rename, each name under its old field or the message's, which goes first
#[derive(Deserialize)]
struct OldRename {
    #[serde(default, deserialize_with = "given")]
    old_morphology_id: Option<String>,
    #[serde(default, deserialize_with = "given")]
    old_morphology_name: Option<String>,
    #[serde(default, deserialize_with = "given")]
    new_morphology_id: Option<String>,
    #[serde(default, deserialize_with = "given")]
    new_morphology_name: Option<String>,
}

/// A name that is there has to be a text, not null
fn given<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

impl OldCalls for MorphologyRequestCategory {
    fn read(call: MorphologyPathMatch, sent: SentRequest<'_>) -> Result<MorphologyRequests, ReadError<MorphologyResponses>> {
        if matches!(call, MorphologyPathMatch::EditRename(_)) {
            if let Some(names) = sent.body_as::<OldRename>() {
                let old = names.old_morphology_id.or(names.old_morphology_name);
                let new = names.new_morphology_id.or(names.new_morphology_name);
                if let (Some(old), Some(new)) = (old, new) {
                    return Ok(EditRenameFeagiRequestMessage::new(old, new).into());
                }
            }
        }
        as_sent::<Self>(call, sent)
    }

    fn write(response: MorphologyResponses) -> RestReply<MorphologyResponses> {
        replies::morphology(response)
    }
}
