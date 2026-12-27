use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMKind;
use crate::feagi_connectome::connectome_burst::burst_basis::metrics::BurstEngineMetrics;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::{
    VoxelToVoxelSynapseInternalStorage, VoxelToVoxelSynaptogenesisStorage, VoxelToVoxelSynaptogenesisStorageParameters,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesisStorageOrGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::visualization::{NeuronVisualizationVoxelByteIndex, VisualizationStructureChangeCounter};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultantCorticalAreaProperties, ConnectomeEditResultantQueryMetrics};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeResultantCorticalAreaAdd, ConnectomeReshapeResultantMemoryInputAdd, ConnectomeReshapeResultantMemoryReplayAdd,
    ConnectomeReshapeResultantVoxelToVoxelMappingEntriesAdd,
    ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd, ConnectomeReshapeStepEnum,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use crate::feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};

pub type FIQ = FeagiIndexQuantizationStandard;

pub mod real_brain;

#[allow(dead_code)] // Not every test file uses these
pub const ROOT_NAME: &str = "Mapped Genome";
#[allow(dead_code)]
pub const MULTIPLIER: f32 = 2.5;

/// The visualization of the areas added to a stand in connectome starts this many bytes apart, no matter
/// their size. Its change counter is the number of areas
#[allow(dead_code)]
pub const VISUALIZATION_BYTES_PER_AREA: usize = 4;

/// What a stand in connectome was asked to do
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConnectomeAsked {
    BurstRate(TargetFrequency),
    AddCorticalArea { neuron_model: NMKind },
    AddMappingEntry,
    EditCorticalProperties,
    Resume,
    AddMemoryInput { source_key: u64 },
    AddMemoryReplay,
}

/// Stands in for the connectome worker a genome worker needs. Its thread ends once the genome worker
/// drops the requester, giving everything it was asked to do, in order
#[allow(dead_code)] // Not every test file starts a worker
pub fn stand_in_connectome() -> (ConnectomeRequester<FIQ, SingleEngineIndexing>, std::thread::JoinHandle<Vec<ConnectomeAsked>>) {
    stand_in_connectome_with(StandInControls::default())
}

/// What a test sets on a stand in connectome while it runs
#[allow(dead_code)] // Not every test file uses these
#[derive(Clone, Default)]
pub struct StandInControls {
    /// What it answers a query for the metrics with
    pub metrics: Arc<Mutex<BurstEngineMetrics>>,
    /// Answers a cortical properties edit with the wrong kind of answer, so the genome manager can't resume it
    pub refuse_property_edits: Arc<AtomicBool>,
    /// Answers a query for the metrics with the wrong kind of answer, as an engine that is broken would
    pub refuse_metrics: Arc<AtomicBool>,
    /// Is gone as soon as the genome is loaded, which ends with a resume
    pub gone_once_loaded: bool,
}

/// [`stand_in_connectome`], with `controls` to change what it answers
#[allow(dead_code)] // Not every test file uses these
pub fn stand_in_connectome_with(controls: StandInControls) -> (ConnectomeRequester<FIQ, SingleEngineIndexing>, std::thread::JoinHandle<Vec<ConnectomeAsked>>) {
    let (requester, responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
    let connectome = std::thread::spawn(move || {
        let mut asked = Vec::new();
        let mut number_areas = 0;
        let mut number_mapping_entries = 0;
        while !(controls.gone_once_loaded && matches!(asked.last(), Some(ConnectomeAsked::Resume))) && block_on_thread(responder.async_process_next(async |request| match request {
            NeuralProcessingUnitRequest::BurstRate(rate) => {
                asked.push(ConnectomeAsked::BurstRate(rate));
                NeuralProcessingUnitResultant::BurstRate
            }
            NeuralProcessingUnitRequest::Resume => {
                asked.push(ConnectomeAsked::Resume);
                NeuralProcessingUnitResultant::Resumed
            }
            NeuralProcessingUnitRequest::ConnectomeEdit(engine, ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaAdd(add))) => {
                asked.push(ConnectomeAsked::AddCorticalArea { neuron_model: add.cortical_area_neurogenesis.kind() });
                let added = ConnectomeReshapeResultantCorticalAreaAdd {
                    new_cortical_index: EngineCorticalIndex::quant_from_usize_unchecked(number_areas),
                    visualization_start_index: NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(number_areas * VISUALIZATION_BYTES_PER_AREA),
                    visualization_change_counter: VisualizationStructureChangeCounter(number_areas as u16 + 1),
                };
                number_areas += 1;
                NeuralProcessingUnitResultant::ConnectomeEdit(engine, Ok(added.into()))
            }
            NeuralProcessingUnitRequest::ConnectomeEdit(
                engine,
                ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::VoxelToVoxelMappingEntryAdd(add)),
            ) => {
                assert!(add.source_index.quant_to_usize() < number_areas && add.destination_index.quant_to_usize() < number_areas);
                asked.push(ConnectomeAsked::AddMappingEntry);
                let added = ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd {
                    mapping_axon_index: EngineAxonBundleIndex::quant_from_usize_unchecked(number_mapping_entries),
                };
                number_mapping_entries += 1;
                NeuralProcessingUnitResultant::ConnectomeEdit(engine, Ok(added.into()))
            }
            NeuralProcessingUnitRequest::ConnectomeEdit(
                engine,
                ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::VoxelToVoxelMappingEntriesAdd(add)),
            ) => {
                asked.push(ConnectomeAsked::AddMappingEntry);
                let mut added = ConnectomeReshapeResultantVoxelToVoxelMappingEntriesAdd { mapping_axon_indexes: Vec::new() };
                for mapping in &add.mappings {
                    assert!(mapping.source_index.quant_to_usize() < number_areas && mapping.destination_index.quant_to_usize() < number_areas);
                    added.mapping_axon_indexes.push(EngineAxonBundleIndex::quant_from_usize_unchecked(number_mapping_entries));
                    number_mapping_entries += 1;
                }
                NeuralProcessingUnitResultant::ConnectomeEdit(engine, Ok(added.into()))
            }
            NeuralProcessingUnitRequest::ConnectomeEdit(engine, ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::MemoryInputAdd(add))) => {
                assert!(add.source_index.quant_to_usize() < number_areas && add.memory_index.quant_to_usize() < number_areas);
                asked.push(ConnectomeAsked::AddMemoryInput { source_key: add.source_key });
                NeuralProcessingUnitResultant::ConnectomeEdit(engine, Ok(ConnectomeReshapeResultantMemoryInputAdd.into()))
            }
            NeuralProcessingUnitRequest::ConnectomeEdit(engine, ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::MemoryReplayAdd(add))) => {
                assert!(add.twin_index.quant_to_usize() < number_areas && add.memory_index.quant_to_usize() < number_areas);
                asked.push(ConnectomeAsked::AddMemoryReplay);
                NeuralProcessingUnitResultant::ConnectomeEdit(engine, Ok(ConnectomeReshapeResultantMemoryReplayAdd.into()))
            }
            NeuralProcessingUnitRequest::ConnectomeEdit(engine, ConnectomeEditEnum::CorticalAreaProperties(edit)) => {
                asked.push(ConnectomeAsked::EditCorticalProperties);
                if controls.refuse_property_edits.load(Ordering::SeqCst) {
                    return NeuralProcessingUnitResultant::Nothing;
                }
                let edited = ConnectomeEditResultantCorticalAreaProperties { engine_cortical_index: edit.engine_cortical_index };
                NeuralProcessingUnitResultant::ConnectomeEdit(engine, Ok(edited.into()))
            }
            // The genome manager always has this one open. It is not recorded, so what the tests assert stays the same
            NeuralProcessingUnitRequest::ConnectomeEdit(engine, ConnectomeEditEnum::QueryMetrics(_)) => {
                if controls.refuse_metrics.load(Ordering::SeqCst) {
                    return NeuralProcessingUnitResultant::Nothing;
                }
                NeuralProcessingUnitResultant::ConnectomeEdit(engine, Ok(ConnectomeEditResultantQueryMetrics(*controls.metrics.lock().unwrap()).into()))
            }
            _ => panic!("the stand in connectome can't do this"),
        }))
        .is_ok()
        {}
        asked
    });
    (requester, connectome)
}

/// A genome with only power, mapped to itself by stored synapses
pub fn builder_with_stored_mapping() -> (GenomeBuilder<FIQ>, CorticalMappingVoxelToVoxelIdentifier, MappingEntryID) {
    let mut builder = GenomeBuilder::<FIQ>::init_void(
        GenomeObjectMetadata::new(ROOT_NAME.to_string(), String::new()),
        TargetFrequency::new_from_frequency(30.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root_id = builder.get_root_region_id().clone();
    let power_id = builder
        .add_cortical_area_with_spawning_request(
            GenomeObjectMetadata::new("Power".to_string(), String::new()),
            Default::default(),
            root_id,
            CSTFoundationPower::new_default_spawning_request_for::<FIQ, NMExclusivePowerQuantFloat32>(()),
        )
        .unwrap();

    let entry_id = builder
        .add_cortical_mapping_entry_voxel_to_voxel(
            power_id,
            power_id,
            ConnectivityRuleIdentifier::AllToAll,
            stored_synaptogenesis(),
            None,
            SynapticDelay::SHORTEST,
        )
        .unwrap();
    (builder, CorticalMappingVoxelToVoxelIdentifier { source: power_id, destination: power_id }, entry_id)
}

/// Stored synapses of an all to all mapping between 2 areas of a single neuron
pub fn stored_synaptogenesis() -> SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    let layout = || {
        NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(
            DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([1, 1, 1, 1]),
        )
    };
    let storage = VoxelToVoxelSynaptogenesisStorage::new(
        ConnectivityRuleMapperAllToAll::init_generator(layout(), layout(), ()).unwrap().into_enum(),
        VoxelToVoxelSynaptogenesisStorageParameters {
            synapse_internal_data: VoxelToVoxelSynapseInternalStorage(vec![()]),
            axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::new(MULTIPLIER) },
            axon_bundle_internal: (),
            axon_bundle_scratch: (),
            axon_bundle_variance: (),
        },
    );
    SMV2VMultiplierQuantEnum::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(storage)).into()
}
