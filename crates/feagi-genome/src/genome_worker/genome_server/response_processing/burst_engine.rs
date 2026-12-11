use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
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
                        simulation_timestep: graph.target_frequency.duration_between_ticks().as_secs_f64(),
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
                BurstEngineRequests::ReadConfig(m) => {

                    // The designer only knows the target, so it stands in for the current frequency
                    let frequency_hz = graph.target_frequency.tick_frequency();
                    BurstEngineResponses::ReadConfig(Ok(ReadConfigFeagiRequestMessageResponse {
                        burst_frequency_hz: frequency_hz,
                        burst_interval_seconds: graph.target_frequency.duration_between_ticks().as_secs_f64(),
                        target_frequency_hz: frequency_hz,
                        is_running: matches!(graph.state, DesignerGenomeState::Running),
                        is_paused: matches!(graph.state, DesignerGenomeState::Paused),
                    }))
                }
                BurstEngineRequests::ReadFrequencyStatus(m) => {
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
                BurstEngineRequests::CreateSimulationTimestep(m) => {
                    let timestep = m.simulation_timestep;
                    // TODO
                    
                    BurstEngineRequestCategory::not_implemented_response(&request)
                    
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
                    BurstEngineRequestCategory::not_implemented_response(&request)
                }
            }
        }
    ).await.is_ok()
}
