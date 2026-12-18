use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::data::genomes::designer::{DesignerGenomeState, GenomeDesigner};

pub(crate) async fn burst_engine_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<BurstEngineRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph: &mut GenomeDesigner<FIQ>) -> bool {

    responder.try_process_next(
        async | request: BurstEngineRequests | {
           match &request {
                BurstEngineRequests::Nothing => {
                    BurstEngineResponses::Nothing
                }
                BurstEngineRequests::ReadSimulationTimestep(_m) => {
                    BurstEngineResponses::ReadSimulationTimestep(Ok(ReadSimulationTimestepFeagiRequestMessageResponse {
                        simulation_timestep: graph.get_target_frequency().duration_between_ticks().as_secs_f64(),
                    }))
                }
                BurstEngineRequests::ReadStats(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::ReadStatus(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::ReadBurstCounter(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::ReadConfig(_m) => {
                    // The designer only knows the target, so it stands in for the current frequency
                    let frequency = graph.get_target_frequency();
                    BurstEngineResponses::ReadConfig(Ok(ReadConfigFeagiRequestMessageResponse {
                        burst_frequency_hz: frequency.tick_frequency(),
                        burst_interval_seconds: frequency.duration_between_ticks().as_secs_f64(),
                        target_frequency_hz: frequency.tick_frequency(),
                        is_running: matches!(graph.state, DesignerGenomeState::Running),
                        is_paused: matches!(graph.state, DesignerGenomeState::Paused),
                    }))
                }
                BurstEngineRequests::ReadFrequencyStatus(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::CreateSimulationTimestep(m) => {
                    BurstEngineResponses::CreateSimulationTimestep(match TargetFrequency::new_from_time_between_ticks(m.simulation_timestep) {
                        Err(_) => Err(CreateSimulationTimestepFeagiRequestMessageError::InvalidTimestep),
                        Ok(frequency) => match graph.set_target_frequency(frequency).await {
                            Err(_) => Err(CreateSimulationTimestepFeagiRequestMessageError::ConnectomeNotResponding),
                            Ok(()) => Ok(CreateSimulationTimestepFeagiRequestMessageResponse {
                                message: format!("Simulation timestep set to {} seconds", m.simulation_timestep),
                            }),
                        },
                    })
                }
                BurstEngineRequests::CreateControl(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::CreateStart(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::CreateStop(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::CreateHold(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::CreateResume(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::EditConfig(m) => {
                    BurstEngineResponses::EditConfig(edit_config(graph, m).await)
                }
            }
        }
    ).await.is_ok()
}

/// Applies the settings that were given, then gives the resulting configuration
async fn edit_config<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    edit: &EditConfigFeagiRequestMessage,
) -> Result<EditConfigFeagiRequestMessageResponse, EditConfigFeagiRequestMessageError> {
    if let Some(burst_frequency_hz) = edit.burst_frequency_hz {
        let frequency = TargetFrequency::new_from_frequency(burst_frequency_hz).map_err(|_| EditConfigFeagiRequestMessageError::InvalidFrequency)?;
        graph
            .set_target_frequency(frequency)
            .await
            .map_err(|_| EditConfigFeagiRequestMessageError::ConnectomeNotResponding)?;
    }

    let frequency = graph.get_target_frequency();
    Ok(EditConfigFeagiRequestMessageResponse {
        burst_frequency_hz: frequency.tick_frequency(),
        burst_interval_seconds: frequency.duration_between_ticks().as_secs_f64(),
        target_frequency_hz: frequency.tick_frequency(),
        is_running: matches!(graph.state, DesignerGenomeState::Running),
        is_paused: matches!(graph.state, DesignerGenomeState::Paused),
    })
}
