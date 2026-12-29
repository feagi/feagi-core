//! Deleting and resizing cortical areas, against a real burst engine. The engine reports how many neurons and synapses it holds, which
//! must be what the genome says it holds. Refusals leave the genome as it was and the engine bursting

#![cfg(feature = "std")]

use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use super::*;
use crate::feagi_genome::basis::brain_region_ports::RegionPorts;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierDataAxonBundleProperties, V2VMultiplier};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRegulationSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::feagi_genome::basis::cortical_mapping::memory_input::{CorticalMappingMemoryInput, CorticalMappingMemoryInputIdentifier};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::{CorticalMappingEntryContainer, CorticalMappingVoxelToVoxelContainer};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalTypedStorageOrGenerator};
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLite;
use crate::feagi_genome::data::genomes::storage::sealed::{GenesisDensity, GenesisDensityGeneratorOnly};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::voxel_to_all::{ConnectivityRuleMapperVoxelToAll, ConnectivityRuleVoxelToAllParameters};
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::UserDefinedConnectivityRuleID;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::feagi_genome::basis::cortical_area::CorticalSubTypeLayoutDefault;
use crate::feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{
    ConnectomeEditQueryMetrics, ConnectomeEditResultantEnum as Resultant, ConnectomeEditError as EditError,
};
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::BurstEngineNeuronIo;
use crate::feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitError, CPURayonBurstEngineInitParameters};
use crate::feagi_connectome::connectome_burst::npu_workers::std_single_engine::NeuronProcessorSingleEngineWorkerBuilder;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepEnum};
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum,
};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

type F = FeagiIndexQuantizationStandard;
type InnerEngine = CPURayonBurstEngine<F, ()>;
type Processor = FeagiWorker<FeagiStdThreadSpawner, crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend, (), ()>;

//region The engine

/// What the engine does with the next edit the genome manager sends it
#[derive(Clone, Copy)]
enum Fate {
    /// Says it is corrupted, without changing anything
    Corrupt,
    /// Refuses the step that removes an area, as if something was still attached to it
    RefuseRemoval,
    /// Answers a question about removing an axon bundle as if it had a list of modulators
    RefuseBundleRemoval,
    /// Refuses a step that adds an axon bundle as if the memory limit was reached, once this many adds have gone through
    RefuseAddAfter(u8),
    /// Refuses a step that replaces the plasticity of an axon bundle as if the memory limit was reached, once this many have gone through
    RefusePlasticityAfter(u8),
    /// Refuses the step that adds the playback of a memory input as if the memory limit was reached
    RefuseReplayAdd,
    /// Refuses a step that adds an area as if the memory limit was reached, once this many adds have gone through
    RefuseAreaAddAfter(u8),
    /// Says it is corrupted at a step that removes an area, once this many removals have gone through
    CorruptRemovalAfter(u8),
    /// Says it is corrupted at a step that adds an area, once this many adds have gone through
    CorruptAreaAddAfter(u8),
    /// Refuses the step that replaces the modulators as if the memory limit was reached
    RefuseModulators,
    /// Fails an area reset, once this many have gone through
    RefuseResetAfter(u8),
    /// Fails the step that reads areas out, without saying that it is corrupted
    RefuseReadOut,
    /// Refuses any step that changes the connectome as if the memory limit was reached, once this many have gone through
    RefuseStepAfter(u8),
    /// Answers any step that changes the connectome with an unknown failure, once this many have gone through
    FailStepAfter(u8),
    /// Refuses every step that replaces the modulators
    RefuseEveryModulators,
    /// Refuses the second area that is added, and then the removal of the first
    RefuseSecondAreaAndRemoval,
    RefuseSecondArea,
    /// Refuses a step that forgets memories as if the memory limit was reached, once this many have gone through
    RefuseForgetAfter(u8),
    /// Refuses a step that resizes an area as if the memory limit was reached, once this many have gone through
    RefuseResizeAfter(u8),
}

struct CountingEngineParameters {
    most_bytes: u64,
    /// How many neurons and synapses it holds, sent after a burst when they changed
    counts: Sender<(usize, usize)>,
    fates: Receiver<Fate>,
    /// One for every step that changes the connectome that reaches the engine
    steps: Sender<()>,
    /// What the engine holds in the way of connections, as text, sent after a burst when it changed
    shapes: Sender<String>,
    /// When each burst started
    burst_starts: Sender<Instant>,
    /// Holds the next step that reads areas out
    gates: Receiver<ReadOutGate>,
}

/// Says that a read out has reached the engine, and keeps it there until released
struct ReadOutGate {
    reached: Sender<()>,
    release: Receiver<()>,
}

/// The real engine, which reports what it holds, and can be told to fail an edit
struct CountingEngine {
    inner: InnerEngine,
    parameters: CountingEngineParameters,
    last_counts: (usize, usize),
    last_shape: String,
    /// A fate that arrived and waits for the edit it is meant for
    pending_fate: Option<Fate>,
}

impl BurstEngineNeuronIo<F> for CountingEngine {}

impl BurstEngine<F, ()> for CountingEngine {
    type InitParameters = CountingEngineParameters;
    type InitError = CPURayonBurstEngineInitError;
    type ConnectomeData = <InnerEngine as BurstEngine<F, ()>>::ConnectomeData;
    type ConnectomeAllocator = <InnerEngine as BurstEngine<F, ()>>::ConnectomeAllocator;

    async fn init_burst_engine(
        parameters: Self::InitParameters,
        engine_index: crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::BurstEngineIndex,
        visualization_transmitter: (),
    ) -> Result<Self, Self::InitError> {
        let inner = <InnerEngine as BurstEngine<F, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters { most_bytes: parameters.most_bytes, ..Default::default() }, engine_index, visualization_transmitter).await?;
        Ok(Self { inner, parameters, last_counts: (usize::MAX, usize::MAX), last_shape: String::new(), pending_fate: None })
    }

    fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
        self.inner.get_connectome_allocator_and_connectome_data()
    }

    async fn run_connectome_edit(
        &mut self,
        edit: crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditEnum<F>,
    ) -> Result<Resultant<F>, EditError<F>> {
        use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{
            AxonBundleRemovalRefusal, ConnectomeEditEnum, ConnectomeEditResultantCheckAxonBundleRemoval,
        };
        // The burst loop tells the engine its time budget after every resume, and the genome manager asks for metrics, both whenever
        // they like. A fate waits for an edit of the genome manager, or it would be used up by one of those first
        let is_genome_edit = matches!(
            edit,
            ConnectomeEditEnum::CheckAxonBundleRemoval(_) | ConnectomeEditEnum::CorticalAreaProperties(_) | ConnectomeEditEnum::EditConnectomeStep(_) | ConnectomeEditEnum::AreaReset(_)
        );
        if self.pending_fate.is_none() {
            self.pending_fate = self.parameters.fates.try_recv().ok();
        }
        if matches!(edit, ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaReadOut(_))) {
            if let Ok(gate) = self.parameters.gates.try_recv() {
                let _ = gate.reached.send(());
                // A test that fails drops its end, so this thread is not left waiting
                let _ = gate.release.recv_timeout(Duration::from_secs(120));
            }
        }
        match (self.pending_fate, &edit) {
            (Some(Fate::Corrupt), _) if is_genome_edit => {
                self.pending_fate = None;
                return Err(EditError::GeneralEngineFailure("the test engine is corrupted on purpose", true));
            }
            (Some(Fate::RefuseResetAfter(left)), ConnectomeEditEnum::AreaReset(reset)) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::InvalidCorticalAreaIndex(reset.area));
                }
                self.pending_fate = Some(Fate::RefuseResetAfter(left - 1));
            }
            (Some(Fate::RefuseReadOut), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaReadOut(_))) => {
                self.pending_fate = None;
                return Err(EditError::GeneralEngineFailure("the test engine fails the read out on purpose", false));
            }
            (Some(Fate::RefuseRemoval), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaRemove(step))) => {
                self.pending_fate = None;
                return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::CorticalAreaStillConnected(step.area)));
            }
            (Some(Fate::RefuseBundleRemoval), ConnectomeEditEnum::CheckAxonBundleRemoval(_)) => {
                self.pending_fate = None;
                return Ok(Resultant::CheckAxonBundleRemoval(ConnectomeEditResultantCheckAxonBundleRemoval(Some(AxonBundleRemovalRefusal::HasMappingList))));
            }
            (Some(Fate::RefuseAddAfter(left)), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::VoxelToVoxelMappingEntryAdd(_) | ConnectomeReshapeStepEnum::VoxelToVoxelMappingEntriesAdd(_))) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }));
                }
                self.pending_fate = Some(Fate::RefuseAddAfter(left - 1));
            }
            (Some(Fate::RefusePlasticityAfter(left)), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::AxonBundlePlasticityReplace(_))) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }));
                }
                self.pending_fate = Some(Fate::RefusePlasticityAfter(left - 1));
            }
            (Some(Fate::RefuseAreaAddAfter(left)), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaAdd(_))) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }));
                }
                self.pending_fate = Some(Fate::RefuseAreaAddAfter(left - 1));
            }
            (Some(Fate::RefuseReplayAdd), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::MemoryReplayAdd(_))) => {
                self.pending_fate = None;
                return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }));
            }
            (Some(Fate::CorruptRemovalAfter(left)), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaRemove(_))) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::GeneralEngineFailure("the test engine is corrupted on purpose", true));
                }
                self.pending_fate = Some(Fate::CorruptRemovalAfter(left - 1));
            }
            (Some(Fate::CorruptAreaAddAfter(left)), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaAdd(_))) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::GeneralEngineFailure("the test engine is corrupted on purpose", true));
                }
                self.pending_fate = Some(Fate::CorruptAreaAddAfter(left - 1));
            }
            (Some(Fate::RefuseAreaAddAfter(left)), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaAdd(_))) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory {
                        needed_bytes: 2,
                        most_bytes: 1,
                    }));
                }
                self.pending_fate = Some(Fate::RefuseAreaAddAfter(left - 1));
            }
            (Some(Fate::RefuseForgetAfter(left)), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::MemoryTemporalDepthSet(_))) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }));
                }
                self.pending_fate = Some(Fate::RefuseForgetAfter(left - 1));
            }
            (Some(Fate::RefuseResizeAfter(left)), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaResize(_))) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }));
                }
                self.pending_fate = Some(Fate::RefuseResizeAfter(left - 1));
            }
            (Some(Fate::RefuseModulators), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::ModulationReplace(_))) => {
                self.pending_fate = None;
                return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory {
                    needed_bytes: 2,
                    most_bytes: 1,
                }));
            }
            (Some(Fate::RefuseStepAfter(left)), ConnectomeEditEnum::EditConnectomeStep(_)) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }));
                }
                self.pending_fate = Some(Fate::RefuseStepAfter(left - 1));
            }
            (Some(Fate::FailStepAfter(left)), ConnectomeEditEnum::EditConnectomeStep(_)) => {
                if left == 0 {
                    self.pending_fate = None;
                    return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::UnknownFailure));
                }
                self.pending_fate = Some(Fate::FailStepAfter(left - 1));
            }
            (Some(Fate::RefuseEveryModulators), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::ModulationReplace(_))) => {
                return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }));
            }
            (Some(Fate::RefuseSecondAreaAndRemoval), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaAdd(_))) => {
                self.pending_fate = Some(Fate::RefuseSecondArea);
            }
            (Some(Fate::RefuseSecondArea), ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaAdd(_))) => {
                self.pending_fate = Some(Fate::RefuseRemoval);
                return Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }));
            }
            _ => {}
        }
        if matches!(edit, ConnectomeEditEnum::EditConnectomeStep(_)) {
            let _ = self.parameters.steps.send(());
        }
        self.inner.run_connectome_edit(edit).await
    }

    async fn run_burst(&mut self, send_visualization: bool) {
        let _ = self.parameters.burst_starts.send(Instant::now());
        self.inner.run_burst(send_visualization).await;
        let (_, data) = self.inner.get_connectome_allocator_and_connectome_data();
        let counts = (data.phase_2_neuron_dynamics.neuron_indexes_dynamics.len(), data.phase_5_synapse_dynamics.synapses.len());
        if counts != self.last_counts {
            self.last_counts = counts;
            let _ = self.parameters.counts.send(counts);
        }
        let shape = connection_shape(data);
        if shape != self.last_shape {
            self.last_shape = shape.clone();
            let _ = self.parameters.shapes.send(shape);
        }
    }
}

/// Every synapse by source area, destination area and source neuron, plus outgoing counts, independent of order; charges are left out.
fn connection_shape(data: &<InnerEngine as BurstEngine<F, ()>>::ConnectomeData) -> String {
    let mut synapses: Vec<(usize, usize, usize)> = data
        .phase_5_synapse_dynamics
        .synapses
        .store()
        .iter()
        .map(|synapse| {
            let table = data.table_axon_bundle.axon_bundle_lookups.get(synapse.axon_bundle).unwrap();
            (table.source_cortical_index.quant_to_usize(), table.destination_cortical_index.quant_to_usize(), synapse.source_neuron.quant_to_usize())
        })
        .collect();
    synapses.sort();
    let outgoing: Vec<String> = data.neuron_model_data.feagi_legacy_32_bit.store().iter().map(|neuron| format!("{:?}", neuron.inversed_outgoing_connection_count)).collect();
    // The settings of the axon bundles that learn, without their scratch, which changes with every burst
    let mut plastic: Vec<String> = data.axon_bundle_model_data.voxel_plastic_float_32.store().iter().map(|element| format!("{:?} {:?}", element.properties, element.internal)).collect();
    plastic.sort();
    format!("{synapses:?} {outgoing:?} {plastic:?}")
}

//endregion

//region The genome

struct Ids {
    region: BrainRegionID,
    power: CorticalIdentifier,
    a: CorticalIdentifier,
    b: CorticalIdentifier,
    c: CorticalIdentifier,
    d: CorticalIdentifier,
    /// Not connected to anything
    e: CorticalIdentifier,
    /// A source of the memory area, with its twin
    s: CorticalIdentifier,
    twin: CorticalIdentifier,
    memory: CorticalIdentifier,
    /// Only in the genome that asks for it
    x: CorticalIdentifier,
}

fn id<CST: CorticalSubType>(number: u8) -> CorticalIdentifier {
    CorticalIdentifier::try_new_id_from_bytes::<CST>([number, 2, 3, 4, 5, number]).unwrap()
}

fn layout(dimensions: [usize; 3]) -> NeuronLayoutVoxel<F> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([dimensions[0], dimensions[1], dimensions[2], 1]))
}

fn interconnect(dimensions: [usize; 3]) -> CorticalTypedStorageOrGenerator<F> {
    let mut generator = <NMFeagiLegacyQuantStandard32Bit as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
        F,
        <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<F>,
    >();
    generator.neuron_layout = layout(dimensions);
    let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<F>>(generator);
    CSTProcessingInterconnect::new_spawning_request::<F, NMNeurogenesisGeneratorTag<F>>(neurogenesis, ()).export_internal_neurogenesis()
}

fn map_all_to_all(builder: &mut GenomeBuilder<F>, from: CorticalIdentifier, from_dimensions: [usize; 3], to: CorticalIdentifier, to_dimensions: [usize; 3]) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(from_dimensions), layout(to_dimensions), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(from, to, ConnectivityRuleIdentifier::AllToAll, SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
        .unwrap();
}

/// A with its twin source S and memory area M, and areas with mappings in, out and onto themselves
fn genome() -> (GenomeStorageLite<F>, Ids) {
    genome_with(false)
}

/// [`genome`], and if `with_x` an area X as well, with mappings from power and B, to A and onto itself, and an input of the memory area
fn genome_with(with_x: bool) -> (GenomeStorageLite<F>, Ids) {
    genome_without_mappings(with_x, &[])
}

/// [`genome_with`] without some of the mappings between the interconnect areas, by their number: 0 A to B, 1 B to C, 2 C to itself, 3 D to A,
/// 4 C to A, 5 S to C
fn genome_without_mappings(with_x: bool, skipped: &[usize]) -> (GenomeStorageLite<F>, Ids) {
    let (builder, ids) = builder_without_mappings(with_x, skipped);
    (builder.export_as_storage_genome_lite(), ids)
}

/// [`genome_without_mappings`], before it is exported, so that a test can add to it
fn builder_without_mappings(with_x: bool, skipped: &[usize]) -> (GenomeBuilder<F>, Ids) {
    let mut builder = GenomeBuilder::<F>::init_void(
        GenomeObjectMetadata::new("Test genome".to_string(), String::new()),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let power = builder
        .add_cortical_area_with_spawning_request(
            GenomeObjectMetadata::new("Power".to_string(), String::new()),
            Default::default(),
            root,
            CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(()),
        )
        .unwrap();
    let add = |builder: &mut GenomeBuilder<F>, name: &str, number: u8, dimensions: [usize; 3]| {
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(GenomeObjectMetadata::new(name.to_string(), String::new()), Default::default(), region, id::<CSTProcessingInterconnect>(number), interconnect(dimensions))
            .unwrap()
    };
    let (a, b, c, d, e) = (add(&mut builder, "A", 1, [2, 2, 2]), add(&mut builder, "B", 2, [3, 1, 2]), add(&mut builder, "C", 3, [2, 2, 1]), add(&mut builder, "D", 4, [1, 1, 4]), add(&mut builder, "E", 5, [2, 3, 1]));
    let s = add(&mut builder, "S", 6, [2, 1, 2]);
    let twin = add(&mut builder, "Twin", 7, [2, 1, 2]);
    let memory = builder
        .add_cortical_area_with_neurogenesis_and_specific_id(
            GenomeObjectMetadata::new("Memory".to_string(), String::new()),
            Default::default(),
            region,
            id::<CSTProcessingMemory>(8),
            CSTProcessingMemory::new_default_spawning_request_for::<F, NMFeagiLegacyMemoryQuantStandard32Bit>(()).export_internal_neurogenesis(),
        )
        .unwrap();
    builder.add_memory_input(s, memory, Some(twin)).unwrap();
    builder.add_memory_input(a, memory, None).unwrap();

    let power_layout = <CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout();
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(power_layout, layout([2, 2, 2]), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(power, a, ConnectivityRuleIdentifier::AllToAll, SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
        .unwrap();
    let mappings = [
        (a, [2, 2, 2], b, [3, 1, 2]),
        (b, [3, 1, 2], c, [2, 2, 1]),
        (c, [2, 2, 1], c, [2, 2, 1]),
        (d, [1, 1, 4], a, [2, 2, 2]),
        (c, [2, 2, 1], a, [2, 2, 2]),
        (s, [2, 1, 2], c, [2, 2, 1]),
    ];
    for (number, (from, from_dimensions, to, to_dimensions)) in mappings.into_iter().enumerate() {
        if !skipped.contains(&number) {
            map_all_to_all(&mut builder, from, from_dimensions, to, to_dimensions);
        }
    }
    let x = id::<CSTProcessingInterconnect>(9);
    if with_x {
        add(&mut builder, "X", 9, [3, 2, 2]);
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(<CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout(), layout([3, 2, 2]), ()).unwrap().into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(power, x, ConnectivityRuleIdentifier::AllToAll, SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
            .unwrap();
        map_all_to_all(&mut builder, b, [3, 1, 2], x, [3, 2, 2]);
        map_all_to_all(&mut builder, x, [3, 2, 2], a, [2, 2, 2]);
        map_all_to_all(&mut builder, x, [3, 2, 2], x, [3, 2, 2]);
        builder.add_memory_input(x, memory, None).unwrap();
    }
    // Power is outside of Inner, so every area of it is a port, for the edits that connect them across its edge
    let mut ported = vec![a, b, c, d, e, s, memory];
    if with_x {
        ported.push(x);
    }
    builder.set_region_ports(region, RegionPorts::new(ported.clone(), ported, Vec::new())).unwrap();
    (builder, Ids { region, power, a, b, c, d, e, s, twin, memory, x })
}

//endregion

//region The brain

struct TestBrain {
    designer: GenomeDesigner<F>,
    processor: Processor,
    counts: Receiver<(usize, usize)>,
    fates: Sender<Fate>,
    steps: Receiver<()>,
    shapes: Receiver<String>,
    burst_starts: Receiver<Instant>,
    gates: Sender<ReadOutGate>,
    last_shape: String,
    last_counts: (usize, usize),
}

impl TestBrain {
    fn new(genome: GenomeStorageLite<F>) -> Self {
        Self::load(genome, None).unwrap()
    }

    /// Starts an engine that treats the genome as `fate` says while it loads, if given
    fn load(genome: GenomeStorageLite<F>, fate: Option<Fate>) -> Result<Self, LoadGenomeError<F>> {
        Self::load_limited(genome, fate, CPURayonBurstEngineInitParameters::default().most_bytes)
    }

    fn load_limited(genome: GenomeStorageLite<F>, fate: Option<Fate>, most_bytes: u64) -> Result<Self, LoadGenomeError<F>> {
        Self::load_storage(GenomeStorageLiteOrFull::Lite(genome), fate, most_bytes)
    }

    fn load_storage(genome: GenomeStorageLiteOrFull<F>, fate: Option<Fate>, most_bytes: u64) -> Result<Self, LoadGenomeError<F>> {
        let mut brain = Self::load_paused(genome, fate, most_bytes)?;
        block_on_thread(brain.designer.resume_connectome()).unwrap();
        Ok(brain)
    }

    /// Without a burst since it was loaded
    fn load_paused(genome: GenomeStorageLiteOrFull<F>, fate: Option<Fate>, most_bytes: u64) -> Result<Self, LoadGenomeError<F>> {
        let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
        let (counts_sender, counts) = channel();
        let (fates, fates_receiver) = channel();
        if let Some(fate) = fate {
            fates.send(fate).unwrap();
        }
        let (steps_sender, steps) = channel();
        let (shapes_sender, shapes) = channel();
        let (burst_starts_sender, burst_starts) = channel();
        let (gates, gates_receiver) = channel();
        let builder = NeuronProcessorSingleEngineWorkerBuilder::<F, (), CountingEngine> {
            initial_target_frequency: frequency,
            initial_visualization_frequency: frequency,
            engine_init_parameters: CountingEngineParameters { most_bytes, counts: counts_sender, fates: fates_receiver, steps: steps_sender, shapes: shapes_sender, burst_starts: burst_starts_sender, gates: gates_receiver },
            neuron_io: None,
        };
        let (_visualization, (requester, responder)) = builder.spawn_related_channel_pairs();
        let (processor, ()) = builder.build_worker(&FeagiStdThreadSpawner, ((), responder)).unwrap();
        let designer = block_on_thread(GenomeDesigner::new_from_lite_or_full(genome, requester))?;
        Ok(Self { designer, processor, counts, fates, steps, shapes, burst_starts, gates, last_shape: String::new(), last_counts: (0, 0) })
    }

    fn bursts(&mut self) -> u64 {
        match block_on_thread(self.designer.request_edit(ConnectomeEditQueryMetrics.into())).unwrap() {
            Resultant::QueryMetrics(metrics) => u64::from(metrics.0.bursts),
            _ => panic!("not metrics"),
        }
    }

    /// Makes the burst loop send its own time budget edit and waits, so a previously sent fate must survive for the genome manager's edit.
    fn let_the_loop_send_its_own_edit(&mut self) {
        block_on_thread(self.designer.set_target_frequency(TargetFrequency::new_from_frequency(900.0).unwrap())).unwrap();
        assert!(self.is_bursting());
    }

    /// Waits for three more bursts. Returns as soon as they ran: a busy computer can take seconds for them, as every
    /// test runs a brain of its own. The limit is only reached by a brain that does not burst
    fn is_bursting(&mut self) -> bool {
        let before = self.bursts();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(60) {
            if self.bursts() > before + 2 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    }

    /// What the engine holds, once it burst after the last edit
    fn engine_counts(&mut self) -> (usize, usize) {
        assert!(self.is_bursting(), "the engine does not burst");
        while let Ok(counts) = self.counts.try_recv() {
            self.last_counts = counts;
        }
        self.last_counts
    }

    /// How many steps that change the connectome reached the engine since this was last asked
    fn steps_sent(&mut self) -> usize {
        let mut steps = 0;
        while self.steps.try_recv().is_ok() {
            steps += 1;
        }
        steps
    }

    /// The connections the engine holds, once it burst after the last edit
    fn engine_shape(&mut self) -> String {
        assert!(self.is_bursting(), "the engine does not burst");
        while let Ok(shape) = self.shapes.try_recv() {
            self.last_shape = shape;
        }
        self.last_shape.clone()
    }

    /// What the genome says the engine holds: neurons and synapses
    fn genome_counts(&self) -> (usize, usize) {
        let mut neurons = 0;
        for (area, _) in self.designer.cortical_areas.values() {
            neurons += match area.neurogenesis.get_layout_cortical_context::<F>() {
                CorticalLayoutContextEnum::Voxel(dimensions) => dimensions.as_slice()[..3].iter().map(|side| side.quant_to_usize()).product::<usize>(),
                // A memory area holds as many as its layout says, whatever its dimensions are
                CorticalLayoutContextEnum::Linear(count) => count.quant_to_usize(),
            };
        }
        let mut synapses = 0;
        for (mapping, _) in self.designer.mappings_voxel_to_voxel.values() {
            for entry in mapping.get_mappings().values() {
                synapses += match entry.synapse_model_parameters() {
                    SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => generator.connectivity_rule().number_of_neuron_pairs().quant_to_usize(),
                    SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => generator.connectivity_rule().number_of_neuron_pairs().quant_to_usize(),
                };
            }
        }
        (neurons, synapses)
    }

    fn check_counts(&mut self) {
        let genome = self.genome_counts();
        assert_eq!(self.engine_counts(), genome, "neurons and synapses of the engine and of the genome");
    }

    fn delete(&mut self, areas: &[CorticalIdentifier]) -> Result<Vec<ModulatorID>, DeleteCorticalAreasError<F>> {
        block_on_thread(self.designer.delete_cortical_areas(areas))
    }

    fn resize(&mut self, area: &CorticalIdentifier, dimensions: [u32; 3]) -> Result<(), ResizeCorticalAreaError<F>> {
        block_on_thread(self.designer.resize_cortical_area(area, dimensions, None, None, None, ResizeMemories::Refuse)).map(|_| ())
    }

    fn start_of(&self, area: &CorticalIdentifier) -> usize {
        let CorticalAreaVisualizationContext::DimensionalVoxelIndex(start) = &self.designer.cortical_areas[area].1.visualization_array_read_start_index;
        start.quant_to_usize()
    }

    /// The areas in the order of the visualization
    fn areas_in_visualization_order(&self) -> Vec<CorticalIdentifier> {
        let mut areas: Vec<CorticalIdentifier> = self.designer.cortical_areas.keys().copied().collect();
        areas.sort_by_key(|area| (self.start_of(area), area.to_bytes()));
        areas
    }

    /// A brain that was only given the areas in the order the visualization has them gives each the start the edited brain
    /// gave it, as the engine decides where they go
    fn check_visualization(&mut self) {
        let areas = self.areas_in_visualization_order();
        // Only the areas the visualization has bytes for. A memory area has none
        let (genome, _) = genome_with_regions_only();
        let mut fresh = TestBrain::new(genome);
        let region = *fresh.designer.inner_brain_regions.keys().next().unwrap();
        for area in &areas {
            let (container, _) = &self.designer.cortical_areas[area];
            let copy = CorticalAreaContainer::new(
                container.metadata.clone(),
                container.positioning,
                region,
                container.neurogenesis.copy_neurogenesis_as_generator::<F>(),
                None,
                Vec::new(),
            );
            // Not the areas that only the genome of this test could give a place
            block_on_thread(fresh.designer.insert_cortical_area(*area, copy)).unwrap();
        }
        block_on_thread(fresh.designer.resume_connectome()).unwrap();
        for area in &areas {
            assert_eq!(self.start_of(area), fresh.start_of(area), "where the visualization of {area} starts");
        }
        fresh.stop();
    }

    fn stop(mut self) {
        let _ = block_on_thread(self.processor.stop());
        let _ = self.processor.join();
    }
}

/// A connection the engine refuses while a genome loads gives an error that names both areas and says why
#[test]
fn a_mapping_refused_while_loading_is_named() {
    let Err(error) = TestBrain::load(genome().0, Some(Fate::RefuseAddAfter(0))) else { panic!("the genome was loaded") };
    assert!(matches!(error, LoadGenomeError::Mapping { .. }), "{error:?}");
    let refusal = ConnectomeReshapeError::<F>::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }.to_string();
    let text = error.to_string();
    assert!(text.starts_with("The mapping from ") && text.ends_with(&refusal), "{text}");
}

/// An entry the engine refuses takes the entries of its mapping that were added before it away again
#[test]
fn a_refused_entry_takes_the_earlier_entries_of_its_mapping_away() {
    let (mut twice, ids) = builder_without_mappings(false, &[]);
    map_all_to_all(&mut twice, ids.a, [2, 2, 2], ids.b, [3, 1, 2]);
    let pair = CorticalMappingVoxelToVoxelIdentifier { source: ids.a, destination: ids.b };
    let mapping = twice.export_as_storage_genome_lite().mappings_voxel_to_voxel.remove(&pair).unwrap();
    let mapping = mapping.convert_synaptogenesis(GenesisDensityGeneratorOnly::synaptogenesis_into_storage_or_generator);

    let mut brain = TestBrain::new(genome_without_mappings(false, &[0]).0);
    let before = brain.engine_counts();
    brain.steps_sent();
    brain.fates.send(Fate::RefuseAddAfter(1)).unwrap();
    block_on_thread(brain.designer.insert_mapping_voxel_to_voxel(pair, mapping)).unwrap_err();
    block_on_thread(brain.designer.resume_connectome()).unwrap();
    // The first entry and its removal; the refused one never reaches the engine
    assert_eq!(brain.steps_sent(), 2);
    assert_eq!(brain.engine_counts(), before);
    brain.check_counts();
    brain.stop();
}

fn genome_with_regions_only() -> (GenomeStorageLite<F>, BrainRegionID) {
    let mut builder = GenomeBuilder::<F>::init_void(
        GenomeObjectMetadata::new("Fresh".to_string(), String::new()),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    (builder.export_as_storage_genome_lite(), region)
}

/// Everything the designer holds in maps, as text, in an order that does not depend on the maps
fn dump(designer: &GenomeDesigner<F>) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let mut areas: Vec<_> = designer.cortical_areas.iter().collect();
    areas.sort_by_key(|(id, _)| id.to_bytes());
    for (id, (container, context)) in areas {
        let mut incoming: Vec<_> = context.incoming_mappings.iter().map(|id| id.to_bytes()).collect();
        let mut outgoing: Vec<_> = context.outgoing_mappings.iter().map(|id| id.to_bytes()).collect();
        incoming.sort();
        outgoing.sort();
        let _ = writeln!(out, "area {id} {container:?} index {:?} start {:?} in {incoming:?} out {outgoing:?}", context.cortical_area_index, context.visualization_array_read_start_index.clone_as_text());
    }
    let mut mappings: Vec<_> = designer.mappings_voxel_to_voxel.iter().collect();
    mappings.sort_by_key(|(id, _)| (id.source.to_bytes(), id.destination.to_bytes()));
    for (id, (mapping, context)) in mappings {
        let mut entries: Vec<String> = mapping
            .get_mappings()
            .iter()
            .map(|(entry_id, entry)| format!("{entry_id:?} {:?} {:?} {:?} bundle {:?}", entry.connectivity_rule_id(), entry.synapse_model_parameters(), entry.modulators(), context.axon_bundle_indexes.get(entry_id)))
            .collect();
        entries.sort();
        let _ = writeln!(out, "mapping {id:?} {entries:?}");
    }
    let mut rules: Vec<_> = designer.connectivity_rules.iter().map(|(id, (_, context))| format!("{id:?} used {}", context.number_uses)).collect();
    rules.sort();
    let _ = writeln!(out, "rules {rules:?}");
    let mut inputs: Vec<_> = designer.memory_inputs.iter().map(|(id, input)| format!("{id:?} {input:?}")).collect();
    inputs.sort();
    let _ = writeln!(out, "memory inputs {inputs:?}");
    let mut modulators: Vec<_> = designer.modulators.iter().map(|(id, modulator)| format!("{id:?} {modulator:?}")).collect();
    modulators.sort();
    let _ = writeln!(out, "modulators {modulators:?}");
    let mut regions: Vec<String> = Vec::new();
    let mut contained = |name: String, context: &BrainRegionDesignerContext| {
        let mut areas: Vec<_> = context.contained_cortical_areas.iter().map(|id| id.to_bytes()).collect();
        areas.sort();
        regions.push(format!("{name} {areas:?}"));
    };
    contained("root".to_string(), &designer.root_brain_region.1);
    for (id, (_, context)) in &designer.inner_brain_regions {
        contained(format!("{id:?}"), context);
    }
    regions.sort();
    let _ = writeln!(out, "regions {regions:?}");
    let _ = writeln!(out, "counter {:?} damaged {} state paused {}", designer.visualization_change_counter, designer.is_engine_damaged, matches!(designer.state, DesignerGenomeState::Paused));
    out
}

trait StartAsText {
    fn clone_as_text(&self) -> String;
}

impl StartAsText for CorticalAreaVisualizationContext<F> {
    fn clone_as_text(&self) -> String {
        let CorticalAreaVisualizationContext::DimensionalVoxelIndex(start) = self;
        start.quant_to_usize().to_string()
    }
}

//endregion

//region Deleting

#[test]
fn deleting_an_area_takes_everything_that_names_it_with_it() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.check_counts();
    let uses_before = brain.designer.connectivity_rules[&ConnectivityRuleIdentifier::AllToAll].1.number_uses;

    // B has a mapping in from A and out to C
    brain.delete(&[ids.b]).unwrap();
    assert!(!brain.designer.cortical_areas.contains_key(&ids.b));
    assert!(brain.designer.mappings_voxel_to_voxel.keys().all(|mapping| mapping.source != ids.b && mapping.destination != ids.b));
    assert_eq!(brain.designer.connectivity_rules[&ConnectivityRuleIdentifier::AllToAll].1.number_uses, uses_before - 2);
    assert!(!brain.designer.cortical_areas[&ids.a].1.outgoing_mappings.contains(&ids.b));
    assert!(!brain.designer.cortical_areas[&ids.c].1.incoming_mappings.contains(&ids.b));
    // C still has mappings in from itself and from S
    assert!(brain.designer.cortical_areas[&ids.c].1.incoming_mappings.contains(&ids.c));
    assert!(!brain.designer.inner_brain_regions[&ids.region].1.contained_cortical_areas.contains(&ids.b));
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    brain.check_counts();
    brain.check_visualization();

    // Deleting it again says it is gone
    assert!(matches!(brain.delete(&[ids.b]), Err(DeleteCorticalAreasError::CorticalAreaNotFound(_))));
    brain.stop();
}

#[test]
fn deleting_an_area_connected_to_itself_and_deleting_the_first_and_the_last() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.delete(&[ids.c]).unwrap();
    brain.check_counts();
    brain.check_visualization();
    let first = *brain.areas_in_visualization_order().first().unwrap();
    let last = *brain.areas_in_visualization_order().last().unwrap();
    let to_delete: Vec<_> = [first, last].into_iter().filter(|area| !matches!(area, CorticalIdentifier::Foundation(_))).collect();
    brain.delete(&to_delete).unwrap();
    brain.check_counts();
    brain.check_visualization();
    brain.stop();
}

#[test]
fn deleting_a_source_takes_its_twin_and_keeps_the_input_of_the_other_source() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.delete(&[ids.s]).unwrap();
    assert!(!brain.designer.cortical_areas.contains_key(&ids.s) && !brain.designer.cortical_areas.contains_key(&ids.twin));
    assert_eq!(brain.designer.memory_inputs.len(), 1);
    // A still feeds the memory area
    assert!(brain.designer.cortical_areas[&ids.memory].1.incoming_mappings.contains(&ids.a));
    assert!(!brain.designer.cortical_areas[&ids.memory].1.incoming_mappings.contains(&ids.s));
    assert!(brain.designer.cortical_areas[&ids.memory].1.outgoing_mappings.is_empty());
    brain.check_counts();
    brain.check_visualization();
    brain.stop();
}

#[test]
fn deleting_a_memory_area_takes_its_twins_and_leaves_the_sources() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.delete(&[ids.memory]).unwrap();
    assert!(!brain.designer.cortical_areas.contains_key(&ids.memory) && !brain.designer.cortical_areas.contains_key(&ids.twin));
    assert!(brain.designer.cortical_areas.contains_key(&ids.s) && brain.designer.memory_inputs.is_empty());
    assert!(!brain.designer.cortical_areas[&ids.a].1.outgoing_mappings.contains(&ids.memory));
    // A still feeds B
    assert!(brain.designer.cortical_areas[&ids.a].1.outgoing_mappings.contains(&ids.b));
    brain.check_counts();
    brain.check_visualization();
    brain.stop();
}

#[test]
fn several_areas_are_deleted_in_one_pause_and_a_twin_with_its_owner_is_fine() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    // The twin first and twice, then its source: the same as the source alone
    brain.delete(&[ids.twin, ids.d, ids.twin, ids.s, ids.d]).unwrap();
    for area in [ids.twin, ids.d, ids.s] {
        assert!(!brain.designer.cortical_areas.contains_key(&area));
    }
    brain.check_counts();
    brain.check_visualization();
    brain.stop();
}

#[test]
fn every_refused_deletion_changes_nothing_and_leaves_the_engine_bursting() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let unknown = id::<CSTProcessingInterconnect>(99);
    brain.designer.note_areas_used_by_agent(7, vec![ids.e]);
    let before = dump(&brain.designer);
    let cases: Vec<(Vec<CorticalIdentifier>, &str)> = vec![
        (vec![], "EmptyList"),
        (vec![ids.d, unknown], "CorticalAreaNotFound"),
        (vec![ids.a, ids.power], "CoreAreaNotDeletable"),
        (vec![ids.a, ids.twin], "TwinBelongsToMemory"),
        (vec![ids.a, ids.e], "AreaUsedByAgent"),
    ];
    for (areas, name) in cases {
        let error = brain.delete(&areas).unwrap_err();
        assert!(format!("{error:?}").starts_with(name), "{areas:?} gave {error:?}, wanted {name}");
        assert_eq!(dump(&brain.designer), before, "{name} changed the genome");
        assert!(matches!(brain.designer.state, DesignerGenomeState::Running), "{name} left the engine paused");
    }
    assert!(brain.is_bursting());
    brain.check_counts();

    // Once released it can go
    brain.designer.release_areas_used_by_agent(7);
    brain.designer.release_areas_used_by_agent(8);
    brain.delete(&[ids.e]).unwrap();
    brain.stop();
}

/// Nothing puts back what a delete has detached
#[test]
fn a_removal_the_engine_refuses_after_the_area_was_detached_damages_the_connectome() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.fates.send(Fate::RefuseRemoval).unwrap();
    brain.let_the_loop_send_its_own_edit();
    let error = brain.delete(&[ids.d]).unwrap_err();
    assert!(matches!(error, DeleteCorticalAreasError::Connectome(_)), "{error:?}");
    assert!(brain.designer.is_engine_damaged());
    assert!(brain.designer.cortical_areas.contains_key(&ids.d));
    brain.stop();
}

//endregion

//region Deleting a mapping

impl TestBrain {
    fn delete_mapping(&mut self, from: CorticalIdentifier, to: CorticalIdentifier) -> Result<(), DeleteMappingError<F>> {
        block_on_thread(self.designer.delete_mapping(from, to))
    }

    fn has_mapping(&self, from: CorticalIdentifier, to: CorticalIdentifier) -> bool {
        self.designer.mappings_voxel_to_voxel.contains_key(&CorticalMappingVoxelToVoxelIdentifier { source: from, destination: to })
    }
}

#[test]
fn deleting_a_mapping_takes_the_pair_its_uses_and_its_connection_notes_and_frees_the_engine_bundle() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.check_counts();
    let uses_before = brain.designer.connectivity_rules[&ConnectivityRuleIdentifier::AllToAll].1.number_uses;
    let pair = CorticalMappingVoxelToVoxelIdentifier { source: ids.a, destination: ids.b };
    let old_bundle = *brain.designer.mappings_voxel_to_voxel[&pair].1.axon_bundle_indexes.values().next().unwrap();

    brain.delete_mapping(ids.a, ids.b).unwrap();
    assert!(!brain.has_mapping(ids.a, ids.b));
    assert_eq!(brain.designer.connectivity_rules[&ConnectivityRuleIdentifier::AllToAll].1.number_uses, uses_before - 1);
    assert!(!brain.designer.cortical_areas[&ids.a].1.outgoing_mappings.contains(&ids.b));
    assert!(!brain.designer.cortical_areas[&ids.b].1.incoming_mappings.contains(&ids.a));
    // What else connects them stays, and the other mappings of both areas are still there
    assert!(brain.designer.cortical_areas[&ids.b].1.outgoing_mappings.contains(&ids.c));
    assert!(brain.designer.cortical_areas[&ids.a].1.incoming_mappings.contains(&ids.d));
    assert!(brain.has_mapping(ids.b, ids.c) && brain.has_mapping(ids.d, ids.a));
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    brain.check_counts();
    brain.check_visualization();

    // The engine freed the axon bundle: the next one made takes its slot
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([2, 2, 2]), layout([3, 1, 2]), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    let data: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<F>> = SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into();
    let entry = MappingEntryID::new_random();
    let mapping = CorticalMappingVoxelToVoxelContainer::new(HashMap::from([(entry, CorticalMappingEntryContainer::new(ConnectivityRuleIdentifier::AllToAll, data, SynapticDelay::SHORTEST, Vec::new()))]));
    block_on_thread(brain.designer.insert_mapping_voxel_to_voxel(pair, mapping)).unwrap();
    block_on_thread(brain.designer.resume_connectome()).unwrap();
    assert_eq!(*brain.designer.mappings_voxel_to_voxel[&pair].1.axon_bundle_indexes.values().next().unwrap(), old_bundle);
    brain.check_counts();
    brain.stop();
}

#[test]
fn deleting_a_mapping_of_an_area_onto_itself_and_one_of_two_that_connect_a_pair() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.delete_mapping(ids.c, ids.c).unwrap();
    assert!(!brain.designer.cortical_areas[&ids.c].1.incoming_mappings.contains(&ids.c));
    assert!(!brain.designer.cortical_areas[&ids.c].1.outgoing_mappings.contains(&ids.c));
    // C still has its inputs from B and S, and its output to A
    assert!(brain.designer.cortical_areas[&ids.c].1.incoming_mappings.contains(&ids.b));
    assert!(brain.designer.cortical_areas[&ids.c].1.incoming_mappings.contains(&ids.s));
    assert!(brain.designer.cortical_areas[&ids.c].1.outgoing_mappings.contains(&ids.a));
    brain.check_counts();
    // From the power area, and the oldest
    brain.delete_mapping(ids.power, ids.a).unwrap();
    brain.check_counts();
    brain.check_visualization();
    brain.stop();
}

#[test]
fn a_pair_without_a_mapping_is_left_as_it_is_and_the_refusals_change_nothing() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let unknown = id::<CSTProcessingInterconnect>(99);
    let before = dump(&brain.designer);
    // No mapping, as in the old core, which replaced the rules of the pair by none
    brain.delete_mapping(ids.d, ids.e).unwrap();
    brain.delete_mapping(ids.a, ids.a).unwrap();
    assert_eq!(dump(&brain.designer), before);
    // The playback of a twin only goes with its memory input
    let cases: Vec<(CorticalIdentifier, CorticalIdentifier, &str)> = vec![
        (ids.a, unknown, "CorticalAreaNotFound"),
        (unknown, ids.a, "CorticalAreaNotFound"),
        (ids.memory, ids.twin, "MemoryInputNotEditable"),
    ];
    for (from, to, name) in cases {
        let error = brain.delete_mapping(from, to).unwrap_err();
        assert!(format!("{error:?}").starts_with(name), "{error:?}, wanted {name}");
        assert_eq!(dump(&brain.designer), before, "{name} changed the genome");
        assert!(matches!(brain.designer.state, DesignerGenomeState::Running), "{name} left the engine paused");
    }
    assert!(brain.is_bursting());
    brain.check_counts();
    brain.stop();
}

//region Memory inputs

impl TestBrain {
    fn create_memory_input(&mut self, source: CorticalIdentifier, memory: CorticalIdentifier) -> Result<bool, CreateMemoryInputError<F>> {
        block_on_thread(self.designer.create_memory_input(source, memory, None))
    }

    fn twin_of(&self, source: CorticalIdentifier, memory: CorticalIdentifier) -> Option<CorticalIdentifier> {
        self.designer.memory_inputs[&CorticalMappingMemoryInputIdentifier { source, memory }].twin
    }
}

#[test]
fn a_memory_input_is_made_with_its_twin_and_goes_with_it() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let areas_before = brain.designer.cortical_areas.len();
    assert!(brain.create_memory_input(ids.b, ids.memory).unwrap());
    let twin = brain.twin_of(ids.b, ids.memory).unwrap();
    assert_eq!(brain.designer.cortical_areas.len(), areas_before + 1);
    let (source, source_context) = &brain.designer.cortical_areas[&ids.b];
    let (copy, copy_context) = &brain.designer.cortical_areas[&twin];
    assert_eq!(copy.metadata.name, "B_twin");
    assert_eq!(copy.parent_region, source.parent_region);
    // B is 3 wide, and a quarter of that is rounded up
    assert_eq!(copy.positioning.position_3d.as_slice()[0], source.positioning.position_3d.as_slice()[0] + 4);
    assert!(source_context.outgoing_mappings.contains(&ids.memory));
    assert!(copy_context.incoming_mappings.contains(&ids.memory));
    brain.check_counts();
    brain.check_visualization();

    // Asked again, nothing is made
    let before = dump(&brain.designer);
    assert!(!brain.create_memory_input(ids.b, ids.memory).unwrap());
    assert_eq!(dump(&brain.designer), before);

    brain.delete_mapping(ids.b, ids.memory).unwrap();
    assert!(!brain.designer.cortical_areas.contains_key(&twin));
    assert_eq!(brain.designer.cortical_areas.len(), areas_before);
    assert!(!brain.designer.cortical_areas[&ids.b].1.outgoing_mappings.contains(&ids.memory));
    assert!(!brain.designer.cortical_areas[&ids.memory].1.incoming_mappings.contains(&ids.b));
    // An input without a twin, and one from the genome with its twin
    brain.delete_mapping(ids.a, ids.memory).unwrap();
    brain.delete_mapping(ids.s, ids.memory).unwrap();
    assert!(brain.designer.memory_inputs.is_empty());
    assert!(!brain.designer.cortical_areas.contains_key(&ids.twin));
    assert!(brain.is_bursting());
    brain.check_counts();
    brain.check_visualization();
    brain.stop();
}

#[test]
fn a_refused_memory_input_changes_nothing() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let unknown = id::<CSTProcessingInterconnect>(99);
    let before = dump(&brain.designer);
    for (source, memory, name) in [
        (unknown, ids.memory, "CorticalAreaNotFound"),
        (ids.b, unknown, "CorticalAreaNotFound"),
        (ids.b, ids.c, "DestinationNotMemory"),
        (ids.memory, ids.memory, "OwnSource"),
    ] {
        let error = brain.create_memory_input(source, memory).unwrap_err();
        assert!(format!("{error:?}").starts_with(name), "{error:?}, wanted {name}");
        assert_eq!(dump(&brain.designer), before, "{name} changed the genome");
    }

    // The twin and the input are in the connectome when it refuses the playback. Both go again
    let without_counter = |brain: &TestBrain| dump(&brain.designer).lines().filter(|line| !line.starts_with("counter")).map(str::to_string).collect::<Vec<_>>();
    let before = without_counter(&brain);
    brain.fates.send(Fate::RefuseReplayAdd).unwrap();
    brain.let_the_loop_send_its_own_edit();
    let error = brain.create_memory_input(ids.b, ids.memory).unwrap_err();
    assert!(matches!(error, CreateMemoryInputError::InputRefused(_)), "{error:?}");
    assert!(!brain.designer.is_engine_damaged());
    assert_eq!(without_counter(&brain), before);
    assert!(brain.is_bursting());
    brain.check_counts();
    brain.check_visualization();
    assert!(brain.create_memory_input(ids.b, ids.memory).unwrap());
    brain.stop();
}

#[test]
fn a_twin_in_use_keeps_its_memory_input() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.designer.note_areas_used_by_agent(7, vec![ids.twin]);
    let before = dump(&brain.designer);
    let error = brain.delete_mapping(ids.s, ids.memory).unwrap_err();
    assert!(matches!(error, DeleteMappingError::TwinUsedByAgent(_)), "{error:?}");
    assert_eq!(dump(&brain.designer), before);
    brain.designer.release_areas_used_by_agent(7);
    brain.delete_mapping(ids.s, ids.memory).unwrap();
    brain.check_counts();
    brain.stop();
}

//endregion

#[test]
fn a_bundle_the_engine_refuses_to_remove_refuses_the_deletion_and_changes_nothing() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let before = dump(&brain.designer);
    brain.fates.send(Fate::RefuseBundleRemoval).unwrap();
    brain.let_the_loop_send_its_own_edit();
    let error = brain.delete_mapping(ids.b, ids.c).unwrap_err();
    assert!(matches!(error, DeleteMappingError::EngineRefusedRemoval { .. }), "{error:?}");
    assert_eq!(dump(&brain.designer), before);
    assert!(brain.is_bursting());
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    // Asked again, the engine has no objection
    brain.delete_mapping(ids.b, ids.c).unwrap();
    assert!(!brain.has_mapping(ids.b, ids.c));
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_corrupted_connectome_refuses_the_deletion_of_a_mapping_from_then_on() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.fates.send(Fate::Corrupt).unwrap();
    brain.let_the_loop_send_its_own_edit();
    assert!(matches!(brain.delete_mapping(ids.b, ids.c), Err(DeleteMappingError::Connectome(_))));
    assert!(brain.designer.is_engine_damaged());
    let before = dump(&brain.designer);
    assert!(matches!(brain.delete_mapping(ids.a, ids.b), Err(DeleteMappingError::EngineDamaged)));
    assert_eq!(dump(&brain.designer), before);
    brain.stop();
}

//endregion

//region Resizing

#[test]
fn resizing_makes_the_neurons_and_every_mapping_of_the_area_again() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    for dimensions in [[4, 3, 2], [1, 1, 1], [2, 2, 2], [5, 1, 1]] {
        // C has mappings in, out and onto itself
        brain.resize(&ids.c, dimensions).unwrap();
        brain.check_counts();
        brain.check_visualization();
        let (area, _) = &brain.designer.cortical_areas[&ids.c];
        let CorticalLayoutContextEnum::Voxel(layout) = area.neurogenesis.get_layout_cortical_context::<F>() else { panic!("not voxels") };
        assert_eq!([0, 1, 2].map(|axis| layout.as_slice()[axis].quant_to_u32_unchecked()), dimensions);
        assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    }
    // The area is the last in the visualization, and the others are as they were in order
    assert_eq!(*brain.areas_in_visualization_order().last().unwrap(), ids.c);
    brain.stop();
}

#[test]
fn resizing_the_first_area_and_an_area_without_mappings() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let first = brain.areas_in_visualization_order().into_iter().find(|area| [ids.b, ids.c, ids.d].contains(area)).unwrap();
    brain.resize(&first, [3, 3, 3]).unwrap();
    brain.check_counts();
    brain.check_visualization();
    brain.resize(&ids.e, [1, 2, 9]).unwrap();
    brain.check_counts();
    brain.check_visualization();
    brain.stop();
}

#[test]
fn resizing_to_the_same_size_does_nothing_even_for_an_area_that_can_not_be_resized() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let before = dump(&brain.designer);
    let bursts = brain.bursts();
    brain.resize(&ids.c, [2, 2, 1]).unwrap();
    // A core area, with the size it has
    brain.resize(&ids.power, [1, 1, 1]).unwrap();
    assert_eq!(dump(&brain.designer), before);
    assert!(brain.bursts() >= bursts);
    assert!(brain.is_bursting());
    brain.stop();
}

#[test]
fn a_source_is_resized_with_all_its_twins_and_every_memory_area_that_hangs_on_it_forgets() {
    // The twin of S is watched too and has a twin itself, another memory area watches the first, and S and its twin are connected
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    let add = |builder: &mut GenomeBuilder<F>, name: &str, id, neurogenesis| {
        builder.add_cortical_area_with_neurogenesis_and_specific_id(GenomeObjectMetadata::new(name.to_string(), String::new()), Default::default(), ids.region, id, neurogenesis).unwrap()
    };
    let memory = || CSTProcessingMemory::new_default_spawning_request_for::<F, NMFeagiLegacyMemoryQuantStandard32Bit>(()).export_internal_neurogenesis();
    let of_twin = add(&mut builder, "Of the twin", id::<CSTProcessingMemory>(20), memory());
    let of_memory = add(&mut builder, "Of the memory", id::<CSTProcessingMemory>(21), memory());
    let apart = add(&mut builder, "Apart", id::<CSTProcessingMemory>(22), memory());
    let second_twin = add(&mut builder, "Second twin", id::<CSTProcessingInterconnect>(23), interconnect([2, 1, 2]));
    builder.add_memory_input(ids.twin, of_twin, Some(second_twin)).unwrap();
    builder.add_memory_input(ids.memory, of_memory, None).unwrap();
    builder.add_memory_input(ids.b, apart, None).unwrap();
    map_all_to_all(&mut builder, ids.s, [2, 1, 2], ids.twin, [2, 1, 2]);
    map_all_to_all(&mut builder, ids.twin, [2, 1, 2], ids.s, [2, 1, 2]);
    map_all_to_all(&mut builder, second_twin, [2, 1, 2], ids.d, [1, 1, 4]);
    let mut brain = TestBrain::new(builder.export_as_storage_genome_lite());

    let before = dump(&brain.designer);
    assert!(matches!(brain.resize(&ids.s, [3, 1, 2]), Err(ResizeCorticalAreaError::ResizeForgetsMemories(id)) if id == ids.s));
    assert_eq!(dump(&brain.designer), before);
    let named = brain.designer.memories_forgotten_with(&ids.s);
    assert_eq!(named[0].memory, ids.memory, "the one that watches the area itself comes first");
    let named: HashMap<CorticalIdentifier, (Option<CorticalIdentifier>, bool)> = named.into_iter().map(|area| (area.memory, (area.twin, area.learned_directly))).collect();
    assert_eq!(named, HashMap::from([(ids.memory, (Some(ids.twin), true)), (of_twin, (Some(second_twin), false)), (of_memory, (None, false))]));

    for dimensions in [[3, 1, 2], [1, 1, 1], [2, 2, 2]] {
        let resized = block_on_thread(brain.designer.resize_cortical_area(&ids.s, dimensions, None, None, None, ResizeMemories::Forget)).unwrap();
        assert_eq!(resized.twins, [ids.twin, second_twin]);
        let mut forgotten: Vec<CorticalIdentifier> = resized.forgotten.iter().map(|(memory, _)| *memory).collect();
        let mut wanted = vec![ids.memory, of_twin, of_memory];
        for list in [&mut forgotten, &mut wanted] {
            list.sort_by_key(|id| id.to_string());
        }
        assert_eq!(forgotten, wanted);
        for area in [ids.s, ids.twin, second_twin] {
            let CorticalLayoutContextEnum::Voxel(layout) = brain.designer.cortical_areas[&area].0.neurogenesis.get_layout_cortical_context::<F>() else { panic!("not voxels") };
            assert_eq!([0, 1, 2].map(|axis| layout.as_slice()[axis].quant_to_u32_unchecked()), dimensions);
        }
        brain.check_counts();
        brain.check_visualization();
        assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    }
    brain.steps_sent();

    // Something connected to the brain uses a twin, so the source stays as well
    brain.designer.note_areas_used_by_agent(3, vec![second_twin]);
    let before = dump(&brain.designer);
    let error = block_on_thread(brain.designer.resize_cortical_area(&ids.s, [3, 1, 2], None, None, None, ResizeMemories::Forget)).unwrap_err();
    assert!(matches!(error, ResizeCorticalAreaError::AreaUsedByAgent(area) if area == second_twin), "{error:?}");
    assert_eq!(dump(&brain.designer), before, "nothing of the chain changed");
    assert_eq!(brain.steps_sent(), 0, "nothing was forgotten");
    brain.stop();
}

#[test]
fn every_refused_resize_changes_nothing_and_leaves_the_engine_bursting() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.designer.note_areas_used_by_agent(3, vec![ids.d]);
    let before = dump(&brain.designer);
    let cases: Vec<(CorticalIdentifier, [u32; 3], &str)> = vec![
        (id::<CSTProcessingInterconnect>(99), [2, 2, 2], "CorticalAreaNotFound"),
        (ids.power, [2, 2, 2], "CoreAreaNotResizable"),
        (ids.memory, [2, 2, 2], "ResizeAreaFeedsMemory"),
        (ids.s, [3, 3, 3], "ResizeForgetsMemories"),
        (ids.twin, [3, 3, 3], "ResizeAreaFeedsMemory"),
        (ids.d, [3, 3, 3], "AreaUsedByAgent"),
        (ids.c, [0, 2, 2], "InvalidDimensions"),
        (ids.c, [2, 0, 2], "InvalidDimensions"),
        (ids.c, [u32::MAX, u32::MAX, 2], "InvalidDimensions"),
    ];
    for (area, dimensions, name) in cases {
        let error = brain.resize(&area, dimensions).unwrap_err();
        assert!(format!("{error:?}").starts_with(name), "{dimensions:?} gave {error:?}, wanted {name}");
        assert_eq!(dump(&brain.designer), before, "{name} changed the genome");
        assert!(matches!(brain.designer.state, DesignerGenomeState::Running), "{name} left the engine paused");
    }
    let error = block_on_thread(brain.designer.resize_cortical_area(&ids.c, [3, 3, 3], None, Some(2), None, ResizeMemories::Forget)).unwrap_err();
    assert!(matches!(error, ResizeCorticalAreaError::DensityNotSupported));
    assert_eq!(dump(&brain.designer), before);
    // The connectome says it would be too large: an area with no mappings, so only the neurons count
    let error = brain.resize(&ids.e, [2000, 2000, 1000]).unwrap_err();
    assert!(
        matches!(&error, ResizeCorticalAreaError::Connectome(GenomeConnectomeEditError::Edit(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { .. })))),
        "{error:?}"
    );
    assert_eq!(dump(&brain.designer), before);
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    assert!(brain.is_bursting());
    brain.check_counts();
    brain.stop();
}

/// The mappings as the designer records them, their axon bundles included, and the memory inputs
fn connection_records(designer: &GenomeDesigner<F>) -> String {
    dump(designer).lines().filter(|line| line.starts_with("mapping ") || line.starts_with("memory inputs ")).collect::<Vec<_>>().join("\n")
}

/// The smallest limit the brain loads with, so that next to nothing can be added to it
fn smallest_limit(stored: impl Fn() -> GenomeStorageLite<F>) -> u64 {
    let (mut refused, mut loaded) = (0u64, CPURayonBurstEngineInitParameters::default().most_bytes);
    while loaded - refused > 1 {
        let limit = refused + (loaded - refused) / 2;
        match TestBrain::load_limited(stored(), None, limit) {
            Ok(brain) => {
                brain.stop();
                loaded = limit;
            }
            Err(_) => refused = limit,
        }
    }
    loaded
}

/// Interconnect areas of these sizes, and all to all mappings between them by their place in the list, made in the order given
fn chain_genome(sizes: &[usize], mappings: &[(usize, usize)], delay: SynapticDelay) -> (GenomeStorageLite<F>, Vec<CorticalIdentifier>) {
    let mut builder = GenomeBuilder::<F>::init_void(
        GenomeObjectMetadata::new("Test genome".to_string(), String::new()),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let areas: Vec<CorticalIdentifier> = sizes
        .iter()
        .zip(1u8..)
        .map(|(size, number)| {
            builder
                .add_cortical_area_with_neurogenesis_and_specific_id(GenomeObjectMetadata::new(format!("Area {number}"), String::new()), Default::default(), region, id::<CSTProcessingInterconnect>(number), interconnect([1, 1, *size]))
                .unwrap()
        })
        .collect();
    for (from, to) in mappings {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([1, 1, sizes[*from]]), layout([1, 1, sizes[*to]]), ()).unwrap().into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(areas[*from], areas[*to], ConnectivityRuleIdentifier::AllToAll, SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(), None, delay)
            .unwrap();
    }
    (builder.export_as_storage_genome_lite(), areas)
}

/// The resize is refused for memory, and neither the genome nor the engine has changed
fn assert_refused_for_memory(brain: &mut TestBrain, area: &CorticalIdentifier, dimensions: [u32; 3]) {
    let (genome_before, engine_before) = (dump(&brain.designer), brain.engine_shape());
    let error = brain.resize(area, dimensions).unwrap_err();
    assert!(
        matches!(&error, ResizeCorticalAreaError::Connectome(GenomeConnectomeEditError::Edit(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { .. })))),
        "{error:?}"
    );
    assert_eq!(dump(&brain.designer), genome_before);
    assert_eq!(brain.engine_shape(), engine_before);
    assert!(!brain.designer.is_engine_damaged());
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    assert!(brain.is_bursting());
    brain.check_counts();
}

#[test]
fn at_the_memory_limit_a_resize_is_refused_also_a_smaller_one() {
    let limit = smallest_limit(|| genome().0);
    let (stored, ids) = genome();
    let mut brain = TestBrain::load_limited(stored, None, limit).unwrap();
    assert_refused_for_memory(&mut brain, &ids.c, [3, 2, 1]);
    assert_refused_for_memory(&mut brain, &ids.c, [1, 1, 1]);
    brain.stop();
}

#[test]
fn at_the_memory_limit_a_shrink_next_to_a_delayed_mapping_leaves_the_brain_as_it_was() {
    let stored = || chain_genome(&[20, 200], &[(0, 1)], SynapticDelay::new(3).unwrap());
    let limit = smallest_limit(|| stored().0);
    let (genome, areas) = stored();
    let mut brain = TestBrain::load_limited(genome, None, limit).unwrap();
    assert_refused_for_memory(&mut brain, &areas[0], [1, 1, 19]);
    brain.stop();
}

#[test]
fn at_the_memory_limit_a_shrink_that_leaves_holes_behind_leaves_the_brain_as_it_was() {
    // The fourth area's input mapping and output mapping are taken off and added again, with one between them that stays
    let stored = || chain_genome(&[30, 1, 10, 20, 10], &[(0, 3), (1, 4), (3, 2)], SynapticDelay::SHORTEST);
    let limit = smallest_limit(|| stored().0);
    let (genome, areas) = stored();
    let mut brain = TestBrain::load_limited(genome, None, limit).unwrap();
    assert_refused_for_memory(&mut brain, &areas[3], [1, 1, 19]);
    brain.stop();
}

#[test]
fn a_resize_the_engine_refuses_part_way_goes_back_to_the_old_size() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let records = connection_records(&brain.designer);
    brain.check_counts();
    // C at its mapping entries, A at its own after its memory input, and S at the playback of its memory input
    for (area, fate) in [(ids.c, Fate::RefuseAddAfter(0)), (ids.a, Fate::RefuseAddAfter(0)), (ids.s, Fate::RefuseReplayAdd)] {
        brain.fates.send(fate).unwrap();
        let error = block_on_thread(brain.designer.resize_cortical_area(&area, [3, 3, 3], None, None, None, ResizeMemories::Forget)).unwrap_err();
        assert!(matches!(error, ResizeCorticalAreaError::TakenBack(_)), "{error:?}");
        assert!(!brain.designer.is_engine_damaged());
        assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
        brain.check_counts();
        brain.check_visualization();
        assert_eq!(connection_records(&brain.designer), records);
    }
    brain.resize(&ids.c, [3, 3, 3]).unwrap();
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_resize_that_can_not_go_back_damages_the_connectome() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    // One for the resize, and one for the way back
    brain.fates.send(Fate::RefuseAddAfter(0)).unwrap();
    brain.fates.send(Fate::RefuseAddAfter(0)).unwrap();
    assert!(matches!(brain.resize(&ids.c, [3, 3, 3]), Err(ResizeCorticalAreaError::NotTakenBack(_))));
    assert!(brain.designer.is_engine_damaged());
    brain.stop();
}

//endregion

//region Damage and pauses

#[test]
fn a_corrupted_connectome_refuses_every_edit_and_resume_from_then_on() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.fates.send(Fate::Corrupt).unwrap();
    brain.let_the_loop_send_its_own_edit();
    // The check of the connectome is the first edit sent, and the corruption is found there
    assert!(matches!(brain.delete(&[ids.e]), Err(DeleteCorticalAreasError::Connectome(_))));
    assert!(brain.designer.is_engine_damaged());
    let before = dump(&brain.designer);
    assert!(matches!(brain.delete(&[ids.d]), Err(DeleteCorticalAreasError::EngineDamaged)));
    assert!(matches!(brain.resize(&ids.c, [3, 3, 3]), Err(ResizeCorticalAreaError::EngineDamaged)));
    assert!(matches!(block_on_thread(brain.designer.resume_connectome()), Err(GenomeConnectomeEditError::EngineDamaged)));
    let properties = brain.designer.get_editable_cortical_properties(&ids.a).unwrap();
    assert!(matches!(block_on_thread(brain.designer.set_editable_cortical_properties(&ids.a, properties, ResizeMemories::Refuse)), Err(SetCorticalPropertiesError::Connectome(GenomeConnectomeEditError::EngineDamaged))));
    let request = CSTProcessingInterconnect::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(());
    let created = block_on_thread(brain.designer.create_cortical_area(GenomeObjectMetadata::new("New".to_string(), String::new()), Default::default(), ids.region, request, None));
    assert!(matches!(created, Err(CreateCorticalAreaError::Connectome(GenomeConnectomeEditError::EngineDamaged))));
    assert_eq!(dump(&brain.designer), before);
    brain.stop();
}

#[test]
fn a_lost_reply_damages_the_connectome() {
    let (genome, ids) = genome();
    let TestBrain { mut designer, mut processor, .. } = TestBrain::new(genome);
    // The engine is gone, so nobody answers
    block_on_thread(processor.stop()).unwrap();
    processor.join().unwrap();
    assert!(block_on_thread(designer.delete_cortical_areas(&[ids.e])).is_err());
    assert!(designer.is_engine_damaged());
    assert!(matches!(block_on_thread(designer.delete_cortical_areas(&[ids.d])), Err(DeleteCorticalAreasError::EngineDamaged)));
}

#[test]
fn a_reset_that_fails_partway_leaves_the_brain_running() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.fates.send(Fate::RefuseResetAfter(1)).unwrap();
    let failed = block_on_thread(brain.designer.reset_areas(&[ids.c, ids.d, ids.e]));
    assert!(matches!(failed, Err(AreaResetError::Connectome(_))), "{failed:?}");
    assert!(!brain.designer.is_engine_damaged());
    assert!(brain.is_bursting());
    // More areas than are sent ahead of their answers, the same area each time, as it is reset every time
    let many = [ids.c; 30];
    let counts = block_on_thread(brain.designer.reset_areas(&many)).unwrap();
    assert_eq!(counts, [counts[0]; 30]);
    // A failure in a later batch is heard of too, and no answer is left behind for the next call
    brain.fates.send(Fate::RefuseResetAfter(20)).unwrap();
    assert!(block_on_thread(brain.designer.reset_areas(&many)).is_err());
    assert!(!brain.designer.is_engine_damaged());
    assert!(brain.is_bursting());
    assert_eq!(block_on_thread(brain.designer.reset_areas(&many)).unwrap(), counts);
    brain.stop();
}

#[test]
fn a_reset_leaves_a_paused_brain_paused_and_a_damaged_one_refuses_it() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    block_on_thread(brain.designer.hold_connectome()).unwrap();
    block_on_thread(brain.designer.reset_areas(&[ids.c])).unwrap();
    assert!(matches!(brain.designer.state, DesignerGenomeState::Paused));
    block_on_thread(brain.designer.resume_connectome()).unwrap();
    brain.fates.send(Fate::Corrupt).unwrap();
    brain.let_the_loop_send_its_own_edit();
    assert!(matches!(block_on_thread(brain.designer.reset_areas(&[ids.c])), Err(AreaResetError::Connectome(_))));
    assert!(brain.designer.is_engine_damaged());
    assert!(matches!(block_on_thread(brain.designer.reset_areas(&[ids.c])), Err(AreaResetError::EngineDamaged)));
    brain.stop();
}

#[test]
fn a_reset_that_damages_the_connectome_among_others_sent_ahead_leaves_the_brain_paused() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.fates.send(Fate::Corrupt).unwrap();
    brain.let_the_loop_send_its_own_edit();
    assert!(matches!(block_on_thread(brain.designer.reset_areas(&[ids.c, ids.d, ids.e])), Err(AreaResetError::Connectome(_))));
    assert!(brain.designer.is_engine_damaged());
    assert!(matches!(brain.designer.state, DesignerGenomeState::Paused));
    assert!(matches!(block_on_thread(brain.designer.reset_areas(&[ids.c])), Err(AreaResetError::EngineDamaged)));
    brain.stop();
}

#[test]
fn an_edit_resumes_only_what_it_paused() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    // Paused before the edit, by whoever paused it
    match block_on_thread(brain.designer.send(NeuralProcessingUnitRequest::Pause)).unwrap() {
        NeuralProcessingUnitResultant::Paused => {}
        _ => panic!("not paused"),
    }
    brain.designer.state = DesignerGenomeState::Paused;
    brain.delete(&[ids.e]).unwrap();
    brain.resize(&ids.c, [3, 3, 3]).unwrap();
    assert!(matches!(brain.designer.state, DesignerGenomeState::Paused));
    let bursts = brain.bursts();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(brain.bursts(), bursts, "an edit resumed a brain that was paused before it");

    // Resumed by whoever paused it, and then an edit goes as usual
    block_on_thread(brain.designer.resume_connectome()).unwrap();
    assert!(brain.is_bursting());
    brain.delete(&[ids.d]).unwrap();
    assert!(brain.is_bursting());
    brain.stop();
}

//endregion

//region Fires

use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use std::collections::BTreeSet;

type FiringEngine = CPURayonBurstEngine<F, BurstEngineVisualizationFull<F, AllocVisualizationTransmitter<F>>>;

/// The designer on a stand in connectome that hands every edit to an engine the test owns, so the test runs the bursts itself
struct OwnedEngine {
    designer: GenomeDesigner<F>,
    engine: std::thread::JoinHandle<FiringEngine>,
    frames: AllocVisualizationReceiver<F>,
    /// True for every pause and false for every resume that reaches the connectome
    holds: std::sync::mpsc::Receiver<bool>,
}

impl OwnedEngine {
    fn new(genome: GenomeStorageLite<F>) -> Self {
        Self::answering_resumes(genome, usize::MAX)
    }

    /// The connectome answers this many resumes, the one after loading included, and then something else
    fn answering_resumes(genome: GenomeStorageLite<F>, resumes: usize) -> Self {
        Self::failing(genome, resumes, false)
    }

    /// As [`Self::answering_resumes`], and with `refuses_areas` no area can be added
    fn failing(genome: GenomeStorageLite<F>, mut resumes: usize, refuses_areas: bool) -> Self {
        let (transmitter, frames) = FeagiChannelAllocBuilder::create_channels(2);
        let mut engine = block_on_thread(<FiringEngine as BurstEngine<F, BurstEngineVisualizationFull<F, AllocVisualizationTransmitter<F>>>>::init_burst_engine(
            CPURayonBurstEngineInitParameters::default(),
            BurstEngineIndex(0),
            transmitter,
        ))
        .unwrap();
        let (requester, responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
        let (held, holds) = channel();
        let engine = std::thread::spawn(move || {
            while block_on_thread(responder.async_process_next(async |request| match request {
                NeuralProcessingUnitRequest::Nothing => NeuralProcessingUnitResultant::Nothing,
                NeuralProcessingUnitRequest::BurstRate(_) => NeuralProcessingUnitResultant::BurstRate,
                NeuralProcessingUnitRequest::VisualizationRate(_) => NeuralProcessingUnitResultant::VisualizationRate,
                NeuralProcessingUnitRequest::Pause => {
                    let _ = held.send(true);
                    NeuralProcessingUnitResultant::Paused
                }
                NeuralProcessingUnitRequest::Resume => {
                    let _ = held.send(false);
                    if resumes == 0 {
                        return NeuralProcessingUnitResultant::Nothing;
                    }
                    resumes -= 1;
                    NeuralProcessingUnitResultant::Resumed
                }
                NeuralProcessingUnitRequest::ConnectomeEdit(index, edit) => {
                    // Not while the genome loads, which ends with the first resume
                    let is_refused = refuses_areas && resumes == 0 && matches!(edit, ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaAdd(_)));
                    let result = if is_refused {
                        Err(EditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: 2, most_bytes: 1 }))
                    } else {
                        engine.run_connectome_edit(edit).await
                    };
                    NeuralProcessingUnitResultant::ConnectomeEdit(index, result)
                }
            }))
            .is_ok()
            {}
            engine
        });
        let mut designer = block_on_thread(GenomeDesigner::new_from_lite_or_full(GenomeStorageLiteOrFull::Lite(genome), requester)).unwrap();
        block_on_thread(designer.resume_connectome()).unwrap();
        Self { designer, engine, frames, holds }
    }

    /// Runs `bursts` bursts, and gives every fire as the burst, the name of the area and the number of the neuron
    fn fires(self, bursts: usize) -> BTreeSet<(usize, String, usize)> {
        let Self { designer, engine, frames, holds: _ } = self;
        // The areas, with where their bits start and how many neurons they have
        let mut areas: Vec<(String, usize, usize)> = Vec::new();
        for (area, context) in designer.cortical_areas.values() {
            let CorticalAreaVisualizationContext::DimensionalVoxelIndex(start) = &context.visualization_array_read_start_index;
            let neurons = match area.neurogenesis.get_layout_cortical_context::<F>() {
                CorticalLayoutContextEnum::Voxel(dimensions) => dimensions.as_slice()[..3].iter().map(|side| side.quant_to_usize()).product::<usize>(),
                CorticalLayoutContextEnum::Linear(_) => 0,
            };
            areas.push((area.metadata.name.clone(), start.quant_to_usize(), neurons));
        }
        let counter = designer.visualization_change_counter;
        // Ends the stand in connectome, which gives the engine back
        drop(designer);
        let mut engine = engine.join().unwrap();
        let mut fires = BTreeSet::new();
        for burst in 0..bursts {
            block_on_thread(engine.run_burst(true));
            let frame = frames.try_recv().unwrap_or_else(|_| panic!("no frame after burst {burst}"));
            assert_eq!(frame.change_counter, counter, "the change counter of the frame");
            let bytes = frame.bit_data.store();
            for (name, start, neurons) in &areas {
                for neuron in 0..*neurons {
                    if bytes[start + neuron / 8] >> (neuron % 8) & 1 == 1 {
                        fires.insert((burst, name.clone(), neuron));
                    }
                }
            }
        }
        fires
    }
}

const BURSTS: usize = 500;

fn difference(left: &BTreeSet<(usize, String, usize)>, right: &BTreeSet<(usize, String, usize)>) -> (usize, usize) {
    (left.difference(right).count(), right.difference(left).count())
}

/// A brain, with an area that is made, connected in and out and onto itself, and deleted again, fires as one without
#[test]
fn a_brain_with_an_area_made_and_deleted_again_fires_as_before() {
    let baseline = OwnedEngine::new(genome().0).fires(BURSTS);
    assert!(baseline.len() > 100, "so little fires that the test shows nothing: {}", baseline.len());
    assert!(baseline.iter().map(|(_, name, _)| name).collect::<BTreeSet<_>>().len() >= 4, "too few areas fire");

    let (genome, ids) = genome();
    let mut brain = OwnedEngine::new(genome);
    let created = block_on_thread(brain.designer.create_cortical_area(
        GenomeObjectMetadata::new("Created".to_string(), String::new()),
        Default::default(),
        ids.region,
        CSTProcessingInterconnect::new_spawning_request::<F, NMNeurogenesisGeneratorTag<F>>(
            <NMFeagiLegacyQuantStandard32Bit as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<F>>({
                let mut generator = <NMFeagiLegacyQuantStandard32Bit as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
                    F,
                    <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<F>,
                >();
                generator.neuron_layout = layout([3, 2, 2]);
                generator
            }),
            (),
        ), None))
    .unwrap();
    let power_layout = <CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout();
    let connect = |brain: &mut OwnedEngine, from: CorticalIdentifier, from_layout: NeuronLayoutVoxel<F>, to: CorticalIdentifier, to_layout: NeuronLayoutVoxel<F>| {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(from_layout, to_layout, ()).unwrap().into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
        let data: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<F>> = SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into();
        let entry = MappingEntryID::new_random();
        let mapping = CorticalMappingVoxelToVoxelContainer::new(HashMap::from([(entry, CorticalMappingEntryContainer::new(ConnectivityRuleIdentifier::AllToAll, data, SynapticDelay::SHORTEST, Vec::new()))]));
        block_on_thread(brain.designer.insert_mapping_voxel_to_voxel(CorticalMappingVoxelToVoxelIdentifier { source: from, destination: to }, mapping)).unwrap();
    };
    connect(&mut brain, ids.power, power_layout, created, layout([3, 2, 2]));
    connect(&mut brain, ids.b, layout([3, 1, 2]), created, layout([3, 2, 2]));
    connect(&mut brain, created, layout([3, 2, 2]), ids.a, layout([2, 2, 2]));
    connect(&mut brain, created, layout([3, 2, 2]), created, layout([3, 2, 2]));
    block_on_thread(brain.designer.insert_memory_input(CorticalMappingMemoryInputIdentifier { source: created, memory: ids.memory }, CorticalMappingMemoryInput { twin: None })).unwrap();
    block_on_thread(brain.designer.resume_connectome()).unwrap();
    block_on_thread(brain.designer.delete_cortical_areas(&[created])).unwrap();
    let edited = brain.fires(BURSTS);
    assert_eq!(difference(&baseline, &edited), (0, 0), "fires missing from and extra in the brain that was edited");
}

/// A brain with an area, with that area deleted, fires as one that never had it, whose areas are in the order the others are in
#[test]
fn a_brain_with_an_area_deleted_fires_as_one_loaded_without_it() {
    let fresh = OwnedEngine::new(genome_with(false).0).fires(BURSTS);
    let (genome, ids) = genome_with(true);
    let mut brain = OwnedEngine::new(genome);
    block_on_thread(brain.designer.delete_cortical_areas(&[ids.x])).unwrap();
    let edited = brain.fires(BURSTS);
    assert!(fresh.len() > 100);
    assert_eq!(difference(&fresh, &edited), (0, 0));
}

/// A brain with mappings deleted fires as one that was loaded without them
#[test]
fn a_brain_with_mappings_deleted_fires_as_one_loaded_without_them() {
    let fresh = OwnedEngine::new(genome_without_mappings(false, &[2, 4]).0).fires(BURSTS);
    assert!(fresh.len() > 100, "so little fires that the test shows nothing: {}", fresh.len());
    assert!(fresh.iter().map(|(_, name, _)| name).collect::<BTreeSet<_>>().len() >= 3, "too few areas fire");
    let (genome, ids) = genome();
    let mut brain = OwnedEngine::new(genome);
    block_on_thread(brain.designer.delete_mapping(ids.c, ids.c)).unwrap();
    block_on_thread(brain.designer.delete_mapping(ids.c, ids.a)).unwrap();
    let edited = brain.fires(BURSTS);
    assert_eq!(difference(&fresh, &edited), (0, 0), "fires missing from and extra in the brain that was edited");
}

//endregion

//region Cloning an area

impl TestBrain {
    fn clone_area(&mut self, area: CorticalIdentifier, with_mappings: bool) -> Result<CorticalIdentifier, CloneCorticalAreaError<F>> {
        let metadata = GenomeObjectMetadata::new("Clone".to_string(), String::new());
        block_on_thread(self.designer.clone_cortical_area(area, metadata, Default::default(), with_mappings, None))
    }

    /// The mappings and memory inputs by name, and how often each rule is used
    fn connections(&self) -> String {
        let mut pairs: Vec<String> = self.designer.mappings_voxel_to_voxel.keys().map(|pair| format!("{} {}", pair.source, pair.destination)).collect();
        pairs.sort();
        format!("{pairs:?} {} {}", self.designer.memory_inputs.len(), self.uses_of_all_to_all())
    }
}

/// C has mappings in, out and onto itself. The second one the engine is asked to add for the clone fails
#[test]
fn a_clone_with_a_mapping_the_engine_refuses_is_taken_away_again() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let (counts, shape, connections) = (brain.engine_counts(), brain.engine_shape(), brain.connections());
    let areas: HashSet<CorticalIdentifier> = brain.designer.cortical_areas.keys().copied().collect();
    brain.fates.send(Fate::RefuseAddAfter(1)).unwrap();
    brain.let_the_loop_send_its_own_edit();
    let error = brain.clone_area(ids.c, true).unwrap_err();
    assert!(matches!(error, CloneCorticalAreaError::MappingsRefused(ReplaceMappingError::AddRefused(_))), "{error:?}");
    assert_eq!(brain.designer.cortical_areas.keys().copied().collect::<HashSet<_>>(), areas);
    assert_eq!((brain.engine_counts(), brain.engine_shape(), brain.connections()), (counts, shape, connections));
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    brain.check_counts();
    brain.check_visualization();
    // Asked again, the engine has no objection
    let clone = brain.clone_area(ids.c, true).unwrap();
    assert!(brain.designer.contains_cortical_area_id(&clone));
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_clone_has_the_leak_of_its_source() {
    let (genome, driven, _) = leak_genome(both_leaks(), [1, 3, 15], 1.0);
    let mut brain = TestBrain::new(genome);
    // Power feeds the area from the root, and the copy would be no port: for this test power is in the region too, so that no edge is crossed
    let region = brain.designer.cortical_areas[&driven].0.parent_region;
    for (id, (area, _)) in brain.designer.cortical_areas.iter_mut() {
        if matches!(id, CorticalIdentifier::Foundation(_)) {
            area.parent_region = region;
        }
    }
    let clone = brain.clone_area(driven, true).unwrap();
    assert_eq!(brain.designer.cortical_areas[&clone].0.get_leak(), Some(both_leaks()));
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_twin_is_cloned_only_without_its_mappings() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let before = dump(&brain.designer);
    brain.steps_sent();
    assert!(matches!(brain.clone_area(ids.twin, true), Err(CloneCorticalAreaError::MemoryInputNotCloneable(_))));
    assert_eq!((brain.steps_sent(), dump(&brain.designer)), (0, before));
    let clone = brain.clone_area(ids.twin, false).unwrap();
    assert!(brain.designer.mappings_voxel_to_voxel.keys().all(|pair| pair.source != clone && pair.destination != clone));
    brain.check_counts();
    brain.stop();
}

/// The playback of an input is refused: of the source S, whose copy needs a twin, and of the memory area, whose copy needs one for S
#[test]
fn a_clone_with_a_memory_connection_the_engine_refuses_is_taken_away_again() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let feeds_memory = |brain: &TestBrain| {
        brain.designer.memory_inputs.iter().find(|(_, input)| input.twin.is_some()).map(|(id, _)| id.source).unwrap()
    };
    for source in [feeds_memory(&brain), ids.memory] {
        let (counts, shape, connections) = (brain.engine_counts(), brain.engine_shape(), brain.connections());
        let areas: HashSet<CorticalIdentifier> = brain.designer.cortical_areas.keys().copied().collect();
        brain.fates.send(Fate::RefuseReplayAdd).unwrap();
        brain.let_the_loop_send_its_own_edit();
        let error = brain.clone_area(source, true).unwrap_err();
        assert!(matches!(error, CloneCorticalAreaError::MemoryInputRefused(CreateMemoryInputError::InputRefused(_))), "{error:?}");
        assert_eq!(brain.designer.cortical_areas.keys().copied().collect::<HashSet<_>>(), areas);
        assert_eq!((brain.engine_counts(), brain.engine_shape(), brain.connections()), (counts, shape, connections));
        brain.check_counts();
        brain.check_visualization();
    }
    brain.stop();
}

//endregion

//region Replacing a mapping

fn rule(multiplier: f32) -> NewMappingRule {
    NewMappingRule::fixed(ConnectivityRuleIdentifier::AllToAll, multiplier, SynapticDelay::SHORTEST)
}

impl TestBrain {
    fn replace(&mut self, from: CorticalIdentifier, to: CorticalIdentifier, rules: &[NewMappingRule]) -> Result<MappingApplied, ReplaceMappingError<F>> {
        block_on_thread(self.designer.replace_mapping(from, to, rules))
    }

    /// The rules of a mapping as the genome has them, sorted: the rule and the multiplier
    fn rules_of(&self, from: CorticalIdentifier, to: CorticalIdentifier) -> Vec<(String, f32)> {
        use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
        let mut rules: Vec<(String, f32)> = self.designer.mappings_voxel_to_voxel[&CorticalMappingVoxelToVoxelIdentifier { source: from, destination: to }]
            .0
            .get_mappings()
            .values()
            .map(|entry| match entry.synapse_model_parameters() {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => (format!("{:?}", entry.connectivity_rule_id()), generator.axon_bundle_properties().multiplier.quant_to_f32()),
                SMV2VData::Plastic(_) => panic!("no plastic mappings here: use stored_summary"),
            })
            .collect();
        rules.sort_by(|a, b| a.partial_cmp(b).unwrap());
        rules
    }

    fn uses_of_all_to_all(&self) -> usize {
        self.designer.connectivity_rules[&ConnectivityRuleIdentifier::AllToAll].1.number_uses
    }
}

#[test]
fn the_same_rules_send_nothing_and_other_rules_make_every_bundle_again() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let before = dump(&brain.designer);
    brain.steps_sent();
    // As stored: the rule and a multiplier of 1
    brain.replace(ids.a, ids.b, &[rule(1.0)]).unwrap();
    assert_eq!(brain.steps_sent(), 0);
    assert_eq!(dump(&brain.designer), before);

    let pair = CorticalMappingVoxelToVoxelIdentifier { source: ids.a, destination: ids.b };
    let old_bundle = *brain.designer.mappings_voxel_to_voxel[&pair].1.axon_bundle_indexes.values().next().unwrap();
    let uses = brain.uses_of_all_to_all();
    // A new multiplier: one add and one remove, and the same number of uses
    brain.replace(ids.a, ids.b, &[rule(-0.5)]).unwrap();
    assert_eq!(brain.steps_sent(), 2);
    assert_eq!(brain.rules_of(ids.a, ids.b), vec![("AllToAll".to_string(), -0.5)]);
    assert_eq!(brain.uses_of_all_to_all(), uses);
    let new_bundle = *brain.designer.mappings_voxel_to_voxel[&pair].1.axon_bundle_indexes.values().next().unwrap();
    assert_ne!(new_bundle, old_bundle, "the bundle is made fresh");
    // Then the same again sends nothing
    brain.replace(ids.a, ids.b, &[rule(-0.5)]).unwrap();
    assert_eq!(brain.steps_sent(), 0);
    assert_eq!(brain.designer.mapping_synapse_count(ids.a, ids.b), 48);
    assert!(brain.designer.cortical_areas[&ids.a].1.outgoing_mappings.contains(&ids.b));
    assert!(brain.designer.cortical_areas[&ids.b].1.incoming_mappings.contains(&ids.a));
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_delay_alone_makes_the_connection_again_and_the_same_delay_sends_nothing() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let delayed = |bursts: u8| NewMappingRule { delay: SynapticDelay::new(bursts).unwrap(), ..rule(1.0) };
    let pair = CorticalMappingVoxelToVoxelIdentifier { source: ids.a, destination: ids.b };
    let delays = |brain: &TestBrain| -> Vec<u8> { brain.designer.mappings_voxel_to_voxel[&pair].0.get_mappings().values().map(|entry| entry.delay().bursts()).collect() };
    brain.steps_sent();
    // One add and one removal for each new delay, none for the same again
    for bursts in [6, 7] {
        brain.replace(ids.a, ids.b, &[delayed(bursts)]).unwrap();
        assert_eq!(brain.steps_sent(), 2);
        assert_eq!(delays(&brain), [bursts]);
        brain.replace(ids.a, ids.b, &[delayed(bursts)]).unwrap();
        assert_eq!(brain.steps_sent(), 0);
    }
    brain.check_counts();
    brain.stop();
}

#[test]
fn one_rule_becomes_two_and_two_become_three_with_the_uses_and_the_freed_bundles_right() {
    let (fresh_genome, _) = genome();
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let uses = brain.uses_of_all_to_all();
    brain.steps_sent();
    brain.replace(ids.a, ids.b, &[rule(1.0), rule(2.0)]).unwrap();
    // Two adds, then one remove
    assert_eq!(brain.steps_sent(), 3);
    assert_eq!(brain.rules_of(ids.a, ids.b), vec![("AllToAll".to_string(), 1.0), ("AllToAll".to_string(), 2.0)]);
    assert_eq!(brain.uses_of_all_to_all(), uses + 1);
    brain.check_counts();

    brain.replace(ids.a, ids.b, &[rule(1.0), rule(2.0), rule(3.0)]).unwrap();
    // Three adds, then one remove of the two old ones
    assert_eq!(brain.steps_sent(), 4);
    assert_eq!(brain.designer.mappings_voxel_to_voxel[&CorticalMappingVoxelToVoxelIdentifier { source: ids.a, destination: ids.b }].1.axon_bundle_indexes.len(), 3);
    assert_eq!(brain.uses_of_all_to_all(), uses + 2);
    assert_eq!(brain.designer.mapping_synapse_count(ids.a, ids.b), 144);
    brain.check_counts();

    // Back to one: one add, then one remove of the three
    brain.replace(ids.a, ids.b, &[rule(4.0)]).unwrap();
    assert_eq!(brain.steps_sent(), 2);
    assert_eq!(brain.uses_of_all_to_all(), uses);
    brain.check_counts();
    // The engine freed the others, so a brain made with only this mapping holds the same connections
    let shape = brain.engine_shape();
    brain.stop();
    let mut fresh = TestBrain::new(fresh_genome);
    fresh.replace(ids.a, ids.b, &[rule(4.0)]).unwrap();
    assert_eq!(fresh.engine_shape(), shape, "what the engine holds is what a brain made with this mapping holds");
    fresh.stop();
}

#[test]
fn a_replace_that_makes_a_mapping_where_none_is_joins_the_areas() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    assert!(!brain.has_mapping(ids.d, ids.e));
    brain.steps_sent();
    brain.replace(ids.d, ids.e, &[rule(1.0)]).unwrap();
    assert_eq!(brain.steps_sent(), 1);
    assert!(brain.has_mapping(ids.d, ids.e));
    assert!(brain.designer.cortical_areas[&ids.d].1.outgoing_mappings.contains(&ids.e));
    assert!(brain.designer.cortical_areas[&ids.e].1.incoming_mappings.contains(&ids.d));
    assert_eq!(brain.designer.mapping_synapse_count(ids.d, ids.e), 24);
    brain.check_counts();
    brain.stop();
}

#[test]
fn an_add_the_engine_refuses_on_the_second_of_three_leaves_the_genome_and_the_engine_as_they_were() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.engine_counts();
    let before = dump(&brain.designer);
    let shape = brain.engine_shape();
    brain.fates.send(Fate::RefuseAddAfter(1)).unwrap();
    brain.let_the_loop_send_its_own_edit();
    brain.steps_sent();
    let error = brain.replace(ids.a, ids.b, &[rule(5.0), rule(6.0), rule(7.0)]).unwrap_err();
    assert!(matches!(error, ReplaceMappingError::AddRefused(_)), "{error:?}");
    // The add that went through, and its removal. The refused add never reached the engine
    assert_eq!(brain.steps_sent(), 2);
    assert_eq!(dump(&brain.designer), before);
    assert_eq!(brain.engine_shape(), shape);
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    brain.check_counts();
    // Asked again, the engine has no objection
    brain.replace(ids.a, ids.b, &[rule(5.0), rule(6.0), rule(7.0)]).unwrap();
    assert_eq!(brain.rules_of(ids.a, ids.b).len(), 3);
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_bundle_the_engine_refuses_to_remove_refuses_the_replace_before_any_add() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let before = dump(&brain.designer);
    brain.fates.send(Fate::RefuseBundleRemoval).unwrap();
    brain.let_the_loop_send_its_own_edit();
    brain.steps_sent();
    let error = brain.replace(ids.b, ids.c, &[rule(2.0)]).unwrap_err();
    assert!(matches!(error, ReplaceMappingError::EngineRefusedRemoval { .. }), "{error:?}");
    assert_eq!(brain.steps_sent(), 0);
    assert_eq!(dump(&brain.designer), before);
    brain.stop();
}

#[test]
fn no_rules_delete_the_mapping_and_the_other_refusals_change_nothing() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.replace(ids.b, ids.c, &[]).unwrap();
    assert!(!brain.has_mapping(ids.b, ids.c));
    assert!(!brain.designer.cortical_areas[&ids.b].1.outgoing_mappings.contains(&ids.c));
    brain.check_counts();

    let unknown = id::<CSTProcessingInterconnect>(99);
    let before = dump(&brain.designer);
    brain.steps_sent();
    let user_defined = ConnectivityRuleIdentifier::Vector(crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::UserDefinedConnectivityRuleID::new_random());
    let cases: Vec<(CorticalIdentifier, CorticalIdentifier, Vec<NewMappingRule>, &str)> = vec![
        (ids.a, unknown, vec![rule(1.0)], "CorticalAreaNotFound"),
        (unknown, ids.a, vec![rule(1.0)], "CorticalAreaNotFound"),
        (ids.a, ids.memory, vec![rule(1.0)], "MemoryInputNotEditable"),
        (ids.s, ids.memory, vec![rule(1.0)], "MemoryInputNotEditable"),
        (ids.memory, ids.a, vec![rule(1.0)], "NotVoxelArea"),
        (ids.a, ids.b, vec![NewMappingRule { rule: user_defined, ..rule(1.0) }], "UnknownRule"),
        (ids.a, ids.b, vec![learning_rule(SMV2VPlasticDataAxonBundleProperties { start_weight: -1.0, ..learns(1, 1, 1, 3, 1.0) })], "PlasticSettings"),
        (ids.a, ids.b, vec![rule(f32::NAN)], "MultiplierNotFinite"),
        (ids.a, ids.b, vec![rule(f32::INFINITY)], "MultiplierNotFinite"),
    ];
    for (from, to, rules, name) in cases {
        let error = brain.replace(from, to, &rules).unwrap_err();
        assert!(format!("{error:?}").starts_with(name), "{error:?}, wanted {name}");
        assert_eq!(dump(&brain.designer), before, "{name} changed the genome");
        assert_eq!(brain.steps_sent(), 0, "{name} sent a step");
        assert!(matches!(brain.designer.state, DesignerGenomeState::Running), "{name} left the engine paused");
    }
    assert!(brain.is_bursting());
    brain.stop();
}

//region Rules that learn

/// A rule that learns with these numbers, whose weights start at the size of the multiplier
fn learns(constant: i64, ltp_multiplier: i8, ltd_multiplier: i8, window: u16, multiplier: f32) -> SMV2VPlasticDataAxonBundleProperties {
    SMV2VPlasticDataAxonBundleProperties {
        start_weight: multiplier.abs(),
        is_inhibitory: multiplier < 0.0,
        mode: PlasticityMode::CoFiring,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(window.max(1)).unwrap(),
            constant,
            ltp_multiplier,
            ltd_multiplier,
            learning_rate: 1.0,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: false,
        },
    }
}

fn learning_rule(properties: SMV2VPlasticDataAxonBundleProperties) -> NewMappingRule {
    NewMappingRule { rule: ConnectivityRuleIdentifier::AllToAll, modulators: Vec::new(), kind: NewMappingKind::Learning(properties), delay: SynapticDelay::SHORTEST }
}

fn switched_off(properties: SMV2VPlasticDataAxonBundleProperties) -> SMV2VPlasticDataAxonBundleProperties {
    SMV2VPlasticDataAxonBundleProperties { mode: PlasticityMode::Off, ..properties }
}

/// What a test stores in a mapping
#[derive(Clone)]
enum Stored {
    Fixed(f32),
    Plastic(SMV2VPlasticDataAxonBundleProperties),
}

impl TestBrain {
    /// Gives a pair that has no mapping the stored rules, in the genome and the engine. The areas are E and D
    fn store(&mut self, ids: &Ids, stored: &[Stored]) {
        let pair = CorticalMappingVoxelToVoxelIdentifier { source: ids.e, destination: ids.d };
        let mut entries = HashMap::new();
        for kind in stored {
            let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([2, 3, 1]), layout([1, 1, 4]), ()).unwrap().into_enum();
            let data: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<F>> = match kind {
                Stored::Fixed(multiplier) => {
                    let generator = VoxelToVoxelSynaptogenesisGenerator::<F, SMV2VMultiplierFloat32Definition>::new(
                        mapper,
                        VoxelToVoxelSynaptogenesisGeneratorParameters {
                            axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::new(*multiplier) },
                            axon_bundle_internal: (),
                            axon_bundle_scratch: (),
                            axon_bundle_variance: (),
                        },
                    );
                    SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into()
                }
                Stored::Plastic(properties) => {
                    let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties.clone()).unwrap();
                    let generator = VoxelToVoxelSynaptogenesisGenerator::<F, SMV2VPlasticFloat32Definition>::new(mapper, parameters);
                    SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into()
                }
            };
            entries.insert(MappingEntryID::new_random(), CorticalMappingEntryContainer::new(ConnectivityRuleIdentifier::AllToAll, data, SynapticDelay::SHORTEST, Vec::new()));
        }
        block_on_thread(self.designer.insert_mapping_voxel_to_voxel(pair, CorticalMappingVoxelToVoxelContainer::new(entries))).unwrap();
        block_on_thread(self.designer.resume_connectome()).unwrap();
        assert!(self.is_bursting());
        self.steps_sent();
    }

    /// The rules of E to D as the genome has them, sorted, as text: the kind, its numbers and its signed multiplier
    fn stored_summary(&self, ids: &Ids) -> Vec<String> {
        use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
        let Some((mapping, _)) = self.designer.mappings_voxel_to_voxel.get(&CorticalMappingVoxelToVoxelIdentifier { source: ids.e, destination: ids.d }) else { return Vec::new() };
        let mut summary: Vec<String> = mapping
            .get_mappings()
            .values()
            .map(|entry| match entry.synapse_model_parameters() {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => format!("fixed {}", generator.axon_bundle_properties().multiplier.quant_to_f32()),
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => {
                    let p = generator.axon_bundle_properties();
                    let sign = if p.is_inhibitory { -1.0 } else { 1.0 };
                    format!("plastic {:?} constant {} ltp {} ltd {} window {} mult {}", p.mode, p.rule.constant, p.rule.ltp_multiplier, p.rule.ltd_multiplier, p.rule.window.bursts(), sign * p.start_weight)
                }
            })
            .collect();
        summary.sort();
        summary
    }
}

fn plastic_text(mode: &str, constant: i64, ltp: i8, ltd: i8, window: u16, multiplier: f32) -> String {
    format!("plastic {mode} constant {constant} ltp {ltp} ltd {ltd} window {window} mult {multiplier}")
}

/// Every pairing of a rule of the request with a stored one: the steps it sends, how it is applied, and what the genome holds after
#[test]
fn every_row_of_the_table_sends_the_expected_steps_and_the_genome_holds_what_was_asked() {
    use Stored::{Fixed, Plastic};
    let p = || learns(5, 2, 1, 3, 1.0);
    let delayed = |bursts: u8| NewMappingRule { delay: SynapticDelay::new(bursts).unwrap(), ..learning_rule(p()) };
    let on = |mode: &str, constant, ltp, ltd, window, multiplier| plastic_text(mode, constant, ltp, ltd, window, multiplier);
    // Name, stored, requested, steps sent, how it is applied, the genome afterwards
    type Case = (&'static str, Vec<Stored>, Vec<NewMappingRule>, usize, MappingApplied, Vec<String>);
    let cases: Vec<Case> = vec![
        ("learning, the same", vec![Plastic(p())], vec![learning_rule(p())], 0, MappingApplied::InPlace, vec![on("CoFiring", 5, 2, 1, 3, 1.0)]),
        ("only the window", vec![Plastic(p())], vec![learning_rule(learns(5, 2, 1, 9, 1.0))], 1, MappingApplied::InPlace, vec![on("CoFiring", 5, 2, 1, 9, 1.0)]),
        ("constant", vec![Plastic(p())], vec![learning_rule(learns(7, 2, 1, 3, 1.0))], 1, MappingApplied::InPlace, vec![on("CoFiring", 7, 2, 1, 3, 1.0)]),
        ("ltp and ltd", vec![Plastic(p())], vec![learning_rule(learns(5, 3, 4, 3, 1.0))], 1, MappingApplied::InPlace, vec![on("CoFiring", 5, 3, 4, 3, 1.0)]),
        // 5 x 2 and 10 x 1 are the same step, and still reach the genome
        ("numbers with the same steps", vec![Plastic(p())], vec![learning_rule(learns(10, 1, 1, 3, 1.0))], 1, MappingApplied::InPlace, vec![on("CoFiring", 10, 1, 1, 3, 1.0)]),
        ("learning to fixed", vec![Plastic(p())], vec![rule(1.0)], 1, MappingApplied::InPlace, vec![on("Off", 5, 2, 1, 3, 1.0)]),
        ("a stored off, sent as fixed", vec![Plastic(switched_off(p()))], vec![rule(1.0)], 0, MappingApplied::InPlace, vec![on("Off", 5, 2, 1, 3, 1.0)]),
        ("off to on", vec![Plastic(switched_off(p()))], vec![learning_rule(p())], 1, MappingApplied::InPlace, vec![on("CoFiring", 5, 2, 1, 3, 1.0)]),
        ("a stored off, sent as off", vec![Plastic(switched_off(p()))], vec![learning_rule(switched_off(p()))], 0, MappingApplied::InPlace, vec![on("Off", 5, 2, 1, 3, 1.0)]),
        ("fixed to learning", vec![Fixed(1.0)], vec![learning_rule(p())], 2, MappingApplied::Rebuilt, vec![on("CoFiring", 5, 2, 1, 3, 1.0)]),
        ("fixed, the same", vec![Fixed(1.0)], vec![rule(1.0)], 0, MappingApplied::InPlace, vec!["fixed 1".to_string()]),
        ("fixed, another multiplier", vec![Fixed(1.0)], vec![rule(2.0)], 2, MappingApplied::Rebuilt, vec!["fixed 2".to_string()]),
        ("learning, another multiplier", vec![Plastic(p())], vec![learning_rule(learns(5, 2, 1, 3, 2.0))], 2, MappingApplied::Rebuilt, vec![on("CoFiring", 5, 2, 1, 3, 2.0)]),
        ("learning, another sign", vec![Plastic(p())], vec![learning_rule(learns(5, 2, 1, 3, -1.0))], 2, MappingApplied::Rebuilt, vec![on("CoFiring", 5, 2, 1, 3, -1.0)]),
        ("learning, another delay", vec![Plastic(p())], vec![delayed(4)], 2, MappingApplied::Rebuilt, vec![on("CoFiring", 5, 2, 1, 3, 1.0)]),
        ("one rule more", vec![Plastic(p())], vec![learning_rule(p()), rule(1.0)], 3, MappingApplied::Rebuilt, vec![on("CoFiring", 5, 2, 1, 3, 1.0), "fixed 1".to_string()]),
        ("one rule less", vec![Plastic(p()), Fixed(1.0)], vec![learning_rule(p())], 2, MappingApplied::Rebuilt, vec![on("CoFiring", 5, 2, 1, 3, 1.0)]),
        ("no rules", vec![Plastic(p())], vec![], 1, MappingApplied::Rebuilt, vec![]),
        // {fixed, learning} against {fixed, off}, in both orders
        ("fixed and learning, against fixed and off", vec![Fixed(1.0), Plastic(switched_off(p()))], vec![rule(1.0), learning_rule(p())], 1, MappingApplied::InPlace, vec!["fixed 1".to_string(), on("CoFiring", 5, 2, 1, 3, 1.0)]),
        ("learning and fixed, against fixed and off", vec![Fixed(1.0), Plastic(switched_off(p()))], vec![learning_rule(p()), rule(1.0)], 1, MappingApplied::InPlace, vec!["fixed 1".to_string(), on("CoFiring", 5, 2, 1, 3, 1.0)]),
        ("fixed and fixed, against fixed and learning", vec![Fixed(1.0), Plastic(p())], vec![rule(1.0), rule(1.0)], 1, MappingApplied::InPlace, vec!["fixed 1".to_string(), on("Off", 5, 2, 1, 3, 1.0)]),
        ("two learning rules, one changes", vec![Plastic(p()), Plastic(learns(5, 2, 1, 3, 2.0))], vec![learning_rule(learns(5, 2, 1, 3, 2.0)), learning_rule(learns(5, 2, 1, 8, 1.0))], 1, MappingApplied::InPlace, vec![on("CoFiring", 5, 2, 1, 3, 2.0), on("CoFiring", 5, 2, 1, 8, 1.0)]),
        ("two learning rules, both change", vec![Plastic(p()), Plastic(learns(5, 2, 1, 3, 2.0))], vec![learning_rule(learns(5, 2, 1, 4, 1.0)), learning_rule(learns(5, 2, 1, 8, 2.0))], 2, MappingApplied::InPlace, vec![on("CoFiring", 5, 2, 1, 4, 1.0), on("CoFiring", 5, 2, 1, 8, 2.0)]),
        ("nothing stored, nothing asked", vec![], vec![], 0, MappingApplied::InPlace, vec![]),
    ];
    for (name, stored, requested, steps, applied, after) in cases {
        let (genome, ids) = genome();
        let mut brain = TestBrain::new(genome);
        if !stored.is_empty() {
            brain.store(&ids, &stored);
        }
        brain.steps_sent();
        let result = brain.replace(ids.e, ids.d, &requested);
        assert_eq!(result.as_ref().ok(), Some(&applied), "{name}: {result:?}");
        assert_eq!(brain.steps_sent(), steps, "{name}: steps sent");
        let mut after = after;
        after.sort();
        assert_eq!(brain.stored_summary(&ids), after, "{name}: the genome");
        assert!(matches!(brain.designer.state, DesignerGenomeState::Running), "{name}: left the engine paused");
        brain.check_counts();
        // Asked again, it changes nothing
        let again = brain.replace(ids.e, ids.d, &requested);
        assert_eq!(again.as_ref().ok(), Some(&MappingApplied::InPlace), "{name}: again {again:?}");
        assert_eq!(brain.steps_sent(), 0, "{name}: the same again sent steps");
        brain.stop();
    }
}

/// The engine holds the new settings after a step in place, and the old ones again after a refused second step
#[test]
fn a_refused_second_step_gives_the_first_its_old_settings_back_in_the_engine_and_the_genome() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let old = [learns(5, 2, 1, 3, 1.0), learns(5, 2, 1, 3, 2.0)];
    brain.store(&ids, &[Stored::Plastic(old[0].clone()), Stored::Plastic(old[1].clone())]);
    let asked = [learning_rule(learns(9, 2, 1, 8, 1.0)), learning_rule(learns(9, 2, 1, 8, 2.0))];
    let genome_before = brain.stored_summary(&ids);
    let dump_before = dump(&brain.designer);
    let shape_before = brain.engine_shape();
    // The second step is refused
    brain.fates.send(Fate::RefusePlasticityAfter(1)).unwrap();
    let error = brain.replace(ids.e, ids.d, &asked).unwrap_err();
    assert!(matches!(error, ReplaceMappingError::Connectome(_)), "{error:?}");
    // One step, then its undo
    assert_eq!(brain.steps_sent(), 2);
    assert_eq!(brain.stored_summary(&ids), genome_before);
    assert_eq!(dump(&brain.designer), dump_before);
    assert_eq!(brain.engine_shape(), shape_before, "the engine has the old settings again");
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    assert!(brain.is_bursting());
    // Without the refusal, the engine takes both
    brain.replace(ids.e, ids.d, &asked).unwrap();
    assert_eq!(brain.steps_sent(), 2);
    assert_ne!(brain.engine_shape(), shape_before);
    assert_eq!(brain.stored_summary(&ids), vec![plastic_text("CoFiring", 9, 2, 1, 8, 1.0), plastic_text("CoFiring", 9, 2, 1, 8, 2.0)]);
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_new_pair_gets_its_rules_that_learn_made_and_a_second_request_changes_nothing() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.steps_sent();
    let asked = [learning_rule(learns(5, 2, 1, 3, 1.0))];
    assert_eq!(brain.replace(ids.e, ids.d, &asked).unwrap(), MappingApplied::Rebuilt);
    assert_eq!(brain.steps_sent(), 1);
    assert_eq!(brain.stored_summary(&ids), vec![plastic_text("CoFiring", 5, 2, 1, 3, 1.0)]);
    brain.check_counts();
    brain.stop();
}

//endregion

#[test]
fn a_corrupted_connectome_refuses_the_replace_of_a_mapping_from_then_on() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    brain.fates.send(Fate::Corrupt).unwrap();
    brain.let_the_loop_send_its_own_edit();
    assert!(brain.replace(ids.b, ids.c, &[rule(3.0)]).is_err());
    assert!(brain.designer.is_engine_damaged());
    let before = dump(&brain.designer);
    assert!(matches!(brain.replace(ids.a, ids.b, &[rule(3.0)]), Err(ReplaceMappingError::EngineDamaged)));
    assert_eq!(dump(&brain.designer), before);
    brain.stop();
}

//endregion

//region Leak and delay, judged by fires

// Power drives the area Driven with 1 in every burst, from burst 1 on. Its neurons have a threshold of 3, no leak share, no
// rest after a fire, and keep their charge. A neuron that loses L per burst so holds 1 + (n - 1) * (1 - L) in the n-th burst
// since it fired (or since the start), and fires in the first one with 3 or more.
//
// The constant leak is 0.25. The homeostat drives a current between 0.375 and 0.625 that starts in the middle, at 0.5. Its
// target rate is 0 and its gain is large, so the current stays at 0.5 until the first fire, and is 0.625 from then on. L is so
// 0.75 before the first fire, which gives it in burst 9, and 0.875 after it, which gives a fire every 17 bursts.

const LEAK_BURSTS: usize = 80;
const DRIVEN_FIRES: [usize; 5] = [9, 26, 43, 60, 77];
const DELAYS: [(&str, u8); 3] = [("After 1", 1), ("After 3", 3), ("After 15", 15)];

fn homeostat_current() -> LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit> {
    LeakHomeostatSettings {
        rule: LeakRule::Proportional,
        target: LeakTarget::Current,
        set_point: LeakSetPoint::Area,
        silent_neurons: SilentNeurons::OneSided,
        target_firing_per_burst: 0.0,
        rate_ema_tau_bursts: 1000.0,
        gain: 1.0e6,
        min: 0.375,
        max: 0.625,
        update_every_n_bursts: 1.0,
        arm_bursts: 1.0,
        arm_tau_bursts: None,
        min_target_firing_per_burst: 0.0,
        leak_levels: 2.0,
        counter_timeout_bursts: 1.0,
    }
}

const BOTH_LEAKS: f32 = 0.25;

/// An interconnect area of one neuron that has the given threshold, keeps its charge, does not rest after a fire, and gives
/// every synapse its whole output
fn one_neuron(threshold: f32) -> CorticalTypedStorageOrGenerator<F> {
    let mut generator = <NMFeagiLegacyQuantStandard32Bit as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
        F,
        <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<F>,
    >();
    generator.neuron_layout = layout([1, 1, 1]);
    generator.universal_properties.is_psp_uniform = true;
    generator.cortical_properties.firing_threshold = CorticalAreaNeuronPotential::new(threshold);
    generator.cortical_properties.refractory_period = Period::QUANT_ZERO;
    generator.neuron_internal.refractory_countdown = Period::QUANT_ZERO;
    let neurogenesis = <NMFeagiLegacyQuantStandard32Bit as crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<F>>(generator);
    CSTProcessingInterconnect::new_spawning_request::<F, NMNeurogenesisGeneratorTag<F>>(neurogenesis, ()).export_internal_neurogenesis()
}

/// A genome with `leak` on Driven and mappings from Driven per delay, saved and reloaded. `power_multiplier` is Power's mapping strength.
fn leak_genome(leak: LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>, delays: [u8; 3], power_multiplier: f32) -> (GenomeStorageLite<F>, CorticalIdentifier, [CorticalIdentifier; 3]) {
    let mut builder = GenomeBuilder::<F>::init_void(
        GenomeObjectMetadata::new("Leak and delay".to_string(), String::new()),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let power = builder
        .add_cortical_area_with_spawning_request(
            GenomeObjectMetadata::new("Power".to_string(), String::new()),
            Default::default(),
            root,
            CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(()),
        )
        .unwrap();
    let add = |builder: &mut GenomeBuilder<F>, name: &str, number: u8, threshold: f32| {
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(GenomeObjectMetadata::new(name.to_string(), String::new()), Default::default(), region, id::<CSTProcessingInterconnect>(number), one_neuron(threshold))
            .unwrap()
    };
    let driven = add(&mut builder, "Driven", 1, 3.0);
    builder.set_area_leak(driven, leak).unwrap();
    let power_layout = <CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout();
    let map = |builder: &mut GenomeBuilder<F>, from, from_layout: NeuronLayoutVoxel<F>, to, delay: u8, multiplier: f32| {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(from_layout, layout([1, 1, 1]), ()).unwrap().into_enum();
        let synaptogenesis = VoxelToVoxelSynaptogenesisGenerator::<F, SMV2VMultiplierFloat32Definition>::new(
            mapper,
            VoxelToVoxelSynaptogenesisGeneratorParameters {
                axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::new(multiplier) },
                axon_bundle_internal: (),
                axon_bundle_scratch: (),
                axon_bundle_variance: (),
            },
        );
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(from, to, ConnectivityRuleIdentifier::AllToAll, SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(), None, SynapticDelay::new(delay).unwrap())
            .unwrap();
    };
    map(&mut builder, power, power_layout, driven, 1, power_multiplier);
    let mut targets = [driven; 3];
    for (place, (name, _)) in DELAYS.iter().enumerate() {
        targets[place] = add(&mut builder, name, 2 + place as u8, 1.0);
        map(&mut builder, driven, layout([1, 1, 1]), targets[place], delays[place], 1.0);
    }
    let bytes = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()).to_file_bytes().unwrap();
    let GenomeStorageLiteOrFull::Lite(loaded) = GenomeStorageLiteOrFull::<F>::from_file_bytes(&bytes).unwrap() else { panic!("not a lite genome") };
    (loaded, driven, targets)
}

fn both_leaks() -> LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit> {
    LeakRegulationSettings { constant_leak: BOTH_LEAKS, homeostat: Some(homeostat_current()) }
}

/// The bursts in which each area fired, by the name of the area, without Power. Fires of a second neuron are the same
/// bursts, which `neurons` checks
fn fired_by_area(fires: &BTreeSet<(usize, String, usize)>, name: &str, neurons: usize) -> Vec<usize> {
    let of = |neuron: usize| fires.iter().filter(|(_, area, at)| area == name && *at == neuron).map(|(burst, ..)| *burst).collect::<Vec<_>>();
    for neuron in 1..neurons {
        assert_eq!(of(0), of(neuron), "neuron {neuron} of {name} fires in other bursts than neuron 0");
    }
    of(0)
}

/// What the areas of a delay fire in, if Driven fires in `driven` and the mappings have the delays `delays`
fn check_targets(fires: &BTreeSet<(usize, String, usize)>, driven: &[usize], delays: [u8; 3]) {
    for ((name, _), delay) in DELAYS.iter().zip(delays) {
        let wanted: Vec<usize> = driven.iter().map(|burst| burst + usize::from(delay)).filter(|burst| *burst < LEAK_BURSTS).collect();
        assert_eq!(fired_by_area(fires, name, 1), wanted, "{name} with a delay of {delay}");
    }
}

fn run_leak_genome(leak: LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>, delays: [u8; 3]) -> BTreeSet<(usize, String, usize)> {
    OwnedEngine::new(leak_genome(leak, delays, 1.0).0).fires(LEAK_BURSTS)
}

#[test]
fn a_loaded_genome_leaks_and_delays_as_worked_out_by_hand() {
    let delays = [1, 3, 15];
    let fires = run_leak_genome(both_leaks(), delays);
    assert_eq!(fired_by_area(&fires, "Driven", 1), DRIVEN_FIRES);
    check_targets(&fires, &DRIVEN_FIRES, delays);
}

#[test]
fn without_the_constant_leak_the_fires_are_others() {
    // L is 0.5 until the first fire, in burst 5, and 0.625 after it, which gives a fire every 7 bursts
    let fires = run_leak_genome(LeakRegulationSettings { constant_leak: 0.0, ..both_leaks() }, [1, 3, 15]);
    let driven = [5, 12, 19, 26, 33, 40, 47, 54, 61, 68, 75];
    assert_eq!(fired_by_area(&fires, "Driven", 1), driven);
}

#[test]
fn without_the_homeostat_the_fires_are_others() {
    // L is 0.25, which gives a fire every 4 bursts
    let fires = run_leak_genome(LeakRegulationSettings { homeostat: None, ..both_leaks() }, [1, 3, 15]);
    let driven: Vec<usize> = (1..20).map(|fire| 4 * fire).collect();
    assert_eq!(fired_by_area(&fires, "Driven", 1), driven);
}

#[test]
fn each_delay_of_one_burst_instead_fires_its_area_earlier() {
    for changed in 1..DELAYS.len() {
        let mut delays = [1, 3, 15];
        delays[changed] = 1;
        let fires = run_leak_genome(both_leaks(), delays);
        check_targets(&fires, &DRIVEN_FIRES, delays);
        let name = DELAYS[changed].0;
        assert_ne!(fired_by_area(&fires, name, 1), fired_by_area(&run_leak_genome(both_leaks(), [1, 3, 15]), name, 1));
    }
    // The first area has a delay of 1, so its control is the other way round
    let fires = run_leak_genome(both_leaks(), [2, 3, 15]);
    check_targets(&fires, &DRIVEN_FIRES, [2, 3, 15]);
}

#[test]
fn a_resized_area_keeps_a_frozen_mapping_frozen() {
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    // E to D learns, and is frozen
    let pair = CorticalMappingVoxelToVoxelIdentifier { source: ids.e, destination: ids.d };
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([2, 3, 1]), layout([1, 1, 4]), ()).unwrap().into_enum();
    let mut parameters = SMV2VPlasticFloat32Definition::default_voxel_to_voxel_synaptogenesis::<F>(mapper.clone()).copy_parameters();
    parameters.axon_bundle_internal.is_frozen = true;
    let generator = VoxelToVoxelSynaptogenesisGenerator::new(mapper, parameters);
    let data: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<F>> = SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into();
    let mapping = CorticalMappingVoxelToVoxelContainer::new(HashMap::from([(MappingEntryID::new_random(), CorticalMappingEntryContainer::new(ConnectivityRuleIdentifier::AllToAll, data, SynapticDelay::SHORTEST, Vec::new()))]));
    block_on_thread(brain.designer.insert_mapping_voxel_to_voxel(pair, mapping)).unwrap();
    let is_frozen = |brain: &TestBrain| {
        let entry = brain.designer.mappings_voxel_to_voxel[&pair].0.get_mappings().values().next().unwrap();
        let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) = entry.synapse_model_parameters() else { panic!("not a mapping that learns") };
        generator.copy_parameters().axon_bundle_internal.is_frozen
    };
    assert!(is_frozen(&brain), "the mapping was not frozen to begin with");
    brain.resize(&ids.d, [1, 1, 3]).unwrap();
    assert!(is_frozen(&brain), "resizing thawed the mapping");
    brain.stop();
}

#[test]
fn a_resized_area_keeps_its_leak_and_its_mappings_keep_their_delays() {
    let delays = [1, 3, 15];
    // Driven has two neurons once resized, so Power gives twice as much, and each neuron gets 1 as before
    let (genome, driven, targets) = leak_genome(both_leaks(), delays, 2.0);
    let mut brain = OwnedEngine::new(genome);
    // Every mapping is made again: Driven is an end of all four
    block_on_thread(brain.designer.resize_cortical_area(&driven, [2, 1, 1], None, None, None, ResizeMemories::Refuse)).unwrap();
    assert_eq!(brain.designer.cortical_areas[&driven].0.get_leak(), Some(both_leaks()));
    for (target, delay) in targets.iter().zip(delays) {
        let pair = CorticalMappingVoxelToVoxelIdentifier { source: driven, destination: *target };
        let entries: Vec<u8> = brain.designer.mappings_voxel_to_voxel[&pair].0.get_mappings().values().map(|entry| entry.delay().bursts()).collect();
        assert_eq!(entries, [delay]);
    }
    let fires = brain.fires(LEAK_BURSTS);
    assert_eq!(fired_by_area(&fires, "Driven", 2), DRIVEN_FIRES);
    check_targets(&fires, &DRIVEN_FIRES, delays);
}

//endregion

//region Learned mappings

use crate::feagi_genome::basis::cortical_mapping::learned_mapping::{CorticalMappingLearnedMapping, CorticalMappingLearnedMappingIdentifier};
use crate::feagi_genome::genome_worker::genome_server::learned_mapping_log::{FullLearnedMapping, LearnedMappingLog};
use core::num::NonZeroU32;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::LearnedMappingReport;

/// The settings of a learned mapping that learns by co-firing (or the given mode), from a window
fn associative(window: u16, mode: PlasticityMode) -> SMV2VPlasticDataAxonBundleProperties {
    SMV2VPlasticDataAxonBundleProperties {
        start_weight: 1.0,
        is_inhibitory: false,
        mode,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(window).unwrap(),
            constant: 1,
            ltp_multiplier: 3,
            ltd_multiplier: 1,
            learning_rate: 1.0,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: true,
        },
    }
}

/// [`genome`] with two learned mappings out of its memory area, onto B and onto C, with the given limits
fn learned_genome(limit_to_b: Option<u32>, limit_to_c: Option<u32>) -> (GenomeStorageLite<F>, Ids) {
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    builder.add_learned_mapping(ids.memory, ids.b, associative(3, PlasticityMode::CoFiring), SynapticDelay::SHORTEST, limit_to_b.and_then(NonZeroU32::new)).unwrap();
    builder.add_learned_mapping(ids.memory, ids.c, associative(5, PlasticityMode::CoFiring), SynapticDelay::new(2).unwrap(), limit_to_c.and_then(NonZeroU32::new)).unwrap();
    (builder.export_as_storage_genome_lite(), ids)
}

impl TestBrain {
    fn learned_report(&mut self, from: CorticalIdentifier, to: CorticalIdentifier) -> Option<LearnedMappingReport> {
        block_on_thread(self.designer.query_learned_mapping(from, to)).unwrap()
    }

    /// Waits for the mapping to hold at least this many links, and says if it did
    fn wait_for_links(&mut self, from: CorticalIdentifier, to: CorticalIdentifier, at_least: u32) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            if self.learned_report(from, to).is_some_and(|report| report.links >= at_least) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    /// How many mappings the engine says ran full, as its metrics tell
    fn filled(&mut self) -> u32 {
        let Resultant::QueryMetrics(metrics) = block_on_thread(self.designer.request_edit(ConnectomeEditQueryMetrics.into())).unwrap() else { panic!("not metrics") };
        metrics.0.learned_mappings_filled
    }
}

#[test]
fn a_genome_with_learned_mappings_loads_them_into_the_engine_and_lists_the_areas_as_connected() {
    let (genome, ids) = learned_genome(Some(77), None);
    let mut brain = TestBrain::new(genome);
    assert_eq!(brain.designer.learned_mappings.len(), 2);
    let to_b = brain.learned_report(ids.memory, ids.b).expect("the mapping to B is in the engine");
    assert_eq!((to_b.most_links, to_b.links_refused, to_b.was_ever_full), (77, 0, false));
    // The limit that was left out is the engine's default of 1 million
    assert_eq!(brain.learned_report(ids.memory, ids.c).unwrap().most_links, 1_000_000);
    // A pair that has none, or one the other way round, has none in the engine either
    assert_eq!(brain.learned_report(ids.memory, ids.e), None);
    assert_eq!(brain.learned_report(ids.b, ids.memory), None);

    let (_, memory) = &brain.designer.cortical_areas[&ids.memory];
    assert!(memory.outgoing_mappings.contains(&ids.b) && memory.outgoing_mappings.contains(&ids.c));
    assert!(brain.designer.cortical_areas[&ids.b].1.incoming_mappings.contains(&ids.memory));
    assert!(brain.designer.is_connected(&ids.memory, &ids.c) && !brain.designer.is_connected(&ids.c, &ids.memory));
    // A learned mapping makes no synapses, so the counts are those of the genome
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_learned_mapping_is_stopped_and_reset_by_its_ends_and_keeps_its_links() {
    let (genome, ids) = learned_genome(None, None);
    let mut brain = TestBrain::new(genome);
    assert!(brain.wait_for_links(ids.memory, ids.b, 1), "no link in 20 seconds");
    // Memories don't run out while their area is stopped, and so their links stay
    block_on_thread(brain.designer.set_memory_area_frozen(ids.memory, true)).unwrap();
    // The switch of the area is another than that of the mapping
    assert_eq!(block_on_thread(brain.designer.is_mapping_frozen(ids.memory, ids.b)).unwrap(), Some(false));
    block_on_thread(brain.designer.set_mapping_frozen(ids.memory, ids.b, true)).unwrap();
    assert!(brain.learned_report(ids.memory, ids.b).unwrap().is_learning_frozen);
    assert!(!brain.learned_report(ids.memory, ids.c).unwrap().is_learning_frozen);
    let frozen = block_on_thread(brain.designer.frozen_learning()).unwrap();
    assert_eq!((frozen.memory_areas, frozen.mappings), (vec![ids.memory], vec![(ids.memory, ids.b)]));

    let links = u64::from(brain.learned_report(ids.memory, ids.b).unwrap().links);
    let reset = block_on_thread(brain.designer.reset_mapping_weights(ids.memory, ids.b)).unwrap();
    assert_eq!(reset.synapses, links);
    assert_eq!(u64::from(brain.learned_report(ids.memory, ids.b).unwrap().links), links);
    let into_b = block_on_thread(brain.designer.reset_incoming_weights(&[ids.b])).unwrap()[0];
    assert!(into_b.mappings >= 1 && into_b.synapses >= links);
    brain.stop();
}

#[test]
fn a_reset_forgets_in_a_memory_area_and_keeps_the_weights_of_the_others() {
    let (genome, ids) = learned_genome(None, None);
    let mut brain = TestBrain::new(genome);
    assert!(brain.wait_for_links(ids.memory, ids.b, 1), "no link in 20 seconds");
    let counts = block_on_thread(brain.designer.reset_areas(&[ids.b, ids.memory])).unwrap();
    assert_eq!(counts[0], 6, "the neurons of B");
    assert!(counts[1] >= 1, "the memories: {counts:?}");
    assert!(!brain.designer.is_engine_damaged());
    brain.stop();
}

#[test]
fn a_small_brain_loaded_from_a_file_learns_a_link_and_a_full_mapping_is_named_once() {
    // Made up, saved, loaded from the bytes: what the engine holds is what the file says
    let (genome, ids) = learned_genome(Some(1), None);
    let bytes = GenomeStorageLiteOrFull::Lite(genome).to_file_bytes().unwrap();
    let GenomeStorageLiteOrFull::Lite(loaded) = GenomeStorageLiteOrFull::<F>::from_file_bytes(&bytes).unwrap() else { panic!("lite") };
    let mut brain = TestBrain::new(loaded);
    assert!(brain.wait_for_links(ids.memory, ids.c, 1), "the mapping onto C made no link in 20 seconds");
    // The one onto B holds one at most, and refuses the others, which B has 6 neurons for
    assert!(brain.wait_for_links(ids.memory, ids.b, 1), "the mapping onto B made no link in 20 seconds");
    let start = Instant::now();
    while !brain.learned_report(ids.memory, ids.b).unwrap().was_ever_full && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let report = brain.learned_report(ids.memory, ids.b).unwrap();
    assert!(report.was_ever_full && report.links == 1 && report.links_refused > 0, "{report:?}");

    // The log line: nothing while the number is the one it saw, one line for the mapping that ran full when it changes, and no second
    let mut log = LearnedMappingLog::default();
    assert_eq!(block_on_thread(log.look(Some(0), &mut brain.designer)), []);
    assert_eq!(block_on_thread(log.look(None, &mut brain.designer)), []);
    let filled = brain.filled();
    assert_eq!(filled, 1);
    let named = block_on_thread(log.look(Some(filled), &mut brain.designer));
    assert_eq!(named, [FullLearnedMapping { source_name: "Memory".to_string(), destination_name: "B".to_string(), most_links: 1 }]);
    for _ in 0..3 {
        assert_eq!(block_on_thread(log.look(Some(filled), &mut brain.designer)), []);
    }
    // Another change of the number names it once more only if it is not named yet, which it is
    assert_eq!(block_on_thread(log.look(Some(filled + 1), &mut brain.designer)), []);
    assert_eq!(block_on_thread(log.look(Some(filled + 1), &mut brain.designer)), []);
    brain.stop();
}

#[test]
fn a_full_learned_mapping_stays_counted_once_when_its_destination_is_resized() {
    let (genome, ids) = learned_genome(Some(1), None);
    let mut brain = TestBrain::new(genome);
    let start = Instant::now();
    while brain.filled() == 0 && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let before = brain.learned_report(ids.memory, ids.b).unwrap();
    assert!(before.was_ever_full, "{before:?}");
    brain.resize(&ids.b, [2, 2, 2]).unwrap();
    let after = brain.learned_report(ids.memory, ids.b).unwrap();
    assert!(after.was_ever_full && after.links_refused >= before.links_refused, "{before:?} {after:?}");
    assert_eq!(brain.filled(), 1);
    brain.stop();
}

#[test]
fn a_mapping_that_is_removed_and_made_again_is_named_again() {
    let (genome, ids) = learned_genome(Some(1), None);
    let mut brain = TestBrain::new(genome);
    let start = Instant::now();
    while brain.filled() == 0 && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(brain.filled(), 1);
    let mut log = LearnedMappingLog::default();
    assert_eq!(block_on_thread(log.look(Some(1), &mut brain.designer)).len(), 1);
    assert_eq!(log.named.len(), 1);
    // Gone from the genome: the log forgets it, even if the number does not change
    let id = CorticalMappingLearnedMappingIdentifier { source: ids.memory, destination: ids.b };
    let learned: CorticalMappingLearnedMapping = brain.designer.learned_mappings.remove(&id).unwrap();
    assert_eq!(block_on_thread(log.look(Some(1), &mut brain.designer)), []);
    assert!(log.named.is_empty());
    // Made again, and the engine says it ran full: one more line
    brain.designer.learned_mappings.insert(id, learned);
    assert_eq!(block_on_thread(log.look(Some(2), &mut brain.designer)).len(), 1);
    assert_eq!(block_on_thread(log.look(Some(2), &mut brain.designer)), []);
    brain.stop();
}

#[test]
fn deleting_an_end_drops_the_learned_mappings_of_the_area_and_resizing_keeps_them() {
    let (genome, ids) = learned_genome(None, None);
    let mut brain = TestBrain::new(genome);
    brain.check_counts();

    // Resizing the destination keeps the mapping in the genome, and the engine still has it
    brain.resize(&ids.b, [2, 2, 2]).unwrap();
    assert_eq!(brain.designer.learned_mappings.len(), 2);
    assert!(brain.designer.cortical_areas[&ids.memory].1.outgoing_mappings.contains(&ids.b));
    assert!(brain.learned_report(ids.memory, ids.b).is_some());
    brain.check_counts();

    // What the engine counted about a mapping and its learning switch survive, though its links start over
    block_on_thread(brain.designer.set_mapping_frozen(ids.memory, ids.c, true)).unwrap();
    let before = brain.learned_report(ids.memory, ids.c).unwrap();
    brain.resize(&ids.c, [3, 2, 1]).unwrap();
    let after = brain.learned_report(ids.memory, ids.c).unwrap();
    assert_eq!((after.most_links, after.is_learning_frozen), (before.most_links, true));

    // Deleting the destination takes its mapping, in the genome and in the engine, and not the other one
    brain.delete(&[ids.b]).unwrap();
    assert_eq!(brain.designer.learned_mappings.keys().map(|id| id.destination).collect::<Vec<_>>(), [ids.c]);
    assert!(!brain.designer.cortical_areas[&ids.memory].1.outgoing_mappings.contains(&ids.b));
    assert!(brain.designer.cortical_areas[&ids.memory].1.outgoing_mappings.contains(&ids.c));
    assert!(brain.learned_report(ids.memory, ids.c).is_some());
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    brain.check_counts();
    brain.check_visualization();

    // Deleting the source takes the rest
    brain.delete(&[ids.memory]).unwrap();
    assert!(brain.designer.learned_mappings.is_empty());
    assert!(!brain.designer.cortical_areas[&ids.c].1.incoming_mappings.contains(&ids.memory));
    brain.check_counts();
    assert!(brain.is_bursting());
    brain.stop();
}

#[test]
fn a_learned_mapping_is_changed_where_it_stands_and_removed_alone_in_the_genome_and_the_engine() {
    let (genome, ids) = learned_genome(Some(77), None);
    let mut brain = TestBrain::new(genome);
    let pair = CorticalMappingLearnedMappingIdentifier { source: ids.memory, destination: ids.b };
    // Ordinary rules are not for this pair
    let result = block_on_thread(brain.designer.replace_mapping(ids.memory, ids.b, &[rule(2.0)]));
    assert!(matches!(result, Err(ReplaceMappingError::MemoryInputNotEditable { from, to }) if from == ids.memory && to == ids.b), "{:?}", result.err());

    assert!(brain.wait_for_links(ids.memory, ids.b, 1), "no link in 20 seconds");
    block_on_thread(brain.designer.set_memory_area_frozen(ids.memory, true)).unwrap();
    block_on_thread(brain.designer.set_mapping_frozen(ids.memory, ids.b, true)).unwrap();
    let before = brain.learned_report(ids.memory, ids.b).unwrap();
    // The flag is set for whoever leaves it out
    let mut settings = associative(9, PlasticityMode::CoFiring);
    settings.rule.is_associative = false;
    let delay = SynapticDelay::new(4).unwrap();
    let applied = block_on_thread(brain.designer.set_learned_mapping(ids.memory, ids.b, settings, delay, Vec::new())).unwrap();
    assert_eq!(applied, MappingApplied::InPlace);
    let expected = CorticalMappingLearnedMapping { properties: associative(9, PlasticityMode::CoFiring), delay, most_links: NonZeroU32::new(77), modulators: Vec::new() };
    assert_eq!(brain.designer.learned_mappings[&pair], expected);
    // Its links, its limit and its switch stay
    assert_eq!(brain.learned_report(ids.memory, ids.b), Some(before));
    assert!(before.is_learning_frozen && before.most_links == 77 && before.links > 0);

    // Refused before anything changes
    let mut refused = associative(9, PlasticityMode::CoFiring);
    refused.rule.learning_rate = 0.0;
    let result = block_on_thread(brain.designer.set_learned_mapping(ids.memory, ids.b, refused, delay, Vec::new()));
    assert!(matches!(result, Err(SetLearnedMappingError::Settings(_))), "{:?}", result.err());
    let result = block_on_thread(brain.designer.set_learned_mapping(ids.b, ids.c, associative(3, PlasticityMode::CoFiring), delay, Vec::new()));
    assert!(matches!(result, Err(SetLearnedMappingError::SourceNotMemory(id)) if id == ids.b), "{:?}", result.err());
    assert_eq!(brain.designer.learned_mappings[&pair], expected);

    // The other mapping out of the same area stays
    brain.delete_mapping(ids.memory, ids.b).unwrap();
    assert_eq!(brain.learned_report(ids.memory, ids.b), None);
    assert!(brain.learned_report(ids.memory, ids.c).is_some());
    assert_eq!(brain.designer.learned_mappings.keys().map(|id| id.destination).collect::<Vec<_>>(), [ids.c]);
    assert!(!brain.designer.cortical_areas[&ids.memory].1.outgoing_mappings.contains(&ids.b));
    assert!(!brain.designer.cortical_areas[&ids.b].1.incoming_mappings.contains(&ids.memory));
    // An empty list of rules is the same
    let applied = block_on_thread(brain.designer.replace_mapping(ids.memory, ids.c, &[])).unwrap();
    assert_eq!(applied, MappingApplied::Rebuilt);
    assert!(brain.designer.learned_mappings.is_empty() && brain.learned_report(ids.memory, ids.c).is_none());
    assert!(!brain.designer.is_connected(&ids.memory, &ids.c));
    brain.check_counts();
    assert!(brain.is_bursting());
    brain.stop();
}

//endregion

//region The order of the inputs of a neuron

// Power drives eight areas with one neuron each in every burst, and each of those drives Target through three entries. Target
// never fires and leaks nothing, so its charge is the sum of everything it got. The strengths are so far apart that the sum
// depends on the order they are added in.

const SOURCES: u8 = 8;
const STRENGTHS: [f32; 3] = [0.1, 3.0e5, 0.7];
const LOADS: usize = 8;
const ORDER_BURSTS: usize = 20;

fn many_inputs_genome() -> Vec<u8> {
    let mut builder = GenomeBuilder::<F>::init_void(
        GenomeObjectMetadata::new("Many inputs".to_string(), String::new()),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    let power = builder
        .add_cortical_area_with_spawning_request(
            GenomeObjectMetadata::new("Power".to_string(), String::new()),
            Default::default(),
            root,
            CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(()),
        )
        .unwrap();
    let power_layout = <CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout();
    let add = |builder: &mut GenomeBuilder<F>, name: &str, number: u8, threshold: f32| {
        let name = GenomeObjectMetadata::new(name.to_string(), String::new());
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(name, Default::default(), region, id::<CSTProcessingInterconnect>(number), one_neuron(threshold))
            .unwrap()
    };
    let map = |builder: &mut GenomeBuilder<F>, from, from_layout: NeuronLayoutVoxel<F>, to, strength: f32| {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(from_layout, layout([1, 1, 1]), ()).unwrap().into_enum();
        let synaptogenesis = VoxelToVoxelSynaptogenesisGenerator::<F, SMV2VMultiplierFloat32Definition>::new(
            mapper,
            VoxelToVoxelSynaptogenesisGeneratorParameters {
                axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::new(strength) },
                axon_bundle_internal: (),
                axon_bundle_scratch: (),
                axon_bundle_variance: (),
            },
        );
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(
                from,
                to,
                ConnectivityRuleIdentifier::AllToAll,
                SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(),
                None,
                SynapticDelay::SHORTEST,
            )
            .unwrap();
    };
    let target = add(&mut builder, "Target", 100, 1.0e30);
    for number in 1..=SOURCES {
        let source = add(&mut builder, &format!("Source {number}"), number, 1.0);
        map(&mut builder, power, power_layout.clone(), source, 100.0);
        for strength in STRENGTHS {
            map(&mut builder, source, layout([1, 1, 1]), target, strength * f32::from(number));
        }
    }
    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()).to_file_bytes().unwrap()
}

/// The entries of all mappings in the order the engine got them, and the bits of the charge of every neuron after each burst
fn order_and_charges(file: &[u8]) -> (Vec<(CorticalMappingVoxelToVoxelIdentifier, MappingEntryID)>, Vec<Vec<u32>>) {
    // Every load makes its hash maps anew, which gives them another order
    let GenomeStorageLiteOrFull::Lite(genome) = GenomeStorageLiteOrFull::<F>::from_file_bytes(file).unwrap() else { panic!("not a lite genome") };
    let OwnedEngine { designer, engine, frames: _frames, holds: _ } = OwnedEngine::new(genome);
    let mut entries: Vec<(usize, CorticalMappingVoxelToVoxelIdentifier, MappingEntryID)> = Vec::new();
    for (mapping_id, (_, context)) in &designer.mappings_voxel_to_voxel {
        for (entry_id, bundle) in &context.axon_bundle_indexes {
            entries.push((bundle.quant_to_usize(), mapping_id.clone(), *entry_id));
        }
    }
    entries.sort_by_key(|(bundle, ..)| *bundle);
    drop(designer);
    let mut engine = engine.join().unwrap();
    let mut charges = Vec::new();
    for _ in 0..ORDER_BURSTS {
        block_on_thread(engine.run_burst(false));
        let (_, connectome) = engine.get_connectome_allocator_and_connectome_data();
        charges.push(connectome.neuron_potentials.feagi_legacy_32_bit.store().iter().map(|charge| charge.deref().to_bits()).collect());
    }
    (entries.into_iter().map(|(_, mapping_id, entry_id)| (mapping_id, entry_id)).collect(), charges)
}

#[test]
fn a_genome_loaded_again_adds_up_the_inputs_of_its_neurons_in_the_same_order() {
    let file = many_inputs_genome();
    let (order, charges) = order_and_charges(&file);
    assert_eq!(order.len(), usize::from(SOURCES) * (1 + STRENGTHS.len()));
    assert!(charges.last().unwrap().iter().any(|bits| f32::from_bits(*bits) > 1.0e6), "the target got no input");
    for load in 1..LOADS {
        let (order_again, charges_again) = order_and_charges(&file);
        assert!(order == order_again, "load {load} gave the engine the mappings in another order");
        assert_eq!(charges, charges_again, "load {load} gave other charges");
    }
}

//endregion

#[test]
fn an_area_in_use_does_not_move_to_another_group_until_it_is_released() {
    use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, MotorUnit, Unit};
    use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D};
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let place = NewUnitPlace {
        parent_region: *brain.designer.get_root_brain_region_id(),
        anchor: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
        position_2d: GenomeObjectCoordinate2D::new_from_array([0, 0]),
    };
    let request = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor));
    let area = block_on_thread(brain.designer.create_cortical_unit(request, place, None, ResizeMemories::Refuse, None)).unwrap().created[0];
    let group = |brain: &TestBrain| brain.designer.cortical_areas[&area].0.get_unit_area().unwrap().group();
    let before = group(&brain);

    brain.designer.note_areas_used_by_agent(7, vec![area]);
    assert_eq!(brain.designer.move_unit_areas_to_groups(&[(area, 5)]), Err(MoveGroupsError::AreaUsedByAgent(area)));
    assert_eq!(group(&brain), before);
    // Staying where it is changes nothing for whoever uses it
    assert_eq!(brain.designer.move_unit_areas_to_groups(&[(area, before)]), Ok(vec![]));
    brain.designer.release_areas_used_by_agent(7);
    assert_eq!(brain.designer.move_unit_areas_to_groups(&[(area, 5)]), Ok(vec![area]));
    assert_eq!(group(&brain), 5);
    brain.stop();
}

#[test]
fn every_area_of_an_agent_with_another_size_is_told_at_once_and_nothing_changes() {
    use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, MotorUnit, SensorUnit, Unit};
    use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D};
    use crate::feagi_genome::genome_worker::genome_server::unit_areas::{create_unit_areas_channels, UnitAreasError, UnitAreasQuestion, UnitAreasQuestionKind};
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let root = *brain.designer.get_root_brain_region_id();
    let place = || NewUnitPlace {
        parent_region: root,
        anchor: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
        position_2d: GenomeObjectCoordinate2D::new_from_array([0, 0]),
    };
    let units = [
        CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity)),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor)),
    ];
    let areas = units.map(|unit| block_on_thread(brain.designer.create_cortical_unit(unit, place(), None, ResizeMemories::Refuse, None)).unwrap().created[0]);
    let before = brain.designer.cortical_areas.len();

    let (requester, mut responder) = create_unit_areas_channels::<F>();
    let question = UnitAreasQuestion {
        number: 1,
        kind: UnitAreasQuestionKind::Find,
        units: units.iter().map(|unit| unit.with_channels(2.try_into().unwrap())).collect(),
        unit_names: Vec::new(),
        stimulated_areas: Vec::new(),
        agent: None,
    };
    requester.questions.try_send(question).unwrap();
    assert!(block_on_thread(responder.answer_next(&mut brain.designer)));
    let answer = requester.answers.try_recv().unwrap();

    assert_eq!(answer.refused, Some(UnitAreasError::SizeDiffers));
    assert!(answer.areas.is_empty());
    for (unit, area) in areas.iter().enumerate() {
        let name = &brain.designer.cortical_areas[area].0.metadata.name;
        let conflict = answer.size_conflicts.iter().find(|conflict| conflict.cortical_id == *area).unwrap();
        assert_eq!((usize::from(conflict.unit), &conflict.name), (unit, name));
        assert_eq!(conflict.asked[0], 2 * conflict.found[0]);
    }
    assert_eq!(brain.designer.cortical_areas.len(), before);
    assert!(!brain.designer.is_used_by_agent(&areas[0]));
    brain.stop();
}

mod modulators;
mod board;
mod ports;
mod add_block;
mod missing_units;
mod failed_change;

//region Learned Forms

use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnectNMEnum;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemoryNMEnum;
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPowerNMEnum;
use crate::feagi_genome::basis::cortical_area::foundation::CTFoundationEnum;
use crate::feagi_genome::basis::cortical_area::processing::CTProcessingEnum;
use crate::feagi_genome::data::genomes::file::GENOME_FILE_HEADER_LENGTH;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped::Period as MemoryPeriod;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::MemoryNeuronState;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::NMFeagiLegacyMemoryDataNeuronInternal;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::feagi_genome::basis::cortical_area::CorticalTypedEnum;
use crate::feagi_genome::data::genomes::file::{GenomeFileKind, GenomeFileLoadError, StoredDataPlace};
use crate::feagi_genome::data::genomes::genome_builder::tests::{counters_not_default, neuron_not_default};
use crate::feagi_genome::data::genomes::storage::GenomeStorageFull;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::stored_links::{StoredLearnedSource, StoredLearnedSources};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::GenomeLoadError;
use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::feagi_connectome::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::basis::neurons::CorticalAreaNeuronCount;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisByGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisStorageOrGenerator};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyDataNeuronInternal;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::NMFeagiLegacyMemoryDataCorticalInternal;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::SynapseLearning;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDataAxonBundleInternal;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::{
    VoxelToVoxelInternalData, VoxelToVoxelSynapseInternalStorage, VoxelToVoxelSynaptogenesisStorage,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesisStorageOrGenerator as SynapticStorageOrGenerator;

/// [`genome`] with a plastic mapping from D to E. `rest` is what a new neuron of an interconnect area starts with: 0 as
/// converted genomes have it, or the 1 of built ones
fn keeps_learned_forms_genome(converted: bool) -> (GenomeStorageLite<F>, Ids) {
    let (builder, ids) = keeps_learned_forms_builder();
    let mut genome = builder.export_as_storage_genome_lite();
    if converted {
        keeps_learned_forms_as_converted(&mut genome);
    }
    (genome, ids)
}

/// Gives the neurons the rest countdown a converted genome has
fn keeps_learned_forms_as_converted(genome: &mut GenomeStorageLite<F>) {
    for area in genome.cortical_areas.values_mut() {
        if let CorticalTypedEnum::Processing(CTProcessingEnum::Interconnect(CSTProcessingInterconnectNMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(generator)))) =
            &mut area.neurogenesis
        {
            generator.neuron_internal.refractory_countdown = Period::QUANT_ZERO;
        }
    }
}

/// [`builder_without_mappings`] with a plastic connection from D to E
fn keeps_learned_forms_builder() -> (GenomeBuilder<F>, Ids) {
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([1, 1, 4]), layout([2, 3, 1]), ()).unwrap().into_enum();
    let mut properties = associative(3, PlasticityMode::CoFiring);
    properties.rule.is_associative = false;
    let generator = VoxelToVoxelSynaptogenesisGenerator::new(mapper, plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties).unwrap());
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(ids.d, ids.e, ConnectivityRuleIdentifier::AllToAll, SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
        .unwrap();
    (builder, ids)
}

/// The genome with learned data: in memory areas and plastic connections, and in a connectome everywhere. `missing` values are
/// left out of the data of the area or connection it names
fn keeps_learned_forms_full(genome: GenomeStorageLite<F>, connectome: bool, missing: (u32, u32)) -> GenomeStorageFull<F> {
    keeps_learned_forms_changed(genome, connectome, missing, true, |_, _| {})
}

type MemoryModel = NMFeagiLegacyMemoryQuantStandard32Bit;
type MemoryChange = fn(&mut NeurogenesisGeneratorUniformDefault<F, MemoryModel>, &mut Vec<NMFeagiLegacyMemoryDataNeuronInternal<MemoryModel>>);

/// [`keeps_learned_forms_full`], with learning `frozen` or not, and `change` made to the start data and the neurons of each memory area
fn keeps_learned_forms_changed(genome: GenomeStorageLite<F>, connectome: bool, missing: (u32, u32), frozen: bool, change: MemoryChange) -> GenomeStorageFull<F> {
    let (missing_neurons, missing_synapses) = missing;
    let cortical_areas = genome
        .cortical_areas
        .into_iter()
        .map(|(id, area)| {
            let CorticalAreaContainer { metadata, positioning, parent_region, neurogenesis, unit_area, modulators, visible, sub_group, _p } = area;
            let mut neurogenesis = neurogenesis.into_storage_or_generator::<F>();
            match &mut neurogenesis {
                CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(method)))) => {
                    let NeurogenesisStorageOrGenerator::Generator(generator) = method else { panic!("not a generator") };
                    let count = u32::try_from(generator.neuron_layout.get_number_neurons_to_allocate_for().quant_to_usize()).unwrap();
                    let mut neurons: Vec<_> = (0..count).map(|_| generator.neuron_internal.clone()).collect();
                    neurons[0] = neuron_not_default();
                    let internal = NMFeagiLegacyMemoryDataCorticalInternal::new(counters_not_default(), frozen);
                    let mut start = generator.clone();
                    change(&mut start, &mut neurons);
                    let storage = NeurogenesisByStorage::from_generator(&start, internal, neurons).unwrap();
                    *method = NeurogenesisStorageOrGenerator::Storage(storage);
                }
                CorticalTypedEnum::Processing(CTProcessingEnum::Interconnect(CSTProcessingInterconnectNMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(method))))
                    if connectome =>
                {
                    let NeurogenesisStorageOrGenerator::Generator(generator) = method else { panic!("not a generator") };
                    let count = u32::try_from(generator.neuron_layout.get_number_neurons_to_allocate_for().quant_to_usize()).unwrap() - missing_neurons;
                    let neurons = (0..count).map(|_| NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::new(3.0) }).collect();
                    let storage = NeurogenesisByStorage::new(
                        generator.neuron_layout.clone(),
                        generator.universal_properties,
                        generator.cortical_properties.clone(),
                        generator.cortical_internal.clone(),
                        generator.cortical_variance.clone(),
                        neurons,
                        generator.start_data(),
                    );
                    *method = NeurogenesisStorageOrGenerator::Storage(storage);
                }
                // Its neurons have no saved bytes
                CorticalTypedEnum::Foundation(CTFoundationEnum::Power(CSTFoundationPowerNMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(method)))) if connectome => {
                    let NeurogenesisStorageOrGenerator::Generator(generator) = method else { panic!("not a generator") };
                    let count = generator.neuron_layout.get_number_neurons_to_allocate_for().quant_to_usize();
                    let neurons = (0..count).map(|_| generator.neuron_internal.clone()).collect();
                    let storage = NeurogenesisByStorage::from_generator(generator, generator.cortical_internal.clone(), neurons).unwrap();
                    *method = NeurogenesisStorageOrGenerator::Storage(storage);
                }
                _ => {}
            }
            let mut copy = CorticalAreaContainer::new(metadata, positioning, parent_region, neurogenesis, unit_area, modulators);
            copy.visible = visible;
            copy.sub_group = sub_group;
            (id, copy)
        })
        .collect();
    let mappings_voxel_to_voxel = genome
        .mappings_voxel_to_voxel
        .into_iter()
        .map(|(id, mapping)| {
            let mut entries = HashMap::new();
            for (entry_id, entry) in mapping.get_mappings() {
                let synapse = match entry.synapse_model_parameters() {
                    SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => {
                        let count = u32::try_from(generator.get_number_synapses_to_allocate().quant_to_usize()).unwrap() - missing_synapses;
                        let mut learned = SynapseLearning::new(0.25);
                        learned.trace = 0.5;
                        let data = VoxelToVoxelInternalData {
                            synapses: VoxelToVoxelSynapseInternalStorage((0..count).map(|_| learned).collect()),
                            axon_bundle: SMV2VPlasticDataAxonBundleInternal { is_frozen: frozen },
                        };
                        let storage = VoxelToVoxelSynaptogenesisStorage::new(
                            generator.connectivity_rule().clone(),
                            crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::VoxelToVoxelSynaptogenesisStorageParameters {
                                synapse_internal_data: data.synapses,
                                axon_bundle_properties: generator.axon_bundle_properties().clone(),
                                axon_bundle_internal: data.axon_bundle,
                                axon_bundle_scratch: *generator.axon_bundle_scratch(),
                                axon_bundle_variance: *generator.axon_bundle_variance(),
                            },
                        );
                        SMV2VPlasticQuantEnum::Float32(SynapticStorageOrGenerator::Storage(storage)).into()
                    }
                    SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) if connectome => {
                        let count = u32::try_from(generator.get_number_synapses_to_allocate().quant_to_usize()).unwrap();
                        let data = VoxelToVoxelInternalData {
                            synapses: VoxelToVoxelSynapseInternalStorage((0..count).map(|_| ()).collect()),
                            axon_bundle: *generator.axon_bundle_internal(),
                        };
                        let storage = VoxelToVoxelSynaptogenesisStorage::from_generator(generator, data).unwrap();
                        SMV2VMultiplierQuantEnum::Float32(SynapticStorageOrGenerator::Storage(storage)).into()
                    }
                    SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => {
                        SMV2VMultiplierQuantEnum::Float32(SynapticStorageOrGenerator::Generator(generator.copy_as_generator())).into()
                    }
                };
                entries.insert(*entry_id, CorticalMappingEntryContainer::new(entry.connectivity_rule_id(), synapse, entry.delay(), entry.modulators().to_vec()));
            }
            (id, CorticalMappingVoxelToVoxelContainer::new(entries))
        })
        .collect();
    GenomeStorageFull {
        target_frequency: genome.target_frequency,
        root_brain_region: genome.root_brain_region,
        inner_brain_regions: genome.inner_brain_regions,
        cortical_areas,
        connectivity_rules: genome.connectivity_rules,
        mappings_voxel_to_voxel,
        memory_inputs: genome.memory_inputs,
        learned_mappings: genome.learned_mappings,
        modulators: genome.modulators,
        unit_owners: genome.unit_owners,
        owner_scope: genome.owner_scope,
        learned: None,
    }
}

fn keeps_learned_forms_loaded(full: GenomeStorageFull<F>) -> TestBrain {
    TestBrain::load_storage(GenomeStorageLiteOrFull::Full(full), None, CPURayonBurstEngineInitParameters::default().most_bytes).unwrap()
}

#[test]
fn keeps_learned_forms_a_genome_plus_and_a_connectome_keep_the_rules_of_their_genome() {
    for converted in [true, false] {
        let original = GenomeStorageLiteOrFull::Lite(keeps_learned_forms_genome(converted).0).to_file_bytes().unwrap();
        for (kind, connectome) in [(GenomeFileKind::GenomePlus, false), (GenomeFileKind::Connectome, true)] {
            // Region IDs are random, so the learned genome is made from the same file as the original
            let GenomeStorageLiteOrFull::Lite(genome) = GenomeStorageLiteOrFull::<F>::from_file_bytes(&original).unwrap() else { panic!("lite") };
            let full = keeps_learned_forms_full(genome, connectome, (0, 0));
            let bytes = full.to_learned_file_bytes(kind).unwrap();
            let loaded = GenomeStorageFull::<F>::from_learned_file_bytes(&bytes, kind).unwrap();
            assert!(loaded.to_learned_file_bytes(kind).unwrap() == bytes, "the learned data is not kept");
            let brain = keeps_learned_forms_loaded(loaded);
            let designed = GenomeStorageLiteOrFull::Lite(brain.designer.to_storage()).to_file_bytes().unwrap();
            assert!(designed == original, "{kind:?}, converted {converted}: the genome is not the original one");
            brain.stop();
        }
    }
}

#[test]
fn keeps_learned_forms_a_learned_connection_and_a_memory_source_can_be_edited_after_loading() {
    let (genome, ids) = keeps_learned_forms_genome(false);
    let mut brain = keeps_learned_forms_loaded(keeps_learned_forms_full(genome, false, (0, 0)));
    brain.replace(ids.d, ids.e, &[rule(2.0)]).unwrap();
    // A memory area itself can't be resized, so its source is, and it forgets
    block_on_thread(brain.designer.resize_cortical_area(&ids.s, [3, 1, 2], None, None, None, ResizeMemories::Forget)).unwrap();
    brain.check_counts();
    brain.stop();
}

#[test]
fn keeps_learned_forms_each_loader_refuses_the_other_kinds_and_data_that_does_not_fit() {
    let genome = || keeps_learned_forms_genome(false).0;
    let lite = GenomeStorageLiteOrFull::Lite(genome()).to_file_bytes().unwrap();
    let plus = keeps_learned_forms_full(genome(), false, (0, 0)).to_learned_file_bytes(GenomeFileKind::GenomePlus).unwrap();
    let connectome = keeps_learned_forms_full(genome(), true, (0, 0)).to_learned_file_bytes(GenomeFileKind::Connectome).unwrap();
    let full = |bytes: &[u8], kind| GenomeStorageFull::<F>::from_learned_file_bytes(bytes, kind).err();
    assert!(matches!(GenomeStorageLiteOrFull::<F>::from_file_bytes(&plus), Err(GenomeFileLoadError::IsAGenomePlus)));
    assert!(matches!(GenomeStorageLiteOrFull::<F>::from_file_bytes(&connectome), Err(GenomeFileLoadError::IsAConnectome)));
    assert!(matches!(full(&lite, GenomeFileKind::GenomePlus), Some(GenomeFileLoadError::IsAGenome)));
    assert!(matches!(full(&lite, GenomeFileKind::Connectome), Some(GenomeFileLoadError::IsAGenome)));
    assert!(matches!(full(&plus, GenomeFileKind::Connectome), Some(GenomeFileLoadError::IsAGenomePlus)));
    assert!(matches!(full(&connectome, GenomeFileKind::GenomePlus), Some(GenomeFileLoadError::IsAConnectome)));

    for (missing, is_area) in [((1, 0), true), ((0, 1), false)] {
        let bytes = keeps_learned_forms_full(genome(), true, missing).to_learned_file_bytes(GenomeFileKind::Connectome).unwrap();
        let Some(GenomeFileLoadError::StoredDataMismatch(place)) = full(&bytes, GenomeFileKind::Connectome) else { panic!("loaded") };
        assert_eq!(matches!(place, StoredDataPlace::Area(_)), is_area, "{place}");
    }
}

/// Fails instead of waiting for ever if `work` does not end
fn ends_in_time(work: impl FnOnce() + Send + 'static) {
    let started = Instant::now();
    let worker = std::thread::spawn(work);
    while !worker.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(120), "loading did not end");
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Err(panic) = worker.join() {
        std::panic::resume_unwind(panic);
    }
}

/// A learned file with other content, and its checksum made valid again
fn keeps_learned_forms_resealed(file: &[u8], content: &[u8]) -> Vec<u8> {
    let mut bytes = file[..GENOME_FILE_HEADER_LENGTH - 4].to_vec();
    bytes.extend_from_slice(&crc32fast::hash(content).to_le_bytes());
    bytes.extend_from_slice(content);
    bytes
}

/// Both learned files of the test genome, with their kinds
fn keeps_learned_forms_files() -> [(GenomeFileKind, Vec<u8>); 2] {
    [(GenomeFileKind::GenomePlus, false), (GenomeFileKind::Connectome, true)].map(|(kind, connectome)| {
        // Few memory slots, so that every byte of the file can be damaged in turn
        let mut genome = keeps_learned_forms_genome(false).0;
        for area in genome.cortical_areas.values_mut() {
            if let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(generator)))) =
                &mut area.neurogenesis
            {
                generator.neuron_layout = NeuronLayoutLinear::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(4));
            }
        }
        let file = keeps_learned_forms_full(genome, connectome, (0, 0)).to_learned_file_bytes(kind).unwrap();
        (kind, file)
    })
}

#[test]
fn keeps_learned_forms_a_cut_learned_file_is_an_error() {
    ends_in_time(|| {
        for (kind, file) in keeps_learned_forms_files() {
            let content = &file[GENOME_FILE_HEADER_LENGTH..];
            for length in 0..content.len() {
                let cut = keeps_learned_forms_resealed(&file, &content[..length]);
                assert!(matches!(GenomeStorageFull::<F>::from_learned_file_bytes(&cut, kind), Err(GenomeFileLoadError::Decode(_))), "{kind:?} cut at {length}");
                let cut = &file[..GENOME_FILE_HEADER_LENGTH + length];
                assert!(matches!(GenomeStorageFull::<F>::from_learned_file_bytes(cut, kind), Err(GenomeFileLoadError::ChecksumMismatch { .. })), "{kind:?} cut at {length}");
            }
        }
    });
}

#[test]
fn keeps_learned_forms_changed_bytes_and_huge_counts_end_quickly() {
    ends_in_time(|| {
        // The largest number a count can be written as
        const HUGE: [u8; 10] = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01];
        for (kind, file) in keeps_learned_forms_files() {
            let content = &file[GENOME_FILE_HEADER_LENGTH..];
            for position in 0..content.len() {
                for change in [content[position] ^ 0xFF, 0x00, 0x01, 0x7F, 0x80, content[position].wrapping_add(1)] {
                    let mut damaged = content.to_vec();
                    damaged[position] = change;
                    let _ = GenomeStorageFull::<F>::from_learned_file_bytes(&keeps_learned_forms_resealed(&file, &damaged), kind);
                }
                let mut damaged = content.to_vec();
                damaged.splice(position..=position, HUGE);
                let _ = GenomeStorageFull::<F>::from_learned_file_bytes(&keeps_learned_forms_resealed(&file, &damaged), kind);
            }
        }
    });
}

/// A connectome with numbers no healthy brain holds: in memory neurons, countdowns, weights and traces. Two memory neurons in
/// use have one pattern
fn keeps_learned_forms_odd_numbers() -> (Vec<u8>, Ids) {
    let (genome, ids) = keeps_learned_forms_genome(false);
    let full = keeps_learned_forms_changed(genome, true, (0, 0), false, |_, neurons| {
        neurons[0].memory.state = MemoryNeuronState::ShortTerm;
        neurons[0].memory.lifespan = MemoryPeriod::new(f32::NAN);
        neurons[0].memory.lifespan_growth = MemoryPeriod::new(f32::NEG_INFINITY);
        neurons[0].memory.initial_lifespan = MemoryPeriod::new(-1.0);
        neurons[0].charge = CorticalAreaNeuronPotential::new(f32::NAN);
        neurons[0].refractory_countdown = MemoryPeriod::new(f32::NAN);
        neurons[1] = neurons[0].clone();
        neurons[1].memory.lifespan = MemoryPeriod::new(0.5);
        neurons[2] = neurons[0].clone();
        neurons[2].memory.state = MemoryNeuronState::LongTerm;
        neurons[2].memory.lifespan = MemoryPeriod::new(f32::INFINITY);
        neurons[2].charge = CorticalAreaNeuronPotential::new(f32::INFINITY);
        neurons[2].refractory_countdown = MemoryPeriod::new(f32::INFINITY);
    });
    let file = full.to_learned_file_bytes(GenomeFileKind::Connectome).unwrap();
    let mut content = file[GENOME_FILE_HEADER_LENGTH..].to_vec();
    let pair = |first: f32, second: f32| [first.to_le_bytes(), second.to_le_bytes()].concat();
    // Every other neuron keeps its countdown, so that areas still fire and their synapses are used
    let countdowns = [pair(f32::NAN, 3.0), pair(f32::INFINITY, 3.0), pair(-1.0, 3.0)];
    let synapses = [pair(f32::NAN, 0.5), pair(f32::INFINITY, f32::NAN), pair(f32::NEG_INFINITY, f32::INFINITY), pair(-1.0, -1.0)];
    for (saved, odd) in [(pair(3.0, 3.0), &countdowns[..]), (pair(0.25, 0.5), &synapses[..])] {
        let mut found = 0;
        let mut at = 0;
        while at + saved.len() <= content.len() {
            if content[at..at + saved.len()] == saved[..] {
                content[at..at + saved.len()].copy_from_slice(&odd[found % odd.len()]);
                found += 1;
                at += saved.len();
            } else {
                at += 1;
            }
        }
        assert!(found >= odd.len(), "{found}");
    }
    (keeps_learned_forms_resealed(&file, &content), ids)
}

#[test]
fn keeps_learned_forms_numbers_are_kept_as_saved() {
    let (bytes, _) = keeps_learned_forms_odd_numbers();
    let loaded = GenomeStorageFull::<F>::from_learned_file_bytes(&bytes, GenomeFileKind::Connectome).unwrap();
    assert!(loaded.to_learned_file_bytes(GenomeFileKind::Connectome).unwrap() == bytes, "the numbers are not kept");
}

#[test]
fn keeps_learned_forms_a_brain_with_odd_numbers_bursts() {
    let (bytes, ids) = keeps_learned_forms_odd_numbers();
    let mut brain = keeps_learned_forms_loaded(GenomeStorageFull::<F>::from_learned_file_bytes(&bytes, GenomeFileKind::Connectome).unwrap());
    // A rest longer than any that was saved, which only a neuron that fires gets
    let mut properties = brain.designer.get_editable_cortical_properties(&ids.d).unwrap();
    let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(legacy)) = &mut properties else { panic!("not a legacy area") };
    legacy.cortical_properties.refractory_period = Period::new(1000.0);
    block_on_thread(brain.designer.set_editable_cortical_properties(&ids.d, properties, ResizeMemories::Forget)).unwrap();
    // Makes the source of the plastic connection fire
    brain.replace(ids.power, ids.d, &[rule(1.0)]).unwrap();
    brain.run(50);
    let held = brain.read(GenomeFileKind::Connectome);
    let countdowns = keeps_learned_forms_countdowns(&held, ids.d);
    assert!(countdowns.iter().any(|countdown| countdown.is_finite() && *countdown > 3.0), "D did not fire: {countdowns:?}");
    let synapses = keeps_learned_forms_synapses(&held, ids.d, ids.e);
    assert!(synapses.iter().any(|synapse| synapse.weight.quant_to_f64().is_nan()), "no odd weight in the engine");
    brain.stop();
}

//region Read out from a running brain

use crate::feagi_genome::genome_worker::genome_file_worker::{GenomeFileWorkerBuilder, GenomeLoading};
use crate::feagi_genome::genome_worker::genome_load::{check, check_runnable, create_load_step_channels, BuiltInGenomes, GenomeSource};
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::genome_worker::genome_server::genome_copy::{answer_genome_copy, create_genome_copy_channels, GenomeCopyQuestion, GenomeCopyRequester, GenomeCopyResponder};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaEdit, CorticalAreaRequests, CorticalAreaResponses, EditCorticalAreaFeagiRequestMessage, OwnCorticalAreaChanges};
use crate::feagi_genome::genome_worker::genome_server::requests::category_structs::GenomeManagerRequesters;
use crate::feagi_genome::genome_worker::genome_server::unit_areas::{create_unit_areas_channels, AskingAgent, Changes, UnitAreasAnswerKind, UnitAreasQuestion, UnitAreasQuestionKind, UnitAreasRequester};
use crate::feagi_genome::genome_worker::genome_server::worker_builder::GenomeManagerWorkerBuilder;
use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, SensorUnit, Unit};
use core::future::Future;
use core::pin::{pin, Pin};
use core::task::{Context, Poll, Waker};
use crate::feagi_genome::basis::cortical_area::foundation::CorticalIdentifierFoundation;
use crate::basis::parallelism::feagi_signal::signal_traits::FeagiSignalListener;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{self, GenomeFileError, GenomeFileRequestCategory, GenomeFileRequests, GenomeFileResponses, LeftOut};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_upload::GenomeFileUploads;
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend as Channels;
use crate::basis::parallelism::feagi_signal::implementations::std_signal::FeagiSignalStdBackend;

use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedDecimalTrait;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisMethod;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMInternalDataTag, NeuronModelInternalData};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;
use super::export::{plan_areas, plan_ranges, PlannedRange, BYTES_PER_ITEM, MOST_BYTES_PER_STEP};

impl TestBrain {
    fn run(&mut self, bursts: u64) {
        let end = self.bursts() + bursts;
        let started = Instant::now();
        while self.bursts() < end {
            assert!(started.elapsed() < Duration::from_secs(60), "the engine does not burst");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn pause(&mut self) {
        block_on_thread(self.designer.send(NeuralProcessingUnitRequest::Pause)).unwrap();
        self.designer.state = DesignerGenomeState::Paused;
    }

    fn read(&mut self, kind: GenomeFileKind) -> GenomeStorageFull<F> {
        block_on_thread(self.designer.to_storage_full(kind == GenomeFileKind::Connectome)).unwrap()
    }

    fn file(&mut self, kind: GenomeFileKind) -> Vec<u8> {
        self.read(kind).to_learned_file_bytes(kind).unwrap()
    }

    fn rules(&self) -> Vec<u8> {
        GenomeStorageLiteOrFull::Lite(self.designer.to_storage()).to_file_bytes().unwrap()
    }
}

fn keeps_learned_forms_from_file(bytes: &[u8], kind: GenomeFileKind) -> TestBrain {
    let full = GenomeStorageFull::<F>::from_learned_file_bytes(bytes, kind).unwrap();
    TestBrain::load_paused(GenomeStorageLiteOrFull::Full(full), None, CPURayonBurstEngineInitParameters::default().most_bytes).unwrap()
}

fn keeps_learned_forms_synapses(full: &GenomeStorageFull<F>, source: CorticalIdentifier, destination: CorticalIdentifier) -> Vec<SynapseLearning<f32>> {
    keeps_learned_forms_data(full, source, destination).synapses.0
}

fn keeps_learned_forms_bundle(full: &GenomeStorageFull<F>, source: CorticalIdentifier, destination: CorticalIdentifier) -> SMV2VPlasticDataAxonBundleInternal {
    keeps_learned_forms_data(full, source, destination).axon_bundle
}

fn keeps_learned_forms_data(full: &GenomeStorageFull<F>, source: CorticalIdentifier, destination: CorticalIdentifier) -> VoxelToVoxelInternalData<SMV2VPlasticFloat32Definition> {
    let mapping = &full.mappings_voxel_to_voxel[&CorticalMappingVoxelToVoxelIdentifier { source, destination }];
    let entry = mapping.get_mappings().values().next().unwrap();
    let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(SynapticStorageOrGenerator::Storage(storage))) = entry.synapse_model_parameters() else {
        panic!("no learned data")
    };
    storage.copy_internal_data()
}

fn keeps_learned_forms_countdowns(full: &GenomeStorageFull<F>, area: CorticalIdentifier) -> Vec<f64> {
    let CorticalTypedEnum::Processing(CTProcessingEnum::Interconnect(CSTProcessingInterconnectNMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(
        NeurogenesisStorageOrGenerator::Storage(storage),
    )))) = &full.cortical_areas[&area].neurogenesis
    else {
        panic!("no stored neurons")
    };
    let layout = storage.get_neuron_layout();
    (0..layout.get_number_neurons_to_allocate_for().quant_to_usize())
        .map(|neuron| storage.spawn_neuron_data_at(layout, &CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron)).0.refractory_countdown.quant_to_f64())
        .collect()
}

/// How many slots of a memory area hold a memory neuron in the saved data
fn keeps_learned_forms_used_memories(full: &GenomeStorageFull<F>, area: CorticalIdentifier) -> usize {
    let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(
        NeurogenesisStorageOrGenerator::Storage(storage),
    )))) = &full.cortical_areas[&area].neurogenesis
    else {
        panic!("no stored neurons")
    };
    let layout = storage.get_neuron_layout();
    let fresh: NMFeagiLegacyMemoryDataNeuronInternal<MemoryModel> = Default::default();
    (0..layout.get_number_neurons_to_allocate_for().quant_to_usize())
        .filter(|neuron| storage.spawn_neuron_data_at(layout, &CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(*neuron)).0.memory != fresh.memory)
        .count()
}

/// [`keeps_learned_forms_builder`] with what makes it learn: D and E driven by power, and the memory area linked onto B
fn keeps_learned_forms_driven(converted: bool) -> (GenomeStorageLite<F>, Ids) {
    let (mut builder, ids) = keeps_learned_forms_builder();
    for (to, dimensions) in [(ids.d, [1, 1, 4]), (ids.e, [2, 3, 1])] {
        let power_layout = <CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout();
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(power_layout, layout(dimensions), ()).unwrap().into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(ids.power, to, ConnectivityRuleIdentifier::AllToAll, SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
            .unwrap();
    }
    builder.add_learned_mapping(ids.memory, ids.b, associative(3, PlasticityMode::CoFiring), SynapticDelay::SHORTEST, None).unwrap();
    let mut genome = builder.export_as_storage_genome_lite();
    if converted {
        keeps_learned_forms_as_converted(&mut genome);
    }
    (genome, ids)
}

#[test]
fn keeps_learned_forms_a_running_brain_comes_back_from_its_genome_plus_and_connectome() {
    for converted in [true, false] {
        for kind in [GenomeFileKind::GenomePlus, GenomeFileKind::Connectome] {
            let (genome, ids) = keeps_learned_forms_driven(converted);
            let mut brain = TestBrain::new(genome);
            let original = brain.rules();
            keeps_learned_forms_pause_with_links(&mut brain, &ids);
            let report = block_on_thread(brain.designer.query_memory_area(&ids.memory)).unwrap().expect("a memory area");
            assert!(report.memories > 0, "{kind:?}: no memory is held when saving");
            let held = brain.read(kind);
            let used = keeps_learned_forms_used_memories(&held, ids.memory);
            assert_eq!(used, usize::try_from(report.memories).unwrap(), "{kind:?}: the memories are not in the saved data");
            let synapses = keeps_learned_forms_synapses(&held, ids.d, ids.e);
            assert!(synapses.iter().any(|synapse| *synapse != SynapseLearning::new(1.0)), "{kind:?}: nothing was learned");
            let links = keeps_learned_forms_links(&held);
            let counted = block_on_thread(brain.designer.query_learned_mapping(ids.memory, ids.b)).unwrap().expect("a learned mapping").links;
            assert!(counted > 0, "{kind:?}: no links were learned");
            assert_eq!(links.len(), counted as usize, "{kind:?}: not every link is in the saved data");
            let learned = held.to_learned_file_bytes(kind).unwrap();
            let mut copy = keeps_learned_forms_from_file(&learned, kind);
            assert!(copy.file(kind) == learned, "{kind:?}: the data changed on the way");
            assert!(copy.rules() == original, "{kind:?}: the rules changed");
            let of_copy = block_on_thread(copy.designer.query_memory_area(&ids.memory)).unwrap();
            assert_eq!(of_copy, Some(report), "{kind:?}: the copy holds other memories");
            let read = copy.read(kind);
            assert_eq!(keeps_learned_forms_links(&read), links, "{kind:?}: ends or weights of links changed");
            assert_eq!(block_on_thread(copy.designer.query_learned_mapping(ids.memory, ids.b)).unwrap().unwrap().links, counted, "{kind:?}");
            brain.stop();
            copy.stop();
        }
    }
}

/// The checks of a load take both learned forms, and say what each file does not hold
#[test]
fn keeps_learned_forms_the_checks_of_a_load_take_them_and_say_what_is_left_out() {
    let (genome, ids) = keeps_learned_forms_driven(false);
    let mut brain = TestBrain::new(genome);
    // Memories live a few bursts: paused where some are held
    keeps_learned_forms_pause_with_links(&mut brain, &ids);
    for kind in [GenomeFileKind::GenomePlus, GenomeFileKind::Connectome] {
        let checked = check::<F>(GenomeSource::Upload(brain.file(kind)), &BuiltInGenomes::default()).unwrap_or_else(|error| panic!("{kind:?}: {error}"));
        let connectome = kind == GenomeFileKind::Connectome;
        assert_eq!(checked.left_out, LeftOut { learned_links: false, replay_patterns: true, run_state: connectome }, "{kind:?}");
        assert!(matches!(checked.genome, GenomeStorageLiteOrFull::Full(_)), "{kind:?}");
        check_runnable(&checked.genome).unwrap();
    }
    let design = check::<F>(GenomeSource::Upload(brain.rules()), &BuiltInGenomes::default()).unwrap();
    assert_eq!(design.left_out, LeftOut::default());
    brain.stop();
}

#[test]
fn keeps_learned_forms_a_read_out_neither_pauses_nor_changes_the_engine() {
    let (genome, _) = keeps_learned_forms_driven(false);
    let mut brain = TestBrain::new(genome);
    brain.run(100);
    brain.read(GenomeFileKind::Connectome);
    assert!(matches!(brain.designer.state, DesignerGenomeState::Running));
    assert!(brain.is_bursting());
    brain.pause();
    let first = brain.file(GenomeFileKind::Connectome);
    brain.read(GenomeFileKind::GenomePlus);
    assert!(brain.file(GenomeFileKind::Connectome) == first);
    brain.stop();
}

/// A plastic connection whose synapses each hold their own number, loaded, read out and compared. All to all, or from one voxel to all
fn keeps_learned_forms_numbered_synapses(source_neurons: usize, destination_neurons: usize, from_one_voxel: bool) {
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    let mut add = |number: u8, neurons: usize| {
        let metadata = GenomeObjectMetadata::new(format!("Area {number}"), String::new());
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(metadata, Default::default(), ids.region, id::<CSTProcessingInterconnect>(number), interconnect([1, 1, neurons]))
            .unwrap()
    };
    let (from, to) = (add(20, source_neurons), add(21, destination_neurons));
    let (sources, destinations) = (layout([1, 1, source_neurons]), layout([1, 1, destination_neurons]));
    let (mapper, rule, synapses) = if from_one_voxel {
        let voxel = ConnectivityRuleVoxelToAllParameters(CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([0, 0, source_neurons - 1]));
        let id = UserDefinedConnectivityRuleID::from_id_bytes([1; 8]);
        let rule = builder
            .add_connectivity_rule_with_typed_parameters::<ConnectivityRuleMapperVoxelToAll<F>>(GenomeObjectMetadata::new("From one voxel".to_string(), String::new()), voxel.clone(), Some(id))
            .unwrap();
        (ConnectivityRuleMapperVoxelToAll::init_generator(sources, destinations, voxel).unwrap().into_enum(), rule, destination_neurons)
    } else {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(sources, destinations, ()).unwrap().into_enum();
        (mapper, ConnectivityRuleIdentifier::AllToAll, source_neurons * destination_neurons)
    };
    // A voxel mapping in a file never learns as a memory connection does
    let mut properties = associative(3, PlasticityMode::CoFiring);
    properties.rule.is_associative = false;
    let generator = VoxelToVoxelSynaptogenesisGenerator::new(mapper, plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties).unwrap());
    let numbered: Vec<_> = (0..u32::try_from(synapses).unwrap())
        .map(|number| SynapseLearning::new((number + 1) as f32))
        .collect();
    let data = VoxelToVoxelInternalData {
        synapses: VoxelToVoxelSynapseInternalStorage(numbered.clone()),
        axon_bundle: SMV2VPlasticDataAxonBundleInternal { is_frozen: true },
    };
    let storage = VoxelToVoxelSynaptogenesisStorage::from_generator(&generator, data).unwrap();
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(from, to, rule, SMV2VPlasticQuantEnum::Float32(SynapticStorageOrGenerator::Storage(storage)).into(), None, SynapticDelay::SHORTEST)
        .unwrap();
    let full = builder.export_as_storage_genome_full();
    let mut brain = TestBrain::load_paused(GenomeStorageLiteOrFull::Full(full), None, CPURayonBurstEngineInitParameters::default().most_bytes).unwrap();
    let full = brain.read(GenomeFileKind::GenomePlus);
    let read = keeps_learned_forms_synapses(&full, from, to);
    assert_eq!(read.len(), numbered.len());
    assert!(read == numbered, "the synapses came out in another order");
    assert!(keeps_learned_forms_bundle(&full, from, to).is_frozen, "the bundle data was lost");
    brain.stop();
}

#[test]
fn keeps_learned_forms_synapses_of_a_rule_that_is_not_one_to_one_keep_their_order() {
    keeps_learned_forms_numbered_synapses(4, 6, false);
}

#[test]
fn keeps_learned_forms_synapses_of_a_rule_from_one_voxel_keep_their_order() {
    keeps_learned_forms_numbered_synapses(4, 24, true);
}

#[test]
fn keeps_learned_forms_a_connection_of_one_synapse_more_than_an_answer_comes_back_whole() {
    // More than the one step it starts in holds
    assert!(5 * 52_429 > (MOST_BYTES_PER_STEP - BYTES_PER_ITEM) / size_of::<SynapseLearning<f32>>());
    keeps_learned_forms_numbered_synapses(5, 52_429, false);
}

/// Proves only that repeated read outs leave at least half the bursts per second. Not that no burst is lost, which varies with the computer
#[test]
fn keeps_learned_forms_read_outs_keep_at_least_half_the_burst_rate() {
    const WINDOW: Duration = Duration::from_secs(3);
    // A rate that the computer holds also while other tests run: a debug build doesn't reach 30 then, and the two rates compare nothing
    let frequency = if cfg!(debug_assertions) { 5.0 } else { 30.0 };
    let mut brain = keeps_learned_forms_large_brain(frequency);
    assert!(brain.is_bursting());

    let (before, started) = (brain.bursts(), Instant::now());
    std::thread::sleep(WINDOW);
    let quiet = (brain.bursts() - before) as f64 / started.elapsed().as_secs_f64();

    let (before, started) = (brain.bursts(), Instant::now());
    let mut read_outs = 0;
    while started.elapsed() < WINDOW {
        for kind in [GenomeFileKind::GenomePlus, GenomeFileKind::Connectome] {
            brain.read(kind);
            read_outs += 1;
        }
    }
    let busy = (brain.bursts() - before) as f64 / started.elapsed().as_secs_f64();

    let Resultant::QueryMetrics(metrics) = block_on_thread(brain.designer.request_edit(ConnectomeEditQueryMetrics.into())).unwrap() else { panic!("not metrics") };
    println!("bursts per second: {quiet:.1} quiet, {busy:.1} during {read_outs} read outs; late: {}, by at most {:?}", metrics.0.late_bursts, metrics.0.late_by_longest);
    assert!(busy >= quiet / 2.0, "{busy:.1} bursts per second during read outs, {quiet:.1} without");
    brain.stop();
}

/// Two connections that learn, of more than one step each to read out, bursting at this rate
fn keeps_learned_forms_large_brain(frequency: f64) -> TestBrain {
    let (mut builder, ids) = keeps_learned_forms_builder();
    let mut add = |number: u8| {
        let metadata = GenomeObjectMetadata::new(format!("Area {number}"), String::new());
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(metadata, Default::default(), ids.region, id::<CSTProcessingInterconnect>(number), interconnect([1, 1, 600]))
            .unwrap()
    };
    let (from, to) = (add(20), add(21));
    for (source, destination) in [(from, to), (to, from)] {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([1, 1, 600]), layout([1, 1, 600]), ()).unwrap().into_enum();
        let mut properties = associative(3, PlasticityMode::CoFiring);
        properties.rule.is_associative = false;
        let generator = VoxelToVoxelSynaptogenesisGenerator::new(mapper, plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties).unwrap());
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(source, destination, ConnectivityRuleIdentifier::AllToAll, SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into(), None, SynapticDelay::SHORTEST)
            .unwrap();
    }
    let mut brain = TestBrain::new(builder.export_as_storage_genome_lite());
    block_on_thread(brain.designer.set_target_frequency(TargetFrequency::new_from_frequency(frequency).unwrap())).unwrap();
    brain
}

/// The genome file worker, with the test standing in for the genome manager
struct FileWorker {
    files: FeagiCategoryRequester<GenomeFileRequestCategory, Channels>,
    copies: GenomeCopyResponder<F>,
    worker: FeagiWorker<FeagiStdThreadSpawner, Channels, (), ()>,
}

impl FileWorker {
    fn start(brain: &TestBrain) -> Self {
        let (genome, copies) = create_genome_copy_channels::<F>();
        let (files, worker) = Self::spawn(brain.designer.connectome.clone(), genome);
        Self { files, copies, worker }
    }

    fn spawn(
        connectome: ConnectomeRequester<F, SingleEngineIndexing>,
        genome: GenomeCopyRequester<F>,
    ) -> (FeagiCategoryRequester<GenomeFileRequestCategory, Channels>, FeagiWorker<FeagiStdThreadSpawner, Channels, (), ()>) {
        let (steps, _) = create_load_step_channels::<F>();
        let (_, old_brain_gone) = FeagiSignalStdBackend::create_signal_pair::<()>();
        let (_, brain_access) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
        let loading = GenomeLoading { steps, old_brain_gone, brain_access, connectome, built_in_genomes: BuiltInGenomes { barebones: None, essential: None } };
        let builder = GenomeFileWorkerBuilder::<F, GenomeFileUploads>::new(None);
        let ((files, responder), (_, uploads)) = builder.spawn_related_channel_pairs();
        let (worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responder, uploads, genome, loading)).unwrap();
        (files, worker)
    }

    /// A download of this kind of file, with what it leaves out
    fn download(&mut self, brain: &mut TestBrain, kind: GenomeFileKind) -> Result<(Vec<u8>, LeftOut), GenomeFileError> {
        let mut files = self.files.clone();
        let made = std::thread::spawn(move || {
            let request = match kind {
                GenomeFileKind::Genome => panic!("not a learned form"),
                GenomeFileKind::GenomePlus => GenomeFileRequests::ReadDownloadGenomePlus(genome_file::ReadDownloadGenomePlusFeagiRequestMessage {}),
                GenomeFileKind::Connectome => GenomeFileRequests::ReadDownloadConnectome(genome_file::ReadDownloadConnectomeFeagiRequestMessage {}),
            };
            match block_on_thread(files.make_request(request)).unwrap() {
                GenomeFileResponses::ReadDownloadGenomePlus(reply) => reply.map(|reply| (reply.bytes, reply.left_out)),
                GenomeFileResponses::ReadDownloadConnectome(reply) => reply.map(|reply| (reply.bytes, reply.left_out)),
                _ => panic!("no reply"),
            }
        });
        let started = Instant::now();
        while !made.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(120), "the download did not end");
            block_on_thread(answer_genome_copy(&self.copies, Ok(&mut brain.designer)));
            std::thread::sleep(Duration::from_millis(1));
        }
        made.join().unwrap()
    }

    fn stop(mut self) {
        block_on_thread(self.worker.stop()).unwrap();
        self.worker.join().unwrap();
    }
}

#[test]
fn keeps_learned_forms_downloaded_files_load_and_download_the_same() {
    for kind in [GenomeFileKind::GenomePlus, GenomeFileKind::Connectome] {
        let (genome, ids) = keeps_learned_forms_driven(false);
        let mut brain = TestBrain::new(genome);
        let mut files = FileWorker::start(&brain);
        let original = brain.rules();
        keeps_learned_forms_pause_with_links(&mut brain, &ids);
        let (file, left_out) = files.download(&mut brain, kind).unwrap();
        let connectome = kind == GenomeFileKind::Connectome;
        assert_eq!(left_out, LeftOut { learned_links: false, replay_patterns: true, run_state: connectome }, "{kind:?}");

        // Without a burst since it was loaded
        let mut copy = keeps_learned_forms_from_file(&file, kind);
        let mut files_of_copy = FileWorker::start(&copy);
        let (again, left_out) = files_of_copy.download(&mut copy, kind).unwrap();
        assert!(again == file, "{kind:?}: the file changed on the way");
        assert!(copy.rules() == original, "{kind:?}: the genome changed");
        assert_eq!(left_out, LeftOut { learned_links: false, replay_patterns: true, run_state: connectome }, "{kind:?}");
        files.stop();
        files_of_copy.stop();
        brain.stop();
        copy.stop();
    }
}

/// The genome manager over the test engine, at one burst a second
struct ManagedBrain {
    /// Only its engine is used. The genome manager has a genome of its own
    engine: TestBrain,
    manager: FeagiWorker<FeagiStdThreadSpawner, Channels, (), ()>,
    requesters: GenomeManagerRequesters<Channels>,
    unit_areas: UnitAreasRequester<F>,
}

impl ManagedBrain {
    /// With the end that asks the manager for copies
    fn start() -> (Self, GenomeCopyRequester<F>) {
        let (genome, _) = keeps_learned_forms_driven(false);
        let engine = TestBrain::load_paused(GenomeStorageLiteOrFull::Lite(genome), None, CPURayonBurstEngineInitParameters::default().most_bytes).unwrap();
        let frequency = TargetFrequency::new_from_frequency(1.0).unwrap();
        let essentials = GenomeBuilder::<F>::init_essentials_genome(frequency).export_as_storage_genome_lite();
        let (copies, copy_responder) = create_genome_copy_channels::<F>();
        let (unit_areas, unit_areas_responder) = create_unit_areas_channels::<F>();
        let (state, mut states) = FeagiSignalStdBackend::create_signal_pair::<BrainAccess>();
        let builder = GenomeManagerWorkerBuilder::with_genome(GenomeStorageLiteOrFull::Lite(essentials))
            .with_genome_copies(copy_responder)
            .with_unit_areas(unit_areas_responder)
            .with_state_signal(state);
        let (requesters, responders) = builder.spawn_related_channel_pairs();
        let (manager, ()) = builder.build_worker(&FeagiStdThreadSpawner, (responders, engine.designer.connectome.clone())).unwrap();
        let started = Instant::now();
        while states.try_take().unwrap() != Some(BrainAccess::Running) {
            assert!(started.elapsed() < Duration::from_secs(120), "the brain does not run");
            std::thread::sleep(Duration::from_millis(1));
        }
        (Self { engine, manager, requesters, unit_areas }, copies)
    }

    /// The next read out stays in the engine. The first says when it is there, the second lets it go
    fn hold_read_out(&mut self) -> (Receiver<()>, Sender<()>) {
        let (reached, is_reached) = channel();
        let (release, released) = channel();
        self.engine.gates.send(ReadOutGate { reached, release: released }).unwrap();
        (is_reached, release)
    }

    fn stop(mut self) {
        block_on_thread(self.manager.stop()).unwrap();
        self.manager.join().unwrap();
        self.engine.stop();
    }
}

fn keeps_learned_forms_polled<Output>(future: &mut Pin<&mut impl Future<Output = Output>>) -> Option<Output> {
    match future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(output) => Some(output),
        Poll::Pending => None,
    }
}

type ManagerCopy = Result<GenomeStorageLiteOrFull<F>, GenomeFileError>;

async fn keeps_learned_forms_connectome_copy(copies: &mut GenomeCopyRequester<F>) -> ManagerCopy {
    let ask = |question: &mut GenomeCopyQuestion| question.0 = GenomeFileKind::Connectome;
    copies.make_request_in_place(ask, |copy| core::mem::replace(&mut copy.genome, Err(GenomeFileError::GenomeLoading))).await.unwrap()
}

fn keeps_learned_forms_areas(copy: ManagerCopy) -> Vec<(CorticalIdentifier, String)> {
    let Ok(GenomeStorageLiteOrFull::Full(brain)) = copy else { panic!("no connectome copy") };
    brain.get_cortical_areas().iter().map(|(id, area)| (*id, area.metadata.name.clone())).collect()
}

/// Done with channels rather than over REST, where nothing tells that a copy has started. The order shows that both waited: the
/// genome manager answers one thing at a time, so the copy is answered before either of them
#[test]
fn keeps_learned_forms_an_edit_and_a_registration_sent_during_a_copy_are_answered_after_it() {
    let (mut brain, mut copies) = ManagedBrain::start();
    let before = keeps_learned_forms_areas(block_on_thread(keeps_learned_forms_connectome_copy(&mut copies)));
    let renamed = "Renamed during a copy".to_string();
    let id = before.iter().map(|(id, _)| *id).find(|id| !matches!(id, CorticalIdentifier::Foundation(CorticalIdentifierFoundation::Power(_)))).unwrap();
    let is_renamed = |areas: &[(CorticalIdentifier, String)]| areas.iter().any(|(_, name)| *name == renamed);

    let (is_reached, release) = brain.hold_read_out();
    let mut held = copies.clone();
    let mut copy = pin!(keeps_learned_forms_connectome_copy(&mut held));
    assert!(keeps_learned_forms_polled(&mut copy).is_none());
    is_reached.recv_timeout(Duration::from_secs(120)).expect("the copy starts");

    let OwnCorticalAreaChanges { changes, others } = serde_json::from_value(serde_json::json!({"cortical_name": renamed})).unwrap();
    let edit = CorticalAreaEdit { cortical_id: id.into(), changes, others };
    let mut areas = brain.requesters.cortical_area.clone();
    let mut rename = pin!(areas.make_request(CorticalAreaRequests::EditCorticalArea(EditCorticalAreaFeagiRequestMessage { edit })));
    assert!(keeps_learned_forms_polled(&mut rename).is_none());
    let registration = UnitAreasQuestion {
        number: 1,
        kind: UnitAreasQuestionKind::Find,
        units: vec![CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Infrared))],
        unit_names: Vec::new(),
        stimulated_areas: Vec::new(),
        agent: Some(AskingAgent { uuid: crate::feagi_io_units::agent_uuid::test_uuid("saver"), name: None, changes: Some(Changes { is_ready: true, ..Changes::default() }) }),
    };
    brain.unit_areas.questions.try_send(registration).unwrap();
    assert!(keeps_learned_forms_polled(&mut copy).is_none(), "the copy is held in the engine");
    release.send(()).unwrap();

    let (mut copied, mut edited, mut registered) = (None, None, None);
    let started = Instant::now();
    while copied.is_none() || edited.is_none() || registered.is_none() {
        assert!(started.elapsed() < Duration::from_secs(120), "not all were answered");
        let new_edit = edited.is_none().then(|| keeps_learned_forms_polled(&mut rename)).flatten();
        let new_registration = registered.is_none().then(|| brain.unit_areas.answers.try_recv().ok()).flatten().filter(|answer| answer.kind == UnitAreasAnswerKind::Find);
        // Looked at after the others, so it has to be there if one of them is
        if copied.is_none() {
            copied = keeps_learned_forms_polled(&mut copy);
        }
        assert!(new_edit.is_none() && new_registration.is_none() || copied.is_some(), "answered before the copy");
        edited = edited.or(new_edit);
        registered = registered.or(new_registration);
        std::thread::sleep(Duration::from_millis(1));
    }
    match edited.unwrap().unwrap() {
        CorticalAreaResponses::EditCorticalArea(Ok(_)) => {}
        CorticalAreaResponses::EditCorticalArea(Err(error)) => panic!("not renamed: {error}"),
        _ => panic!("not an edit"),
    }
    let registered = registered.unwrap();
    assert!(registered.refused.is_none() && !registered.created.is_empty());

    // The file shows the brain from before both
    let areas = keeps_learned_forms_areas(copied.unwrap());
    assert!(areas.len() == before.len() && !is_renamed(&areas), "{areas:?}");
    let areas = keeps_learned_forms_areas(block_on_thread(keeps_learned_forms_connectome_copy(&mut copies)));
    assert!(areas.len() > before.len() && is_renamed(&areas), "{areas:?}");
    brain.stop();
}

/// The workers are told to stop while the copy is in the engine, and stop once it has left it
#[test]
fn keeps_learned_forms_stop_during_a_copy_returns() {
    let (mut brain, copies) = ManagedBrain::start();
    let (mut files, mut file_worker) = FileWorker::spawn(brain.engine.designer.connectome.clone(), copies);
    let (is_reached, release) = brain.hold_read_out();
    let mut copy = pin!(files.make_request(GenomeFileRequests::ReadDownloadConnectome(genome_file::ReadDownloadConnectomeFeagiRequestMessage {})));
    assert!(keeps_learned_forms_polled(&mut copy).is_none());
    is_reached.recv_timeout(Duration::from_secs(120)).expect("the copy starts");
    let started = Instant::now();
    {
        let mut stop_files = pin!(file_worker.stop());
        let mut stop_manager = pin!(brain.manager.stop());
        let (mut files_stopped, mut manager_stopped) = (keeps_learned_forms_polled(&mut stop_files), keeps_learned_forms_polled(&mut stop_manager));
        release.send(()).unwrap();
        while files_stopped.is_none() || manager_stopped.is_none() {
            assert!(started.elapsed() < Duration::from_secs(120), "stop does not return");
            files_stopped = files_stopped.or_else(|| keeps_learned_forms_polled(&mut stop_files));
            manager_stopped = manager_stopped.or_else(|| keeps_learned_forms_polled(&mut stop_manager));
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    file_worker.join().unwrap();
    brain.manager.join().unwrap();
    println!("stopped {:?} after a copy at 1 Hz was let go", started.elapsed());
    brain.engine.stop();
}

/// A read out that only fails, or gets no reply, leaves the engine usable. An edit that gets no reply does not
#[test]
fn keeps_learned_forms_a_failed_read_out_says_what_became_of_the_brain() {
    let cases = [
        (Some(Fate::RefuseReadOut), GenomeFileError::CannotReadBrain, false),
        (Some(Fate::Corrupt), GenomeFileError::EngineDamaged, true),
        (None, GenomeFileError::EngineGone, false),
    ];
    for (fate, error, damaged) in cases {
        let (genome, ids) = keeps_learned_forms_driven(false);
        let mut brain = TestBrain::new(genome);
        let mut files = FileWorker::start(&brain);
        match fate {
            Some(fate) => brain.fates.send(fate).unwrap(),
            // The engine is gone, so nothing answers
            None => {
                block_on_thread(brain.processor.stop()).unwrap();
            }
        }
        assert_eq!(files.download(&mut brain, GenomeFileKind::Connectome).unwrap_err(), error);
        assert_eq!(brain.designer.is_engine_damaged(), damaged);
        match fate {
            Some(Fate::RefuseReadOut) => assert!(files.download(&mut brain, GenomeFileKind::Connectome).is_ok()),
            // It stays damaged, and is not asked again
            Some(_) => assert_eq!(files.download(&mut brain, GenomeFileKind::GenomePlus).unwrap_err(), error),
            None => {
                assert!(block_on_thread(brain.designer.reset_areas(&[ids.memory])).is_err());
                assert!(brain.designer.is_engine_damaged(), "an edit may or may not have happened");
            }
        }
        files.stop();
        if fate.is_some() {
            brain.stop();
        }
    }
}

/// Needs a rate the computer holds: 30 bursts a second in a release build, and fewer with the slow engine of a debug build
#[test]
#[ignore = "compares speeds, so it needs a quiet computer"]
fn keeps_learned_forms_downloads_lose_no_burst() {
    const DOWNLOADS: usize = 20;
    let frequency = if cfg!(debug_assertions) { 5.0 } else { 30.0 };
    let mut brain = keeps_learned_forms_large_brain(frequency);
    let mut files = FileWorker::start(&brain);
    assert!(brain.is_bursting());
    let starts_within = |brain: &mut TestBrain, from: Instant, to: Instant| {
        let starts: Vec<Instant> = brain.burst_starts.try_iter().filter(|start| (from..=to).contains(start)).collect();
        let longest = starts.windows(2).map(|pair| pair[1] - pair[0]).max().unwrap_or_default();
        (starts.len(), longest)
    };
    for kind in [GenomeFileKind::GenomePlus, GenomeFileKind::Connectome] {
        let _ = brain.burst_starts.try_iter().count();
        let from = Instant::now();
        let mut size = 0;
        for _ in 0..DOWNLOADS {
            size = files.download(&mut brain, kind).unwrap().0.len();
        }
        let time = from.elapsed();
        let (during, longest_during) = starts_within(&mut brain, from, from + time);

        let _ = brain.burst_starts.try_iter().count();
        let from = Instant::now();
        std::thread::sleep(time);
        let (quiet, longest_quiet) = starts_within(&mut brain, from, from + time);
        println!(
            "{kind:?} at {frequency} Hz, {size} bytes: {during} bursts in {time:.1?} with {DOWNLOADS} downloads, longest gap {longest_during:.1?}; {quiet} without, longest gap {longest_quiet:.1?}"
        );
        // One burst may fall on either side of a window
        assert!(during + 1 >= quiet, "{kind:?}: {during} bursts with downloads, {quiet} without");
    }
    files.stop();
    brain.stop();
}

/// Each step is within the limit, and the ranges are every synapse of every bundle once, in order
fn keeps_learned_forms_planned(bundles: &[(usize, usize)]) -> Vec<Vec<PlannedRange>> {
    let steps = plan_ranges(bundles);
    let mut next = vec![None; bundles.len()];
    let mut order = Vec::new();
    for step in &steps {
        assert!(!step.is_empty());
        assert!(step.iter().map(|range| BYTES_PER_ITEM + range.count * bundles[range.bundle].1).sum::<usize>() <= MOST_BYTES_PER_STEP);
        for range in step {
            assert_eq!(range.first, next[range.bundle].unwrap_or(0));
            next[range.bundle] = Some(range.first + range.count);
            order.push(range.bundle);
        }
    }
    assert!(order.is_sorted());
    assert!(next.iter().zip(bundles).all(|(read, (synapses, _))| *read == Some(*synapses)), "{next:?}");
    steps
}

#[test]
fn keeps_learned_forms_the_planned_ranges_lose_and_repeat_nothing() {
    let fit = (MOST_BYTES_PER_STEP - BYTES_PER_ITEM) / 8;
    let lengths = |steps: Vec<Vec<PlannedRange>>| steps.iter().map(Vec::len).collect::<Vec<_>>();
    assert!(plan_ranges(&[]).is_empty());
    assert_eq!(lengths(keeps_learned_forms_planned(&[(0, 8), (0, 0)])), vec![2]);
    assert_eq!(lengths(keeps_learned_forms_planned(&[(fit, 8)])), vec![1]);
    assert_eq!(lengths(keeps_learned_forms_planned(&[(fit + 1, 8)])), vec![1, 1]);
    // Small ones share a step, also with the rest of a split one
    assert_eq!(lengths(keeps_learned_forms_planned(&[(3, 8), (2 * fit, 8), (5, 8)])), vec![2, 1, 2]);
    // Synapses without data count only as their range
    assert_eq!(lengths(keeps_learned_forms_planned(&[(100_000_000, 0), (100_000_000, 0)])), vec![2]);
    let most = MOST_BYTES_PER_STEP / BYTES_PER_ITEM;
    assert_eq!(lengths(keeps_learned_forms_planned(&vec![(1, 0); most + 1])), vec![most, 1]);
}

#[test]
fn keeps_learned_forms_the_planned_areas_are_whole_and_in_order() {
    let fit = MOST_BYTES_PER_STEP - BYTES_PER_ITEM;
    assert!(plan_areas(&[]).is_empty());
    assert_eq!(plan_areas(&[fit]), vec![0..1]);
    assert_eq!(plan_areas(&[fit - BYTES_PER_ITEM, 0, 0]), vec![0..2, 2..3]);
    // One larger than a step goes alone
    assert_eq!(plan_areas(&[1, 3 * MOST_BYTES_PER_STEP, 1, 1]), vec![0..1, 1..2, 2..4]);
    let most = MOST_BYTES_PER_STEP / BYTES_PER_ITEM;
    assert_eq!(plan_areas(&vec![0; most + 1]), vec![0..most, most..most + 1]);
}

#[test]
fn keeps_learned_forms_data_of_another_size_is_not_joined_to_a_generator() {
    let (genome, ids) = keeps_learned_forms_genome(false);
    let generator = &genome.cortical_areas[&ids.d].neurogenesis;
    let data = |count: usize| {
        let neurons = (0..count).map(|_| NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::new(3.0) }).collect();
        let internal = NeuronModelInternalData::<NMFeagiLegacyQuantStandard32Bit> { cortical: Default::default(), neurons };
        NMEnum::from(<NMFeagiLegacyQuantStandard32Bit as NeuronModel>::wrap::<NMInternalDataTag>(internal))
    };
    assert!(generator.with_internal_data(data(3)).is_none());
    assert!(generator.with_internal_data(data(4)).is_some());
}

#[test]
fn keeps_learned_forms_a_clone_of_a_loaded_memory_area_starts_fresh() {
    let (genome, ids) = keeps_learned_forms_genome(false);
    let full = keeps_learned_forms_changed(genome, false, (0, 0), false, |start, neurons| {
        start.cortical_internal = NMFeagiLegacyMemoryDataCorticalInternal::new(counters_not_default(), true);
        start.neuron_internal = neurons[0].clone();
    });
    let file = full.to_learned_file_bytes(GenomeFileKind::GenomePlus).unwrap();
    // Paused, so that no burst moves the clock of the clone
    let mut brain = keeps_learned_forms_from_file(&file, GenomeFileKind::GenomePlus);
    let clone = brain.clone_area(ids.memory, false).unwrap();
    let held = brain.read(GenomeFileKind::GenomePlus);
    let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(
        NeurogenesisStorageOrGenerator::Storage(storage),
    )))) = &held.cortical_areas[&clone].neurogenesis
    else {
        panic!("no stored neurons")
    };
    assert_eq!(*storage.get_model_cortical_internal(), Default::default(), "the clone has counters or is frozen");
    let layout = storage.get_neuron_layout();
    let fresh: NMFeagiLegacyMemoryDataNeuronInternal<MemoryModel> = Default::default();
    for neuron in 0..layout.get_number_neurons_to_allocate_for().quant_to_usize() {
        let held = storage.spawn_neuron_data_at(layout, &CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron)).0;
        assert_eq!(held, fresh, "the clone has a used slot");
    }
    brain.stop();
}

//endregion

//region Owners of units

use super::unit_owners::{owner_label, OwnedUnit, OwnerRecord, UnitFound, UnitMatch, WrongOwnerRecord, OWNER_LABEL_BYTES};
use crate::feagi_io_units::agent_uuid::AgentUuidBytes;
use crate::basis::feagi_id::feagi_id::FeagiID;
use crate::feagi_genome::basis::cortical_unit::{Frames, MotorUnit, Placement, UnitArea};
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D};
use std::num::NonZeroU16;

fn motor() -> Unit {
    Unit::Motor(MotorUnit::RotaryMotor)
}

fn owner(number: u8) -> AgentUuidBytes {
    AgentUuidBytes::try_from_id_bytes([number; 16]).unwrap()
}

fn request(group: u16) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(motor()).with_group(group)
}

impl TestBrain {
    fn make_unit(&mut self, request: CorticalUnitSpawnRequest) -> Vec<CorticalIdentifier> {
        let place = NewUnitPlace {
            parent_region: *self.designer.get_root_brain_region_id(),
            anchor: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
            position_2d: GenomeObjectCoordinate2D::new_from_array([0, 0]),
        };
        block_on_thread(self.designer.create_cortical_unit(request, place, None, ResizeMemories::Refuse, None)).unwrap().created
    }

    fn own(&mut self, number: u8, asked_group: u16, group: u16, areas: &[CorticalIdentifier]) {
        let unit = OwnedUnit { kind: motor(), asked_group, group, areas: heapless::Vec::from_slice(areas).unwrap() };
        let mut record = self.designer.unit_owners.get(&owner(number)).cloned().unwrap_or_default();
        record.units.push(unit);
        self.designer.set_unit_owner(owner(number), record).unwrap();
    }

    fn compare(&self, request: CorticalUnitSpawnRequest) -> UnitMatch {
        self.designer.compare_unit(&request.check().unwrap(), |_| true)
    }
}

#[test]
fn a_label_is_cut_between_characters() {
    assert_eq!(owner_label("camera").as_str(), "camera");
    let long = "é".repeat(OWNER_LABEL_BYTES);
    assert_eq!(owner_label(&long).as_str(), "é".repeat(OWNER_LABEL_BYTES / 2));
}

#[test]
fn an_owner_finds_its_unit_by_the_group_it_asked_for_and_never_another_owners() {
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let first = brain.make_unit(request(1));
    let second = brain.make_unit(request(2));
    brain.own(1, 0, 1, &first);
    brain.own(1, 1, 2, &second);
    let group_of = |brain: &TestBrain, number: u8, asked: u16| brain.designer.own_unit(&owner(number), motor(), asked).map(|unit| (unit.group, unit.areas.to_vec()));
    assert_eq!(group_of(&brain, 1, 0), Some((1, first.clone())));
    assert_eq!(group_of(&brain, 1, 1), Some((2, second.clone())));
    assert_eq!(group_of(&brain, 1, 2), None);
    assert_eq!(group_of(&brain, 2, 0), None);
    assert_eq!(brain.designer.own_unit(&owner(1), Unit::Sensor(SensorUnit::Infrared), 0), None);
    let third = brain.make_unit(request(3));
    brain.own(2, 0, 3, &third);
    assert_eq!(group_of(&brain, 2, 0), Some((3, third.clone())));
    assert_eq!(group_of(&brain, 1, 0), Some((1, first.clone())));
    assert_eq!(brain.designer.owner_of(&first[0]), Some(owner(1)));
    assert_eq!(brain.designer.owner_of(&third[0]), Some(owner(2)));
    brain.stop();
}

fn owned(kind: Unit, group: u16, areas: &[CorticalIdentifier]) -> OwnerRecord {
    let unit = OwnedUnit { kind, asked_group: group, group, areas: heapless::Vec::from_slice(areas).unwrap() };
    OwnerRecord { label: owner_label("camera"), units: vec![unit] }
}

#[test]
fn a_wrong_record_is_refused_and_changes_nothing() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let areas = brain.make_unit(request(1));
    let other = brain.make_unit(request(2));
    brain.own(2, 2, 2, &other);
    let infrared = Unit::Sensor(SensorUnit::Infrared);
    let set = |brain: &mut TestBrain, record: OwnerRecord| brain.designer.set_unit_owner(owner(1), record);
    assert_eq!(set(&mut brain, owned(infrared, 1, &areas)), Err(WrongOwnerRecord::OtherKind(areas[0])));
    assert_eq!(set(&mut brain, owned(motor(), 3, &areas)), Err(WrongOwnerRecord::OtherGroup(areas[0])));
    assert_eq!(set(&mut brain, owned(motor(), 1, &[ids.a])), Err(WrongOwnerRecord::NotOfAUnit(ids.a)));
    assert_eq!(set(&mut brain, owned(motor(), 1, &[])), Err(WrongOwnerRecord::NoAreas));
    assert_eq!(set(&mut brain, owned(motor(), 2, &other)), Err(WrongOwnerRecord::AreaOwnedTwice(other[0])));
    assert_eq!(set(&mut brain, owned(motor(), 1, &[areas[0], areas[0]])), Err(WrongOwnerRecord::AreaOwnedTwice(areas[0])));
    let mut twice = owned(motor(), 1, &areas);
    twice.units.push(twice.units[0].clone());
    assert_eq!(set(&mut brain, twice), Err(WrongOwnerRecord::UnitListedTwice));
    brain.delete(&areas).unwrap();
    assert_eq!(set(&mut brain, owned(motor(), 1, &areas)), Err(WrongOwnerRecord::AreaMissing(areas[0])));
    assert_eq!(brain.designer.own_unit(&owner(1), motor(), 1), None);
    // An owner's new record takes the place of the one with the same areas
    assert_eq!(brain.designer.set_unit_owner(owner(2), owned(motor(), 2, &other)), Ok(()));
    brain.stop();
}

fn found(found: UnitFound) -> UnitMatch {
    UnitMatch { found, other_coding: Vec::new() }
}

#[test]
fn a_unit_fits_only_with_the_same_coding_sizes_and_channels() {
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let two = NonZeroU16::new(2).unwrap();
    assert_eq!(brain.compare(request(1)), found(UnitFound::Nothing));
    let areas = brain.make_unit(request(1).with_channels(two));
    assert_eq!(brain.compare(request(1).with_channels(two)), found(UnitFound::Fits(areas.clone())));
    assert_eq!(brain.compare(request(1).with_channels(NonZeroU16::new(3).unwrap())), found(UnitFound::Differs(areas.clone())));
    let larger = request(1).with_channels(two).with_channel_size(0, [1, 1, 20]).unwrap();
    assert_eq!(brain.compare(larger), found(UnitFound::Differs(areas.clone())));
    assert_eq!(
        brain.compare(request(1).with_channels(two).with_frames(Frames::Incremental)),
        UnitMatch { found: UnitFound::OtherCodingOnly, other_coding: areas.clone() }
    );
    assert_eq!(brain.compare(request(2).with_channels(two)), found(UnitFound::Nothing));
    assert_eq!(brain.designer.compare_unit(&request(1).check().unwrap(), |_| false), found(UnitFound::LeftOut));
    brain.stop();
}

#[test]
fn areas_with_another_coding_are_told_beside_those_that_match() {
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let midi = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::MidiOutput));
    let areas = brain.make_unit(midi);
    assert_eq!(areas.len(), 2);
    // The notes are a grid, which has no placement
    assert_eq!(
        brain.compare(midi.with_placement(Placement::Fractional)),
        UnitMatch { found: UnitFound::Differs(vec![areas[0]]), other_coding: vec![areas[1]] }
    );
    brain.stop();
}

#[test]
fn an_area_that_does_not_know_its_channels_fits_only_when_its_size_tells_them() {
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let forget_channels = |brain: &mut TestBrain, area: CorticalIdentifier| {
        let (container, _) = brain.designer.cortical_areas.get_mut(&area).unwrap();
        let there = container.unit_area.unwrap();
        container.unit_area = Some(UnitArea::new(there.role(), there.area(), there.group(), None, there.coding()).unwrap());
    };
    // A motor takes one column per channel, so two columns are two channels
    let motors = request(1).with_channels(NonZeroU16::new(2).unwrap());
    let areas = brain.make_unit(motors);
    forget_channels(&mut brain, areas[0]);
    assert_eq!(brain.compare(motors), found(UnitFound::Fits(areas.clone())));
    // A grid channel may be of any width, so two channels of one width could also be one channel twice as wide
    let grid = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput)).with_channels(NonZeroU16::new(2).unwrap());
    let areas = brain.make_unit(grid);
    forget_channels(&mut brain, areas[0]);
    assert_eq!(brain.compare(grid), found(UnitFound::ChannelsNotTold(areas.clone())));
    brain.stop();
}

#[test]
fn a_unit_with_only_some_of_its_areas_does_not_fit() {
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SegmentedVision));
    let areas = brain.make_unit(request);
    assert!(areas.len() > 1);
    let UnitFound::Fits(mut fitting) = brain.compare(request).found else { panic!("the whole unit does not fit") };
    fitting.sort_by_key(|id| id.to_bytes());
    let mut made = areas.clone();
    made.sort_by_key(|id| id.to_bytes());
    assert_eq!(fitting, made);
    brain.delete(&[areas[0]]).unwrap();
    assert!(matches!(brain.compare(request).found, UnitFound::Differs(rest) if rest.len() == areas.len() - 1));
    brain.stop();
}

/// An owned motor area in a brain, with the area of a second unit that has no owner
fn brain_with_owned_motor() -> (TestBrain, Ids, CorticalIdentifier, CorticalIdentifier) {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let area = brain.make_unit(request(1))[0];
    let unowned = brain.make_unit(request(2))[0];
    brain.own(1, 1, 1, &[area]);
    (brain, ids, area, unowned)
}

#[test]
fn an_owned_area_is_not_given_another_size_by_hand() {
    let (mut brain, _, area, _) = brain_with_owned_motor();
    let before = dump(&brain.designer);
    assert!(matches!(brain.resize(&area, [1, 1, 20]), Err(ResizeCorticalAreaError::AreaOwned(id)) if id == area));
    let unit = request(1).with_channel_size(0, [1, 1, 20]).unwrap();
    let place = NewUnitPlace {
        parent_region: *brain.designer.get_root_brain_region_id(),
        anchor: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
        position_2d: GenomeObjectCoordinate2D::new_from_array([0, 0]),
    };
    assert!(matches!(
        block_on_thread(brain.designer.create_cortical_unit(unit, place, None, ResizeMemories::Forget, None)),
        Err(CreateCorticalUnitError::Resize { error: ResizeCorticalAreaError::AreaOwned(_), .. })
    ));
    assert_eq!(dump(&brain.designer), before);
    brain.designer.forget_unit_owner(&owner(1));
    brain.resize(&area, [1, 1, 20]).unwrap();
    brain.stop();
}

#[test]
fn an_owned_area_is_not_given_other_channels_by_hand() {
    let (mut brain, _, area, _) = brain_with_owned_motor();
    let size = super::units::area_size(&brain.designer.cortical_areas[&area].0).unwrap();
    let channels = |brain: &mut TestBrain, count: u16| {
        block_on_thread(brain.designer.resize_cortical_area(&area, size, NonZeroU16::new(count), None, None, ResizeMemories::Refuse))
    };
    assert!(channels(&mut brain, 1).is_ok(), "the channels it has change nothing");
    assert!(matches!(channels(&mut brain, 2), Err(ResizeCorticalAreaError::AreaOwned(id)) if id == area));
    brain.stop();
}

#[test]
fn an_owned_area_is_not_deleted_by_hand_also_not_in_a_list() {
    let (mut brain, _, area, unowned) = brain_with_owned_motor();
    let before = dump(&brain.designer);
    assert!(matches!(brain.delete(&[area]), Err(DeleteCorticalAreasError::AreaOwned(id)) if id == area));
    assert!(matches!(brain.delete(&[unowned, area]), Err(DeleteCorticalAreasError::AreaOwned(id)) if id == area));
    assert_eq!(dump(&brain.designer), before);
    brain.designer.forget_unit_owner(&owner(1));
    brain.delete(&[unowned, area]).unwrap();
    brain.stop();
}

#[test]
fn a_circuit_with_an_owned_area_is_not_deleted() {
    let (mut brain, ids, area, _) = brain_with_owned_motor();
    // Sensor and motor areas are of the root circuit, so the test puts it into an inner one itself
    let root = *brain.designer.get_root_brain_region_id();
    brain.designer.cortical_areas.get_mut(&area).unwrap().0.parent_region = ids.region;
    brain.designer.root_brain_region.1.contained_cortical_areas.remove(&area);
    brain.designer.inner_brain_regions.get_mut(&ids.region).unwrap().1.contained_cortical_areas.insert(area);
    assert_ne!(root, ids.region);
    let refused = block_on_thread(brain.designer.delete_brain_region_and_members(&ids.region));
    assert!(
        matches!(&refused, Err(DeleteBrainRegionAndMembersError::Areas(DeleteCorticalAreasError::AreaOwned(id))) if *id == area),
        "{refused:?}"
    );
    brain.designer.forget_unit_owner(&owner(1));
    block_on_thread(brain.designer.delete_brain_region_and_members(&ids.region)).unwrap();
    brain.stop();
}

#[test]
fn an_owned_area_does_not_move_to_another_group_by_hand() {
    let (mut brain, _, area, _) = brain_with_owned_motor();
    assert_eq!(brain.designer.move_unit_areas_to_groups(&[(area, 5)]), Err(MoveGroupsError::AreaOwned(area)));
    // Staying in its group is no move
    assert_eq!(brain.designer.move_unit_areas_to_groups(&[(area, 1)]), Ok(vec![]));
    brain.designer.forget_unit_owner(&owner(1));
    assert_eq!(brain.designer.move_unit_areas_to_groups(&[(area, 5)]), Ok(vec![area]));
    brain.stop();
}

#[test]
fn an_owned_area_keeps_its_wiring_parameters_name_and_position_editable() {
    let (mut brain, ids, area, _) = brain_with_owned_motor();
    brain.replace(ids.a, area, &[rule(1.0)]).unwrap();
    brain.replace(ids.a, area, &[rule(2.0)]).unwrap();
    brain.delete_mapping(ids.a, area).unwrap();
    let properties = brain.designer.get_editable_cortical_properties(&area).unwrap();
    block_on_thread(brain.designer.set_editable_cortical_properties(&area, properties, ResizeMemories::Refuse)).unwrap();
    // Name and position are set straight into the area, as the request does, so no lock stands there
    let (container, _) = brain.designer.cortical_areas.get_mut(&area).unwrap();
    container.metadata.name = "Renamed".to_string();
    container.positioning.position_3d = GenomeObjectCoordinate3D::new_from_array([1, 2, 3]);
    assert_eq!(brain.designer.owner_of(&area), Some(owner(1)));
    brain.stop();
}

#[test]
fn forgetting_an_owner_keeps_areas_and_connections_which_another_owner_can_then_fit() {
    let (genome, ids) = genome();
    let mut brain = TestBrain::new(genome);
    let areas = brain.make_unit(request(1));
    brain.replace(ids.a, areas[0], &[rule(1.0)]).unwrap();
    brain.own(1, 1, 1, &areas);
    let before = dump(&brain.designer);
    let connections = brain.connections();
    let unowned_match = |brain: &TestBrain| brain.designer.compare_unit(&request(1).check().unwrap(), |id| brain.designer.owner_of(id).is_none());
    assert_eq!(unowned_match(&brain), found(UnitFound::LeftOut));

    assert!(brain.designer.forget_unit_owner(&owner(1)));
    assert!(!brain.designer.forget_unit_owner(&owner(1)));
    assert_eq!(dump(&brain.designer), before);
    assert_eq!(brain.connections(), connections);
    assert!(brain.has_mapping(ids.a, areas[0]));
    assert_eq!(brain.designer.own_unit(&owner(1), motor(), 1), None);
    assert_eq!(unowned_match(&brain), found(UnitFound::Fits(areas.clone())));
    brain.stop();
}

//endregion

#[test]
fn owners_stay_in_the_brain_when_saved_and_do_not_come_with_an_added_block() {
    use crate::feagi_genome::data::genomes::addition::AdditionRequest;
    let (genome, _) = genome();
    let mut brain = TestBrain::new(genome);
    let areas = brain.make_unit(request(1));
    brain.own(1, 1, 1, &areas);
    let GenomeStorageFull { unit_owners: full, .. } = brain.read(GenomeFileKind::GenomePlus);
    assert_eq!(full.len(), 1);
    let file = GenomeStorageLiteOrFull::Lite(brain.designer.to_storage()).to_file_bytes().unwrap();
    brain.stop();

    let GenomeStorageLiteOrFull::Lite(saved) = GenomeStorageLiteOrFull::<F>::from_file_bytes(&file).unwrap() else { panic!("lite") };
    let mut loaded = TestBrain::new(saved);
    assert_eq!(loaded.designer.owner_of(&areas[0]), Some(owner(1)));
    assert!(matches!(loaded.delete(&areas), Err(DeleteCorticalAreasError::AreaOwned(_))));

    // A block with an owner, added to a brain without one
    let (other, _) = crate::feagi_genome::data::genomes::designer::tests::genome();
    let mut other = TestBrain::new(other);
    let GenomeStorageLiteOrFull::Lite(block) = GenomeStorageLiteOrFull::<F>::from_file_bytes(&file).unwrap() else { panic!("lite") };
    let request = AdditionRequest {
        title: "Added".to_string(),
        origin: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
        parent_region: *other.designer.get_root_brain_region_id(),
        new_region: BrainRegionIDBuilder::default().into_ids().0,
        from_this_brain: false,
    };
    block_on_thread(other.designer.add_block(block, &request)).unwrap();
    assert!(other.designer.unit_owners.is_empty());
    other.stop();
    loaded.stop();
}

//region The plan of a registration

use super::registration_plan::{lowest_free_group, PlannedResize, Registration, RegistrationPlan, RegistrationRefused, UnitAction};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorStrength, ModulatorTiming};

type Planned = Result<RegistrationPlan, RegistrationRefused<F>>;

fn midi() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::MidiOutput))
}

fn vision(side: u32) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SimpleVision)).with_channel_size(0, [side, side, 3]).unwrap()
}

impl TestBrain {
    /// The bytes the brain would be saved as
    fn saved(&self) -> Vec<u8> {
        GenomeStorageLiteOrFull::Lite(self.designer.to_storage()).to_file_bytes().unwrap()
    }

    /// The plan of owner 1, whose older session asked question 1. Planning, refused or not, changes nothing
    fn plan_with(&mut self, units: &[CorticalUnitSpawnRequest], stimulated: &[CorticalIdentifier]) -> Planned {
        let before = self.saved();
        let plan = block_on_thread(self.designer.plan_registration(&Registration {
            owner: owner(1),
            label: owner_label("camera"),
            units,
            stimulated,
            unit_names: &[],
            ending: &[1],
        }));
        assert_eq!(self.saved(), before);
        plan
    }

    fn plan(&mut self, units: &[CorticalUnitSpawnRequest]) -> Planned {
        self.plan_with(units, &[])
    }

    /// Makes the units and records them for this owner, each at the group it is made in
    fn register(&mut self, number: u8, requests: &[CorticalUnitSpawnRequest]) -> Vec<Vec<CorticalIdentifier>> {
        requests
            .iter()
            .map(|request| {
                let areas = self.make_unit(*request);
                self.record(number, request.unit(), request.group(), request.group(), &areas);
                areas
            })
            .collect()
    }

    fn record(&mut self, number: u8, kind: Unit, asked_group: u16, group: u16, areas: &[CorticalIdentifier]) {
        let unit = OwnedUnit { kind, asked_group, group, areas: heapless::Vec::from_slice(areas).unwrap() };
        let mut record = self.designer.unit_owners.get(&owner(number)).cloned().unwrap_or_default();
        record.units.push(unit);
        self.designer.set_unit_owner(owner(number), record).unwrap();
    }
}

fn brain_and_ids() -> (TestBrain, Ids) {
    let (genome, ids) = genome();
    (TestBrain::new(genome), ids)
}

fn actions(plan: &RegistrationPlan) -> Vec<(UnitAction, u16)> {
    plan.units.iter().map(|unit| (unit.action, unit.group)).collect()
}

#[test]
fn the_same_registration_again_has_nothing_to_do_also_while_its_older_session_uses_the_areas() {
    let (mut brain, _) = brain_and_ids();
    let areas = brain.register(1, &[request(0), vision(64)]).concat();
    brain.designer.note_areas_used_by_agent(1, areas.clone());
    let plan = brain.plan(&[request(0), vision(64)]).unwrap();
    assert!(plan.leaves_areas_as_they_are());
    assert_eq!(actions(&plan), [(UnitAction::Kept, 0), (UnitAction::Kept, 0)]);
    assert_eq!(plan.units.iter().flat_map(|unit| unit.areas.clone()).collect::<Vec<_>>(), areas);
    brain.stop();
}

#[test]
fn another_size_resizes_the_own_area_and_names_the_memories_that_forget() {
    let (mut brain, ids) = brain_and_ids();
    let areas = brain.register(1, &[vision(64)]).concat();
    brain.create_memory_input(areas[0], ids.memory).unwrap();
    brain.designer.note_areas_used_by_agent(1, areas.clone());
    let plan = brain.plan(&[vision(128)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Resized, 0)]);
    assert_eq!(plan.units[0].resize, [PlannedResize { id: areas[0], dimensions: [128, 128, 3], channels: NonZeroU16::new(1) }]);
    assert!(plan.units[0].make.is_empty() && plan.delete.is_empty());
    assert_eq!(plan.forgetting.iter().map(|area| area.memory).collect::<Vec<_>>(), [ids.memory]);
    brain.stop();
}

#[test]
fn a_dropped_unit_is_deleted_and_a_new_one_is_made() {
    let (mut brain, _) = brain_and_ids();
    let areas = brain.register(1, &[vision(64)]).concat();
    let plan = brain.plan(&[request(0)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Made, 0)]);
    assert_eq!(plan.units[0].make, [0]);
    assert_eq!(plan.delete, areas);
    brain.stop();
}

#[test]
fn a_modulator_that_loses_its_driver_is_named() {
    let (mut brain, _) = brain_and_ids();
    let areas = brain.register(1, &[request(0), request(1)]);
    let timing = ModulatorTiming { duration_bursts: 2, pause_bursts: 1 };
    let settings = ModulatorSettings::new(ModulatorKind::TransmissionGain, 2.0, ModulatorStrength::Fixed, timing).unwrap();
    let modulator = block_on_thread(brain.designer.create_modulator("Gain".to_string(), settings, Some(areas[0][0]), None)).unwrap();
    let plan = brain.plan(&[request(1)]).unwrap();
    assert_eq!((plan.delete, plan.without_driver), (areas[0].clone(), vec![modulator]));
    brain.stop();
}

#[test]
fn a_fitting_unit_without_an_owner_is_taken_with_its_wiring() {
    let (mut brain, ids) = brain_and_ids();
    let areas = brain.make_unit(request(0));
    brain.replace(ids.a, areas[0], &[rule(1.0)]).unwrap();
    let plan = brain.plan(&[request(0)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::TakenOver, 0)]);
    assert!(plan.leaves_areas_as_they_are());
    assert_eq!(plan.units[0].areas, areas);
    brain.stop();
}

#[test]
fn an_area_that_does_not_know_its_channels_is_taken_and_gets_the_number() {
    let (mut brain, _) = brain_and_ids();
    let grid = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput)).with_channels(NonZeroU16::new(2).unwrap());
    let areas = brain.make_unit(grid);
    let (container, _) = brain.designer.cortical_areas.get_mut(&areas[0]).unwrap();
    let there = container.unit_area.unwrap();
    container.unit_area = Some(UnitArea::new(there.role(), there.area(), there.group(), None, there.coding()).unwrap());
    let plan = brain.plan(&[grid]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::TakenOver, 0)]);
    assert_eq!(plan.units[0].write_channels, [(areas[0], NonZeroU16::new(2).unwrap())]);
    brain.stop();
}

#[test]
fn an_unowned_unit_of_another_size_stays_and_a_new_one_is_made_in_the_lowest_free_group() {
    let (mut brain, _) = brain_and_ids();
    brain.make_unit(vision(64));
    let plan = brain.plan(&[vision(128)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Made, 1)]);
    assert!(plan.delete.is_empty() && plan.units[0].resize.is_empty());
    brain.stop();
}

#[test]
fn another_coding_deletes_the_own_area_and_makes_one_in_the_same_group() {
    let (mut brain, _) = brain_and_ids();
    let areas = brain.register(1, &[request(2)]).concat();
    let plan = brain.plan(&[request(2).with_frames(Frames::Incremental)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Made, 2)]);
    assert_eq!(plan.units[0].make, [0]);
    assert_eq!(plan.delete, areas);
    brain.stop();
}

#[test]
fn a_unit_is_found_by_the_group_asked_for_not_the_group_in_use() {
    let (mut brain, _) = brain_and_ids();
    let first = brain.make_unit(request(1));
    let second = brain.make_unit(request(2));
    brain.record(1, motor(), 0, 1, &first);
    brain.record(1, motor(), 1, 2, &second);
    let plan = brain.plan(&[request(0), request(1)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Kept, 1), (UnitAction::Kept, 2)]);
    assert_eq!((plan.units[0].areas.clone(), plan.units[1].areas.clone()), (first, second));
    assert!(plan.leaves_areas_as_they_are());
    brain.stop();
}

#[test]
fn an_own_unit_with_only_some_areas_is_completed() {
    let (mut brain, _) = brain_and_ids();
    let areas = brain.make_unit(midi());
    brain.delete(&[areas[1]]).unwrap();
    brain.record(1, midi().unit(), 0, 0, &areas[..1]);
    let plan = brain.plan(&[midi()]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Completed, 0)]);
    assert_eq!((plan.units[0].areas.clone(), plan.units[0].make.clone()), (vec![areas[0]], vec![1]));
    brain.stop();
}

#[test]
fn an_unowned_area_of_an_own_unit_completes_it_if_it_fits_and_refuses_it_if_not() {
    let (mut brain, _) = brain_and_ids();
    let areas = brain.make_unit(midi());
    brain.record(1, midi().unit(), 0, 0, &areas[..1]);
    let plan = brain.plan(&[midi()]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Completed, 0)]);
    assert_eq!(plan.units[0].areas, areas);
    let larger = midi().with_channel_size(1, [5, 1, 20]).unwrap();
    assert!(matches!(brain.plan(&[larger]), Err(RegistrationRefused::PlaceTaken { unit: 0, id }) if id == areas[1]));
    brain.designer.note_areas_used_by_agent(9, vec![areas[1]]);
    assert!(matches!(brain.plan(&[midi()]), Err(RegistrationRefused::AreaUsedByAgent(id)) if id == areas[1]));
    brain.stop();
}

#[test]
fn a_group_another_agent_holds_is_never_given_also_while_it_is_away() {
    let (mut brain, _) = brain_and_ids();
    brain.register(2, &[request(0)]);
    let plan = brain.plan(&[request(0), request(1)]).unwrap();
    // The unit that asked for group 1 gets it, and the other the next free one
    assert_eq!(actions(&plan), [(UnitAction::Made, 2), (UnitAction::Made, 1)]);
    // Also for another coding, which would be another place
    let plan = brain.plan(&[request(0).with_frames(Frames::Incremental)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Made, 1)]);
    brain.stop();
}

#[test]
fn a_damaged_engine_a_unit_asked_twice_and_a_unit_that_cannot_be_are_refused() {
    let (mut brain, _) = brain_and_ids();
    assert!(matches!(brain.plan(&[request(0), request(0)]), Err(RegistrationRefused::UnitAskedTwice { unit: 1 })));
    let narrow = request(1).with_channel_size(0, [2, 1, 10]).unwrap();
    assert!(matches!(brain.plan(&[request(0), narrow]), Err(RegistrationRefused::Request { unit: 1, .. })));
    // Pictures of changes aren't connected yet
    let changes = vision(64).with_frames(Frames::Incremental);
    assert!(matches!(brain.plan(&[request(0), changes]), Err(RegistrationRefused::NotSupportedYet { unit: 1, area: 0 })));
    brain.designer.is_engine_damaged = true;
    assert!(matches!(brain.plan(&[]), Err(RegistrationRefused::EngineDamaged)));
    brain.designer.is_engine_damaged = false;
    brain.stop();
}

#[test]
fn there_is_no_free_group_when_all_are_taken() {
    assert_eq!(lowest_free_group(|_| true), None);
    assert_eq!(lowest_free_group(|group| group != 5), Some(5));
}

#[test]
fn a_resize_that_is_locked_or_cannot_be_built_is_refused() {
    let (mut brain, ids) = brain_and_ids();
    let areas = brain.register(1, &[vision(64)]).concat();
    brain.designer.note_areas_used_by_agent(9, areas.clone());
    let refused = |brain: &mut TestBrain| match brain.plan(&[vision(128)]) {
        Err(RegistrationRefused::Resize { id, error }) if id == areas[0] => error,
        other => panic!("{other:?}"),
    };
    assert!(matches!(refused(&mut brain), ResizeCorticalAreaError::AreaUsedByAgent(_)));
    brain.designer.release_areas_used_by_agent(9);
    brain.replace(ids.a, areas[0], &[rule(1.0)]).unwrap();
    // Without its rule the mapping can't be built for the new size. The brain can't be saved so either, so it is put back
    let saved = brain.saved();
    let rules = std::mem::take(&mut brain.designer.connectivity_rules);
    let plan = block_on_thread(brain.designer.plan_registration(&Registration {
        owner: owner(1),
        label: owner_label("camera"),
        units: &[vision(128)],
        stimulated: &[],
        unit_names: &[],
        ending: &[],
    }));
    assert!(matches!(plan, Err(RegistrationRefused::Resize { error: ResizeCorticalAreaError::RuleCannotSpawnMapper, .. })), "{plan:?}");
    brain.designer.connectivity_rules = rules;
    assert_eq!(brain.saved(), saved);
    brain.stop();
}

#[test]
fn a_delete_and_a_take_over_of_areas_another_session_uses_are_refused() {
    let (mut brain, _) = brain_and_ids();
    let own = brain.register(1, &[request(0), request(1)]).swap_remove(0);
    let unowned = brain.make_unit(vision(64));
    brain.designer.note_areas_used_by_agent(9, vec![own[0], unowned[0]]);
    assert!(matches!(brain.plan(&[request(1)]), Err(RegistrationRefused::Delete(DeleteCorticalAreasError::AreaUsedByAgent(id))) if id == own[0]));
    assert!(matches!(brain.plan(&[request(0), request(1), vision(64)]), Err(RegistrationRefused::AreaUsedByAgent(id)) if id == unowned[0]));
    // What stays as it is may be used by others, as with an area they stimulate
    assert!(brain.plan(&[request(0), request(1)]).unwrap().leaves_areas_as_they_are());
    brain.stop();
}

#[test]
fn an_area_that_is_asked_to_be_stimulated_and_would_be_deleted_is_refused() {
    let (mut brain, ids) = brain_and_ids();
    let areas = brain.register(1, &[request(0), request(1)]).swap_remove(0);
    assert!(matches!(
        brain.plan_with(&[request(1)], &[ids.a, areas[0]]),
        Err(RegistrationRefused::StimulatedAreaDeleted(id)) if id == areas[0]
    ));
    assert!(brain.plan_with(&[request(0), request(1)], &[areas[0]]).is_ok());
    brain.stop();
}

#[test]
fn a_registration_without_units_keeps_what_the_agent_has() {
    let (mut brain, ids) = brain_and_ids();
    let areas = brain.register(1, &[request(0), vision(64)]).concat();
    let plan = brain.plan_with(&[], &[ids.a, areas[0]]).unwrap();
    assert!(plan.units.is_empty() && plan.delete.is_empty() && plan.without_driver.is_empty());
    brain.stop();
}

#[test]
fn an_agent_whose_group_is_held_gets_the_fitting_unit_of_another_group_back_with_its_wiring() {
    let (mut brain, ids) = brain_and_ids();
    brain.register(2, &[request(0)]);
    // As after Forget or another scope: wired, and nobody's
    let areas = brain.make_unit(request(1));
    brain.replace(ids.a, areas[0], &[rule(1.0)]).unwrap();
    let plan = brain.plan(&[request(0)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::TakenOver, 1)]);
    assert_eq!((plan.units[0].asked_group, plan.units[0].areas.clone()), (0, areas.clone()));
    brain.record(1, motor(), 0, 1, &areas);
    let plan = brain.plan(&[request(0)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Kept, 1)]);
    assert!(plan.leaves_areas_as_they_are());
    brain.stop();
}

#[test]
fn two_units_of_one_registration_never_take_the_same_unit() {
    let (mut brain, _) = brain_and_ids();
    brain.register(2, &[request(0), request(1)]);
    let first = brain.make_unit(request(2));
    // One is there for two: the other is made
    let plan = brain.plan(&[request(0), request(1)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::TakenOver, 2), (UnitAction::Made, 3)]);
    let second = brain.make_unit(request(3));
    let plan = brain.plan(&[request(0), request(1)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::TakenOver, 2), (UnitAction::TakenOver, 3)]);
    assert_eq!((plan.units[0].areas.clone(), plan.units[1].areas.clone()), (first, second));
    // A unit another one asks for is left to that one, and so is one another session uses
    let plan = brain.plan(&[request(0), request(3)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::TakenOver, 2), (UnitAction::TakenOver, 3)]);
    let used = plan.units[0].areas.clone();
    brain.designer.note_areas_used_by_agent(9, used);
    let plan = brain.plan(&[request(0)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::TakenOver, 3)]);
    brain.stop();
}

#[test]
fn an_unowned_area_of_another_size_in_the_way_of_a_lost_place_moves_the_unit() {
    let (mut brain, _) = brain_and_ids();
    let own = brain.register(1, &[request(2)]).concat();
    let changes = request(2).with_frames(Frames::Incremental);
    brain.make_unit(changes.with_channel_size(0, [1, 1, 20]).unwrap());
    let plan = brain.plan(&[changes]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Made, 0)]);
    assert_eq!(plan.delete, own);
    brain.stop();
}

#[test]
fn an_area_that_is_there_and_cannot_be_connected_is_refused_before_anything_changes() {
    let (mut brain, ids) = brain_and_ids();
    let areas = brain.register(1, &[request(0), vision(64)]);
    // As a loaded brain may have it: the area of a unit with neurons that nothing from outside reaches
    let neurons = brain.designer.cortical_areas[&ids.power].0.neurogenesis.clone();
    brain.designer.cortical_areas.get_mut(&areas[1][0]).unwrap().0.neurogenesis = neurons;
    let plan = block_on_thread(brain.designer.plan_registration(&Registration {
        owner: owner(1),
        label: owner_label("camera"),
        units: &[request(0), vision(64)],
        stimulated: &[],
        unit_names: &[],
        ending: &[],
    }));
    assert!(matches!(plan, Err(RegistrationRefused::NotSupportedYet { unit: 1, area: 0 })), "{plan:?}");
    brain.stop();
}

//region Room for the whole change of a registration

/// A brain with what `before` registers for owner 1, with a connection into each of its areas, ready to be loaded again
fn brain_to_load(before: &[CorticalUnitSpawnRequest], wire: Wire) -> Vec<u8> {
    let (mut brain, ids) = brain_and_ids();
    let areas = brain.register(1, before);
    for area in areas.iter().flatten() {
        brain.replace(ids.a, *area, &[rule(1.0)]).unwrap();
    }
    wire(&mut brain, &ids, &areas);
    let bytes = brain.saved();
    brain.stop();
    bytes
}

type Wire = fn(&mut TestBrain, &Ids, &[Vec<CorticalIdentifier>]);

/// The smallest memory limit at which the registration is planned, and what stands in the way one byte below it
fn room_of(before: &[CorticalUnitSpawnRequest], asked: &[CorticalUnitSpawnRequest]) {
    room_of_wired(before, asked, |_, _, _| {});
}

fn room_of_wired(before: &[CorticalUnitSpawnRequest], asked: &[CorticalUnitSpawnRequest], wire: Wire) {
    let bytes = brain_to_load(before, wire);
    let load = |most_bytes: u64| {
        let GenomeStorageLiteOrFull::Lite(genome) = GenomeStorageLiteOrFull::<F>::from_file_bytes(&bytes).unwrap() else {
            unreachable!()
        };
        TestBrain::load_limited(genome, None, most_bytes)
    };
    let is_planned = |most_bytes: u64| match load(most_bytes) {
        Ok(mut brain) => {
            let planned = brain.plan(asked).is_ok();
            brain.stop();
            planned
        }
        Err(_) => false,
    };
    let (mut too_small, mut enough) = (0u64, 1 << 30);
    assert!(is_planned(enough));
    while enough - too_small > 1 {
        let middle = too_small + (enough - too_small) / 2;
        if is_planned(middle) {
            enough = middle;
        } else {
            too_small = middle;
        }
    }

    let mut brain = load(too_small).expect("the brain itself fits one byte below what the change needs");
    let before_bytes = brain.saved();
    assert!(matches!(brain.plan(asked), Err(RegistrationRefused::Room(_))));
    assert_eq!(brain.saved(), before_bytes);
    brain.stop();

    let mut brain = load(enough).unwrap();
    let applied = brain.apply(asked);
    assert!(applied.is_ok(), "{applied:?}");
    brain.check_counts();
    brain.stop();

    // With exactly that room every step passes, done by hand in the order of the apply: make, resize, delete
    let mut brain = load(enough).unwrap();
    let plan = brain.plan(asked).unwrap();
    brain.designer.forget_unit_owner(&owner(1));
    let place = |brain: &TestBrain| NewUnitPlace {
        parent_region: *brain.designer.get_root_brain_region_id(),
        anchor: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
        position_2d: GenomeObjectCoordinate2D::new_from_array([0, 0]),
    };
    for (unit, request) in plan.units.iter().zip(asked) {
        if !unit.make.is_empty() {
            let here = place(&brain);
            block_on_thread(brain.designer.create_cortical_unit(request.with_group(unit.group), here, None, ResizeMemories::Forget, None)).unwrap();
        }
    }
    for resize in plan.units.iter().flat_map(|unit| &unit.resize) {
        block_on_thread(brain.designer.resize_cortical_area(&resize.id, resize.dimensions, resize.channels, None, None, ResizeMemories::Forget)).unwrap();
    }
    if !plan.delete.is_empty() {
        brain.delete(&plan.delete).unwrap();
    }
    brain.check_counts();
    brain.stop();
}

#[test]
fn a_change_that_only_makes_areas_needs_exactly_the_room_that_is_said() {
    room_of(&[], &[vision(64), request(0)]);
}

#[test]
fn a_change_that_only_resizes_needs_the_room_that_is_said() {
    room_of(&[vision(64)], &[vision(128)]);
}

#[test]
fn a_change_that_makes_and_resizes_needs_the_room_that_is_said() {
    room_of(&[vision(64)], &[vision(128), request(0)]);
}

#[test]
fn a_change_with_two_resizes_needs_the_room_that_is_said() {
    let touch = |side: u32| CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput)).with_channel_size(0, [side, side, 1]).unwrap();
    room_of(&[vision(64), touch(16)], &[vision(128), touch(32)]);
}

#[test]
fn two_resized_areas_wired_to_each_other_and_into_a_third_need_no_more_room_than_said() {
    let touch = |side: u32| CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput)).with_channel_size(0, [side, side, 1]).unwrap();
    room_of_wired(&[vision(16), touch(4)], &[vision(32), touch(8)], |brain, ids, areas| {
        let (seen, felt) = (areas[0][0], areas[1][0]);
        brain.replace(seen, felt, &[rule(1.0)]).unwrap();
        brain.replace(felt, seen, &[rule(1.0)]).unwrap();
        brain.replace(seen, ids.d, &[rule(1.0)]).unwrap();
        brain.replace(felt, ids.d, &[rule(1.0)]).unwrap();
    });
}

#[test]
fn new_areas_that_use_up_freed_places_need_the_room_that_is_said() {
    // Deleting leaves places behind that the first new areas take
    room_of_wired(&[], &[vision(64), request(0), request(1), midi()], |brain, ids, _| {
        brain.delete(&[ids.s]).unwrap();
    });
}

#[test]
fn a_large_unit_swapped_for_another_needs_room_for_both_on_the_way() {
    // The end state would fit in what the brain holds now, as the new unit is smaller than the one it replaces
    let other = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput)).with_channel_size(0, [32, 32, 1]).unwrap();
    room_of(&[vision(128)], &[other]);
}

//endregion

//region Applying a registration

use super::registration_apply::{AppliedRegistration, FailedStep, RegistrationFailed};
use super::resize::resized_neurogenesis;
use super::units::area_size;
use crate::feagi_genome::genome_worker::genome_server::change_hashes::ChangeHashes;

type Applied = Result<AppliedRegistration, RegistrationFailed<F>>;

impl TestBrain {
    /// The registration of owner 1
    #[allow(clippy::result_large_err)]
    fn apply(&mut self, units: &[CorticalUnitSpawnRequest]) -> Applied {
        block_on_thread(self.designer.apply_registration(&Registration {
            owner: owner(1),
            label: owner_label("camera"),
            units,
            stimulated: &[],
            unit_names: &[],
            ending: &[],
        }))
    }

    /// The brain loaded from what this one would be saved as
    fn loaded_again(&self) -> TestBrain {
        let GenomeStorageLiteOrFull::Lite(genome) = GenomeStorageLiteOrFull::<F>::from_file_bytes(&self.saved()).unwrap() else {
            unreachable!()
        };
        TestBrain::new(genome)
    }

    fn check_loads_the_same(&mut self) {
        let mut loaded = self.loaded_again();
        assert_eq!(loaded.saved(), self.saved());
        assert_eq!(loaded.engine_counts(), self.engine_counts());
        loaded.stop();
    }

    fn record_of(&self, number: u8) -> Vec<(Unit, u16, u16, Vec<CorticalIdentifier>)> {
        let units = self.designer.unit_owners.get(&owner(number)).into_iter().flat_map(|record| &record.units);
        units.map(|unit| (unit.kind, unit.asked_group, unit.group, unit.areas.to_vec())).collect()
    }
}

/// A brain in which owner 1 has these units, with a connection from A into each of their areas
fn brain_with(requests: &[CorticalUnitSpawnRequest]) -> (TestBrain, Ids, Vec<Vec<CorticalIdentifier>>) {
    let (mut brain, ids) = brain_and_ids();
    let areas = brain.register(1, requests);
    for area in areas.iter().flatten() {
        brain.replace(ids.a, *area, &[rule(1.0)]).unwrap();
    }
    (brain, ids, areas)
}

#[test]
fn a_larger_picture_keeps_the_area_and_its_wiring_as_a_resize_by_hand_does() {
    let (applied, ids, areas) = brain_with(&[vision(8)]);
    let mut by_hand = applied.loaded_again();
    let loaded = applied.loaded_again();
    applied.stop();
    let mut applied = loaded;
    by_hand.designer.forget_unit_owner(&owner(1));
    block_on_thread(by_hand.designer.resize_cortical_area(&areas[0][0], [16, 16, 3], None, None, None, ResizeMemories::Forget)).unwrap();
    by_hand.record(1, vision(16).unit(), 0, 0, &areas[0]);
    by_hand.designer.unit_owners.get_mut(&owner(1)).unwrap().label = owner_label("camera");

    let done = applied.apply(&[vision(16)]).unwrap();
    assert_eq!(done.resized, areas[0]);
    assert!(done.made.is_empty() && done.deleted.is_empty() && done.taken_over.is_empty());
    assert_eq!(done.units.len(), 1);
    assert_eq!((done.units[0].action, done.units[0].group), (UnitAction::Resized, 0));
    assert!(applied.designer.cortical_areas[&areas[0][0]].1.incoming_mappings.contains(&ids.a));
    assert_eq!(applied.engine_shape(), by_hand.engine_shape());
    assert_eq!(applied.saved(), by_hand.saved());
    applied.check_counts();
    applied.check_visualization();
    applied.check_loads_the_same();
    applied.stop();
    by_hand.stop();
}

#[test]
fn every_change_pauses_and_resumes_once_and_none_without_a_difference() {
    let (genome, _) = genome();
    let mut brain = OwnedEngine::new(genome);
    let holds = |brain: &OwnedEngine| brain.holds.try_iter().collect::<Vec<_>>();
    holds(&brain);
    let apply = |brain: &mut OwnedEngine, units: &[CorticalUnitSpawnRequest]| {
        let version = brain.designer.structure_version();
        let asked = Registration { owner: owner(1), label: owner_label("camera"), units, stimulated: &[], unit_names: &[], ending: &[] };
        let done = block_on_thread(brain.designer.apply_registration(&asked)).unwrap();
        (done, brain.designer.structure_version() != version)
    };
    // Made, resized and made, deleted, all at once
    for units in [vec![vision(8)], vec![vision(16), request(0)], vec![vision(16)], vec![vision(8), midi()]] {
        let (_, has_changed) = apply(&mut brain, &units);
        assert!(has_changed);
        assert_eq!(holds(&brain), [true, false], "{units:?}");
        let (done, has_changed) = apply(&mut brain, &units);
        assert!(!has_changed && holds(&brain).is_empty(), "{units:?}");
        assert!(done.made.is_empty() && done.resized.is_empty() && done.deleted.is_empty() && done.forgotten.is_empty());
        assert!(done.units.iter().all(|unit| unit.action == UnitAction::Kept));
    }
}

#[test]
fn a_second_identical_registration_changes_nothing_and_each_change_loads_as_it_is() {
    let (mut brain, _) = brain_and_ids();
    for units in [vec![vision(8), request(0)], vec![vision(16), request(0)], vec![request(1), midi()], vec![vision(8)]] {
        brain.apply(&units).unwrap();
        brain.check_loads_the_same();
        let before = brain.saved();
        brain.steps_sent();
        brain.apply(&units).unwrap();
        assert_eq!(brain.saved(), before);
        assert_eq!(brain.steps_sent(), 0);
    }
    brain.stop();
}

#[test]
fn a_taken_unit_is_the_agents_and_gets_the_number_of_channels() {
    let (mut brain, ids) = brain_and_ids();
    let grid = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput)).with_channels(NonZeroU16::new(2).unwrap());
    let areas = brain.make_unit(grid);
    brain.replace(ids.a, areas[0], &[rule(1.0)]).unwrap();
    let (container, _) = brain.designer.cortical_areas.get_mut(&areas[0]).unwrap();
    let there = container.unit_area.unwrap();
    container.unit_area = Some(UnitArea::new(there.role(), there.area(), there.group(), None, there.coding()).unwrap());
    let done = brain.apply(&[grid]).unwrap();
    assert_eq!(done.taken_over, areas);
    assert_eq!(brain.designer.cortical_areas[&areas[0]].0.unit_area.unwrap().channels(), NonZeroU16::new(2));
    assert_eq!(brain.record_of(1), [(grid.unit(), 0, 0, areas)]);
    brain.check_loads_the_same();
    brain.stop();
}

#[test]
fn a_memory_on_the_first_of_two_resizes_is_kept_when_the_second_is_refused() {
    let touch = |side: u32| CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput)).with_channel_size(0, [side, side, 1]).unwrap();
    for is_refused in [true, false] {
        let (mut brain, ids, areas) = brain_with(&[vision(8), touch(4)]);
        brain.create_memory_input(areas[0][0], ids.memory).unwrap();
        // What the memory area learns comes from D, which power drives. It forgets it as it watches the resized area as well
        brain.replace(ids.power, ids.d, &[rule(1.0)]).unwrap();
        brain.create_memory_input(ids.d, ids.memory).unwrap();
        let memories = |brain: &mut TestBrain| block_on_thread(brain.designer.query_memory_area(&ids.memory)).unwrap().expect("a memory area").memories;
        brain.run(300);
        // Paused, so that no new memory forms after the change
        brain.pause();
        let held = memories(&mut brain);
        assert!(held > 0);
        if is_refused {
            brain.fates.send(Fate::RefuseResizeAfter(1)).unwrap();
        }
        let done = brain.apply(&[vision(16), touch(8)]);
        match done {
            Err(RegistrationFailed::ChangedInPart { done, .. }) if is_refused => {
                assert_eq!(done.resized, areas[0]);
                assert!(done.forgotten.is_empty());
                assert!(brain.designer.is_engine_damaged());
                assert!(matches!(brain.designer.state, DesignerGenomeState::Paused));
                // Only the test asks a damaged brain what its engine holds
                brain.designer.is_engine_damaged = false;
                assert_eq!(memories(&mut brain), held);
            }
            Ok(done) if !is_refused => {
                assert_eq!(done.forgotten, [(ids.memory, held)]);
                assert_eq!(memories(&mut brain), 0);
            }
            other => panic!("{other:?}"),
        }
        brain.stop();
    }
}

/// Plants a failure at every step in turn, and looks at what is left
#[test]
fn a_failure_at_any_step_leaves_the_right_record_and_genome_and_engine_alike() {
    let before = [vision(8), request(0)];
    let asked = [vision(16), request(1)];
    for fate in [Fate::RefuseStepAfter as fn(u8) -> Fate, Fate::FailStepAfter] {
        let (mut in_part, mut while_forgetting) = (0, 0);
        for step in 0.. {
            let (mut brain, ids, areas) = brain_with(&before);
            // A memory on the resized area, and a modulator it drives, which is left out and sent again around the resize
            brain.create_memory_input(areas[0][0], ids.memory).unwrap();
            let timing = ModulatorTiming { duration_bursts: 2, pause_bursts: 1 };
            let settings = ModulatorSettings::new(ModulatorKind::TransmissionGain, 2.0, ModulatorStrength::Fixed, timing).unwrap();
            block_on_thread(brain.designer.create_modulator("Gain".to_string(), settings, Some(areas[0][0]), None)).unwrap();
            brain.fates.send(fate(step)).unwrap();
            brain.let_the_loop_send_its_own_edit();
            let (saved, record) = (brain.saved(), brain.record_of(1));
            let done = brain.apply(&asked);
            let is_damaged = brain.designer.is_engine_damaged();
            match &done {
                Ok(_) => {
                    brain.stop();
                    break;
                }
                Err(RegistrationFailed::ChangedInPart { done, step: failed }) => {
                    in_part += 1;
                    while_forgetting += usize::from(matches!(failed, FailedStep::Forget(_)));
                    assert!(is_damaged && matches!(brain.designer.state, DesignerGenomeState::Paused), "step {step}");
                    for (kind, _, _, ids) in brain.record_of(1) {
                        assert!(ids.iter().all(|id| brain.designer.cortical_areas.contains_key(id)), "step {step} {kind:?}");
                    }
                    let recorded: Vec<CorticalIdentifier> = brain.record_of(1).into_iter().flat_map(|unit| unit.3).collect();
                    assert!(done.made.iter().all(|id| recorded.contains(id)), "step {step}");
                    // What was there and wasn't deleted is still the agent's
                    for id in areas.iter().flatten().filter(|id| brain.designer.cortical_areas.contains_key(id)) {
                        assert!(recorded.contains(id), "step {step} {id}");
                    }
                }
                Err(error) => {
                    // A check can find the engine damaged, and then nothing was changed either
                    assert!(is_damaged || matches!(brain.designer.state, DesignerGenomeState::Running), "step {step} {error:?}");
                    assert!(!is_damaged || matches!(error, RegistrationFailed::Refused(_)), "step {step} {error:?}");
                    assert_eq!(brain.saved(), saved, "step {step} {error}");
                    assert_eq!(brain.record_of(1), record);
                }
            }
            // Only the test lets a damaged brain burst again, to count what the engine holds
            brain.designer.is_engine_damaged = false;
            block_on_thread(brain.designer.resume_connectome()).unwrap();
            match &done {
                // An engine that calls itself corrupted while a resize goes back takes no more steps, so it keeps what it
                // holds, as after a resize by hand
                Err(RegistrationFailed::ChangedInPart { step: FailedStep::Resize { error: ResizeCorticalAreaError::NotTakenBack(_), .. }, .. }) => {}
                // A resize that stops while connections are taken off leaves the genome with all of them, as by hand
                Err(RegistrationFailed::ChangedInPart { step: FailedStep::Resize { error: ResizeCorticalAreaError::Connectome(_), .. }, .. }) => {
                    let (engine, genome) = (brain.engine_counts(), brain.genome_counts());
                    assert!(engine.0 == genome.0 && engine.1 <= genome.1, "step {step} {engine:?} {genome:?}");
                }
                _ => brain.check_counts(),
            }
            brain.stop();
            assert!(step < 100, "the registration never passes");
        }
        assert!(in_part > 0 && while_forgetting > 0, "{in_part} {while_forgetting}");
    }
}

#[test]
fn a_brain_edited_and_registered_in_turn_stays_the_same_in_genome_and_engine() {
    let touch = |side: u32| CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput)).with_channel_size(0, [side, side, 1]).unwrap();
    let (mut brain, ids) = brain_and_ids();
    let mut seed = 7u64;
    let mut pick = |most: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % most
    };
    for _ in 0..30 {
        let mut units = Vec::new();
        for unit in [vision(4), vision(8), touch(2), touch(5), request(0), request(1), midi()] {
            let is_there = units.iter().any(|other: &CorticalUnitSpawnRequest| (other.unit(), other.group()) == (unit.unit(), unit.group()));
            if pick(3) == 0 && !is_there {
                units.push(unit);
            }
        }
        brain.apply(&units).unwrap();
        // A person connects areas, and takes the agent away, which leaves its areas for the next registration
        let mut areas: Vec<CorticalIdentifier> = brain.designer.cortical_areas.iter().filter(|(_, (area, _))| area.unit_area.is_some()).map(|(id, _)| *id).collect();
        areas.sort_by_key(|id| id.to_bytes());
        if !areas.is_empty() && pick(2) == 0 {
            let area = areas[pick(areas.len() as u64) as usize];
            let _ = brain.replace(ids.a, area, &[rule(1.0)]);
        }
        if pick(6) == 0 {
            brain.designer.forget_unit_owner(&owner(1));
        }
        brain.check_counts();
        brain.check_visualization();
    }
    brain.check_loads_the_same();
    brain.stop();
}

#[test]
fn a_fitting_unit_that_cannot_be_connected_is_passed_over() {
    let (mut brain, _) = brain_and_ids();
    let first = brain.make_unit(request(0));
    let second = brain.make_unit(request(1));
    // As a loaded brain may have it: the size fits, with two neurons in each voxel
    let make_dense = |brain: &mut TestBrain, area: &CorticalIdentifier| {
        let container = &mut brain.designer.cortical_areas.get_mut(area).unwrap().0;
        let [x, y, z] = area_size(container).unwrap().map(|side| side as usize);
        let layout = NeuronLayoutVoxel::<F>::new_with_writer::<SpatialIndexerWriterIncrementing>(
            DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, y, z, 2]),
        );
        container.neurogenesis = resized_neurogenesis(&container.neurogenesis, &layout).unwrap();
    };
    make_dense(&mut brain, &first[0]);
    // In the group asked for, and in the search for another
    let plan = brain.plan(&[request(0)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::TakenOver, 1)]);
    make_dense(&mut brain, &second[0]);
    let plan = brain.plan(&[request(0)]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::Made, 2)]);
    brain.stop();
}

#[test]
fn a_unit_that_lost_its_place_takes_a_fitting_one_in_the_group_it_asks_for() {
    let (mut brain, _) = brain_and_ids();
    let own = brain.make_unit(request(1));
    brain.record(1, motor(), 0, 1, &own);
    let changes = request(0).with_frames(Frames::Incremental);
    brain.make_unit(changes.with_group(1).with_channel_size(0, [1, 1, 20]).unwrap());
    let free = brain.make_unit(changes);
    let plan = brain.plan(&[changes]).unwrap();
    assert_eq!(actions(&plan), [(UnitAction::TakenOver, 0)]);
    assert_eq!((plan.units[0].areas.clone(), plan.delete), (free, own));
    brain.stop();
}

#[test]
fn a_change_after_which_the_brain_cannot_be_resumed_says_that_it_was_made() {
    let (genome, _) = genome();
    let mut brain = OwnedEngine::answering_resumes(genome, 1);
    let units = [vision(8)];
    let asked = Registration { owner: owner(1), label: owner_label("camera"), units: &units, stimulated: &[], unit_names: &[], ending: &[] };
    match block_on_thread(brain.designer.apply_registration(&asked)) {
        Err(RegistrationFailed::NotResumed { done, .. }) => assert_eq!(done.made.len(), 1),
        other => panic!("{other:?}"),
    }
    assert!(brain.designer.is_engine_damaged());
}

#[test]
fn a_number_of_channels_that_was_not_written_is_not_listed_as_resized() {
    let grid = |channels: u16, width: u32| {
        CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput))
            .with_channels(NonZeroU16::new(channels).unwrap())
            .with_channel_size(0, [width, 8, 1])
            .unwrap()
    };
    let (mut brain, _, areas) = brain_with(&[grid(2, 8), request(0)]);
    // As many neurons as before, so only the number of channels changes, and the delete fails before it is written
    brain.fates.send(Fate::CorruptRemovalAfter(0)).unwrap();
    brain.let_the_loop_send_its_own_edit();
    match brain.apply(&[grid(1, 16)]) {
        Err(RegistrationFailed::ChangedInPart { done, step: FailedStep::Delete(_) }) => assert!(done.resized.is_empty(), "{done:?}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(brain.designer.cortical_areas[&areas[0][0]].0.unit_area.unwrap().channels(), NonZeroU16::new(2));
    brain.stop();
}

#[test]
fn a_delete_that_stops_half_way_names_the_modulators_that_did_lose_their_driver() {
    let (mut brain, _, areas) = brain_with(&[request(0), request(1), vision(8)]);
    let timing = ModulatorTiming { duration_bursts: 2, pause_bursts: 1 };
    let settings = ModulatorSettings::new(ModulatorKind::TransmissionGain, 2.0, ModulatorStrength::Fixed, timing).unwrap();
    for (name, area) in [("First", areas[0][0]), ("Second", areas[1][0])] {
        block_on_thread(brain.designer.create_modulator(name.to_string(), settings, Some(area), None)).unwrap();
    }
    brain.fates.send(Fate::CorruptRemovalAfter(1)).unwrap();
    brain.let_the_loop_send_its_own_edit();
    match brain.apply(&[vision(8)]) {
        Err(RegistrationFailed::ChangedInPart { done, step: FailedStep::Delete(_) }) => {
            assert_eq!((done.deleted.len(), done.without_driver.len()), (1, 1), "{done:?}");
            assert_eq!(brain.designer.modulators[&done.without_driver[0]].driver, None);
        }
        other => panic!("{other:?}"),
    }
    brain.stop();
}

#[test]
fn memories_forgotten_before_a_step_failed_are_told() {
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    let second = id::<CSTProcessingMemory>(20);
    let neurogenesis = CSTProcessingMemory::new_default_spawning_request_for::<F, NMFeagiLegacyMemoryQuantStandard32Bit>(()).export_internal_neurogenesis();
    builder
        .add_cortical_area_with_neurogenesis_and_specific_id(GenomeObjectMetadata::new("Second".to_string(), String::new()), Default::default(), ids.region, second, neurogenesis)
        .unwrap();
    // It watches the other memory area, and forgets when that one does
    builder.add_memory_input(ids.memory, second, None).unwrap();
    let mut brain = TestBrain::new(builder.export_as_storage_genome_lite());
    let areas = brain.register(1, &[vision(8)]).concat();
    brain.create_memory_input(areas[0], ids.memory).unwrap();
    brain.fates.send(Fate::RefuseForgetAfter(1)).unwrap();
    brain.let_the_loop_send_its_own_edit();
    match brain.apply(&[vision(16)]) {
        Err(RegistrationFailed::ChangedInPart { done, step: FailedStep::Forget(_) }) => assert_eq!(done.forgotten.len(), 1, "{done:?}"),
        other => panic!("{other:?}"),
    }
    brain.stop();
}

#[test]
fn a_change_that_stops_and_cannot_be_resumed_says_that_the_brain_stays_paused() {
    let (genome, _) = genome();
    let mut brain = OwnedEngine::failing(genome, 1, true);
    let units = [vision(8)];
    let asked = Registration { owner: owner(1), label: owner_label("camera"), units: &units, stimulated: &[], unit_names: &[], ending: &[] };
    let done = block_on_thread(brain.designer.apply_registration(&asked));
    assert!(matches!(done, Err(RegistrationFailed::FailedAndNotResumed { step: FailedStep::Make { unit: 0, .. }, .. })), "{done:?}");
    assert!(brain.designer.is_engine_damaged());
}

//endregion

//region Forget and scope

#[test]
fn a_connected_agent_is_not_forgotten_and_a_forgotten_unit_goes_to_the_next_with_its_wiring() {
    let (mut brain, ids, areas) = brain_with(&[vision(8)]);
    // Another agent that was given one of the areas doesn't make the owner connected
    brain.designer.note_areas_used_by_agent(8, areas[0].clone());
    brain.designer.note_owner_session(8, owner(2));
    assert!(!brain.designer.is_owner_connected(&owner(1)));
    brain.designer.note_areas_used_by_agent(7, areas[0].clone());
    brain.designer.note_owner_session(7, owner(1));
    assert_eq!(brain.designer.forget_disconnected_owner(&owner(1)), Err(NotForgotten::Connected));
    brain.designer.release_areas_used_by_agent(8);
    brain.designer.release_areas_used_by_agent(7);
    assert_eq!(brain.designer.forget_disconnected_owner(&owner(2)), Err(NotForgotten::Unknown));
    assert_eq!(brain.designer.forget_disconnected_owner(&owner(1)), Ok(areas[0].clone()));
    assert!(brain.designer.unit_owners.is_empty());
    assert!(brain.designer.cortical_areas[&areas[0][0]].1.incoming_mappings.contains(&ids.a));

    let asked = Registration { owner: owner(2), label: owner_label("next"), units: &[vision(8)], stimulated: &[], unit_names: &[], ending: &[] };
    let done = block_on_thread(brain.designer.apply_registration(&asked)).unwrap();
    assert!(done.made.is_empty());
    assert_eq!(done.taken_over, areas[0]);
    assert_eq!(brain.record_of(2), [(vision(8).unit(), 0, 0, areas[0].clone())]);
    assert!(brain.designer.cortical_areas[&areas[0][0]].1.incoming_mappings.contains(&ids.a));
    brain.stop();
}

#[test]
fn entering_another_scope_drops_every_agent_and_no_connection() {
    let (mut brain, ids, areas) = brain_with(&[vision(8)]);
    // A brain without a scope takes the first one and keeps its agents
    assert!(brain.designer.enter_owner_scope("here").is_empty());
    assert!(brain.designer.enter_owner_scope("here").is_empty());
    assert_eq!(brain.designer.enter_owner_scope("there"), [owner(1)]);
    assert!(brain.designer.unit_owners.is_empty());
    assert_eq!(brain.designer.owner_scope(), Some("there"));
    assert!(brain.designer.cortical_areas[&areas[0][0]].1.incoming_mappings.contains(&ids.a));
    brain.stop();
}

#[test]
fn a_new_record_and_a_forgotten_one_change_the_number_that_saving_looks_at() {
    let (mut brain, _) = brain_and_ids();
    let areas = brain.make_unit(vision(8));
    let number = |brain: &TestBrain| ChangeHashes::of(&brain.designer).cortical_areas;
    let without = number(&brain);
    brain.record(1, vision(8).unit(), 0, 0, &areas);
    assert_ne!(number(&brain), without);
    brain.designer.forget_unit_owner(&owner(1));
    assert_eq!(number(&brain), without);
    brain.stop();
}

//endregion

fn projector() -> NewMappingRule {
    NewMappingRule::fixed(ConnectivityRuleIdentifier::Projector, 1.0, SynapticDelay::SHORTEST)
}

/// A sensor and a motor of these channels, of 4 neurons each
fn sensor_and_motor(brain: &mut TestBrain, from: u16, onto: u16) -> (CorticalIdentifier, CorticalIdentifier) {
    let unit = |kind, channels: u16| CorticalUnitSpawnRequest::new(kind).with_group(5).with_channels(channels.try_into().unwrap()).with_channel_size(0, [1, 1, 4]).unwrap();
    let sensor = brain.make_unit(unit(Unit::Sensor(SensorUnit::Proximity), from))[0];
    (sensor, brain.make_unit(unit(Unit::Motor(MotorUnit::CountOutput), onto))[0])
}

#[test]
fn a_projector_onto_fewer_channels_keeps_every_source_connected() {
    let (mut brain, _, _, _) = brain_with_owned_motor();
    let (sensor, motor) = sensor_and_motor(&mut brain, 2, 2);
    let synapses = brain.engine_counts().1;
    brain.replace(sensor, motor, &[projector()]).unwrap();
    assert_eq!(brain.engine_counts().1, synapses + 8);
    block_on_thread(brain.designer.resize_cortical_area(&motor, [1, 1, 4], NonZeroU16::new(1), None, None, ResizeMemories::Forget)).unwrap();
    assert_eq!(brain.engine_counts().1, synapses + 8);
    brain.check_loads_the_same();
    brain.stop();
}

#[test]
fn a_connection_made_for_other_sizes_is_refused_not_built() {
    // B has 3 x 1 x 2 neurons
    let (mut builder, ids) = builder_without_mappings(false, &[0]);
    map_all_to_all(&mut builder, ids.a, [2, 2, 2], ids.b, [4, 1, 2]);
    let Err(error) = TestBrain::load(builder.export_as_storage_genome_lite(), None) else {
        panic!("loaded");
    };
    assert!(format!("{error:?}").contains("InvalidSynaptogenesis"), "{error:?}");
}

/// Every saved link: its mapping, its two memories by slot and birth number, and what it learned
type KeepsLearnedFormsLink = (CorticalMappingLearnedMappingIdentifier, u32, u32, u32, Option<u32>, SynapseLearning<f32>);

fn keeps_learned_forms_links(full: &GenomeStorageFull<F>) -> Vec<KeepsLearnedFormsLink> {
    let learned = full.learned().expect("a saved brain says what it holds");
    learned
        .links
        .iter()
        .flat_map(|(mapping, StoredLearnedSources::Float32(sources))| {
            sources.iter().flat_map(move |source| {
                source.links.iter().map(move |link| {
                    let slot = source.source.quant_to_u32_unchecked();
                    (*mapping, slot, source.birth, link.destination.quant_to_u32_unchecked(), link.destination_birth, link.learning)
                })
            })
        })
        .collect()
}

/// Pauses the brain at a burst where the memory area holds memories with links. Memories live a few bursts here
fn keeps_learned_forms_pause_with_links(brain: &mut TestBrain, ids: &Ids) {
    let started = Instant::now();
    brain.run(100);
    loop {
        brain.pause();
        if block_on_thread(brain.designer.query_learned_mapping(ids.memory, ids.b)).unwrap().expect("a learned mapping").links > 0 {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "no links are learned");
        block_on_thread(brain.designer.resume_connectome()).unwrap();
        brain.run(1);
    }
}

/// Memories here are made and end all the time, so the saves fall before, between and after that
#[test]
fn keeps_learned_forms_a_save_while_learning_goes_on_loads_with_its_links_and_their_memories() {
    let (genome, ids) = keeps_learned_forms_driven(false);
    let mut brain = TestBrain::new(genome);
    brain.run(100);
    let (mut saves, mut with_links) = (0_u32, 0);
    while saves < 20 || with_links < 5 {
        assert!(saves < 200, "links in only {with_links} of {saves} saves");
        brain.run(1 + u64::from(saves % 5));
        let kind = if saves % 2 == 0 { GenomeFileKind::GenomePlus } else { GenomeFileKind::Connectome };
        saves += 1;
        let held = brain.read(kind);
        assert!(matches!(brain.designer.state, DesignerGenomeState::Running), "the save paused the engine");
        let links = keeps_learned_forms_links(&held);
        with_links += u32::from(!links.is_empty());
        // Each names a memory that the file holds, under the same birth number
        let used = keeps_learned_forms_births(&held, ids.memory);
        for (_, slot, birth, ..) in &links {
            assert_eq!(used.get(*slot as usize), Some(&Some(*birth)), "{kind:?}");
        }
        let mut copy = keeps_learned_forms_from_file(&held.to_learned_file_bytes(kind).unwrap(), kind);
        assert_eq!(keeps_learned_forms_links(&copy.read(kind)), links, "{kind:?}: links were lost on the way");
        copy.stop();
    }
    brain.stop();
}

/// The birth number of the memory in each slot of the saved data of a memory area
fn keeps_learned_forms_births(full: &GenomeStorageFull<F>, area: CorticalIdentifier) -> Vec<Option<u32>> {
    let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(
        NeurogenesisStorageOrGenerator::Storage(storage),
    )))) = &full.cortical_areas[&area].neurogenesis
    else {
        panic!("no saved memory area")
    };
    let layout = storage.get_neuron_layout();
    (0..layout.get_number_neurons_to_allocate_for().quant_to_usize())
        .map(|slot| {
            let neuron: NMFeagiLegacyMemoryDataNeuronInternal<MemoryModel> = storage.spawn_neuron_data_at(layout, &CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(slot)).0;
            neuron.memory.is_in_use().then_some(neuron.memory.birth_number)
        })
        .collect()
}

#[test]
fn keeps_learned_forms_a_link_of_a_memory_that_is_not_held_is_not_saved() {
    let (genome, ids) = keeps_learned_forms_driven(false);
    let mut brain = TestBrain::new(genome);
    keeps_learned_forms_pause_with_links(&mut brain, &ids);
    let held = brain.read(GenomeFileKind::GenomePlus);
    let learned = held.learned().unwrap();
    let mut stale = learned.links.clone();
    let StoredLearnedSources::Float32(sources) = &mut stale[0].1;
    let mut of_another = sources[0].clone();
    of_another.birth += 100;
    sources.push(of_another);
    let mut gone = sources[0].links[0];
    gone.destination_birth = Some(gone.destination_birth.unwrap_or(0) + 100);
    sources[0].links.push(gone);
    let kept = GenomeDesigner::<F>::keep_links_of_held_memories(&held.memory_inputs, &held.cortical_areas, stale);
    assert!(kept.links == learned.links, "only the links of held memories");
    assert!(!keeps_learned_forms_births(&held, ids.memory).is_empty());
    brain.stop();
}

#[test]
fn keeps_learned_forms_hostile_learned_links_are_refused_while_the_file_is_read() {
    let (genome, ids) = keeps_learned_forms_driven(false);
    let mut brain = TestBrain::new(genome);
    keeps_learned_forms_pause_with_links(&mut brain, &ids);
    let kind = GenomeFileKind::GenomePlus;
    let pair = CorticalMappingLearnedMappingIdentifier { source: ids.memory, destination: ids.b };
    type Change = fn(&mut Vec<StoredLearnedSource<u32, f32>>, &mut Option<core::num::NonZeroU32>, u32);
    let hostile: [(&str, Change); 12] = [
        ("source slot out of range", |sources, _, _| sources[0].source = u32::MAX - 1),
        ("destination out of range", |sources, _, _| sources[0].links[0].destination = 3 * 2),
        ("source without a memory", |sources, _, empty| sources[0].source = empty),
        ("another source birth", |sources, _, _| sources[0].birth += 1),
        ("another destination birth", |sources, _, _| sources[0].links[0].destination_birth = Some(sources[0].links[0].destination_birth.map_or(0, |birth| birth + 1))),
        ("a weight that is no number", |sources, _, _| sources[0].links[0].learning.weight = f32::NAN),
        ("an endless weight", |sources, _, _| sources[0].links[0].learning.weight = f32::INFINITY),
        ("a weight below 0", |sources, _, _| sources[0].links[0].learning.weight = -1.0),
        ("a trace that is no number", |sources, _, _| sources[0].links[0].learning.trace = f32::NAN),
        ("an endless trace", |sources, _, _| sources[0].links[0].learning.trace = f32::NEG_INFINITY),
        ("too many links", |sources, most, _| {
            let mut other = sources[0].links[0];
            other.destination ^= 1;
            sources[0].links.push(other);
            *most = core::num::NonZeroU32::new(1);
        }),
        ("a pair twice", |sources, _, _| {
            let again = sources[0].links[0];
            sources[0].links.push(again);
        }),
    ];
    for (name, change) in hostile {
        let mut held = brain.read(kind);
        let empty = keeps_learned_forms_births(&held, ids.memory).iter().position(Option::is_none).expect("an empty slot") as u32;
        let mapping = held.learned_mappings.get_mut(&pair).unwrap();
        let StoredLearnedSources::Float32(sources) = &mut held.learned.as_mut().unwrap().links[0].1;
        change(sources, &mut mapping.most_links, empty);
        let bytes = held.to_learned_file_bytes(kind).unwrap();
        let refused = GenomeStorageFull::<F>::from_learned_file_bytes(&bytes, kind).err().unwrap_or_else(|| panic!("{name}: loaded"));
        assert!(matches!(refused, GenomeFileLoadError::StoredDataMismatch(StoredDataPlace::LearnedMapping { .. })), "{name}: {refused}");
        // The checks of a load, which run while the old brain still does
        assert!(matches!(check::<F>(GenomeSource::Upload(bytes), &BuiltInGenomes::default()), Err(GenomeLoadError::FileDamaged)), "{name}");
    }
    brain.stop();
}

/// Written by FEAGI Core's schema 12, which 0.1.3 released. Never made again
#[test]
fn keeps_learned_forms_files_of_schema_12_load() {
    for (kind, file) in [
        (GenomeFileKind::GenomePlus, &include_bytes!("../../../tests/data/learned_schema_12_genome_plus.bin")[..]),
        (GenomeFileKind::Connectome, &include_bytes!("../../../tests/data/learned_schema_12_connectome.bin")[..]),
    ] {
        assert_eq!(file[8], 12, "{kind:?}");
        let checked = check::<F>(GenomeSource::Upload(file.to_vec()), &BuiltInGenomes::default()).unwrap_or_else(|error| panic!("{kind:?}: {error}"));
        assert_eq!(checked.left_out, LeftOut { learned_links: true, replay_patterns: true, run_state: kind == GenomeFileKind::Connectome }, "{kind:?}");
        let mut brain = keeps_learned_forms_from_file(file, kind);
        assert!(keeps_learned_forms_links(&brain.read(kind)).is_empty(), "{kind:?}");
        brain.stop();
    }
}
