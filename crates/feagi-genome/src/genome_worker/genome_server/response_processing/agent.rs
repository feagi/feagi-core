use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::data::genomes::designer::GenomeDesigner;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use crate::basis::cortical_unit::CorticalUnitSpawnRequest;
use crate::genome_worker::genome_server::unit_areas::{find_stimulated_area, FoundStimulatedArea, NotStimulated, RestRefusal, Stimuli, UnitAreasResponder};
use core::fmt::Write;
use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryResponder;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstInputArea, NeuronSignal};

/// What the old core fired neurons with if the call didn't say
const DEFAULT_POTENTIAL: f32 = 100.0;

const FORCE_FIRE: &str = "force_fire";
const CANDIDATE: &str = "candidate";

pub(crate) async fn agent_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<AgentRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph: &mut GenomeDesigner<FIQ>,
    mut unit_areas: Option<&mut UnitAreasResponder<FIQ>>,
) -> bool {
    responder
        .try_process_next(async |request: AgentRequests| match &request {
            AgentRequests::Nothing => AgentResponses::Nothing,
            AgentRequests::CreateManualStimulation(m) => AgentResponses::CreateManualStimulation(stimulate(graph, unit_areas.as_deref(), m)),
            AgentRequests::CreateRegister(m) => {
                let registered = register(graph, unit_areas.as_deref_mut(), &m.agent_id, &m.units, m.motor_rate_hz, &m.as_sent).await;
                AgentResponses::CreateRegister(registered.map(|created| CreateRegisterFeagiRequestMessageResponse {
                    status: "success".to_string(),
                    message: format!("Agent '{}' registered", m.agent_id),
                    success: true,
                    created,
                }))
            }
            AgentRequests::CreateDeviceRegistrations(m) => {
                let registered = register(graph, unit_areas.as_deref_mut(), &m.agent_id, &m.units, None, &m.as_sent).await;
                AgentResponses::CreateDeviceRegistrations(registered.map(|created| CreateDeviceRegistrationsFeagiRequestMessageResponse {
                    success: true,
                    message: format!("Device registrations imported successfully for agent '{}'", m.agent_id),
                    agent_id: m.agent_id.clone(),
                    created,
                }))
            }
            AgentRequests::ReadSharedMem(_) => {
                AgentResponses::ReadSharedMem(Ok(ReadSharedMemFeagiRequestMessageResponse { entries: Default::default() }))
            }
            AgentRequests::CreateConfigure(_) => AgentResponses::CreateConfigure(Ok(CreateConfigureFeagiRequestMessageResponse {
                message: "Agent configuration updated".to_string(),
                status: "not_yet_implemented".to_string(),
            })),
        })
        .await
        .is_ok()
}

async fn register<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    unit_areas: Option<&mut UnitAreasResponder<FIQ>>,
    agent_id: &str,
    units: &[CorticalUnitSpawnRequest],
    motor_rate_hz: Option<f32>,
    as_sent: &Option<String>,
) -> Result<Vec<CreatedArea>, RegisterAgentError> {
    let unit_areas = unit_areas.ok_or_else(|| RegisterAgentError::Refused(RestRefusal::NotAllowed.to_string()))?;
    let made = unit_areas
        .register_by_rest(graph, agent_id, units, motor_rate_hz, as_sent.clone())
        .await
        .map_err(|refusal| match refusal {
            RestRefusal::SizeDiffers(conflicts) => RegisterAgentError::SizeDiffers(
                conflicts
                    .into_iter()
                    .map(|conflict| RegistrationSizeConflict {
                        cortical_id: conflict.cortical_id.to_base_64().as_str().to_owned(),
                        name: conflict.name,
                        asked: conflict.asked,
                        found: conflict.found,
                    })
                    .collect(),
            ),
            RestRefusal::MotorRate { rate_hz, bursts_per_second } => RegisterAgentError::MotorRateRefused { rate_hz, bursts_per_second },
            RestRefusal::Busy => RegisterAgentError::Busy,
            other => RegisterAgentError::Refused(other.to_string()),
        })?;
    let areas = made.iter().filter_map(|id| {
        let (container, _) = graph.get_cortical_areas().get(id)?;
        Some(CreatedArea {
            cortical_id: id.to_base_64().as_str().to_owned(),
            name: container.metadata.name.clone(),
        })
    });
    Ok(areas.collect())
}

/// Finds the neurons and hands them over at once, so no edit of the genome can come in between
fn stimulate<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    unit_areas: Option<&UnitAreasResponder<FIQ>>,
    message: &CreateManualStimulationFeagiRequestMessage,
) -> Result<CreateManualStimulationFeagiRequestMessageResponse, CreateManualStimulationFeagiRequestMessageError> {
    let mode = match message.mode.as_deref() {
        None | Some(FORCE_FIRE) => FORCE_FIRE,
        Some(CANDIDATE) => CANDIDATE,
        Some(_) => return Err(CreateManualStimulationFeagiRequestMessageError::InvalidMode),
    };
    let potential = message.potential.unwrap_or(DEFAULT_POTENTIAL);
    if !(potential.is_finite() && potential > 0.0) {
        return Err(CreateManualStimulationFeagiRequestMessageError::InvalidPotential);
    }

    let mut asked: Vec<_> = message.stimulation_payload.iter().collect();
    asked.sort_unstable_by_key(|(id, _)| *id);
    let mut stimuli = Stimuli::default();
    let (mut requested, mut matched) = (0, 0);
    let mut failed_areas = Vec::new();
    let mut error = String::new();
    for (id, voxels) in asked {
        requested += voxels.len();
        let area = match find_area(graph, id) {
            Ok(area) => area,
            Err(reason) => {
                // Writing into a String can't fail
                let _ = write!(error, "Cortical area {id} {reason}. ");
                failed_areas.push(id.clone());
                continue;
            }
        };
        let mut neurons: Vec<_> = voxels.iter().filter_map(|voxel| neuron_at(&area, voxel)).collect();
        matched += neurons.len();
        // A voxel given twice is one stimulus
        neurons.sort_unstable_by_key(|neuron| neuron.quant_to_usize());
        neurons.dedup();
        if neurons.is_empty() {
            continue;
        }
        stimuli.areas.push(BurstInputArea {
            area: area.engine_index,
            number_signals: neurons.len() as u64,
            is_held_for_a_burst: false,
            is_forced: mode == FORCE_FIRE,
        });
        stimuli
            .signals
            .extend(neurons.into_iter().map(|neuron| NeuronSignal { neuron, potential }));
    }
    let of_failed_areas = failed_areas.iter().map(|id| message.stimulation_payload[id].len()).sum::<usize>();
    let not_found = requested - of_failed_areas - matched;
    if not_found > 0 {
        let _ = write!(error, "Voxels that don't exist: {not_found}. ");
    }

    let stimulated = stimuli.signals.len() as u64;
    let successful_areas = stimuli.areas.len() as u64;
    if stimulated > 0 && !unit_areas.is_some_and(|unit_areas| unit_areas.stimulate(stimuli)) {
        return Err(CreateManualStimulationFeagiRequestMessageError::NotHandedOver);
    }
    Ok(CreateManualStimulationFeagiRequestMessageResponse {
        success: error.is_empty(),
        total_coordinates: stimulated,
        requested_coordinates: requested as u64,
        matched_coordinates: matched as u64,
        unique_neuron_ids: stimulated,
        coordinates_not_found: not_found as u64,
        mode: mode.to_string(),
        applied_potential: potential,
        successful_areas,
        failed_areas,
        error: (!error.is_empty()).then(|| error.trim_end().to_string()),
    })
}

fn find_area<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &str) -> Result<FoundStimulatedArea<FIQ>, NotStimulated> {
    let id = CorticalIdentifierBase64::try_from_str(id).map_err(|_| NotStimulated::Missing)?;
    find_stimulated_area(graph, &id.to_cortical_identifier())
}

fn neuron_at<FIQ: FeagiIndexQuantization>(
    area: &FoundStimulatedArea<FIQ>,
    voxel: &[i32],
) -> Option<feagi_basis::neurons::CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>> {
    let [x, y, z] = voxel else { return None };
    area.neuron_at([u32::try_from(*x).ok()?, u32::try_from(*y).ok()?, u32::try_from(*z).ok()?])
}
