//! Registering over REST: makes the areas the units lack and has the registration kept. No agent is
//! connected by this. The brain server worker answers these calls, one at a time, beside its other work

use super::peripheral_worker::refusal_of;
use super::agent_store::{AgentKey, StoredAgent};
use super::agent_unit::{description_of, AgentUnit};
use super::peripheral_worker::{new_session, Changed, KeptRegistration, RegistrationKeeper};
use super::request_agents::{
    AgentRegistrationRequestCategory, AgentRegistrationRequests, AgentRegistrationResponses, CreateDeviceRegistrationsFeagiRequestMessageResponse,
    CreateRegisterFeagiRequestMessageResponse, CreatedArea, RegisterAgentError, RegistrationSizeConflict,
};
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiCategoryResponder, FeagiRequestCategory};
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CorticalAreaRequestCategory, ReadCorticalIdNameMappingFeagiRequestMessage,
};
use crate::feagi_genome::genome_worker::genome_server::unit_areas::{
    is_above_burst_rate, AskingAgent, Changes, UnitAreasAnswer, UnitAreasAsker, UnitAreasError, UnitAreasQuestion, UnitAreasQuestionKind,
};
use crate::feagi_agent_loop::description::WriteDescriptionError;
use crate::feagi_agent_loop::registration::{
    check_units, is_motor_rate, RegistrationRefusal, AskedUnit, UnitsError, MAX_AREAS_OF_AGENT, MAX_VOXELS_OF_AGENT,
};
use crate::feagi_io_units::GivenName;
use crate::feagi_interop::node::agent_uuid::AgentUuidBytes;

pub(super) struct RestRegistration<FIQ: FeagiIndexQuantization> {
    pub(super) calls: FeagiCategoryResponder<AgentRegistrationRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    pub(super) unit_areas: UnitAreasAsker<FIQ>,
    /// Only for the names of the areas that were made
    pub(super) cortical_areas: FeagiCategoryRequester<CorticalAreaRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    pub(super) keeper: RegistrationKeeper,
    /// Whether areas the genome doesn't have are made
    pub(super) creates_missing_areas: bool,
}

impl<FIQ: FeagiIndexQuantization> RestRegistration<FIQ> {
    /// Waits for the next call and answers it. Returns false once no more can come
    pub(super) async fn answer_next(&mut self) -> bool {
        let Self { calls, unit_areas, cortical_areas, keeper, creates_missing_areas } = self;
        let mut registrar = Registrar { unit_areas, cortical_areas, keeper, creates_missing_areas: *creates_missing_areas };
        calls
            .async_process_next(async |request| match &request {
                AgentRegistrationRequests::Nothing => AgentRegistrationRequestCategory::not_implemented_response(&request),
                AgentRegistrationRequests::CreateRegister(m) => {
                    let registered = registrar.register(&m.agent_id, &m.units, m.motor_rate_hz).await;
                    AgentRegistrationResponses::CreateRegister(registered.map(|created| CreateRegisterFeagiRequestMessageResponse {
                        agent_id: m.agent_id.clone(),
                        created,
                    }))
                }
                AgentRegistrationRequests::CreateDeviceRegistrations(m) => {
                    let registered = registrar.register(&m.agent_id, &m.units, None).await;
                    AgentRegistrationResponses::CreateDeviceRegistrations(registered.map(|created| {
                        CreateDeviceRegistrationsFeagiRequestMessageResponse {
                            agent_id: m.agent_id.clone(),
                            created,
                        }
                    }))
                }
            })
            .await
            .is_ok()
    }
}

/// What a registration is done with, apart from the channel it was asked on
struct Registrar<'a, FIQ: FeagiIndexQuantization> {
    unit_areas: &'a mut UnitAreasAsker<FIQ>,
    cortical_areas: &'a mut FeagiCategoryRequester<CorticalAreaRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    keeper: &'a mut RegistrationKeeper,
    creates_missing_areas: bool,
}

impl<FIQ: FeagiIndexQuantization> Registrar<'_, FIQ> {
    async fn register(
        &mut self,
        agent_id: &str,
        units: &[AgentUnit],
        motor_rate_hz: Option<f32>,
    ) -> Result<Vec<CreatedArea>, RegisterAgentError> {
        let requests: Vec<CorticalUnitSpawnRequest> = units.iter().map(|unit| unit.request).collect();
        let uuid = AgentUuidBytes::from_uuid_text(agent_id).map_err(|_| {
            RegisterAgentError::Refused("This isn't a valid UUID. Check that it was copied in full".to_string())
        })?;
        check_size(&requests)?;
        if motor_rate_hz.is_some_and(|rate| !is_motor_rate(rate)) {
            return Err(RegisterAgentError::Refused(RegistrationRefusal::MotorRateRefused.to_string()));
        }
        let description = description_of(units).map_err(|error| match error {
            WriteDescriptionError::Refused(refused) => RegisterAgentError::DescriptionRefused(refused),
            WriteDescriptionError::TooLarge | WriteDescriptionError::BufferTooSmall => RegisterAgentError::DescriptionTooLarge,
        })?;
        let unit_names = units.iter().map(|unit| GivenName::new(unit.name.as_deref()?).ok()).collect();
        let number = new_session().get();
        let mut question = UnitAreasQuestion {
            number,
            kind: UnitAreasQuestionKind::Find,
            units: requests.clone(),
            unit_names,
            stimulated_areas: Vec::new(),
            agent: Some(AskingAgent {
                uuid,
                name: None,
                changes: self.creates_missing_areas.then(|| Changes { motor_rate_hz, ..Changes::default() }),
            }),
        };
        let mut answer = self.unit_areas.make_request(question.clone()).await.map_err(|_| RegisterAgentError::Stopped)?;
        if answer.is_change_needed {
            // No agent of this UUID uses areas, or no change would be asked for, so nothing has to end first
            if let Some(changes) = question.agent.as_mut().and_then(|agent| agent.changes.as_mut()) {
                changes.is_ready = true;
            }
            answer = self.unit_areas.make_request(question).await.map_err(|_| RegisterAgentError::Stopped)?;
        }
        let registered = self.keep(&answer, uuid, requests, description, motor_rate_hz).await;
        // No agent is connected, so nothing goes on using the areas
        let release = UnitAreasQuestion { number, kind: UnitAreasQuestionKind::Release, ..UnitAreasQuestion::default() };
        let _ = self.unit_areas.make_request(release).await;
        registered
    }

    /// Passes the registration on to be kept, if the areas are there. Gives the areas made
    async fn keep(
        &mut self,
        answer: &UnitAreasAnswer<FIQ>,
        uuid: AgentUuidBytes,
        units: Vec<CorticalUnitSpawnRequest>,
        description: Vec<u8>,
        motor_rate_hz: Option<f32>,
    ) -> Result<Vec<CreatedArea>, RegisterAgentError> {
        // Also when no area had to be made
        let bursts_per_second = answer.bursts_per_second;
        if let Some(rate_hz) = motor_rate_hz.filter(|rate| is_above_burst_rate(*rate, bursts_per_second)) {
            return Err(RegisterAgentError::MotorRateRefused { rate_hz, bursts_per_second });
        }
        match answer.refused {
            None => {}
            Some(UnitAreasError::SizeDiffers) => return Err(size_differs(answer)),
            Some(error) => return Err(RegisterAgentError::Refused(refusal_of(error, &answer.size_conflicts, &units).to_string())),
        }
        let created = self.names_of(answer).await;
        // Told to the agent when it connects, like a change made for its own registration
        let uuid_changes = answer.owner.map(|owner| (owner, Changed { motors: answer.changed_motors.clone(), sensors: answer.changed_sensors.clone(), deleted_units: answer.deleted_units }));
        let agent = StoredAgent {
            key: AgentKey::of_uuid(uuid),
            // It gave no name
            name: None,
            units,
            description,
        };
        // Answered once it is kept, so that a read right after this call sees it
        match self.keeper.make_request(KeptRegistration(Some(agent), uuid_changes)).await {
            Ok(_) => Ok(created),
            Err(_) if created.is_empty() => Err(RegisterAgentError::Stopped),
            Err(_) => Err(RegisterAgentError::NotKept),
        }
    }

    async fn names_of(&mut self, answer: &UnitAreasAnswer<FIQ>) -> Vec<CreatedArea> {
        if answer.created.is_empty() {
            return Vec::new();
        }
        // The areas are there whether or not their names can be read
        let names = match self.cortical_areas.request(ReadCorticalIdNameMappingFeagiRequestMessage {}).await {
            Ok(Ok(reply)) => Some(reply.mapping),
            _ => None,
        };
        let created = answer.created.iter().map(|(_, id)| {
            let id = id.to_base_64();
            CreatedArea {
                name: names.as_ref().and_then(|names| names.get(&id)).cloned(),
                cortical_id: id.as_str().to_owned(),
            }
        });
        created.collect()
    }
}

/// With a comma after every three digits
fn grouped(number: u64) -> String {
    if number < 1000 {
        return number.to_string();
    }
    format!("{},{:03}", grouped(number / 1000), number % 1000)
}

/// What one agent may ask for, checked before anything is made
fn check_size(units: &[CorticalUnitSpawnRequest]) -> Result<(), RegisterAgentError> {
    match check_units(units) {
        // Over REST an agent may register nothing
        Ok(_) | Err(UnitsError::NoUnits) => Ok(()),
        Err(UnitsError::Unit { unit, reason }) => {
            let refusal = RegistrationRefusal::UnitRefused { unit, kind: AskedUnit::at(units, unit), reason };
            Err(RegisterAgentError::Refused(refusal.to_string()))
        }
        Err(UnitsError::TooManyAreas | UnitsError::TooManyVoxels) => Err(RegisterAgentError::Refused(format!(
            "The agent asks for too much. One agent can have at most {MAX_AREAS_OF_AGENT} areas and {} voxels. Ask for fewer or smaller areas",
            grouped(MAX_VOXELS_OF_AGENT)
        ))),
    }
}

fn size_differs<FIQ: FeagiIndexQuantization>(answer: &UnitAreasAnswer<FIQ>) -> RegisterAgentError {
    let conflicts = answer.size_conflicts.iter().map(|conflict| RegistrationSizeConflict {
        cortical_id: conflict.cortical_id.to_base_64().as_str().to_owned(),
        name: conflict.name.clone(),
        asked: conflict.asked,
        found: conflict.found,
    });
    RegisterAgentError::SizeDiffers(conflicts.collect())
}
