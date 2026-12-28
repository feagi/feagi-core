use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_genome::data::genomes::designer::{DesignerGenomeState, GenomeConnectomeEditError, GenomeDesigner};
use crate::feagi_genome::genome_worker::genome_server::burst_metrics::BurstMetricsAsker;
use crate::feagi_genome::genome_worker::genome_server::change_log::{ChangeLog, ChangeSnapshot, GenomeChangeOperation};
use crate::feagi_genome::genome_worker::genome_server::unit_areas::UnitAreasResponder;
use crate::feagi_genome::genome_worker::genome_server::response_processing::fire_history::{
    delete_fire_history, read_fire_history, read_window_size, set_window_size, FireSubscriptions,
};
// Other categories have a stats, status and so on of their own, so these names are not unique in the prelude
use crate::feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::{
    ReadBurstCounterFeagiRequestMessageResponse, ReadFrequencyStatusFeagiRequestMessageResponse, ReadStatsFeagiRequestMessageResponse, ReadStatusFeagiRequestMessageResponse,
};
use crate::feagi_connectome::connectome_burst::burst_basis::metrics::{BurstEngineMetrics, BurstWindow};
use core::time::Duration;

pub(in crate::feagi_genome) async fn burst_engine_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<BurstEngineRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph: &mut GenomeDesigner<FIQ>,
    burst_metrics: &BurstMetricsAsker<FIQ>,
    changes: &mut ChangeLog,
    unit_areas: Option<&UnitAreasResponder<FIQ>>,
    fire_subscriptions: &mut FireSubscriptions,
) -> bool {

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
                BurstEngineRequests::ReadStats(_m) => {
                    let metrics = burst_metrics.newest().copied().unwrap_or_default();
                    let (active, paused) = flags(burst_metrics, &graph.state);
                    let window = measured_window(&metrics);
                    BurstEngineResponses::ReadStats(Ok(ReadStatsFeagiRequestMessageResponse {
                        burst_count: u64::from(metrics.bursts),
                        frequency_hz: graph.get_target_frequency().tick_frequency(),
                        active,
                        paused,
                        burst_time_average_ms: if window.bursts == 0 { 0.0 } else { milliseconds(window.burst_time) / window.bursts as f64 },
                        burst_time_longest_ms: milliseconds(metrics.burst_time_longest),
                        late_burst_count: u64::from(metrics.late_bursts),
                        late_by_average_ms: if metrics.late_bursts == 0 { 0.0 } else { milliseconds(metrics.late_by_total) / metrics.late_bursts as f64 },
                        late_by_longest_ms: milliseconds(metrics.late_by_longest),
                        skipped_visualization_count: u64::from(metrics.visualizations_skipped),
                    }))
                }
                BurstEngineRequests::ReadStatus(_m) => {
                    let (active, paused) = flags(burst_metrics, &graph.state);
                    BurstEngineResponses::ReadStatus(Ok(ReadStatusFeagiRequestMessageResponse {
                        active,
                        paused,
                        burst_count: burst_metrics.newest().map_or(0, |metrics| u64::from(metrics.bursts)),
                        frequency_hz: graph.get_target_frequency().tick_frequency(),
                    }))
                }
                BurstEngineRequests::ReadBurstCounter(_m) => {
                    BurstEngineResponses::ReadBurstCounter(Ok(ReadBurstCounterFeagiRequestMessageResponse {
                        burst_count: burst_metrics.newest().map_or(0, |metrics| u64::from(metrics.bursts)),
                    }))
                }
                BurstEngineRequests::ReadConfig(_m) => {
                    // The designer only knows the target, so it stands in for the current frequency
                    let frequency = graph.get_target_frequency();
                    let (is_running, is_paused) = flags(burst_metrics, &graph.state);
                    BurstEngineResponses::ReadConfig(Ok(ReadConfigFeagiRequestMessageResponse {
                        burst_frequency_hz: frequency.tick_frequency(),
                        burst_interval_seconds: frequency.duration_between_ticks().as_secs_f64(),
                        target_frequency_hz: frequency.tick_frequency(),
                        is_running,
                        is_paused,
                    }))
                }
                BurstEngineRequests::ReadFrequencyStatus(_m) => {
                    let metrics = burst_metrics.newest().copied().unwrap_or_default();
                    let (active, paused) = flags(burst_metrics, &graph.state);
                    let window = measured_window(&metrics);
                    // Nothing bursts while paused or not answering, whatever was measured before
                    let measured_rate = if window.running_time.is_zero() { 0.0 } else { window.bursts as f64 / window.running_time.as_secs_f64() };
                    BurstEngineResponses::ReadFrequencyStatus(Ok(ReadFrequencyStatusFeagiRequestMessageResponse {
                        target_frequency_hz: graph.get_target_frequency().tick_frequency(),
                        actual_frequency_hz: if active && !paused { measured_rate } else { 0.0 },
                        burst_count: u64::from(metrics.bursts),
                        is_measuring: metrics.last_second.is_none(),
                    }))
                }
                BurstEngineRequests::CreateSimulationTimestep(m) => {
                    BurstEngineResponses::CreateSimulationTimestep(set_timestep_and_record(graph, changes, m).await)
                }
                BurstEngineRequests::CreateControl(m) => {
                    let done = set_bursting(graph, unit_areas, m.action).await;
                    BurstEngineResponses::CreateControl(match done {
                        Err(_) => Err(CreateControlFeagiRequestMessageError::ConnectomeNotResponding),
                        Ok(()) => Ok(CreateControlFeagiRequestMessageResponse {
                            message: match m.action {
                                BurstEngineAction::Start => "Burst engine started",
                                BurstEngineAction::Pause => "Burst engine paused",
                                BurstEngineAction::Stop => "Burst engine stopped",
                                BurstEngineAction::Resume => "Burst engine resumed",
                            }
                            .to_string(),
                        }),
                    })
                }
                BurstEngineRequests::CreateStart(_) => {
                    let done = set_bursting(graph, unit_areas, BurstEngineAction::Start).await;
                    BurstEngineResponses::CreateStart(match done {
                        Err(_) => Err(CreateStartFeagiRequestMessageError::ConnectomeNotResponding),
                        Ok(()) => Ok(CreateStartFeagiRequestMessageResponse { message: "Burst engine started successfully".to_string() }),
                    })
                }
                BurstEngineRequests::CreateStop(_) => {
                    let done = set_bursting(graph, unit_areas, BurstEngineAction::Stop).await;
                    BurstEngineResponses::CreateStop(match done {
                        Err(_) => Err(CreateStopFeagiRequestMessageError::ConnectomeNotResponding),
                        Ok(()) => Ok(CreateStopFeagiRequestMessageResponse { message: "Burst engine stopped successfully".to_string() }),
                    })
                }
                BurstEngineRequests::CreateHold(_) => {
                    let done = set_bursting(graph, unit_areas, BurstEngineAction::Pause).await;
                    BurstEngineResponses::CreateHold(match done {
                        Err(_) => Err(CreateHoldFeagiRequestMessageError::ConnectomeNotResponding),
                        Ok(()) => Ok(CreateHoldFeagiRequestMessageResponse { message: "Burst engine paused successfully".to_string() }),
                    })
                }
                BurstEngineRequests::CreateResume(_) => {
                    let done = set_bursting(graph, unit_areas, BurstEngineAction::Resume).await;
                    BurstEngineResponses::CreateResume(match done {
                        Err(_) => Err(CreateResumeFeagiRequestMessageError::ConnectomeNotResponding),
                        Ok(()) => Ok(CreateResumeFeagiRequestMessageResponse { message: "Burst engine resumed successfully".to_string() }),
                    })
                }
                BurstEngineRequests::ReadFireHistory(m) => BurstEngineResponses::ReadFireHistory(read_fire_history(graph, fire_subscriptions, m).await),
                BurstEngineRequests::DeleteFireHistory(m) => {
                    BurstEngineResponses::DeleteFireHistory(delete_fire_history(graph, fire_subscriptions, m).await)
                }
                BurstEngineRequests::ReadFireLedgerAreaWindowSize(m) => {
                    BurstEngineResponses::ReadFireLedgerAreaWindowSize(read_window_size(graph, m).await)
                }
                BurstEngineRequests::EditFireLedgerAreaWindowSize(m) => {
                    BurstEngineResponses::EditFireLedgerAreaWindowSize(set_window_size(graph, fire_subscriptions, m).await)
                }
                BurstEngineRequests::EditConfig(m) => {
                    let before = timestep_of(graph);
                    let result = edit_config(graph, burst_metrics, m).await;
                    // Without a frequency nothing was changed
                    if result.is_ok() && m.burst_frequency_hz.is_some() {
                        record_timestep(graph, changes, before);
                    }
                    BurstEngineResponses::EditConfig(result)
                }
            }
        }
    ).await.is_ok()
}

pub(super) async fn set_timestep_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &CreateSimulationTimestepFeagiRequestMessage,
) -> Result<CreateSimulationTimestepFeagiRequestMessageResponse, CreateSimulationTimestepFeagiRequestMessageError> {
    use CreateSimulationTimestepFeagiRequestMessageError as Error;
    let before = timestep_of(graph);
    let frequency = TargetFrequency::new_from_time_between_ticks(request.simulation_timestep).map_err(|_| Error::InvalidTimestep)?;
    graph.set_target_frequency(frequency).await.map_err(|_| Error::ConnectomeNotResponding)?;
    record_timestep(graph, changes, before);
    Ok(CreateSimulationTimestepFeagiRequestMessageResponse {
        message: format!("Simulation timestep set to {} seconds", request.simulation_timestep),
    })
}

fn timestep_of<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>) -> f64 {
    graph.get_target_frequency().duration_between_ticks().as_secs_f64()
}

fn record_timestep<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, changes: &mut ChangeLog, before: f64) {
    let timestep_s = timestep_of(graph);
    let operation = GenomeChangeOperation::SetSimulationTimestep { timestep_s };
    changes.record(operation, Some(ChangeSnapshot::Timestep(before)), Some(ChangeSnapshot::Timestep(timestep_s)));
}

/// Lets the bursts run or stand still. Stopping is holding and starting is resuming, as a brain without a burst engine doesn't exist here
async fn set_bursting<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    unit_areas: Option<&UnitAreasResponder<FIQ>>,
    action: BurstEngineAction,
) -> Result<(), GenomeConnectomeEditError<FIQ>> {
    let is_held = matches!(action, BurstEngineAction::Pause | BurstEngineAction::Stop);
    // Said before the bursts stand still, so that nobody takes it for a pause of the brain's own. Only asked for ones are:
    // an edit pauses the connectome too
    if let (true, Some(unit_areas)) = (is_held, unit_areas) {
        unit_areas.tell_held(true);
    }
    let done = if is_held { graph.hold_connectome().await } else { graph.resume_connectome().await };
    if let (true, Some(unit_areas)) = (is_held == done.is_err(), unit_areas) {
        unit_areas.tell_held(false);
    }
    done
}

/// Applies the settings that were given, then gives the resulting configuration
async fn edit_config<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    burst_metrics: &BurstMetricsAsker<FIQ>,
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
    let (is_running, is_paused) = flags(burst_metrics, &graph.state);
    Ok(EditConfigFeagiRequestMessageResponse {
        burst_frequency_hz: frequency.tick_frequency(),
        burst_interval_seconds: frequency.duration_between_ticks().as_secs_f64(),
        target_frequency_hz: frequency.tick_frequency(),
        is_running,
        is_paused,
    })
}

/// Whether the engine is alive, and whether it is paused. A paused engine is still alive, as the old core reported it.
/// Shared by everything that answers `active` or `is_running`
fn flags<FIQ: FeagiIndexQuantization>(burst_metrics: &BurstMetricsAsker<FIQ>, state: &DesignerGenomeState) -> (bool, bool) {
    let active = burst_metrics.engine_answers();
    (active, active && matches!(state, DesignerGenomeState::Paused))
}

/// The last full second, or what has been measured since until there is one
fn measured_window(metrics: &BurstEngineMetrics) -> BurstWindow {
    metrics.last_second.unwrap_or(metrics.current_second)
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}
