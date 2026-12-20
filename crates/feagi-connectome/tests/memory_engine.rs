//! Memory areas in the CPU engine
//!
//! How a circuit is played: a Power neuron fires every burst, a player area
//! has one neuron per chosen burst that starts with a countdown so it fires once, and a known list mapping from the player makes
//! the chosen neurons of a source area fire. A legacy neuron counts its countdown down in every burst, with or without input, so a player neuron with
//! countdown `c >= 1` fires in burst `c` (Power's output reaches it in burst 1, so `c = 0` also fires in burst 1), and the source neuron it is
//! mapped to fires in burst `c + 1`. A memory area then sees that fire at the start of burst `c + 2`, and its neuron fires in `c + 3`
#![cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]

use connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelCorticalQuantIndex};
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{MemoryArea, MemoryCounters, MemoryGate, MemoryNeuron, MemorySettings};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition, SourceKey};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::{NMMemoryFireHashingQuantEnum, NMMemoryFireHashingQuantKind};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::{
    NMMemoryFireHashingDataCorticalInternal, NMMemoryFireHashingDataCorticalProperties, NMMemoryFireHashingDataCorticalScratch,
    NMMemoryFireHashingDataCorticalVariance, NMMemoryFireHashingDataNeuronInternal, NMMemoryFireHashingDataNeuronScratch,
    NMMemoryFireHashingDataNeuronVariance,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use connectome_basis::visualization::BurstVisualizationData;
use connectome_burst::burst_basis::burst_engine::BurstEngine;
use connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use connectome_burst::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use connectome_burst::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_burst::burst_cpu::shared_structs::AreaDraws;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::{BurstDelta, Draw};

type FIQ = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<FIQ, AllocVisualizationTransmitter<FIQ>>;
type Engine = CPURayonBurstEngine<FIQ, Visualization>;
type MemoryModel = NMMemoryFireHashingQuantStandard32Bit;
type Neurogenesis = NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>;

const CHANNEL_SLOTS: usize = 2;
/// A refractory period longer than any test
const NEVER_AGAIN: f32 = 1_000_000.0;
/// Bursts from the burst a source fires in to the burst its memory neuron fires in
const FIRE_DELAY: usize = 2;
/// Bursts from a source firing to the memory list showing the result (the step runs at the start of the next burst)
const LIST_DELAY: usize = 1;

fn potential(value: f32) -> CorticalAreaNeuronPotential<f32> {
    CorticalAreaNeuronPotential::new(value)
}

//region The settings of a memory area

#[derive(Clone, Copy)]
struct MemorySpec {
    depth: u16,
    initial_lifespan: u32,
    growth: u32,
    threshold: u32,
    most_neurons: Option<u32>,
    slots: usize,
}

impl MemorySpec {
    fn properties(&self) -> NMMemoryFireHashingDataCorticalProperties<MemoryModel> {
        NMMemoryFireHashingDataCorticalProperties::new(
            core::num::NonZeroU16::new(self.depth).unwrap(),
            core::num::NonZeroU32::new(self.initial_lifespan).unwrap(),
            self.growth,
            core::num::NonZeroU32::new(self.threshold).unwrap(),
            self.most_neurons.and_then(core::num::NonZeroU32::new),
            true,
            potential(1.0),
            potential(1.0),
            potential(0.0),
            0,
            0,
            0,
        )
    }
}

//endregion

//region The engine

fn voxel_layout(x: usize) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, 1, 1, 1]))
}

#[derive(Clone, Copy)]
struct Area {
    index: EngineCorticalIndex<u16>,
    /// The byte its visualization starts at
    byte: usize,
    neurons: usize,
}

#[derive(Clone, Copy)]
struct Memory {
    area: Area,
    /// Among the memory model's cortical areas, and where its neurons start among the model's neurons
    ordinal: usize,
    model_start: usize,
    slots: usize,
}

struct Brain {
    engine: Engine,
    receiver: AllocVisualizationReceiver<FIQ>,
    memories: usize,
    memory_neurons: usize,
}

/// What one burst showed
struct Frame(BurstVisualizationData<FIQ>);

impl Frame {
    /// The neurons of an area that fired
    fn fired(&self, area: &Area) -> Vec<usize> {
        let bytes = self.0.bit_data.store();
        (0..area.neurons).filter(|neuron| bytes[area.byte + neuron / 8] >> (neuron % 8) & 1 == 1).collect()
    }

    /// If any neuron of a memory area fired
    fn memory_fired(&self, memory: &Memory) -> bool {
        self.0.bit_data.store()[memory.area.byte] & 1 == 1
    }
}

/// One neuron of a memory area as `(birth number, is long-term, lifespan, times seen)`
type Listed = (u32, bool, u32, u32);

impl Brain {
    fn new() -> Self {
        let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(CHANNEL_SLOTS);
        let engine = block_on_thread(<Engine as BurstEngine<FIQ, Visualization>>::init_burst_engine(
            CPURayonBurstEngineInitParameters::default(),
            BurstEngineIndex(0),
            transmitter,
        ))
        .unwrap();
        Self { engine, receiver, memories: 0, memory_neurons: 0 }
    }

    fn add_area(&mut self, neurogenesis: Neurogenesis, neurons: usize) -> Area {
        let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis, draw_key: 0 }; // Nothing here is left to chance
        match block_on_thread(self.engine.run_connectome_edit(add.into())).unwrap() {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => Area {
                index: added.new_cortical_index,
                byte: added.visualization_start_index.quant_to_usize(),
                neurons,
            },
            _ => panic!("wrong resultant"),
        }
    }

    fn universal() -> NeuronModelUniversalCorticalProperties<MemoryModel> {
        NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        }
    }

    /// One neuron that fires every burst
    fn power(&mut self) -> Area {
        let generator = NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: voxel_layout(1),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        };
        self.add_area(NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))), 1)
    }

    fn legacy_properties() -> NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit> {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::new(NEVER_AGAIN),
            firing_threshold: CorticalAreaNeuronPotential::QUANT_ONE,
            leak_coefficient: zero,
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: zero,
            excitability: CorticalAreaNeuronPotential::QUANT_ONE,
            consecutive_fire_count_max: 0,
            snooze_period: Period::QUANT_ZERO,
            is_accumulating_charge: false,
        }
    }

    /// A line of neurons that fire on any input of at least 1 and can fire again at once
    fn source(&mut self, neurons: usize) -> Area {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let properties = NMFeagiLegacyDataCorticalProperties { refractory_period: Period::QUANT_ZERO, ..Self::legacy_properties() };
        let generator = NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: voxel_layout(neurons),
            cortical_properties: properties,
            cortical_internal: Default::default(),
            cortical_variance: NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            neuron_internal: NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ZERO },
        };
        self.add_area(NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))), neurons)
    }

    /// A line of neurons that fire once each, in burst `countdown` (burst 1 for a countdown of 0)
    fn player(&mut self, countdowns: &[f32]) -> Area {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let storage = NeurogenesisByStorage::<FIQ, NMFeagiLegacyQuantStandard32Bit>::new(
            voxel_layout(countdowns.len()),
            NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            Self::legacy_properties(),
            Default::default(),
            NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            countdowns
                .iter()
                .map(|countdown| NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::new(*countdown) })
                .collect(),
        );
        self.add_area(NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage))), countdowns.len())
    }

    /// A memory area with no input yet
    fn memory(&mut self, spec: &MemorySpec) -> Memory {
        let layout = NeuronLayoutLinear::<FIQ>::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(spec.slots));
        let generator = NeurogenesisGeneratorUniformDefault::<FIQ, MemoryModel> {
            universal_properties: Self::universal(),
            neuron_layout: layout,
            cortical_properties: spec.properties(),
            cortical_internal: NMMemoryFireHashingDataCorticalInternal::default(),
            cortical_variance: NMMemoryFireHashingDataCorticalVariance::new(),
            neuron_internal: NMMemoryFireHashingDataNeuronInternal::default(),
        };
        let area = self.add_area(
            NMEnum::MemoryFireHashing(NMMemoryFireHashingQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))),
            spec.slots,
        );
        let memory = Memory { area, ordinal: self.memories, model_start: self.memory_neurons, slots: spec.slots };
        self.memories += 1;
        self.memory_neurons += spec.slots;
        memory
    }

    fn add_memory_input_step(&mut self, source: &Area, memory: &Memory, key: u64) -> bool {
        let add = ConnectomeReshapeStepMemoryInputAdd { source_index: source.index, memory_index: memory.area.index, source_key: key };
        block_on_thread(self.engine.run_connectome_edit(add.into())).is_ok()
    }

    /// The neurons of `source` that fire become patterns of `memory`
    fn input(&mut self, source: &Area, memory: &Memory, key: u64) {
        assert!(self.add_memory_input_step(source, memory, key), "the engine refused a memory input");
    }

    fn map(&mut self, source: &Area, destination: &Area, mapper: connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum<FIQ>) {
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: source.index,
            destination_index: destination.index,
            synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
        };
        assert!(block_on_thread(self.engine.run_connectome_edit(add.into())).is_ok(), "the engine refused a mapping");
    }

    /// Makes the neurons of `source` fire in the given bursts (each at least 2: Power's output reaches the player in burst 1). Fires of
    /// one burst are listed once
    fn play(&mut self, source: &Area, firings: &[(usize, Vec<usize>)]) {
        assert!(firings.iter().all(|(burst, _)| *burst >= 2), "a source can't fire before burst 2");
        let power = self.power();
        let countdowns: Vec<f32> = firings.iter().map(|(burst, _)| (*burst - 1) as f32).collect();
        let player = self.player(&countdowns);
        let every_burst = ConnectivityRuleMapperAllToAll::init_generator(voxel_layout(1), voxel_layout(firings.len()), ()).unwrap().into_enum();
        self.map(&power, &player, every_burst);
        let pairs: Vec<(CorticalAreaNeuronLocalIndex<_>, CorticalAreaNeuronLocalIndex<_>)> = firings
            .iter()
            .enumerate()
            .flat_map(|(from, (_, neurons))| {
                neurons.iter().map(move |to| (CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(from), CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(*to)))
            })
            .collect();
        let known = ConnectivityRuleMapperKnownList::init_generator(voxel_layout(firings.len()), voxel_layout(source.neurons), ConnectivityRuleKnownListParameters(pairs))
            .unwrap()
            .into_enum();
        self.map(&player, source, known);
    }

    fn burst(&mut self) -> Frame {
        block_on_thread(self.engine.run_burst(true));
        Frame(self.receiver.try_recv().unwrap())
    }

    /// The neurons a memory area holds, by birth number
    fn listed(&mut self, memory: &Memory) -> Vec<Listed> {
        let (_, data) = self.engine.get_connectome_allocator_and_connectome_data();
        let mut list: Vec<Listed> = data
            .neuron_model_data
            .memory_fire_hashing_32_bit
            .iter()
            .skip(memory.model_start)
            .take(memory.slots)
            .filter(|neuron| neuron.internal.memory.is_in_use())
            .map(|neuron| {
                let m = &neuron.internal.memory;
                (m.birth_number(), m.is_long_term(), m.lifespan(), m.matches())
            })
            .collect();
        list.sort();
        list
    }

    /// The counters of a memory area, as they are saved with the brain
    fn counters(&mut self, memory: &Memory) -> MemoryCounters {
        let (_, data) = self.engine.get_connectome_allocator_and_connectome_data();
        let index = NeuronModelCorticalQuantIndex::<u16>::quant_from_usize_unchecked(memory.ordinal);
        data.cortical_model_data.memory_fire_hashing_32_bit.get(index).unwrap().internal.counters
    }

    fn set_learning_frozen(&mut self, memory: &Memory, is_frozen: bool) {
        let (_, data) = self.engine.get_connectome_allocator_and_connectome_data();
        let index = NeuronModelCorticalQuantIndex::<u16>::quant_from_usize_unchecked(memory.ordinal);
        data.cortical_model_data.memory_fire_hashing_32_bit.get_mut(index).unwrap().internal.is_learning_frozen = is_frozen;
    }
}

//endregion

//region Regression traces of the previous engine

/// A trace of `tests/fixtures/memory-regression/golden-traces.json` of the previous engine, cut down to what a memory area decides.
/// Its harness had a delay of 1 and applied the memory step in the burst of the pattern, so here the source fires 2 bursts later, a
/// list shows 3 bursts later, and a memory neuron fires 3 bursts after the one in the file
struct Golden {
    name: &'static str,
    depth: u16,
    initial_lifespan: u32,
    growth: u32,
    threshold: u32,
    cap: Option<u32>,
    /// Burst and fired neurons of the source
    inputs: &'static [(usize, &'static [usize])],
    /// Bursts in which a memory neuron fired
    memory_fires: &'static [usize],
    /// The neurons after each burst, by birth number
    lists: &'static [&'static [Listed]],
}

/// Bursts from the burst of a source fire in the file to the burst here
const SOURCE_SHIFT: usize = 2;
const LIST_SHIFT: usize = 3;
const MEMORY_FIRE_SHIFT: usize = 3;

const WINDOW_DEPTH1: Golden = Golden {
    name: "window_depth1",
    depth: 1,
    initial_lifespan: 4,
    growth: 3,
    threshold: 7,
    cap: None,
    inputs: &[(1, &[0, 1]), (3, &[0, 1]), (5, &[0, 1]), (8, &[2, 3]), (16, &[0, 1]), (19, &[0, 2]), (22, &[0, 1])],
    memory_fires: &[2, 4, 6, 9, 17, 20, 23],
    lists: &[
        &[],
        &[(0, false, 4, 1)],
        &[(0, false, 3, 1)],
        &[(0, false, 6, 2)],
        &[(0, false, 5, 2)],
        &[(0, false, 8, 3)],
        &[(0, true, 8, 3)],
        &[(0, true, 8, 3)],
        &[(0, true, 8, 3), (1, false, 4, 1)],
        &[(0, true, 8, 3), (1, false, 3, 1)],
        &[(0, true, 8, 3), (1, false, 2, 1)],
        &[(0, true, 8, 3), (1, false, 1, 1)],
        &[(0, true, 8, 3)],
        &[(0, true, 8, 3)],
        &[(0, true, 8, 3)],
        &[(0, true, 8, 3)],
        &[(0, true, 8, 4)],
        &[(0, true, 8, 4)],
        &[(0, true, 8, 4)],
        &[(0, true, 8, 4), (2, false, 4, 1)],
        &[(0, true, 8, 4), (2, false, 3, 1)],
        &[(0, true, 8, 4), (2, false, 2, 1)],
        &[(0, true, 8, 5), (2, false, 1, 1)],
        &[(0, true, 8, 5)],
        &[(0, true, 8, 5)]
    ],
};

const WINDOW_DEPTH3: Golden = Golden {
    name: "window_depth3",
    depth: 3,
    initial_lifespan: 6,
    growth: 3,
    threshold: 100,
    cap: None,
    inputs: &[(2, &[0, 1]), (3, &[2, 3]), (4, &[0, 2]), (8, &[0, 1]), (9, &[2, 3]), (10, &[0, 2]), (14, &[2, 3]), (15, &[0, 1]), (16, &[1, 3])],
    memory_fires: &[3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 15, 16, 17, 18, 19],
    lists: &[
        &[],
        &[],
        &[(0, false, 6, 1)],
        &[(0, false, 5, 1), (1, false, 6, 1)],
        &[(0, false, 4, 1), (1, false, 5, 1), (2, false, 6, 1)],
        &[(0, false, 3, 1), (1, false, 4, 1), (2, false, 5, 1), (3, false, 6, 1)],
        &[(0, false, 2, 1), (1, false, 3, 1), (2, false, 4, 1), (3, false, 5, 1), (4, false, 6, 1)],
        &[(0, false, 1, 1), (1, false, 2, 1), (2, false, 3, 1), (3, false, 4, 1), (4, false, 5, 1)],
        &[(0, false, 4, 2), (1, false, 1, 1), (2, false, 2, 1), (3, false, 3, 1), (4, false, 4, 1)],
        &[(0, false, 3, 2), (1, false, 4, 2), (2, false, 1, 1), (3, false, 2, 1), (4, false, 3, 1)],
        &[(0, false, 2, 2), (1, false, 3, 2), (2, false, 4, 2), (3, false, 1, 1), (4, false, 2, 1)],
        &[(0, false, 1, 2), (1, false, 2, 2), (2, false, 3, 2), (3, false, 4, 2), (4, false, 1, 1)],
        &[(1, false, 1, 2), (2, false, 2, 2), (3, false, 3, 2), (4, false, 4, 2)],
        &[(2, false, 1, 2), (3, false, 2, 2), (4, false, 3, 2)],
        &[(3, false, 1, 2), (4, false, 2, 2), (5, false, 6, 1)],
        &[(4, false, 1, 2), (5, false, 5, 1), (6, false, 6, 1)],
        &[(5, false, 4, 1), (6, false, 5, 1), (7, false, 6, 1)],
        &[(5, false, 3, 1), (6, false, 4, 1), (7, false, 5, 1), (8, false, 6, 1)],
        &[(5, false, 2, 1), (6, false, 3, 1), (7, false, 4, 1), (8, false, 5, 1), (9, false, 6, 1)],
        &[(5, false, 1, 1), (6, false, 2, 1), (7, false, 3, 1), (8, false, 4, 1), (9, false, 5, 1)],
        &[(6, false, 1, 1), (7, false, 2, 1), (8, false, 3, 1), (9, false, 4, 1)]
    ],
};

const CAP_LRU: Golden = Golden {
    name: "cap_lru",
    depth: 1,
    initial_lifespan: 40,
    growth: 1,
    threshold: 1000,
    cap: Some(2),
    inputs: &[(0, &[0, 1]), (2, &[2, 3]), (4, &[0, 1]), (6, &[0, 2]), (8, &[1, 3]), (10, &[0, 1])],
    memory_fires: &[1, 3, 5, 7, 9, 11],
    lists: &[
        &[(0, false, 40, 1)],
        &[(0, false, 39, 1)],
        &[(0, false, 38, 1), (1, false, 40, 1)],
        &[(0, false, 37, 1), (1, false, 39, 1)],
        &[(0, false, 38, 2), (1, false, 38, 1)],
        &[(0, false, 37, 2), (1, false, 37, 1)],
        &[(1, false, 36, 1), (2, false, 40, 1)],
        &[(1, false, 35, 1), (2, false, 39, 1)],
        &[(2, false, 38, 1), (3, false, 40, 1)],
        &[(2, false, 37, 1), (3, false, 39, 1)],
        &[(3, false, 38, 1), (4, false, 40, 1)],
        &[(3, false, 37, 1), (4, false, 39, 1)],
        &[(3, false, 36, 1), (4, false, 38, 1)]
    ],
};

fn check_golden(golden: &Golden) {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let memory = brain.memory(&MemorySpec {
        depth: golden.depth,
        initial_lifespan: golden.initial_lifespan,
        growth: golden.growth,
        threshold: golden.threshold,
        most_neurons: golden.cap,
        slots: 64,
    });
    brain.input(&source, &memory, 1);
    let firings: Vec<(usize, Vec<usize>)> = golden.inputs.iter().map(|(burst, neurons)| (burst + SOURCE_SHIFT, neurons.to_vec())).collect();
    brain.play(&source, &firings);

    for burst in 0..golden.lists.len() + LIST_SHIFT {
        let frame = brain.burst();
        let expected_source = firings.iter().find(|(at, _)| *at == burst).map(|(_, neurons)| neurons.clone()).unwrap_or_default();
        assert_eq!(frame.fired(&source), expected_source, "{}: neurons of the source that fired in burst {burst}", golden.name);
        let expected_fire = golden.memory_fires.iter().any(|at| at + MEMORY_FIRE_SHIFT == burst);
        assert_eq!(frame.memory_fired(&memory), expected_fire, "{}: memory fire in burst {burst}", golden.name);
        let expected_list: &[Listed] = if burst >= LIST_SHIFT { golden.lists[burst - LIST_SHIFT] } else { &[] };
        assert_eq!(brain.listed(&memory), expected_list, "{}: memory neurons after burst {burst}", golden.name);
    }
}

#[test]
fn window_of_one_burst_matches_the_previous_engine() {
    check_golden(&WINDOW_DEPTH1);
}

#[test]
fn window_of_three_bursts_matches_the_previous_engine() {
    check_golden(&WINDOW_DEPTH3);
}

#[test]
fn a_cap_with_least_recently_used_removal_matches_the_previous_engine() {
    check_golden(&CAP_LRU);
}

//endregion

//region When a memory neuron fires

const ONE_MEMORY: MemorySpec = MemorySpec { depth: 1, initial_lifespan: 20, growth: 3, threshold: 100, most_neurons: None, slots: 4 };

/// Runs `bursts` bursts of a memory area of `spec` watching a source of 4 neurons that fires `firings`. Gives the bursts it fired in
fn memory_fire_bursts(spec: &MemorySpec, firings: &[(usize, Vec<usize>)], bursts: usize) -> (Vec<usize>, Vec<usize>) {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let memory = brain.memory(spec);
    brain.input(&source, &memory, 1);
    brain.play(&source, firings);
    let mut source_fires = Vec::new();
    let mut memory_fires = Vec::new();
    for burst in 0..bursts {
        let frame = brain.burst();
        if !frame.fired(&source).is_empty() {
            source_fires.push(burst);
        }
        if frame.memory_fired(&memory) {
            memory_fires.push(burst);
        }
    }
    (source_fires, memory_fires)
}

#[test]
fn a_pattern_in_burst_t_makes_the_memory_neuron_fire_in_t_plus_2() {
    // Seen in burst 2, the memory step runs at the start of burst 3, the neuron fires in burst 4. Not 3, not 5
    let (source, memory) = memory_fire_bursts(&ONE_MEMORY, &[(2, vec![0, 1])], 10);
    assert_eq!(source, [2]);
    assert_eq!(memory, [2 + FIRE_DELAY]);
    // Later in the run, too
    let (source, memory) = memory_fire_bursts(&ONE_MEMORY, &[(6, vec![0, 1])], 12);
    assert_eq!((source, memory), (vec![6], vec![6 + FIRE_DELAY]));
}

#[test]
fn a_pattern_held_for_three_bursts_makes_it_fire_two_bursts_after_each() {
    let held = [(2, vec![0, 1]), (3, vec![0, 1]), (4, vec![0, 1])];
    let (source, memory) = memory_fire_bursts(&ONE_MEMORY, &held, 12);
    assert_eq!(source, [2, 3, 4]);
    assert_eq!(memory, [4, 5, 6]);
}

//endregion

//region Visualization

/// Viewers find an area by the byte it starts at, and take it to end where the next one starts. So to them a memory area has to look
/// like an ordinary area of one voxel, however many neurons it can hold, and must not change a byte of any other area
#[test]
fn a_memory_area_is_sent_as_one_voxel_and_changes_no_byte_of_other_areas() {
    const BURSTS: usize = 10;
    /// The bytes an area of one voxel takes, with the padding up to the next one
    const BLOCK: usize = 4;
    // Each burst as (bytes up to the end of the first area, bytes of the memory area, all bytes after it)
    let run = |with_memory: bool| -> Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        let mut brain = Brain::new();
        let before = brain.source(33);
        let memory = with_memory.then(|| brain.memory(&MemorySpec { initial_lifespan: 50, threshold: 1000, slots: 100, ..ONE_MEMORY }));
        let after = brain.source(11);
        let memory_bytes = match &memory {
            Some(memory) => {
                brain.input(&before, memory, 1);
                assert_eq!(after.byte, memory.area.byte + BLOCK);
                memory.area.byte..after.byte
            }
            None => after.byte..after.byte,
        };
        // Two patterns, so the second neuron fires from the second slot
        brain.play(&before, &[(2, vec![0, 32]), (3, vec![5]), (4, vec![0, 32])]);
        (0..BURSTS)
            .map(|_| {
                let frame = brain.burst();
                let bytes = frame.0.bit_data.store().as_slice();
                (bytes[..memory_bytes.start].to_vec(), bytes[memory_bytes.clone()].to_vec(), bytes[memory_bytes.end..].to_vec())
            })
            .collect()
    };
    let without = run(false);
    let with = run(true);
    for (burst, (alone, beside)) in without.iter().zip(&with).enumerate() {
        assert_eq!((&alone.0, &alone.2), (&beside.0, &beside.2), "burst {burst}: other areas");
        // The first voxel, whichever neuron fired, and nothing in the rest of the block
        let is_firing = u8::from((4..=6).contains(&burst));
        assert_eq!(beside.1, [is_firing, 0, 0, 0], "burst {burst}: the memory area");
    }
}

//endregion

//region Memory areas as sources, and sharing a source

fn memory_area_of_one_slot_cap() -> MemorySpec {
    MemorySpec { initial_lifespan: 50, threshold: 1000, most_neurons: Some(1), ..ONE_MEMORY }
}

#[test]
fn each_new_neuron_of_a_memory_area_makes_its_own_pattern_in_the_next_one() {
    let mut brain = Brain::new();
    let source = brain.source(4);
    // Holds one neuron, so the second pattern takes the slot of the first
    let first = brain.memory(&memory_area_of_one_slot_cap());
    let second = brain.memory(&ONE_MEMORY);
    brain.input(&source, &first, 1);
    brain.input(&first.area, &second, 2);
    brain.play(&source, &[(2, vec![0, 1]), (6, vec![2, 3])]);
    for _ in 0..14 {
        brain.burst();
    }
    // The first area has the second neuron in the slot of the first, with the next birth number
    let first_list = brain.listed(&first);
    assert_eq!(first_list.iter().map(|neuron| neuron.0).collect::<Vec<_>>(), [1]);
    // Both its neurons fired, with different birth numbers, so both are patterns of the second area, though in the same slot
    let second_list = brain.listed(&second);
    assert_eq!(second_list.iter().map(|neuron| (neuron.0, neuron.3)).collect::<Vec<_>>(), [(0, 1), (1, 1)]);
}

#[test]
fn two_memory_areas_with_the_same_source_each_keep_their_own_neurons() {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let all = brain.memory(&MemorySpec { slots: 8, ..ONE_MEMORY });
    let one = brain.memory(&MemorySpec { slots: 8, most_neurons: Some(1), ..ONE_MEMORY });
    brain.input(&source, &all, 1);
    brain.input(&source, &one, 2);
    brain.play(&source, &[(2, vec![0, 1]), (5, vec![2, 3])]);
    let mut fires = (Vec::new(), Vec::new());
    for burst in 0..12 {
        let frame = brain.burst();
        if frame.memory_fired(&all) {
            fires.0.push(burst);
        }
        if frame.memory_fired(&one) {
            fires.1.push(burst);
        }
    }
    assert_eq!(fires, (vec![4, 7], vec![4, 7]));
    assert_eq!(brain.listed(&all).iter().map(|neuron| neuron.0).collect::<Vec<_>>(), [0, 1]);
    // The capped area made room for the second pattern, and the other area was not touched by it
    assert_eq!(brain.listed(&one).iter().map(|neuron| neuron.0).collect::<Vec<_>>(), [1]);
    assert_eq!(brain.counters(&all).in_use(), 2);
    assert_eq!(brain.counters(&one).in_use(), 1);
}

//endregion

//region Learning switch and gate

#[test]
fn a_frozen_area_creates_and_ages_nothing_but_known_patterns_still_fire() {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let memory = brain.memory(&ONE_MEMORY);
    brain.input(&source, &memory, 1);
    brain.play(&source, &[(2, vec![0, 1]), (8, vec![0, 1]), (12, vec![2, 3])]);
    let mut fires = Vec::new();
    for burst in 0..=7 {
        if brain.burst().memory_fired(&memory) {
            fires.push(burst);
        }
    }
    let before = brain.listed(&memory);
    assert_eq!(before.len(), 1);
    brain.set_learning_frozen(&memory, true);
    for burst in 8..=17 {
        if brain.burst().memory_fired(&memory) {
            fires.push(burst);
        }
    }
    // The known pattern in burst 8 fired its neuron in burst 10. The new one in burst 12 was refused, so nothing fired in burst 14
    assert_eq!(fires, [4, 10]);
    // Not grown, not aged, not created
    assert_eq!(brain.listed(&memory), before);
    let counters = brain.counters(&memory);
    assert_eq!((counters.blocked(), counters.matched()), (1, 1));
}

/// `memory.formation` closes only the creation of neurons. The gate comes from the modulation of the shared foundation, which the engine
/// asks through `gate_of`, and a test has no way to set it until that is connected
#[test]
#[ignore = "needs the modulation of the shared foundation to set the gate of an area"]
fn a_closed_formation_creates_nothing_but_known_patterns_still_fire_and_everything_ages() {
    // With the foundation: close formation for the area after the first pattern, play the same pattern and a new one, and expect the
    // first to fire again, the second to create nothing (`counters.blocked() == 1`), and the lifespan of the first to go down by 1 in
    // every burst without a match
}

//endregion

//region The same result on any number of threads

type Trace = Vec<(Vec<usize>, Vec<bool>, Vec<Vec<Listed>>, Vec<MemoryCounters>)>;

/// A source of 10,000 neurons, so that the fingerprint is made in several parts, and two memory areas, one of which watches the other
fn threaded_trace() -> Trace {
    let mut brain = Brain::new();
    let source = brain.source(10_000);
    let first = brain.memory(&MemorySpec { depth: 3, initial_lifespan: 6, growth: 3, threshold: 100, most_neurons: Some(5), slots: 16 });
    let second = brain.memory(&ONE_MEMORY);
    brain.input(&source, &first, 1);
    brain.input(&first.area, &second, 2);
    let pattern = |step: usize| -> Vec<usize> { (0..10_000).filter(|neuron| neuron % (step + 2) == 0).collect() };
    let order = [0, 1, 2, 0, 1, 2, 3, 0, 1, 3, 3, 2];
    let firings: Vec<(usize, Vec<usize>)> = order.iter().enumerate().map(|(at, step)| (at * 2 + 2, pattern(*step))).collect();
    brain.play(&source, &firings);
    let memories = [first, second];
    (0..40)
        .map(|_| {
            let frame = brain.burst();
            (
                frame.fired(&source),
                memories.iter().map(|memory| frame.memory_fired(memory)).collect(),
                memories.iter().map(|memory| brain.listed(memory)).collect(),
                memories.iter().map(|memory| brain.counters(memory)).collect(),
            )
        })
        .collect()
}

#[test]
fn memory_neurons_counters_and_fires_are_the_same_on_1_2_and_8_threads() {
    let traces: Vec<Trace> = [1, 2, 8]
        .into_iter()
        .map(|threads| rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(threaded_trace))
        .collect();
    // The circuit must do something, or the comparison is empty
    assert!(traces[0].iter().any(|(_, fires, _, _)| fires[0]));
    assert!(traces[0].iter().any(|(_, fires, _, _)| fires[1]));
    assert!(traces[0].iter().any(|(_, _, lists, _)| !lists[0].is_empty()));
    assert!(traces[0] == traces[1], "1 thread against 2");
    assert!(traces[0] == traces[2], "1 thread against 8");
}

//endregion

//region Errors of the memory input step

fn trace_with(failing_edits: bool) -> Vec<(Vec<usize>, bool, Vec<Listed>)> {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let other = brain.source(4);
    let memory = brain.memory(&ONE_MEMORY);
    brain.input(&source, &memory, 1);
    if failing_edits {
        let not_memory = Memory { area: other, ordinal: 0, model_start: 0, slots: 0 };
        // A destination that is no memory area, an area as its own input, and an input that exists
        assert!(!brain.add_memory_input_step(&source, &not_memory, 3));
        assert!(!brain.add_memory_input_step(&memory.area, &memory, 4));
        assert!(!brain.add_memory_input_step(&source, &memory, 1));
        assert!(!brain.add_memory_input_step(&source, &memory, 5));
    }
    brain.play(&source, &[(2, vec![0, 1]), (6, vec![2, 3])]);
    (0..12)
        .map(|_| {
            let frame = brain.burst();
            (frame.fired(&source), frame.memory_fired(&memory), brain.listed(&memory))
        })
        .collect()
}

#[test]
fn refused_memory_input_steps_change_nothing() {
    assert_eq!(trace_with(true), trace_with(false));
}

//endregion

//region Dynamics of one memory neuron

type Properties = NMMemoryFireHashingDataCorticalProperties<MemoryModel>;

/// A neuron that holds a pattern, as a step of the lifecycle makes one
fn live_neuron() -> MemoryNeuron {
    let mut neurons = [MemoryNeuron::default()];
    let mut table = vec![PatternIndex::EMPTY; PatternIndex::table_length(1)];
    let mut short_term = [0u32];
    let mut counters = MemoryCounters::default();
    let mut ring = [0u64];
    let mut position = PatternWindowPosition::default();
    let mut fires = FiringFingerprint::default();
    fires.add(0);
    let mut burst = BurstFingerprint::default();
    burst.add_source(SourceKey::new(1), fires);
    let pattern = PatternWindow::new(&mut ring, &mut position).push(burst);
    let settings = MemorySettings {
        initial_lifespan: core::num::NonZeroU32::new(10).unwrap(),
        lifespan_growth: 1,
        longterm_threshold: core::num::NonZeroU32::new(100).unwrap(),
        most_neurons: None,
        makes_room: false,
    };
    let mut area = MemoryArea::new(&mut neurons[..], PatternIndex::new(&mut table).unwrap(), &mut short_term, &mut counters).unwrap();
    area.step(pattern, &settings, MemoryGate::default(), |_| {});
    assert!(neurons[0].is_in_use());
    neurons[0]
}

/// Recall at 2, pattern fire at 1.5, no limits, no rest
fn recall_properties() -> Properties {
    Properties::new(
        core::num::NonZeroU16::new(1).unwrap(),
        core::num::NonZeroU32::new(10).unwrap(),
        1,
        core::num::NonZeroU32::new(100).unwrap(),
        None,
        true,
        potential(1.5),
        potential(2.0),
        potential(0.0),
        0,
        0,
        0,
    )
}

/// One burst of the dynamics of a neuron. Gives if it fired
fn dynamics(
    properties: &Properties,
    internal: &mut NMMemoryFireHashingDataNeuronInternal<MemoryModel>,
    buffer: &mut CorticalAreaNeuronPotential<f32>,
) -> bool {
    let layout = NeuronLayoutLinear::<FIQ>::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(1));
    let index = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(0);
    <CPUParallelNeuronDynamics<FIQ, NMMemoryFireHashingQuantKind> as NeuronCPUParallelDynamics<FIQ, MemoryModel>>::process_model_neuron_dynamics(
        buffer,
        &BurstDelta::default(),
        &layout,
        &index,
        properties,
        &NMMemoryFireHashingDataCorticalInternal::default(),
        &NMMemoryFireHashingDataCorticalScratch::new(),
        internal,
        &mut NMMemoryFireHashingDataNeuronScratch::new(),
        &mut NMMemoryFireHashingDataNeuronVariance::new(),
        &AreaDraws::new(Draw::from_seed(0), 0),
    )
}

/// A burst per input for a neuron that holds a pattern. Gives if it fired ('1') or not ('_') in each, and the charge left
fn recall(properties: &Properties, inputs: &[f32]) -> (String, f32) {
    let mut internal = NMMemoryFireHashingDataNeuronInternal::new(live_neuron(), potential(0.0), 0, 0);
    let mut fires = String::new();
    for input in inputs {
        let mut buffer = potential(*input);
        fires.push(if dynamics(properties, &mut internal, &mut buffer) { '1' } else { '_' });
    }
    (fires, internal.charge.deref())
}

#[test]
fn a_slot_without_a_neuron_never_fires_and_loses_its_input() {
    let mut internal = NMMemoryFireHashingDataNeuronInternal::<MemoryModel>::default();
    let mut buffer = potential(5.0);
    assert!(!dynamics(&recall_properties(), &mut internal, &mut buffer));
    assert_eq!(buffer.deref(), 0.0);
}

#[test]
fn recall_fires_when_the_charge_reaches_the_threshold() {
    assert_eq!(recall(&recall_properties(), &[1.0, 0.5, 0.5]), ("__1".to_string(), 0.0));
    // 1.5 is below 2 and stays as charge
    assert_eq!(recall(&recall_properties(), &[1.5]), ("_".to_string(), 1.5));
}

#[test]
fn recall_does_not_leak_and_a_burst_without_input_changes_nothing() {
    assert_eq!(recall(&recall_properties(), &[1.0, 0.0, 0.0, 0.0, 1.0]), ("____1".to_string(), 0.0));
}

#[test]
fn recall_does_not_fire_above_its_upper_limit() {
    let limited = Properties { recall_threshold_limit: potential(3.0), ..recall_properties() };
    assert_eq!(recall(&limited, &[2.5]), ("1".to_string(), 0.0));
    // Over the limit it keeps collecting and never fires again
    assert_eq!(recall(&limited, &[3.5, 0.5, 1.0]), ("___".to_string(), 5.0));
}

#[test]
fn recall_rests_after_a_fire_and_loses_the_input_meanwhile() {
    let resting = Properties { refractory_period: 2, ..recall_properties() };
    assert_eq!(recall(&resting, &[2.0; 5]), ("1__1_".to_string(), 0.0));
}

#[test]
fn recall_snoozes_after_the_fire_limit() {
    let limited = Properties { refractory_period: 1, consecutive_fire_limit: 2, snooze_period: 3, ..recall_properties() };
    assert_eq!(recall(&limited, &[2.0; 10]).0, "1_1____1_1");
}

#[test]
fn a_pattern_fire_wins_over_recall_and_leaves_its_charge_alone() {
    let properties = recall_properties();
    let mut internal = NMMemoryFireHashingDataNeuronInternal::new(live_neuron(), potential(0.0), 0, 0);
    let mut buffer = potential(1.0);
    assert!(!dynamics(&properties, &mut internal, &mut buffer));
    assert_eq!(internal.charge.deref(), 1.0);

    // Due now: fires with the potential of a pattern plus this burst's input. The charge isn't touched
    internal.memory.schedule_fire(0);
    let mut buffer = potential(0.5);
    assert!(dynamics(&properties, &mut internal, &mut buffer));
    assert_eq!(buffer.deref(), 2.0);
    assert_eq!(internal.charge.deref(), 1.0);

    // Still there for the next recall
    let mut buffer = potential(1.0);
    assert!(dynamics(&properties, &mut internal, &mut buffer));
    assert_eq!(buffer.deref(), 2.0);
    assert_eq!(internal.charge.deref(), 0.0);
}

#[test]
fn a_pattern_fire_scheduled_one_burst_ahead_comes_one_burst_later() {
    let properties = recall_properties();
    let mut internal = NMMemoryFireHashingDataNeuronInternal::new(live_neuron(), potential(0.0), 0, 0);
    internal.memory.schedule_fire(1);
    let mut first = potential(0.0);
    let mut second = potential(0.0);
    assert!(!dynamics(&properties, &mut internal, &mut first));
    assert!(dynamics(&properties, &mut internal, &mut second));
    assert_eq!(second.deref(), 1.5);
}

//endregion
