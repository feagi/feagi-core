//! The other forms of a body that the old interface took. A body not in the old form is read as the message says

use super::{as_sent, replies, OldCalls, OldFormats, OldPayload};
use crate::runtimes::brain_server::request_agents::{
    AgentsWith, ReadAllCapabilitiesFeagiRequestMessage, RegisteredAgentsPathMatch, RegisteredAgentsRequestCategory, RegisteredAgentsRequests,
    ReadDeviceRegistrationsFeagiRequestMessage, RegisteredAgentsResponses,
};
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiRequestPayloadDecoder;
use crate::basis::feagi_warn;
use crate::basis::observability::component;
use crate::runtimes::brain_server::agent_unit::AgentUnit;
use super::registration::{LegacyImport, LegacyLeftOut, LegacyRegistration};
use crate::runtimes::brain_server::request_agents::{
    AgentRegistrationPathMatch, AgentRegistrationRequestCategory, AgentRegistrationRequests, AgentRegistrationResponses,
    CreateDeviceRegistrationsFeagiRequestMessage, CreateRegisterFeagiRequestMessage, RegisterAgentError,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::AgentRequestCategory;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CorticalAreaIdList, CorticalAreaPathMatch, CorticalAreaRequestCategory, CorticalAreaRequests, CorticalAreaResponses,
    CreateMultiCorticalAreaPropertiesFeagiRequestMessage, DeleteMultiCorticalAreaFeagiRequestMessage,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::neuroplasticity::{
    EditQueueDepthFeagiRequestMessage, NeuroplasticityPathMatch, NeuroplasticityRequestCategory, NeuroplasticityRequests, NeuroplasticityResponses,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::{
    EditRenameFeagiRequestMessage, MorphologyPathMatch, MorphologyRequestCategory, MorphologyRequests, MorphologyResponses,
};
use crate::feagi_interop::transport::rest::server::server_basis::{ReadError, RestReply, SentRequest};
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

/// A registration as the old interface took it, on the two paths that had one
#[derive(Deserialize)]
struct OldRegister {
    agent_id: String,
    capabilities: OldCapabilities,
}

#[derive(Deserialize)]
struct OldCapabilities {
    device_registrations: Option<LegacyRegistration>,
    motor: Option<OldRate>,
}

#[derive(Deserialize)]
struct OldRate {
    rate_hz: Option<f32>,
}

#[derive(Deserialize)]
struct OldImport {
    device_registrations: LegacyRegistration,
}

/// What is read of an old registration, or why not all of it can be taken
fn import_of(agent_id: &str, registration: &LegacyRegistration) -> Result<LegacyImport, RegisterAgentError> {
    let import = registration.units();
    if let Some(refused) = import.refused.first() {
        let (key, reason) = (&refused.key, &refused.reason);
        return Err(RegisterAgentError::Refused(format!("{key}: {reason}")));
    }
    for LegacyLeftOut { key, group, channel, fault } in &import.left_out {
        match channel {
            Some(channel) => feagi_warn!(component::GENOME, "Agent {agent_id:?} registers without a part of {key} {group}, channel {channel} (counted from 0): {fault}"),
            None => feagi_warn!(component::GENOME, "Agent {agent_id:?} registers without a part of {key} {group}: {fault}"),
        }
    }
    Ok(import)
}

fn units_of(import: LegacyImport) -> Vec<AgentUnit> {
    import.units.into_iter().map(|read| read.unit).collect()
}

impl OldCalls for AgentRequestCategory {}

impl OldCalls for AgentRegistrationRequestCategory {
    fn write(response: AgentRegistrationResponses) -> RestReply<AgentRegistrationResponses> {
        replies::agent_registration(response)
    }

    async fn read_asking(
        forms: &OldFormats,
        call: AgentRegistrationPathMatch,
        sent: SentRequest<'_>,
    ) -> Result<AgentRegistrationRequests, ReadError<AgentRegistrationResponses>> {
        match &call {
            AgentRegistrationPathMatch::CreateRegister(_) => {
                if let Some(old) = sent.body_as::<OldRegister>() {
                    let units = old.capabilities.device_registrations.as_ref().map_or_else(|| Ok(LegacyImport::default()), |registration| import_of(&old.agent_id, registration));
                    let units = units.map(units_of).map_err(|error| ReadError::Refused(AgentRegistrationResponses::CreateRegister(Err(error))))?;
                    let rate = old.capabilities.motor.and_then(|motor| motor.rate_hz);
                    return Ok(CreateRegisterFeagiRequestMessage::new(old.agent_id, units, rate).into());
                }
            }
            AgentRegistrationPathMatch::CreateDeviceRegistrations(path) => {
                if let Some(old) = sent.body_as::<OldImport>() {
                    let mut import = import_of(&path.agent_id, &old.device_registrations)
                        .map_err(|error| ReadError::Refused(AgentRegistrationResponses::CreateDeviceRegistrations(Err(error))))?;
                    let question = ReadDeviceRegistrationsFeagiRequestMessage::new(path.agent_id.clone());
                    if let Ok(Ok(kept)) = forms.agents.clone().request(question).await {
                        import.take_known_sizes(&kept.units.unwrap_or_default());
                    }
                    return Ok(CreateDeviceRegistrationsFeagiRequestMessage::new(path.agent_id.clone(), units_of(import)).into());
                }
            }
        }
        as_sent::<Self>(call, sent)
    }
}
