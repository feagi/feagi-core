//! Memory areas in the CPU engine. A player neuron with countdown `c >= 1` fires in burst `c` (`c = 0` in burst 1), its source in `c + 1`,
//! the memory area sees it at the start of `c + 2`, and its neuron fires in `c + 3`.
#![cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]

use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
use crate::connectome_basis::modulation::{ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorSettings, ModulatorStrength, ModulatorTiming};
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisStartData;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelCorticalQuantIndex};
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::{MemoryCounters, MemoryNeuron, MemorySettings};
use crate::connectome_burst::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::lifecycle::{MemoryArea, MemoryGate, MemoryNeuronDynamics};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::SourceKey;
use crate::connectome_burst::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition};
use crate::connectome_burst::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern_index::PatternIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::{NMFeagiLegacyMemoryQuantEnum, NMFeagiLegacyMemoryQuantKind};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalScratch,
    NMFeagiLegacyMemoryDataCorticalVariance, NMFeagiLegacyMemoryDataNeuronInternal, NMFeagiLegacyMemoryDataNeuronScratch,
    NMFeagiLegacyMemoryDataNeuronVariance,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::connectome_basis::visualization::BurstVisualizationData;
use crate::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepMemoryReplayAdd,
    ConnectomeReshapeStepModulationReplace, ModulatorPlacement,
    ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::connectome_burst::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::connectome_burst::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::connectome_burst::burst_cpu::shared_structs::{NeuronRandom, SeededRandom};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::BurstDelta;

type FIQ = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<FIQ, AllocVisualizationTransmitter<FIQ>>;
type Engine = CPURayonBurstEngine<FIQ, Visualization>;
type MemoryModel = NMFeagiLegacyMemoryQuantStandard32Bit;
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
    fn properties(&self) -> NMFeagiLegacyMemoryDataCorticalProperties<MemoryModel> {
        NMFeagiLegacyMemoryDataCorticalProperties::new(
            core::num::NonZeroU16::new(self.depth).unwrap(),
            memory_wrapped::Period::new(self.initial_lifespan as f32),
            memory_wrapped::Period::new(self.growth as f32),
            memory_wrapped::Period::new(self.threshold as f32),
            self.most_neurons,
            true,
            potential(1.0),
            potential(1.0),
            potential(0.0),
            memory_wrapped::Period::new(0.0),
            0,
            memory_wrapped::Period::new(0.0),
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
        let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis }; // Nothing here is left to chance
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
            constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
            homeostat: None,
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
            neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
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
                .map(|countdown| NMFeagiLegacyDataNeuronInternal::new(Period::new(*countdown)))
                .collect(),
            NeurogenesisStartData {
                cortical_internal: Default::default(),
                neuron_internal: NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ONE },
            },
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
            cortical_internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
            cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
            neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
        };
        let area = self.add_area(
            NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))),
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

    fn map(&mut self, source: &Area, destination: &Area, mapper: crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum<FIQ>) {
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: source.index,
            destination_index: destination.index,
            synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
            delay: SynapticDelay::SHORTEST,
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
            .feagi_legacy_memory_32_bit
            .iter()
            .skip(memory.model_start)
            .take(memory.slots)
            .filter(|neuron| neuron.internal.memory.is_in_use())
            .map(|neuron| {
                let m = &neuron.internal.memory;
                (m.birth_number, m.is_long_term(), m.lifespan.deref() as u32, m.matches)
            })
            .collect();
        list.sort();
        list
    }

    /// The counters of a memory area, as they are saved with the brain
    fn counters(&mut self, memory: &Memory) -> MemoryCounters<u32> {
        let (_, data) = self.engine.get_connectome_allocator_and_connectome_data();
        let index = NeuronModelCorticalQuantIndex::<u16>::quant_from_usize_unchecked(memory.ordinal);
        data.cortical_model_data.feagi_legacy_memory_32_bit.get(index).unwrap().internal.counters
    }

    fn set_learning_frozen(&mut self, memory: &Memory, is_frozen: bool) {
        let (_, data) = self.engine.get_connectome_allocator_and_connectome_data();
        let index = NeuronModelCorticalQuantIndex::<u16>::quant_from_usize_unchecked(memory.ordinal);
        data.cortical_model_data.feagi_legacy_memory_32_bit.get_mut(index).unwrap().internal.is_learning_frozen = is_frozen;
    }

    /// Subscribes the area to a `memory.formation` modulator of -100%, which follows the fires of `driver`
    fn close_formation(&mut self, memory: &Memory, driver: &Area) {
        let settings = ModulatorSettings::new(ModulatorKind::MemoryFormation, -100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE).unwrap();
        let replace = ConnectomeReshapeStepModulationReplace {
            modulators: vec![ModulatorPlacement { settings, driver: Some(driver.index), previous: None }],
            lists: vec![vec![ModulatorIndex::new(0)]],
            areas: vec![(memory.area.index, ModulatorListIndex::new(1))],
            mappings: vec![],
            learned_mappings: vec![],
        };
        block_on_thread(self.engine.run_connectome_edit(replace.into())).expect("the engine refused the modulator");
    }
}

//endregion

//region Regression traces of the previous engine

/// A previous engine golden trace (`golden-traces.json`), memory parts only. Here sources fire 2 bursts later and lists and memory
/// neurons 3 bursts later than in the file.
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

/// Without modulators, who fired is only counted in a burst with a visualization due. What a memory area shows is counted
/// then, whatever the bursts before it did
#[test]
fn a_memory_area_shows_its_own_burst_after_bursts_without_a_visualization() {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let memory = brain.memory(&ONE_MEMORY);
    brain.input(&source, &memory, 1);
    // The memory neuron fires in bursts 4 and 8
    brain.play(&source, &[(2, vec![0, 1]), (6, vec![0, 1])]);
    let mut shown = Vec::new();
    for burst in 0..10 {
        if [4, 6, 8, 9].contains(&burst) {
            shown.push((burst, brain.burst().memory_fired(&memory)));
        } else {
            block_on_thread(brain.engine.run_burst(false));
        }
    }
    assert_eq!(shown, [(4, true), (6, false), (8, true), (9, false)]);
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
    assert_eq!(brain.counters(&all).in_use, 2);
    assert_eq!(brain.counters(&one).in_use, 1);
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
    assert_eq!((counters.blocked, counters.matched), (1, 1));
}

/// `memory.formation` at -100% closes only the creation of neurons, as long as its driver fires
#[test]
fn a_closed_formation_creates_nothing_but_known_patterns_still_fire_and_everything_ages() {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let memory = brain.memory(&ONE_MEMORY);
    brain.input(&source, &memory, 1);
    brain.play(&source, &[(2, vec![0, 1]), (8, vec![0, 1]), (12, vec![2, 3])]);
    let driver = brain.power();
    let mut fires: Vec<usize> = (0..=7).filter(|_| brain.burst().memory_fired(&memory)).collect();
    let before = brain.listed(&memory);
    assert_eq!(before.len(), 1);

    // The driver fires in every burst, so formation is closed for everything seen from burst 8 on
    brain.close_formation(&memory, &driver);
    fires.extend((8..=17).filter(|_| brain.burst().memory_fired(&memory)));
    // The known pattern in burst 8 fired its neuron in burst 10. The new one in burst 12 made none, so nothing fired in burst 14
    assert_eq!(fires, [4, 10]);
    let counters = brain.counters(&memory);
    assert_eq!((counters.blocked, counters.matched), (1, 1));
    // The match made it grow, and the 9 other bursts took 1 each. Frozen, neither would have happened
    let (birth_number, is_long_term, lifespan, seen) = before[0];
    assert_eq!(brain.listed(&memory), [(birth_number, is_long_term, lifespan + ONE_MEMORY.growth - 9, seen + 1)]);
}

//endregion

//region The same result on any number of threads

type Trace = Vec<(Vec<usize>, Vec<bool>, Vec<Vec<Listed>>, Vec<MemoryCounters<u32>>)>;

/// A source of 10,000 neurons, and two memory areas, one of which watches the other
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

/// Every burst: what the first twin fired, how many twins fired the same, and the counters and replay blocks of the memory area
type ManyTwinsTrace = Vec<(Vec<usize>, usize, MemoryCounters<u32>, Option<(usize, usize)>)>;

/// A memory area of 3 bursts with four twins of a source of 5,000 neurons. It makes a neuron in every burst, so that in the end it
/// has enough slots for each twin to be replayed by a task of its own, and each window is packed in several parts
fn many_twins_trace() -> ManyTwinsTrace {
    const NEURONS: usize = 5_000;
    const BURSTS: usize = 2_200;
    let mut brain = Brain::new();
    let source = brain.source(NEURONS);
    let memory = brain.memory(&MemorySpec { depth: 3, initial_lifespan: 3_000, growth: 3, threshold: 100_000, most_neurons: None, slots: 4_096 });
    brain.input(&source, &memory, 1);
    let twins: Vec<Area> = (0..4)
        .map(|_| {
            let twin = brain.legacy_area(NEURONS, 1.0, false);
            brain.twin(&source, &memory, &twin);
            twin
        })
        .collect();
    // A few neurons spread over the source, and now and then half of it
    let pattern = |step: usize| -> Vec<usize> {
        if step % 500 == 499 {
            return (0..NEURONS).filter(|neuron| neuron % 2 == step % 2).collect();
        }
        let mut neurons = vec![step, (step * 7 + 100) % NEURONS, NEURONS - 1 - step];
        neurons.sort_unstable();
        neurons.dedup();
        neurons
    };
    let firings: Vec<(usize, Vec<usize>)> = (0..BURSTS).map(|step| (step + 2, pattern(step))).collect();
    brain.play(&source, &firings);
    (0..BURSTS + 8)
        .map(|_| {
            let frame = brain.burst();
            let first = frame.fired(&twins[0]);
            let same = twins.iter().filter(|twin| frame.fired(twin) == first).count();
            (first, same, brain.counters(&memory), brain.pool(&memory))
        })
        .collect()
}

#[test]
fn many_twins_of_a_large_source_play_the_same_on_1_2_and_8_threads() {
    let traces: Vec<ManyTwinsTrace> = [1, 2, 8]
        .into_iter()
        .map(|threads| rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(many_twins_trace))
        .collect();
    assert!(traces[0].iter().any(|row| row.0.len() > 2_000), "a large window is played");
    assert!(traces[0].iter().any(|row| row.2.in_use > 2_048), "enough memories for every twin to be a task");
    assert!(traces[0].iter().all(|row| row.1 == 4), "the four twins fire the same");
    assert!(traces[0] == traces[1], "1 thread against 2");
    assert!(traces[0] == traces[2], "1 thread against 8");
}

/// Every burst: whether the area fired, and its counters. Then the neurons it holds at the end
type ManyMemoriesTrace = (Vec<(bool, MemoryCounters<u32>)>, Vec<Listed>);

/// A memory area that holds so many short-term neurons that they are aged in several parts. Some are seen again and become
/// long-term, and in the last bursts the others expire
fn many_memories_trace() -> ManyMemoriesTrace {
    trace_of_many_memories(&MemorySpec { depth: 1, initial_lifespan: 4_300, growth: 1_000, threshold: 4_800, most_neurons: None, slots: 8_192 })
}

fn trace_of_many_memories(spec: &MemorySpec) -> ManyMemoriesTrace {
    const BURSTS: usize = 5_000;
    let mut brain = Brain::new();
    let source = brain.source(BURSTS);
    let memory = brain.memory(spec);
    brain.input(&source, &memory, 1);
    // One burst in a hundred shows the pattern of five bursts before
    let firings: Vec<(usize, Vec<usize>)> = (0..BURSTS).map(|step| (step + 2, vec![if step % 100 == 9 { step - 5 } else { step }])).collect();
    brain.play(&source, &firings);
    let bursts = (0..BURSTS + 8)
        .map(|_| {
            let frame = brain.burst();
            (frame.memory_fired(&memory), brain.counters(&memory))
        })
        .collect();
    (bursts, brain.listed(&memory))
}

#[test]
fn many_memories_of_an_area_age_the_same_on_1_2_and_8_threads() {
    let traces: Vec<ManyMemoriesTrace> = [1, 2, 8]
        .into_iter()
        .map(|threads| rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(many_memories_trace))
        .collect();
    let (bursts, listed) = &traces[0];
    assert!(bursts.iter().any(|(_, counters)| counters.short_term_listed > 4_096), "enough short-term neurons for two parts");
    assert_eq!(listed.iter().filter(|neuron| neuron.1).count(), 50, "every pattern that came back is long-term");
    assert!(bursts.windows(2).any(|pair| pair[1].1.in_use < pair[0].1.in_use), "some expired");
    assert!(traces[0] == traces[1], "1 thread against 2");
    assert!(traces[0] == traces[2], "1 thread against 8");
}

/// The neuron that goes is looked for in several parts, among short-term neurons and then among long-term ones
#[test]
fn many_memories_of_a_full_area_make_room_the_same_on_1_and_8_threads() {
    for (initial_lifespan, threshold) in [(20_000, 100_000), (50, 40)] {
        let spec = MemorySpec { depth: 1, initial_lifespan, growth: 1_000, threshold, most_neurons: Some(4_500), slots: 8_192 };
        let trace = |threads| rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| trace_of_many_memories(&spec));
        let one_thread = trace(1);
        let (bursts, listed) = &one_thread;
        assert_eq!((listed.len(), bursts.last().unwrap().1.evicted), (4_500, 450), "of 4,950 patterns");
        assert_eq!(listed.iter().any(|neuron| neuron.1), initial_lifespan == 50, "long-term neurons");
        assert!(one_thread == trace(8), "1 thread against 8");
    }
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

type Properties = NMFeagiLegacyMemoryDataCorticalProperties<MemoryModel>;

/// A neuron that holds a pattern, as a step of the lifecycle makes one
fn live_neuron() -> MemoryNeuron<MemoryModel> {
    let mut neurons = [MemoryNeuron::default()];
    let mut table = vec![PatternIndex::<FeagiIndexQuantizationStandard>::EMPTY; PatternIndex::<FeagiIndexQuantizationStandard>::table_length(1)];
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
        initial_lifespan: memory_wrapped::Period::new(10.0),
        lifespan_growth: memory_wrapped::Period::new(1.0),
        longterm_threshold: memory_wrapped::Period::new(100.0),
        most_neurons: None,
        makes_room: false,
    };
    let mut area = MemoryArea::new(
        &mut neurons[..],
        PatternIndex::<FeagiIndexQuantizationStandard>::new(&mut table).unwrap(),
        &mut short_term,
        &mut counters,
    )
    .unwrap();
    area.step(pattern, &settings, MemoryGate::default(), |_| {});
    assert!(neurons[0].is_in_use());
    neurons[0]
}

/// Recall at 2, pattern fire at 1.5, no limits, no rest
fn recall_properties() -> Properties {
    Properties::new(
        core::num::NonZeroU16::new(1).unwrap(),
        memory_wrapped::Period::new(10.0),
        memory_wrapped::Period::new(1.0),
        memory_wrapped::Period::new(100.0),
        None,
        true,
        potential(1.5),
        potential(2.0),
        potential(0.0),
        memory_wrapped::Period::new(0.0),
        0,
        memory_wrapped::Period::new(0.0),
    )
}

/// One burst of the dynamics of a neuron. Gives if it fired
fn dynamics(
    properties: &Properties,
    internal: &mut NMFeagiLegacyMemoryDataNeuronInternal<MemoryModel>,
    buffer: &mut CorticalAreaNeuronPotential<f32>,
) -> bool {
    let layout = NeuronLayoutLinear::<FIQ>::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(1));
    let index = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(0);
    <CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyMemoryQuantKind> as NeuronCPUParallelDynamics<FIQ, MemoryModel>>::process_model_neuron_dynamics(
        buffer,
        &BurstDelta::default(),
        &layout,
        &index,
        properties,
        &NMFeagiLegacyMemoryDataCorticalInternal::default(),
        &NMFeagiLegacyMemoryDataCorticalScratch::new(),
        &(),
        internal,
        &mut NMFeagiLegacyMemoryDataNeuronScratch::new(),
        &mut NMFeagiLegacyMemoryDataNeuronVariance::new(),
        || SpikeTrain::new(&[]),
        NeuronRandom::new(SeededRandom::from_seed(0), 0),
    )
}

/// A burst per input for a neuron that holds a pattern. Gives if it fired ('1') or not ('_') in each, and the charge left
fn recall(properties: &Properties, inputs: &[f32]) -> (String, f32) {
    let mut internal = NMFeagiLegacyMemoryDataNeuronInternal::new(live_neuron(), potential(0.0), memory_wrapped::Period::new(0.0), 0);
    let mut fires = String::new();
    for input in inputs {
        let mut buffer = potential(*input);
        fires.push(if dynamics(properties, &mut internal, &mut buffer) { '1' } else { '_' });
    }
    (fires, internal.charge.deref())
}

#[test]
fn a_slot_without_a_neuron_never_fires_and_loses_its_input() {
    let mut internal = NMFeagiLegacyMemoryDataNeuronInternal::<MemoryModel>::default();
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
    let resting = Properties {
        refractory_period: memory_wrapped::Period::new(2.0),
        ..recall_properties()
    };
    assert_eq!(recall(&resting, &[2.0; 5]), ("1__1_".to_string(), 0.0));
}

#[test]
fn recall_snoozes_after_the_fire_limit() {
    let limited = Properties {
        refractory_period: memory_wrapped::Period::new(1.0),
        consecutive_fire_limit: 2,
        snooze_period: memory_wrapped::Period::new(3.0),
        ..recall_properties()
    };
    assert_eq!(recall(&limited, &[2.0; 10]).0, "1_1____1_1");
}

#[test]
fn a_pattern_fire_wins_over_recall_and_leaves_its_charge_alone() {
    let properties = recall_properties();
    let mut internal = NMFeagiLegacyMemoryDataNeuronInternal::new(live_neuron(), potential(0.0), memory_wrapped::Period::new(0.0), 0);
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
    let mut internal = NMFeagiLegacyMemoryDataNeuronInternal::new(live_neuron(), potential(0.0), memory_wrapped::Period::new(0.0), 0);
    internal.memory.schedule_fire(1);
    let mut first = potential(0.0);
    let mut second = potential(0.0);
    assert!(!dynamics(&properties, &mut internal, &mut first));
    assert!(dynamics(&properties, &mut internal, &mut second));
    assert_eq!(second.deref(), 1.5);
}

//endregion

//region Replay twins

type ReshapeError = ConnectomeReshapeError<FIQ>;

impl Brain {
    /// A line of neurons that fire on any input of at least `threshold` and can fire again at once. `uses_potential`: what they send is
    /// the potential they fire with, not the strength of the area
    fn legacy_area(&mut self, neurons: usize, threshold: f32, uses_potential: bool) -> Area {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let properties = NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::QUANT_ZERO,
            firing_threshold: potential(threshold),
            ..Self::legacy_properties()
        };
        let generator = NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: uses_potential,
            },
            neuron_layout: voxel_layout(neurons),
            cortical_properties: properties,
            cortical_internal: Default::default(),
            cortical_variance: NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
        };
        self.add_area(NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))), neurons)
    }

    fn replay_step(&mut self, source: &Area, memory: &Memory, twin: &Area) -> Result<(), ReshapeError> {
        let add = ConnectomeReshapeStepMemoryReplayAdd { source_index: source.index, memory_index: memory.area.index, twin_index: twin.index };
        match block_on_thread(self.engine.run_connectome_edit(add.into())) {
            Ok(_) => Ok(()),
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            Err(other) => panic!("not a reshape error: {other:?}"),
        }
    }

    /// `twin` plays back what `memory` saw in `source`, which must be its input already
    fn twin(&mut self, source: &Area, memory: &Memory, twin: &Area) {
        self.replay_step(source, memory, twin).expect("the engine refused a replay twin");
    }

    /// How many replay blocks a memory area has, and how many are free. None without a replay
    fn pool(&mut self, memory: &Memory) -> Option<(usize, usize)> {
        let (_, data) = self.engine.get_connectome_allocator_and_connectome_data();
        data.memory_areas.replay_blocks(memory.area.index)
    }

    fn spike_train_bursts(&mut self, area: &Area) -> usize {
        let (_, data) = self.engine.get_connectome_allocator_and_connectome_data();
        data.spike_train_bursts(&area.index)
    }

    /// The neurons of `area` that fired in each of `bursts` bursts
    fn fires_of(&mut self, area: &Area, bursts: usize) -> Vec<Vec<usize>> {
        (0..bursts).map(|_| self.burst().fired(area)).collect()
    }
}

/// What the twin fired as `(burst, neurons)`, from a list per burst
fn fires_in(list: &[Vec<usize>]) -> Vec<(usize, Vec<usize>)> {
    list.iter().enumerate().filter(|(_, fired)| !fired.is_empty()).map(|(burst, fired)| (burst, fired.clone())).collect()
}

/// A memory area of `depth` bursts with a source and a twin of 4 neurons that plays `firings`
fn twin_brain(spec: &MemorySpec, firings: &[(usize, Vec<usize>)]) -> (Brain, Area, Memory, Area) {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let memory = brain.memory(spec);
    let twin = brain.legacy_area(4, 1.0, false);
    brain.input(&source, &memory, 1);
    brain.twin(&source, &memory, &twin);
    brain.play(&source, firings);
    (brain, source, memory, twin)
}

#[test]
fn a_twin_plays_a_window_of_one_burst_three_bursts_after_the_source_once() {
    let (mut brain, _, _, twin) = twin_brain(&ONE_MEMORY, &[(2, vec![0, 1])]);
    // Source at 2, memory neuron at 4, twin at 5
    assert_eq!(fires_in(&brain.fires_of(&twin, 12)), [(5, vec![0, 1])]);
}

#[test]
fn a_window_of_three_bursts_plays_its_sets_one_burst_apart_oldest_first() {
    let spec = MemorySpec { depth: 3, ..ONE_MEMORY };
    let (mut brain, source, memory, twin) = twin_brain(&MemorySpec { slots: 8, ..spec }, &[(2, vec![0, 1]), (3, vec![2]), (4, vec![3])]);
    // The neighbours below would hide a neuron that plays only its newest burst, so it is checked that both trains reach back far enough
    for area in [&source, &memory.area] {
        assert_eq!(brain.spike_train_bursts(area), 32, "trains of a whole word, for a window of 3");
    }
    assert_eq!(brain.spike_train_bursts(&twin), 0, "the twin is read by nobody");
    // The neuron of the window [A, B, C] fires in 6 and plays A in 7, B in 8, C in 9. The neurons of the windows around it play the
    // same sets in the same bursts, as every one of them replays a delayed copy of what the source did
    assert_eq!(fires_in(&brain.fires_of(&twin, 16)), [(7, vec![0, 1]), (8, vec![2]), (9, vec![3])]);
}

#[test]
fn a_pattern_seen_again_replays_again_with_no_second_neuron_and_no_more_blocks() {
    let (mut brain, _, memory, twin) = twin_brain(&ONE_MEMORY, &[(2, vec![0, 1]), (12, vec![0, 1])]);
    let mut pools = Vec::new();
    let mut fires = Vec::new();
    for burst in 0..20 {
        let fired = brain.burst().fired(&twin);
        if !fired.is_empty() {
            fires.push((burst, fired));
        }
        if burst == 9 || burst == 19 {
            pools.push(brain.pool(&memory).unwrap());
        }
    }
    assert_eq!(fires, [(5, vec![0, 1]), (15, vec![0, 1])]);
    assert_eq!(pools[0], pools[1], "the pool after the first and after the second time");
    assert_eq!(pools[0].0 - pools[0].1, 1, "one block holds the window");
    let counters = brain.counters(&memory);
    assert_eq!((counters.in_use, counters.matched), (1, 1));
}

#[test]
fn a_twin_with_a_threshold_nothing_reaches_still_fires() {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let memory = brain.memory(&ONE_MEMORY);
    let twin = brain.legacy_area(4, 1_000_000.0, false);
    brain.input(&source, &memory, 1);
    brain.twin(&source, &memory, &twin);
    brain.play(&source, &[(2, vec![1, 3])]);
    assert_eq!(fires_in(&brain.fires_of(&twin, 10)), [(5, vec![1, 3])]);
}

#[test]
fn two_memory_neurons_playing_the_same_twin_neuron_in_one_burst_send_its_potential_once() {
    // With a window of 3 bursts, three neurons play neuron 0 in burst 7: position 0 of the window [A, -, -], position 1 of [-, A, -] and
    // position 2 of [-, -, A]. The twin sends its potential. One low and one high threshold tell 1 from 3 (and from 2)
    let mut brain = Brain::new();
    let source = brain.source(4);
    let memory = brain.memory(&MemorySpec { depth: 3, slots: 8, ..ONE_MEMORY });
    let twin = brain.legacy_area(4, 1.0, true);
    let low = brain.legacy_area(1, 0.9, false);
    let high = brain.legacy_area(1, 1.5, false);
    brain.input(&source, &memory, 1);
    brain.twin(&source, &memory, &twin);
    for destination in [&low, &high] {
        let all = ConnectivityRuleMapperAllToAll::init_generator(voxel_layout(4), voxel_layout(1), ()).unwrap().into_enum();
        brain.map(&twin, destination, all);
    }
    brain.play(&source, &[(2, vec![0])]);
    let mut seen = (Vec::new(), Vec::new(), Vec::new());
    for burst in 0..14 {
        let frame = brain.burst();
        for (list, area) in [(&mut seen.0, &twin), (&mut seen.1, &low), (&mut seen.2, &high)] {
            if !frame.fired(area).is_empty() {
                list.push(burst);
            }
        }
    }
    assert_eq!(seen, (vec![7], vec![8], vec![]));
}

/// Depth 2, a memory area that holds one neuron. A fires in burst 2 and B in burst 5. The neuron of the window [A, -] fires in 5 and is
/// removed at the start of burst 6, by the neuron of [-, B] that takes its slot
fn removed_and_replaced() -> (Vec<Vec<usize>>, Option<(usize, usize)>) {
    let spec = MemorySpec { depth: 2, initial_lifespan: 50, growth: 3, threshold: 1000, most_neurons: Some(1), slots: 4 };
    let (mut brain, _, memory, twin) = twin_brain(&spec, &[(2, vec![0]), (5, vec![1])]);
    let fires = brain.fires_of(&twin, 14);
    let pool = brain.pool(&memory);
    (fires, pool)
}

#[test]
fn a_neuron_removed_in_the_burst_after_it_fired_still_plays_position_0_and_nothing_after() {
    let (fires, pool) = removed_and_replaced();
    // A comes back in 6 from position 0 of the removed neuron, which is played before the step that removes it
    assert_eq!(fires[6], [0]);
    // Its blocks are free again: only the block of the neuron that replaced it is in use
    let (total, free) = pool.unwrap();
    assert_eq!(total - free, 1);
}

#[test]
fn a_slot_used_again_at_once_does_not_replay_the_fire_before_and_replays_its_own_window_later() {
    let (fires, _) = removed_and_replaced();
    // The new neuron has [-, B]. B is played at 9. In 7 the slot shows a fire of the neuron before, which must not play position 1
    assert_eq!(fires_in(&fires), [(6, vec![0]), (9, vec![1])]);
}

#[test]
fn known_patterns_still_replay_when_learning_is_frozen_and_new_ones_do_not() {
    let (mut brain, _, memory, twin) = twin_brain(&ONE_MEMORY, &[(2, vec![0, 1]), (12, vec![0, 1]), (20, vec![2, 3])]);
    let mut fires = Vec::new();
    for burst in 0..10 {
        let fired = brain.burst().fired(&twin);
        if !fired.is_empty() {
            fires.push((burst, fired));
        }
    }
    brain.set_learning_frozen(&memory, true);
    for burst in 10..30 {
        let fired = brain.burst().fired(&twin);
        if !fired.is_empty() {
            fires.push((burst, fired));
        }
    }
    assert_eq!(fires, [(5, vec![0, 1]), (15, vec![0, 1])]);
    assert_eq!(brain.counters(&memory).blocked, 1);
}

#[test]
fn a_second_memory_area_that_watches_the_twin_makes_its_own_neuron_from_the_twin_fires() {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let first = brain.memory(&ONE_MEMORY);
    let twin = brain.legacy_area(4, 1.0, false);
    let second = brain.memory(&ONE_MEMORY);
    brain.input(&source, &first, 1);
    brain.twin(&source, &first, &twin);
    brain.input(&twin, &second, 2);
    brain.play(&source, &[(2, vec![0, 1])]);
    let mut second_fires = Vec::new();
    for burst in 0..12 {
        if brain.burst().memory_fired(&second) {
            second_fires.push(burst);
        }
    }
    // The twin fires in 5, the second area sees it at the start of 6 and its neuron fires in 7
    assert_eq!(second_fires, [7]);
    assert_eq!(brain.listed(&second).iter().map(|neuron| neuron.0).collect::<Vec<_>>(), [0]);
}

#[test]
fn a_window_larger_than_the_pool_makes_it_grow_and_plays_all_of_it() {
    const NEURONS: usize = 1000;
    let mut brain = Brain::new();
    let source = brain.source(NEURONS);
    let memory = brain.memory(&MemorySpec { slots: 8, ..ONE_MEMORY });
    let twin = brain.legacy_area(NEURONS, 1.0, false);
    brain.input(&source, &memory, 1);
    brain.twin(&source, &memory, &twin);
    // One small window first: the first pool holds the least it may. Then a window of 167 blocks, more than doubling it twice over
    let big: Vec<usize> = (0..NEURONS).collect();
    let other: Vec<usize> = (0..NEURONS).filter(|neuron| neuron % 3 != 0).collect();
    brain.play(&source, &[(2, vec![0, 1]), (8, big.clone()), (14, other.clone())]);
    let mut fires = Vec::new();
    let mut pools = Vec::new();
    for burst in 0..24 {
        let fired = brain.burst().fired(&twin);
        if !fired.is_empty() {
            fires.push((burst, fired));
        }
        if burst == 6 || burst == 12 || burst == 18 {
            pools.push(brain.pool(&memory).unwrap());
        }
    }
    assert_eq!(fires, [(5, vec![0, 1]), (11, big), (17, other)]);
    // 64 blocks for the first window, 256 after two doublings for 167 blocks more, 512 for the 111 of the third
    assert_eq!(pools.iter().map(|pool| pool.0).collect::<Vec<_>>(), [64, 256, 512]);
    assert_eq!(pools[2].0 - pools[2].1, 1 + 167 + 111);
}

#[test]
fn memory_areas_without_a_twin_have_no_replay_and_keep_no_spike_trains() {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let memory = brain.memory(&MemorySpec { depth: 3, ..ONE_MEMORY });
    brain.input(&source, &memory, 1);
    brain.play(&source, &[(2, vec![0, 1]), (3, vec![2])]);
    for _ in 0..12 {
        brain.burst();
    }
    assert_eq!(brain.pool(&memory), None);
    assert_eq!([&source, &memory.area].map(|area| brain.spike_train_bursts(area)), [0, 0]);
}

//endregion

//region Replay: refusals, threads and the old recordings

/// The areas of the refusal test, and the trace of the circuit that must not change
struct Refusals {
    brain: Brain,
    source: Area,
    other: Area,
    first: Memory,
    twin: Area,
}

fn refusal_circuit() -> Refusals {
    let mut brain = Brain::new();
    let source = brain.source(4);
    let other = brain.source(4);
    let first = brain.memory(&MemorySpec { slots: 8, ..ONE_MEMORY });
    let twin = brain.legacy_area(4, 1.0, false);
    brain.input(&source, &first, 1);
    Refusals { brain, source, other, first, twin }
}

fn refusal_trace(mut circuit: Refusals, bursts: usize) -> Vec<(Vec<usize>, Vec<usize>, bool, Vec<Listed>)> {
    circuit.brain.play(&circuit.source, &[(2, vec![0, 1]), (6, vec![2, 3])]);
    (0..bursts)
        .map(|_| {
            let frame = circuit.brain.burst();
            (frame.fired(&circuit.source), frame.fired(&circuit.twin), frame.memory_fired(&circuit.first), circuit.brain.listed(&circuit.first))
        })
        .collect()
}

#[test]
fn every_refused_replay_step_gives_its_error_and_changes_nothing() {
    let mut c = refusal_circuit();
    let fake_memory = Memory { area: c.other, ordinal: 0, model_start: 0, slots: 0 };
    let no_such_area = Area { index: EngineCorticalIndex::new(60_000), byte: 0, neurons: 4 };
    // A second memory area, which watches the first one, and one that watches the same source
    let second = c.brain.memory(&MemorySpec { slots: 8, ..ONE_MEMORY });
    c.brain.input(&c.first.area, &second, 2);
    let third = c.brain.memory(&MemorySpec { slots: 8, ..ONE_MEMORY });
    c.brain.input(&c.source, &third, 3);
    let longer = c.brain.legacy_area(5, 1.0, false);
    let first = c.first;
    let (source, other, twin) = (c.source, c.other, c.twin);

    assert!(matches!(c.brain.replay_step(&source, &fake_memory, &twin), Err(ReshapeError::MemoryReplayAreaNotMemory(_))), "not a memory area");
    assert!(matches!(c.brain.replay_step(&other, &first, &twin), Err(ReshapeError::MemoryReplaySourceNotInput(_))), "not an input");
    assert!(matches!(c.brain.replay_step(&first.area, &second, &twin), Err(ReshapeError::MemoryReplaySourceIsMemory(_))), "a memory area as source");
    assert!(matches!(c.brain.replay_step(&source, &first, &second.area), Err(ReshapeError::MemoryReplayTwinIsMemory(_))), "a memory area as twin");
    assert!(matches!(c.brain.replay_step(&source, &first, &source), Err(ReshapeError::MemoryReplayTwinIsSource(_))), "the source as twin");
    assert!(matches!(c.brain.replay_step(&source, &first, &no_such_area), Err(ReshapeError::InvalidCorticalAreaIndex(_))), "no such area");
    assert!(matches!(c.brain.replay_step(&source, &first, &longer), Err(ReshapeError::MemoryReplayTwinLayoutDiffers)), "another layout");
    // Taken by another memory area, and by the same one again
    c.brain.twin(&source, &third, &twin);
    assert!(matches!(c.brain.replay_step(&source, &first, &twin), Err(ReshapeError::MemoryReplayTwinTaken(_))), "taken by another area");
    assert!(matches!(c.brain.replay_step(&source, &third, &twin), Err(ReshapeError::MemoryReplayTwinTaken(_))), "taken by the same area");
    c.brain.replay_step(&source, &third, &twin).unwrap_err();
    // The refused ones left no replay behind
    assert_eq!(c.brain.pool(&first), None);
    assert_eq!(c.brain.pool(&second), None);
}

#[test]
fn a_memory_area_takes_256_twins_and_refuses_the_257th() {
    let mut brain = Brain::new();
    let memory = brain.memory(&MemorySpec { slots: 8, ..ONE_MEMORY });
    let mut pairs = Vec::new();
    for key in 0..257 {
        let source = brain.legacy_area(1, 1.0, false);
        let twin = brain.legacy_area(1, 1.0, false);
        brain.input(&source, &memory, key);
        pairs.push((source, twin));
    }
    for (source, twin) in &pairs[..256] {
        brain.twin(source, &memory, twin);
    }
    let (source, twin) = &pairs[256];
    assert!(matches!(brain.replay_step(source, &memory, twin), Err(ReshapeError::MemoryReplayTooManyTwins)));
}

#[test]
fn a_refused_step_leaves_the_circuit_as_it_was_and_the_twin_works_on() {
    let plain = {
        let mut c = refusal_circuit();
        let (source, first, twin) = (c.source, c.first, c.twin);
        c.brain.twin(&source, &first, &twin);
        refusal_trace(c, 14)
    };
    let refused = {
        let mut c = refusal_circuit();
        let fake = Memory { area: c.other, ordinal: 0, model_start: 0, slots: 0 };
        let (source, other, first, twin) = (c.source, c.other, c.first, c.twin);
        assert!(c.brain.replay_step(&source, &fake, &twin).is_err());
        assert!(c.brain.replay_step(&other, &first, &twin).is_err());
        assert!(c.brain.replay_step(&source, &first, &source).is_err());
        c.brain.twin(&source, &first, &twin);
        assert!(c.brain.replay_step(&source, &first, &twin).is_err());
        refusal_trace(c, 14)
    };
    assert!(plain.iter().any(|(_, twin, _, _)| !twin.is_empty()), "the twin fired in the circuit");
    assert!(plain == refused);
}

type TwinTrace = Vec<(Vec<usize>, Vec<usize>, Vec<bool>, Vec<Vec<Listed>>, Vec<MemoryCounters<u32>>)>;

/// A source and a twin of 10,000 neurons, so that the frames are made in several parts. A memory area of 3 bursts has the
/// twin, and a second one watches it
fn twin_trace() -> TwinTrace {
    let mut brain = Brain::new();
    let source = brain.source(10_000);
    let first = brain.memory(&MemorySpec { depth: 3, initial_lifespan: 6, growth: 3, threshold: 100, most_neurons: Some(5), slots: 16 });
    let twin = brain.legacy_area(10_000, 1.0, false);
    let second = brain.memory(&ONE_MEMORY);
    brain.input(&source, &first, 1);
    brain.twin(&source, &first, &twin);
    brain.input(&twin, &second, 2);
    let pattern = |step: usize| -> Vec<usize> { (0..10_000).filter(|neuron| neuron % (step + 2) == 0).collect() };
    let order = [0, 1, 2, 0, 1, 2, 3, 0, 1, 3, 3, 2];
    let firings: Vec<(usize, Vec<usize>)> = order.iter().enumerate().map(|(at, step)| (at * 2 + 2, pattern(*step))).collect();
    brain.play(&source, &firings);
    let memories = [first, second];
    (0..60)
        .map(|_| {
            let frame = brain.burst();
            (
                frame.fired(&source),
                frame.fired(&twin),
                memories.iter().map(|memory| frame.memory_fired(memory)).collect(),
                memories.iter().map(|memory| brain.listed(memory)).collect(),
                memories.iter().map(|memory| brain.counters(memory)).collect(),
            )
        })
        .collect()
}

#[test]
fn twins_and_the_areas_that_watch_them_are_the_same_on_1_2_and_8_threads() {
    let traces: Vec<TwinTrace> = [1, 2, 8]
        .into_iter()
        .map(|threads| rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(twin_trace))
        .collect();
    assert!(traces[0].iter().any(|row| !row.1.is_empty()), "the twin fires");
    assert!(traces[0].iter().any(|row| row.2[1]), "the second area fires from the twin");
    assert!(traces[0] == traces[1], "1 thread against 2");
    assert!(traces[0] == traces[2], "1 thread against 8");
}

#[derive(serde::Deserialize)]
struct OldSettings {
    initial_lifespan: u32,
    lifespan_growth_rate: f32,
    longterm_threshold: u32,
    memory_neuron_cap: u32,
    temporal_depth: u16,
}

#[derive(serde::Deserialize)]
struct OldBurst {
    fired: std::collections::BTreeMap<String, Vec<String>>,
}

#[derive(serde::Deserialize)]
struct OldTrace {
    name: String,
    settings: OldSettings,
    bursts: Vec<OldBurst>,
}

#[derive(serde::Deserialize)]
struct OldRecordings {
    traces: Vec<OldTrace>,
}

/// The old harness is one burst early on the memory neuron and on the twin, so every fire moves by 3 bursts here (2 for the source and 1
/// for the harness)
#[test]
fn the_old_recordings_with_twin_fires_give_the_same_twin_fires_one_burst_later() {
    let recordings: OldRecordings = serde_json::from_str(include_str!("../../burst_cpu/tests/memory_traces/memory_regression.json")).unwrap();
    let neurons_of = |burst: &OldBurst, key: &str, prefix: &str| -> Vec<usize> {
        let mut found: Vec<usize> = burst.fired.get(key).into_iter().flatten().map(|name| name.strip_prefix(prefix).unwrap().parse().unwrap()).collect();
        found.sort_unstable();
        found
    };
    let mut compared = (0, 0);
    // `formation_blocked` and `learning_freeze` are driven by a modulator neuron whose level the engine can't be given yet, so they can't
    // be fed through it
    for name in ["window_depth1", "window_depth3", "cap_lru"] {
        let trace = recordings.traces.iter().find(|trace| trace.name == name).unwrap();
        let settings = &trace.settings;
        let spec = MemorySpec {
            depth: settings.temporal_depth,
            initial_lifespan: settings.initial_lifespan,
            growth: settings.lifespan_growth_rate as u32,
            threshold: settings.longterm_threshold,
            most_neurons: (settings.memory_neuron_cap > 0).then_some(settings.memory_neuron_cap),
            slots: 64,
        };
        let firings: Vec<(usize, Vec<usize>)> = trace
            .bursts
            .iter()
            .enumerate()
            .map(|(burst, row)| (burst + 2, neurons_of(row, "up", "up")))
            .filter(|(_, neurons)| !neurons.is_empty())
            .collect();
        let (mut brain, _, memory, twin) = twin_brain(&spec, &firings);
        for burst in 0..trace.bursts.len() + 3 {
            let frame = brain.burst();
            let old = burst.checked_sub(3).map(|old| &trace.bursts[old]);
            let (twin_expected, memory_expected) = match old {
                Some(row) => (neurons_of(row, "twin", "twin"), !neurons_of(row, "mem", "m").is_empty() || row.fired.contains_key("mem")),
                None => (Vec::new(), false),
            };
            assert_eq!(frame.fired(&twin), twin_expected, "{name}: twin fires in burst {burst}");
            assert_eq!(frame.memory_fired(&memory), memory_expected, "{name}: memory fires in burst {burst}");
            compared.0 += usize::from(!twin_expected.is_empty());
            compared.1 += 1;
        }
    }
    println!("old recordings through the engine: {} bursts with twin fires of {} bursts, 0 differences", compared.0, compared.1);
    assert!(compared.0 > 20);
}

//endregion

#[test]
fn counts_that_do_not_fit_the_other_number_type_are_refused() {
    let few = MemoryCounters::<u32> { in_use: 3, long_term: 2, matched: 70_000, ..Default::default() };
    let narrow = few.requantize::<u16>().expect("the counts fit");
    assert_eq!((narrow.in_use, narrow.long_term, narrow.matched), (3_u16, 2, 70_000));
    let many = MemoryCounters::<u32> { in_use: 70_000, ..Default::default() };
    assert!(many.requantize::<u16>().is_err());
}
