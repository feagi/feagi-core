//! Answers the calls of the old interface that did nothing. One module for each category, as their messages share names

pub(crate) mod training {
    use crate::genome_worker::genome_server::requests::categories::stub_errors::LegacyStubError;
    use crate::genome_worker::genome_server::requests::categories::training::*;
    use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryResponder;
    use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend as Channels;

    pub(crate) async fn training_response(responder: &FeagiCategoryResponder<TrainingRequestCategory, Channels>) -> bool {
        responder
            .try_process_next(async |request: TrainingRequests| match &request {
                TrainingRequests::Nothing => TrainingResponses::Nothing,
                TrainingRequests::ReadShockOptions(_) => {
                    TrainingResponses::ReadShockOptions(Ok(ReadShockOptionsFeagiRequestMessageResponse { options: Vec::new() }))
                }
                TrainingRequests::ReadShockStatus(_) => TrainingResponses::ReadShockStatus(Ok(ReadShockStatusFeagiRequestMessageResponse {
                    active: false,
                    scenarios: Vec::new(),
                })),
                TrainingRequests::CreateShockActivate(_) => {
                    TrainingResponses::CreateShockActivate(Ok(CreateShockActivateFeagiRequestMessageResponse {
                        message: "Shock activated".to_string(),
                    }))
                }
                TrainingRequests::CreateGameover(_) => TrainingResponses::CreateGameover(Ok(CreateGameoverFeagiRequestMessageResponse {
                    message: "Game over processed".to_string(),
                })),
                TrainingRequests::ReadBrainFitness(_) => {
                    TrainingResponses::ReadBrainFitness(Ok(ReadBrainFitnessFeagiRequestMessageResponse { fitness: 0.0 }))
                }
                TrainingRequests::ReadFitnessCriteria(_) => {
                    TrainingResponses::ReadFitnessCriteria(Ok(ReadFitnessCriteriaFeagiRequestMessageResponse {
                        criteria: Default::default(),
                    }))
                }
                TrainingRequests::EditFitnessCriteria(_) => {
                    TrainingResponses::EditFitnessCriteria(Ok(EditFitnessCriteriaFeagiRequestMessageResponse {
                        message: "Fitness criteria updated successfully".to_string(),
                    }))
                }
                TrainingRequests::CreateFitnessCriteria(_) => {
                    TrainingResponses::CreateFitnessCriteria(Ok(CreateFitnessCriteriaFeagiRequestMessageResponse {
                        message: "Fitness criteria set".to_string(),
                    }))
                }
                TrainingRequests::ReadFitnessStats(_) => {
                    TrainingResponses::ReadFitnessStats(Ok(ReadFitnessStatsFeagiRequestMessageResponse { stats: Default::default() }))
                }
                TrainingRequests::EditFitnessStats(_) => TrainingResponses::EditFitnessStats(Ok(EditFitnessStatsFeagiRequestMessageResponse {
                    message: "Fitness stats updated".to_string(),
                })),
                TrainingRequests::DeleteFitnessStats(_) => TrainingResponses::DeleteFitnessStats(Ok(DeleteFitnessStatsFeagiRequestMessageResponse {
                    message: "Fitness stats deleted".to_string(),
                })),
                TrainingRequests::DeleteResetFitnessStats(_) => {
                    TrainingResponses::DeleteResetFitnessStats(Ok(DeleteResetFitnessStatsFeagiRequestMessageResponse {
                        message: "Fitness stats reset".to_string(),
                    }))
                }
                TrainingRequests::ReadTrainingReport(_) => {
                    TrainingResponses::ReadTrainingReport(Ok(ReadTrainingReportFeagiRequestMessageResponse { report: Default::default() }))
                }
                TrainingRequests::ReadStatus(_) => TrainingResponses::ReadStatus(Ok(ReadStatusFeagiRequestMessageResponse {
                    active: false,
                    mode: "idle".to_string(),
                })),
                TrainingRequests::ReadStats(_) => TrainingResponses::ReadStats(Ok(ReadStatsFeagiRequestMessageResponse {
                    total_episodes: 0,
                    total_rewards: 0.0,
                })),
                TrainingRequests::CreateConfig(_) => TrainingResponses::CreateConfig(Ok(CreateConfigFeagiRequestMessageResponse {
                    message: "Training configured successfully".to_string(),
                })),
                TrainingRequests::CreateShock(m) => TrainingResponses::CreateShock(match m.shock {
                    Some(_) => Ok(CreateShockFeagiRequestMessageResponse {
                        message: "Shock configured successfully".to_string(),
                    }),
                    None => Err(LegacyStubError::MissingShock),
                }),
                TrainingRequests::CreateRewardIntensity(_) => TrainingResponses::CreateRewardIntensity(Err(LegacyStubError::RewardStrengthRetired)),
                TrainingRequests::CreatePunishmentIntensity(_) => {
                    TrainingResponses::CreatePunishmentIntensity(Err(LegacyStubError::PunishmentStrengthRetired))
                }
            })
            .await
            .is_ok()
    }
}

pub(crate) mod neuroplasticity {
    use crate::genome_worker::genome_server::requests::categories::neuroplasticity::*;
    use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryResponder;
    use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend as Channels;

    pub(crate) async fn neuroplasticity_response(responder: &FeagiCategoryResponder<NeuroplasticityRequestCategory, Channels>) -> bool {
        responder
            .try_process_next(async |request: NeuroplasticityRequests| match &request {
                NeuroplasticityRequests::Nothing => NeuroplasticityResponses::Nothing,
                NeuroplasticityRequests::ReadQueueDepth(_) => {
                    NeuroplasticityResponses::ReadQueueDepth(Ok(ReadQueueDepthFeagiRequestMessageResponse { depth: 0 }))
                }
                NeuroplasticityRequests::ReadStatus(_) => NeuroplasticityResponses::ReadStatus(Ok(ReadStatusFeagiRequestMessageResponse {
                    global_plasticity_enabled: true,
                    transforming_areas: Vec::new(),
                    queue_depth: 0,
                })),
                NeuroplasticityRequests::ReadTransforming(_) => {
                    NeuroplasticityResponses::ReadTransforming(Ok(ReadTransformingFeagiRequestMessageResponse { areas: Vec::new() }))
                }
                NeuroplasticityRequests::CreateConfigure(_) => {
                    NeuroplasticityResponses::CreateConfigure(Ok(CreateConfigureFeagiRequestMessageResponse {
                        message: "Neuroplasticity configuration updated".to_string(),
                    }))
                }
                NeuroplasticityRequests::EditQueueDepth(m) => {
                    NeuroplasticityResponses::EditQueueDepth(Ok(EditQueueDepthFeagiRequestMessageResponse {
                        message: format!("Plasticity queue depth set to {}", m.depth),
                    }))
                }
                NeuroplasticityRequests::CreateEnable(m) => NeuroplasticityResponses::CreateEnable(Ok(CreateEnableFeagiRequestMessageResponse {
                    message: format!("Plasticity enabled for area {}", m.area_id),
                })),
                NeuroplasticityRequests::CreateDisable(m) => NeuroplasticityResponses::CreateDisable(Ok(CreateDisableFeagiRequestMessageResponse {
                    message: format!("Plasticity disabled for area {}", m.area_id),
                })),
            })
            .await
            .is_ok()
    }
}

pub(crate) mod evolution {
    use crate::genome_worker::genome_server::requests::categories::evolution::*;
    use crate::genome_worker::genome_server::requests::categories::stub_errors::LegacyStubError;
    use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryResponder;
    use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend as Channels;

    pub(crate) async fn evolution_response(responder: &FeagiCategoryResponder<EvolutionRequestCategory, Channels>) -> bool {
        responder
            .try_process_next(async |request: EvolutionRequests| match &request {
                EvolutionRequests::Nothing => EvolutionResponses::Nothing,
                EvolutionRequests::ReadStatus(_) => EvolutionResponses::ReadStatus(Ok(ReadStatusFeagiRequestMessageResponse {
                    active: false,
                    generation: 0,
                    population_size: 0,
                })),
                EvolutionRequests::CreateConfig(m) => EvolutionResponses::CreateConfig(match m.config {
                    Some(_) => Ok(CreateConfigFeagiRequestMessageResponse {
                        message: "Evolution configured successfully".to_string(),
                    }),
                    None => Err(LegacyStubError::MissingConfig),
                }),
            })
            .await
            .is_ok()
    }
}

pub(crate) mod feagi_genome {
    use crate::genome_worker::genome_server::requests::categories::genome::{
        CreateAppendFeagiRequestMessageResponse, FeagiGenomeRequestCategory, FeagiGenomeRequests, FeagiGenomeResponses,
    };
    use crate::genome_worker::genome_server::requests::categories::stub_errors::LegacyStubError;
    use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryResponder;
    use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend as Channels;

    pub(crate) async fn feagi_genome_response(responder: &FeagiCategoryResponder<FeagiGenomeRequestCategory, Channels>) -> bool {
        responder
            .try_process_next(async |request: FeagiGenomeRequests| match &request {
                FeagiGenomeRequests::Nothing => FeagiGenomeResponses::Nothing,
                FeagiGenomeRequests::CreateAppend(_) => {
                    FeagiGenomeResponses::CreateAppend(Err::<CreateAppendFeagiRequestMessageResponse, _>(LegacyStubError::NotYetImplemented))
                }
            })
            .await
            .is_ok()
    }
}
