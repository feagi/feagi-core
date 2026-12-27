//! Runs random brains on the engine of the ESP32-S3 and on `burst-cpu`, burst by burst with the same input and edits. The same
//! neurons have to fire, and after it every neuron has to hold the same charge

use super::burst_loop::{run_burst_loop, S3Answer, S3BurstLoopChannels, S3Request};
use super::connectome::{S3ConnectomeError, S3SynapsesShape};
use super::engine::S3BurstEngine;
use super::input_output::{S3BurstInput, S3BurstOutput, S3InputArea, S3WaitingInput};
use super::memory_sizes::S3MemorySizes;
use super::neuron_block::NeuronMask;
use super::on_computer::{S3ConnectomeFiller, S3FillingError};
use super::saved_brains_tests::pieces;
use super::saving::S3SavedBrain;
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{
    AxonBundleRemovalRefusal, ConnectomeEditAreaReset, ConnectomeEditCheckAxonBundleRemoval, ConnectomeEditCorticalAreaProperties,
    ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditHandler,
};
use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::neuron_io::{BurstEngineNeuronIo, BurstLoopState, BurstOutputChoice, NeuronIoError, NeuronSignal};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32 as Power;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit as Legacy;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::{NeurogenesisGeneratorUniformDefault, NeurogenesisStartData};
use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::{
    ConnectivityRuleAllToVoxelParameters, ConnectivityRuleMapperAllToVoxel,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{
    ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{
    ConnectivityRuleMapperPattern, ConnectivityRulePatternPair, ConnectivityRulePatternParameters, PatternElementValue,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::randomizer::{
    ConnectivityRuleMapperRandomizer, ConnectivityRuleRandomizerParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::{
    ConnectivityRuleMapperSingleVoxelMap, ConnectivityRuleSingleVoxelMapParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{
    ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::voxel_to_all::{
    ConnectivityRuleMapperVoxelToAll, ConnectivityRuleVoxelToAllParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{
    all_to_all::ConnectivityRuleMapperAllToAll, first_to_last::ConnectivityRuleMapperFirstToLast, last_to_first::ConnectivityRuleMapperLastToFirst,
    projector::ConnectivityRuleMapperProjector, rotator_z::ConnectivityRuleMapperRotatorZ, sweeper::ConnectivityRuleMapperSweeper,
    tile::ConnectivityRuleMapperTile, transpose_xy::ConnectivityRuleMapperTransposeXY, transpose_xz::ConnectivityRuleMapperTransposeXZ,
    transpose_yz::ConnectivityRuleMapperTransposeYZ, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::{
    VoxelToVoxelSynapseInternalStorage, VoxelToVoxelSynaptogenesisStorage, VoxelToVoxelSynaptogenesisStorageParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use core::future::Future;
use core::task::{Context, Waker};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Duration, MockDriver};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use crate::basis::parallelism::feagi_channel::base_channels::implementations::embassy_channels::FeagiChannelEmbassy;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use crate::basis::target_frequency::TargetFrequency;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use std::collections::HashMap;
use std::mem::{discriminant, Discriminant};

use super::test_brains::{add_area, add_mapping};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};

type Fiq = FeagiIndexQuantizationLow;
type Area = EngineCorticalIndex<<Fiq as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Neuron = CorticalAreaNeuronLocalIndex<<Fiq as FeagiIndexQuantization>::NeuronIndexCountQuant>;
type Neurogenesis = NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>>;
type Mapping = SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<Fiq>>;
type Multiplier = SMV2VMultiplierFloat32Definition;
type CpuEngine = CPURayonBurstEngine<Fiq, ()>;
type S3Engine = S3BurstEngine<Fiq>;
type Potential = CorticalAreaNeuronPotential<f32>;

const CASES: u32 = if cfg!(debug_assertions) { 600 } else { 20_000 };
const LARGE_CASES: u32 = 400;
const LOOP_CASES: u32 = if cfg!(debug_assertions) { 200 } else { 3_000 };
const LONG_CASES: u32 = 5;
const BURSTS: usize = 40;
const LONG_RUN: usize = 100_000;
/// How many areas a brain with small ones has at most
const MOST_SMALL_AREAS: usize = 6;
/// Large areas can have more synapses than a test has time for
const MOST_SYNAPSES: usize = 2_000_000;
/// How many kinds of connectivity rules the core has
const RULES: usize = 17;

//region Random brains

/// SplitMix64
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn pick<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())]
    }
}

/// How large the areas of a brain are
#[derive(Clone, Copy, PartialEq)]
enum Areas {
    /// Up to 100 neurons, now and then with several in a voxel
    Small,
    /// 1,000 to 8,000 neurons, as in real brains
    Large,
}

fn dimensions(random: &mut Random, areas: Areas) -> [usize; 4] {
    if areas == Areas::Large {
        return match random.below(3) {
            0 => [random.pick(&[1000, 1023, 1024, 1025, 4097, 8000]), 1, 1, 1],
            1 => [10 + random.below(11), 10 + random.below(11), 10 + random.below(6), 1 + random.below(2)],
            _ => [40 + random.below(41), 25 + random.below(76), 1, 1],
        };
    }
    match random.below(4) {
        0 => [random.pick(&[1, 31, 32, 33, 64, 65, 100]), 1, 1, 1],
        1 => [1 + random.below(4), 1 + random.below(4), 1 + random.below(4), 1 + random.below(2)],
        _ => [1 + random.below(10), 1 + random.below(5), 1 + random.below(2), 1],
    }
}

fn layout(dimensions: [usize; 4]) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn legacy_properties(random: &mut Random) -> NeuronModelEditableCorticalProperties<Legacy> {
    let zero = Potential::QUANT_ZERO;
    let threshold = random.pick(&[0.0, 0.0, 0.1, 0.5, 1.0, 1.0, 2.0, 3.0]);
    let limit = if random.chance(20) {
        threshold + random.pick(&[0.0, 1.0, 5.0])
    } else {
        0.0
    };
    let chance = random.unit();
    let leak = random.unit();
    let increment = if random.chance(25) { random.pick(&[0.1, 0.25, -0.1]) } else { 0.0 };
    NeuronModelEditableCorticalProperties {
        universal_properties: universal_properties(random),
        cortical_properties: NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::new(random.pick(&[0.0, 0.0, 0.0, 1.0, 2.0, 1.5, -1.0])),
            firing_threshold: Potential::new(threshold),
            leak_coefficient: Potential::new(random.pick(&[0.0, 0.0, 1.0, 0.5, 0.1, leak])),
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: Potential::new(limit),
            excitability: Potential::new(random.pick(&[1.0, 1.0, 1.0, 0.5, chance, 0.0])),
            consecutive_fire_count_max: random.pick(&[0, 0, 0, 1, 2, 3, 40]),
            snooze_period: Period::new(random.pick(&[0.0, 0.0, 2.0, 3.0])),
            is_accumulating_charge: random.chance(60),
            constant_leak: zero,
            homeostat: None,
        },
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: Potential::new(increment),
            firing_threshold_increment_y: Potential::new(random.pick(&[0.0, increment])),
            firing_threshold_increment_z: Potential::new(random.pick(&[0.0, increment])),
        },
    }
}

fn universal_properties<NM>(random: &mut Random) -> NeuronModelUniversalCorticalProperties<NM>
where
    NM: crate::connectome_basis::neuron_models::model_basis::NeuronModel<MembranePotentialQuant = f32>,
{
    NeuronModelUniversalCorticalProperties {
        cortical_level_psp: Potential::new(random.pick(&[1.0, 1.0, 0.5, 2.0, 0.3, -1.0])),
        is_psp_uniform: random.chance(70),
        is_psp_using_neuron_potential: random.chance(30),
    }
}

fn legacy(properties: NeuronModelEditableCorticalProperties<Legacy>, dimensions: [usize; 4], rests_for: f32) -> Neurogenesis {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: properties.universal_properties,
        neuron_layout: layout(dimensions),
        cortical_properties: properties.cortical_properties,
        cortical_internal: Default::default(),
        cortical_variance: properties.cortical_variance,
        neuron_internal: NMFeagiLegacyDataNeuronInternal {
            refractory_countdown: Period::new(rests_for),
        },
    };
    NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
        generator,
    )))
}

/// The same area as data of a running brain: every neuron has a value of its own
fn stored_legacy(random: &mut Random, properties: NeuronModelEditableCorticalProperties<Legacy>, dimensions: [usize; 4]) -> Neurogenesis {
    let neurons = dimensions.iter().product::<usize>();
    let rests = (0..neurons).map(|_| NMFeagiLegacyDataNeuronInternal {
        refractory_countdown: Period::new(random.pick(&[0.0, 0.0, 1.0, 2.0, 5.0])),
    });
    let storage = NeurogenesisByStorage::new(
        layout(dimensions),
        properties.universal_properties,
        properties.cortical_properties,
        Default::default(),
        properties.cortical_variance,
        rests.collect(),
        NeurogenesisStartData {
            cortical_internal: Default::default(),
            neuron_internal: NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::new(1.0) },
        },
    );
    NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage)))
}

fn power(universal_properties: NeuronModelUniversalCorticalProperties<Power>, dimensions: [usize; 4]) -> Neurogenesis {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties,
        neuron_layout: layout(dimensions),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
    };
    NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator)))
}

/// None if this kind of rule can't connect areas like these
fn connectivity_rule(random: &mut Random, from: [usize; 4], to: [usize; 4]) -> Option<ConnectivityRuleMapperEnum<Fiq>> {
    fn plain<R: ConnectivityRuleMapper<Fiq, InitParameters = ()>>(from: [usize; 4], to: [usize; 4]) -> Option<ConnectivityRuleMapperEnum<Fiq>> {
        R::init_generator(layout(from), layout(to), ()).ok().map(R::into_enum)
    }
    let neurons = |dimensions: [usize; 4]| dimensions.iter().product::<usize>();
    let mut voxel =
        |of: [usize; 4]| CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([random.below(of[0]), random.below(of[1]), random.below(of[2])]);
    let (source, destination) = (voxel(from), voxel(to));
    match random.below(17) {
        0 => plain::<ConnectivityRuleMapperAllToAll<Fiq>>(from, to),
        1 | 2 => plain::<ConnectivityRuleMapperProjector<Fiq>>(from, to),
        3 => plain::<ConnectivityRuleMapperTransposeXY<Fiq>>(from, to),
        4 => plain::<ConnectivityRuleMapperTransposeYZ<Fiq>>(from, to),
        5 => plain::<ConnectivityRuleMapperTransposeXZ<Fiq>>(from, to),
        6 => plain::<ConnectivityRuleMapperLastToFirst<Fiq>>(from, to),
        7 => plain::<ConnectivityRuleMapperFirstToLast<Fiq>>(from, to),
        8 => plain::<ConnectivityRuleMapperSweeper<Fiq>>(from, to),
        9 => random.pick(&[plain::<ConnectivityRuleMapperTile<Fiq>>, plain::<ConnectivityRuleMapperRotatorZ<Fiq>>])(from, to),
        10 => {
            let parameters = ConnectivityRuleRandomizerParameters { seed: random.next() };
            ConnectivityRuleMapperRandomizer::init_generator(layout(from), layout(to), parameters)
                .ok()
                .map(ConnectivityRuleMapper::into_enum)
        }
        11 => {
            let mut offset = || {
                (
                    random.chance(50),
                    QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(random.below(3)),
                )
            };
            let mut element = || ConnectivityRuleVectorElement {
                x: offset(),
                y: offset(),
                z: offset(),
            };
            let parameters = ConnectivityRuleVectorParameters(vec![element(), element(), element()]);
            ConnectivityRuleMapperVector::init_generator(layout(from), layout(to), parameters)
                .ok()
                .map(ConnectivityRuleMapper::into_enum)
        }
        12 => ConnectivityRuleMapperAllToVoxel::init_generator(layout(from), layout(to), ConnectivityRuleAllToVoxelParameters(destination))
            .ok()
            .map(ConnectivityRuleMapper::into_enum),
        13 => ConnectivityRuleMapperVoxelToAll::init_generator(layout(from), layout(to), ConnectivityRuleVoxelToAllParameters(source))
            .ok()
            .map(ConnectivityRuleMapper::into_enum),
        14 => {
            let parameters = ConnectivityRuleSingleVoxelMapParameters { source, destination };
            ConnectivityRuleMapperSingleVoxelMap::init_generator(layout(from), layout(to), parameters)
                .ok()
                .map(ConnectivityRuleMapper::into_enum)
        }
        15 => {
            use PatternElementValue::*;
            let mut axis = |of: &[PatternElementValue]| [random.pick(of), random.pick(of), random.pick(of)];
            let mut pair = || ConnectivityRulePatternPair {
                source: axis(&[Wildcard, Wildcard, Number(0), NumberRange(0, 2)]),
                destination: axis(&[Wildcard, SameAsSource, ExceptSource, AboveSource, SourceOffsetRange(-1, 1), Number(0)]),
            };
            let parameters = ConnectivityRulePatternParameters(vec![pair(), pair()]);
            ConnectivityRuleMapperPattern::init_generator(layout(from), layout(to), parameters)
                .ok()
                .map(ConnectivityRuleMapper::into_enum)
        }
        _ => {
            let mut neuron = |dimensions| Neuron::quant_from_usize_unchecked(random.below(neurons(dimensions)));
            let pairs = (0..60).map(|_| (neuron(from), neuron(to))).collect();
            ConnectivityRuleMapperKnownList::init_generator(layout(from), layout(to), ConnectivityRuleKnownListParameters(pairs))
                .ok()
                .map(ConnectivityRuleMapper::into_enum)
        }
    }
}

/// A mapping, and if it is given as data of a running brain or as what makes that data
#[derive(Clone)]
struct RandomMapping {
    source: usize,
    destination: usize,
    rule: ConnectivityRuleMapperEnum<Fiq>,
    multiplier: f32,
    is_stored: bool,
}

impl RandomMapping {
    fn synaptogenesis(&self) -> Mapping {
        let rule = self.rule.clone();
        let axon_bundle_properties = SMV2VMultiplierDataAxonBundleProperties {
            multiplier: V2VMultiplier::new(self.multiplier),
        };
        let synaptogenesis = if self.is_stored {
            let parameters = VoxelToVoxelSynaptogenesisStorageParameters {
                synapse_internal_data: VoxelToVoxelSynapseInternalStorage(vec![(); rule.number_of_neuron_pairs().quant_to_usize()]),
                axon_bundle_properties,
                axon_bundle_internal: (),
                axon_bundle_scratch: (),
                axon_bundle_variance: (),
            };
            VoxelToVoxelSynaptogenesisStorage::<Fiq, Multiplier>::new(rule, parameters).into_storage_or_generator_enum()
        } else {
            let parameters = VoxelToVoxelSynaptogenesisGeneratorParameters {
                axon_bundle_properties,
                axon_bundle_internal: (),
                axon_bundle_scratch: (),
                axon_bundle_variance: (),
            };
            VoxelToVoxelSynaptogenesisGenerator::<Fiq, Multiplier>::new(rule, parameters).into_storage_or_generator_enum()
        };
        SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into()
    }
}

fn mapping(rule: ConnectivityRuleMapperEnum<Fiq>, multiplier: f32) -> Mapping {
    let (source, destination, is_stored) = (0, 0, false);
    RandomMapping {
        source,
        destination,
        rule,
        multiplier,
        is_stored,
    }
    .synaptogenesis()
}

//endregion

//region Both engines

fn area(index: usize) -> Area {
    Area::quant_from_usize_unchecked(index)
}

/// The same brain twice
struct Both {
    cpu: CpuEngine,
    s3: S3Engine,
    /// The neurons of each area
    neurons: Vec<usize>,
}

impl Both {
    fn new(areas: &[(Neurogenesis, usize)], mappings: &[RandomMapping], run_seed: u64) -> Self {
        let parameters = CPURayonBurstEngineInitParameters {
            run_seed,
            ..Default::default()
        };
        let engine_index = BurstEngineIndex(run_seed as u8 % 3);
        let mut cpu = block_on_thread(<CpuEngine as BurstEngine<Fiq, ()>>::init_burst_engine(parameters, engine_index, ())).unwrap();
        let mut filler = S3ConnectomeFiller::<Fiq>::default();
        let mut load = |step: ConnectomeEditEnum<Fiq>| {
            filler.take(&step).unwrap();
            let Ok(resultant) = block_on_thread(cpu.run_connectome_edit(step)) else {
                panic!("burst-cpu refused a step")
            };
            filler.answered(&resultant);
        };
        for (neurogenesis, _) in areas {
            let add = ConnectomeReshapeStepCorticalAreaAdd {
                cortical_area_neurogenesis: neurogenesis.clone(),
            };
            load(add.into());
        }
        for mapping in mappings {
            let (source_index, destination_index) = (area(mapping.source), area(mapping.destination));
            let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
                source_index,
                destination_index,
                synaptogenesis: mapping.synaptogenesis(),
                delay: SynapticDelay::SHORTEST,
            };
            load(add.into());
        }
        let connectome = filler.finish().unwrap();
        let s3 = S3Engine::new(connectome, run_seed, engine_index).unwrap();
        let neurons = areas.iter().map(|(_, neurons)| *neurons).collect();
        Self { cpu, s3, neurons }
    }

    fn input(&mut self, index: usize, signals: &[NeuronSignal<Fiq>]) {
        self.cpu.add_neuron_input(area(index), signals).unwrap();
        self.s3.add_neuron_input(area(index), signals).unwrap();
    }

    /// The engine of the ESP32-S3 starts from a saved brain, as on the chip
    fn save_and_load(&mut self, run_seed: u64) {
        #[repr(align(16))]
        struct Aligned<T>(T);
        fn forever<V>(value: V) -> &'static mut V {
            &mut vec![value].leak()[0]
        }
        let mut saved = vec![0; 1 << 20];
        let used = self.s3.connectome.save(&mut saved).unwrap();
        let in_flash = &mut forever(Aligned([0; 1 << 17])).0[..used];
        in_flash.copy_from_slice(&saved[..used]);
        // Small ones, so that the arrays of a brain spread over them
        const PIECES: [u32; 6] = [1 << 13, 1 << 14, 1 << 12, 1 << 14, 1 << 15, 1 << 16];
        let saved = S3SavedBrain::open(in_flash).unwrap();
        let plan = saved.plan(&PIECES).unwrap();
        let connectome = saved.load(&plan, pieces(&PIECES)).unwrap();
        self.s3 = S3Engine::new(connectome, run_seed, BurstEngineIndex(run_seed as u8 % 3)).unwrap();
    }

    /// Gives if the ESP32-S3 engine had a place for the new ones. If not, neither engine gets them
    fn edit(&mut self, index: usize, properties: &NeuronModelEditableCorticalProperties<Legacy>) -> bool {
        let edit = || ConnectomeEditCorticalAreaProperties {
            engine_cortical_index: area(index),
            new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties.clone())),
        };
        let done = block_on_thread(self.s3.connectome_allocator.handle_edit(edit(), &mut self.s3.connectome));
        if let Err(error) = done {
            assert_no_place(&error);
            return false;
        }
        assert!(block_on_thread(self.cpu.run_connectome_edit(edit().into())).is_ok());
        true
    }

    /// Runs a burst on both and compares them. Gives how many neurons fired
    fn burst(&mut self, what: &str) -> usize {
        let areas: Vec<Area> = (0..self.neurons.len()).map(area).collect();
        // What a neuron fires with is what it holds before the burst
        let neurons = &self.s3.connectome.neurons;
        let charges: Vec<Vec<f32>> = neurons
            .table_cortical
            .iter()
            .map(|area| {
                neurons.potentials[area.potentials()]
                    .iter()
                    .map(|potential| potential.quant_to_f32())
                    .collect()
            })
            .collect();
        self.cpu.keep_charges(&areas);
        block_on_thread(self.cpu.run_burst(false));
        self.s3.run_a_burst();

        let mut total = 0;
        for (area, charges) in areas.into_iter().zip(charges) {
            let (mut on_cpu, mut on_s3) = (vec![], vec![]);
            self.cpu
                .for_each_fired_neuron_with_charge(area, |neuron, charge| on_cpu.push((neuron.quant_to_usize(), Bits::of(charge))))
                .unwrap();
            self.s3
                .for_each_fired_neuron(area, |neuron| {
                    on_s3.push((neuron.quant_to_usize(), Bits::of(charges[neuron.quant_to_usize()])))
                })
                .unwrap();
            assert_eq!(on_s3, on_cpu, "{what}, area {area}");
            total += on_cpu.len();
        }
        total
    }

    /// Compares what every neuron holds, also of those that didn't fire
    fn compare_charges(&mut self, what: &str) {
        let on_cpu = self.cpu.get_connectome_allocator_and_connectome_data().1;
        for (index, on_s3) in self.s3.connectome.neurons.table_cortical.iter().enumerate() {
            let on_s3 = &self.s3.connectome.neurons.potentials[on_s3.potentials()];
            let table = on_cpu.table_cortical.cortical_lookups.get(area(index)).unwrap();
            let start = table.model_neuron_quant_start.quant_to_usize();
            let on_cpu = match table.neuron_model_quant_identifier {
                NMKind::ExclusivePower(_) => on_cpu.neuron_potentials.exclusive_power_float_32.store(),
                _ => on_cpu.neuron_potentials.feagi_legacy_32_bit.store(),
            };
            let pairs = on_s3.iter().zip(&on_cpu[start..start + self.neurons[index]]);
            for (neuron, (on_s3, on_cpu)) in pairs.enumerate() {
                let (on_s3, on_cpu) = (Bits::of(on_s3.quant_to_f32()), Bits::of(on_cpu.quant_to_f32()));
                assert_eq!(on_s3, on_cpu, "{what}, area {index}, neuron {neuron}: what it holds");
            }
        }
    }
}

//endregion

/// A charge, to compare every bit of it, but for what `potential_loops` leaves open. All that isn't a number is the same: potentials
/// that grow without end come to that. So are 0 and -0: no comparison and no sum tells them apart, so they fire alike
#[derive(PartialEq)]
struct Bits(u32);

impl Bits {
    fn of(charge: f32) -> Self {
        // -0 and 0 give 0
        Self(if charge.is_nan() { f32::NAN } else { charge + 0.0 }.to_bits())
    }
}

impl core::fmt::Debug for Bits {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(formatter, "{:?}", f32::from_bits(self.0))
    }
}

/// How often the cases came to what matters
#[derive(Default, Debug)]
struct Seen {
    fires: usize,
    one_to_one: usize,
    rows: usize,
    lists: usize,
    bundles_in_parts: usize,
    edits: usize,
    refused_edits: usize,
    passed_over_blocks: usize,
    areas_without_rests: usize,
    areas_with_offsets: usize,
    areas_with_shares: usize,
    areas_with_spike_trains: usize,
    stored_areas: usize,
    stored_mappings: usize,
    /// Brains in which nothing fired in the last 1,000 bursts
    quiet_at_the_end: usize,
    /// How many mappings were made with each connectivity rule
    rules: HashMap<Discriminant<ConnectivityRuleMapperEnum<Fiq>>, usize>,
}

/// The same brain on both engines, which of its areas have the usual neuron model, and what its chance starts from
fn random_brain(random: &mut Random, sizes_of_areas: Areas, seen: &mut Seen) -> (Both, Vec<bool>, u64) {
    let most_areas = if sizes_of_areas == Areas::Large { 4 } else { MOST_SMALL_AREAS };
    let sizes: Vec<[usize; 4]> = (0..1 + random.below(most_areas)).map(|_| dimensions(random, sizes_of_areas)).collect();
    let mut is_legacy = vec![];
    let areas: Vec<(Neurogenesis, usize)> = sizes
        .iter()
        .map(|size| {
            is_legacy.push(random.chance(75));
            let neurogenesis = if is_legacy[is_legacy.len() - 1] {
                let properties = legacy_properties(random);
                if random.chance(30) {
                    seen.stored_areas += 1;
                    stored_legacy(random, properties, *size)
                } else {
                    legacy(properties, *size, random.pick(&[0.0, 0.0, 0.0, 2.0]))
                }
            } else {
                power(universal_properties(random), *size)
            };
            (neurogenesis, size.iter().product())
        })
        .collect();
    let mut mappings = vec![];
    for _ in 0..random.below(11) {
        let (source, destination) = (random.below(areas.len()), random.below(areas.len()));
        let Some(rule) = connectivity_rule(random, sizes[source], sizes[destination]) else {
            continue;
        };
        if rule.number_of_neuron_pairs().quant_to_usize() > MOST_SYNAPSES {
            continue;
        }
        *seen.rules.entry(discriminant(&rule)).or_default() += 1;
        let (multiplier, is_stored) = (random.pick(&[1.0, 1.0, 0.5, 0.1, 0.7, -0.3, -1.0, 0.0]), random.chance(30));
        seen.stored_mappings += usize::from(is_stored);
        mappings.push(RandomMapping {
            source,
            destination,
            rule,
            multiplier,
            is_stored,
        });
    }
    let run_seed = random.next();
    let both = Both::new(&areas, &mappings, run_seed);
    seen.count_shapes(&both.s3);
    (both, is_legacy, run_seed)
}

/// Which random brains run, for how long, and what is compared
struct Runs {
    cases: core::ops::Range<u32>,
    areas: Areas,
    bursts: usize,
    /// What every neuron holds is compared after every so many bursts
    compare_charges_every: usize,
    /// The chance of an edit for an area and burst, in percent
    edits: usize,
    /// Every so many cases starts from a saved brain. None if none does
    save_every: Option<u32>,
}

impl Runs {
    fn run(self) -> Seen {
        let mut seen = Seen::default();
        for case in self.cases.clone() {
            self.run_case(case, &mut seen);
        }
        println!("{seen:?}");
        seen
    }

    fn run_case(&self, case: u32, seen: &mut Seen) {
        let random = &mut Random(0xB2A1_u64 ^ u64::from(case).wrapping_mul(0xD6E8_FEB8_6659_FD93));
        let (mut both, is_legacy, run_seed) = random_brain(random, self.areas, seen);
        if self.save_every.is_some_and(|every| case.is_multiple_of(every)) {
            both.save_and_load(run_seed);
        }
        let mut fires_at_the_end = 0;
        for burst in 0..self.bursts {
            for (index, neurons) in both.neurons.clone().into_iter().enumerate() {
                if random.chance(30) {
                    let signals: Vec<NeuronSignal<Fiq>> = (0..random.below(6))
                        .map(|_| NeuronSignal {
                            neuron: Neuron::quant_from_usize_unchecked(random.below(neurons)),
                            potential: random.pick(&[1.0, 2.0, 0.3, 0.0, -0.0, -0.5, -2.0, 0.7]),
                        })
                        .collect();
                    both.input(index, &signals);
                }
                if is_legacy[index] && random.chance(self.edits) {
                    let is_done = both.edit(index, &legacy_properties(random));
                    seen.edits += usize::from(is_done);
                    seen.refused_edits += usize::from(!is_done);
                }
            }
            let neurons = &both.s3.connectome.neurons;
            let blocks = neurons.busy.iter().zip(neurons.got_input.iter());
            seen.passed_over_blocks += blocks.filter(|(busy, got_input)| (**busy | **got_input) == NeuronMask::NONE).count();
            let fires = both.burst(&format!("case {case}, burst {burst}"));
            seen.fires += fires;
            fires_at_the_end += if burst + 1000 >= self.bursts { fires } else { 0 };
            if (burst + 1) % self.compare_charges_every == 0 {
                both.compare_charges(&format!("case {case}, burst {burst}"));
            }
        }
        seen.quiet_at_the_end += usize::from(fires_at_the_end == 0);
        let sums = &both.s3.connectome.neurons.sums;
        assert!(sums.iter().all(|sum| *sum == Potential::QUANT_ZERO), "case {case}: a sum is left over");
    }
}

/// The only reason to refuse properties of the right model for an area that is there
fn assert_no_place(error: &ConnectomeEditError<Fiq>) {
    let is_it = matches!(error, ConnectomeEditError::GeneralEngineFailure(reason, false) if reason.starts_with("The area was loaded with"));
    assert!(is_it, "{error:?}");
}

/// All cases, or the one in the environment variable `CASE`
fn cases(all: u32) -> (core::ops::Range<u32>, bool) {
    match std::env::var("CASE") {
        Ok(case) => (case.parse().map(|case: u32| case..case + 1).unwrap(), false),
        Err(_) => (0..all, true),
    }
}

#[test]
fn random_brains_fire_as_on_burst_cpu() {
    let (cases, are_all) = cases(CASES);
    let runs = Runs {
        cases,
        areas: Areas::Small,
        bursts: BURSTS,
        compare_charges_every: 1,
        edits: 4,
        save_every: Some(20),
    };
    let seen = runs.run();
    if are_all {
        seen.check();
    }
}

#[test]
#[ignore = "takes long, run in release"]
fn large_random_brains_fire_as_on_burst_cpu() {
    let (cases, are_all) = cases(LARGE_CASES);
    let runs = Runs {
        cases,
        areas: Areas::Large,
        bursts: BURSTS,
        compare_charges_every: 1,
        edits: 4,
        save_every: None,
    };
    let seen = runs.run();
    if are_all {
        seen.check();
    }
}

/// Rounding, counters or chance that differ a little would show here
#[test]
#[ignore = "takes long, run in release"]
fn random_brains_are_the_same_after_100_000_bursts() {
    let (cases, _) = cases(LONG_CASES);
    let runs = Runs {
        cases,
        areas: Areas::Small,
        bursts: LONG_RUN,
        compare_charges_every: 1000,
        edits: 0,
        save_every: None,
    };
    assert_eq!(runs.run().quiet_at_the_end, 0, "a brain that is quiet says nothing");
}

/// A sum is rounded after every mapping, so their order can decide if a neuron fires. Here one engine gets the last two swapped
#[test]
fn mappings_in_another_order_are_noticed() {
    let (one, zero) = (Potential::new(1.0), Potential::new(0.0));
    let mut properties = legacy_properties(&mut Random(7));
    properties.universal_properties = NeuronModelUniversalCorticalProperties {
        cortical_level_psp: one,
        is_psp_uniform: true,
        is_psp_using_neuron_potential: false,
    };
    properties.cortical_properties.refractory_period = Period::new(0.0);
    properties.cortical_properties.firing_threshold = Potential::new(0.5);
    properties.cortical_properties.firing_threshold_limit = zero;
    properties.cortical_properties.excitability = one;
    properties.cortical_properties.consecutive_fire_count_max = 0;
    properties.cortical_variance = NMFeagiLegacyDataCorticalVariance {
        firing_threshold_increment_x: zero,
        firing_threshold_increment_y: zero,
        firing_threshold_increment_z: zero,
    };
    let one_neuron = [1, 1, 1, 1];
    let brain = |multipliers: [f32; 3]| {
        let areas = [(); 2].map(|_| (legacy(properties.clone(), one_neuron, 0.0), 1));
        let mappings = multipliers.map(|multiplier| RandomMapping {
            source: 0,
            destination: 1,
            rule: ConnectivityRuleMapperAllToAll::init_generator(layout(one_neuron), layout(one_neuron), ())
                .unwrap()
                .into_enum(),
            multiplier,
            is_stored: false,
        });
        Both::new(&areas, &mappings, 0)
    };
    // If the second neuron fires on burst-cpu, and on the engine of the ESP32-S3
    let fires = |mut both: Both| {
        both.input(
            0,
            &[NeuronSignal {
                neuron: Neuron::quant_from_usize_unchecked(0),
                potential: 1.0,
            }],
        );
        for _ in 0..2 {
            block_on_thread(both.cpu.run_burst(false));
            both.s3.run_a_burst();
        }
        let (mut on_cpu, mut on_s3) = (false, false);
        both.cpu.for_each_fired_neuron(area(1), |_| on_cpu = true).unwrap();
        both.s3.for_each_fired_neuron(area(1), |_| on_s3 = true).unwrap();
        (on_cpu, on_s3)
    };
    let (in_order, swapped) = ([1e8, -1e8, 1.0], [1e8, 1.0, -1e8]);
    assert_eq!(fires(brain(in_order)), (true, true));
    assert_eq!(fires(brain(swapped)), (false, false));
    let one_swapped = Both {
        s3: brain(swapped).s3,
        ..brain(in_order)
    };
    assert_eq!(fires(one_swapped), (true, false));
}

impl Seen {
    fn count_shapes(&mut self, engine: &S3Engine) {
        let connectome = &engine.connectome;
        for part in connectome.axon_bundles.parts {
            match part {
                S3SynapsesShape::OneToOne => self.one_to_one += 1,
                S3SynapsesShape::Rows(_) => self.rows += 1,
                S3SynapsesShape::Lists(_) => self.lists += 1,
            }
        }
        let bundles = connectome.axon_bundles.table_axon_bundle.iter();
        self.bundles_in_parts += bundles.filter(|bundle| bundle.parts().len() > 1).count();
        let areas = connectome.models.feagi_legacy_32_bit.areas.iter();
        for element in areas {
            self.areas_without_rests += usize::from(element.first_internal.is_none());
            self.areas_with_offsets += usize::from(element.first_variance.is_some());
        }
        for area in connectome.neurons.table_cortical.iter() {
            self.areas_with_shares += usize::from(area.first_share.is_some());
            self.areas_with_spike_trains += usize::from(!area.spike_train_words().is_empty());
        }
    }

    /// Cases that never come to something say nothing about it
    fn check(&self) {
        let counts = [
            self.fires / 1000,
            self.one_to_one,
            self.rows,
            self.lists,
            self.bundles_in_parts,
            self.edits,
            self.refused_edits,
            self.passed_over_blocks,
            self.areas_without_rests,
            self.areas_with_offsets,
            self.areas_with_shares,
            self.areas_with_spike_trains,
            self.stored_areas,
            self.stored_mappings,
        ];
        assert!(counts.iter().all(|count| *count >= 50), "{self:?}");
        assert_eq!(self.rules.len(), RULES, "a connectivity rule was never used: {self:?}");
        assert!(self.rules.values().all(|count| *count >= 10), "{self:?}");
    }
}

//region The burst loop

const SLOTS: usize = 8;
const SIGNALS: usize = 5 * MOST_SMALL_AREAS;
const FIRED: usize = 1024;
type Input = S3BurstInput<Fiq, MOST_SMALL_AREAS, SIGNALS>;
type Output = S3BurstOutput<Fiq, MOST_SMALL_AREAS, FIRED>;
type Channel<'s, T> = FeagiChannelEmbassy<'s, CriticalSectionRawMutex, T, SLOTS>;

fn slots<T: Recyclable>() -> Box<[T; SLOTS]> {
    Box::new(core::array::from_fn(|_| T::new_for_recycler()))
}

/// What came of the requests to the burst loop
#[derive(Default, Debug)]
struct SeenByTheLoop {
    fires: usize,
    pauses: usize,
    edits: usize,
    refused_edits: usize,
    held_inputs: usize,
    inputs_thrown_away: usize,
}

/// What an area gets in the next burst, by the rules that `BurstInputArea` gives
#[derive(Clone, Default)]
struct WaitingSignals {
    signals: Vec<NeuronSignal<Fiq>>,
    is_waiting: bool,
    is_held_for_a_burst: bool,
}

fn run_loop_case(case: u32, seen: &mut SeenByTheLoop) {
    let random = &mut Random(0x100F_u64 ^ u64::from(case).wrapping_mul(0xD6E8_FEB8_6659_FD93));
    let (both, is_legacy, _) = random_brain(random, Areas::Small, &mut Seen::default());
    let Both { mut cpu, s3, neurons } = both;
    let _clock = crate::burst_esp32::tests::esp_32_s3_burst_loop::CLOCK.lock().unwrap_or_else(|error| error.into_inner());
    MockDriver::get().reset();
    let (mut requests, mut answers) = (slots::<S3Request<Fiq>>(), slots::<S3Answer<Fiq>>());
    let (mut input, mut output) = (slots::<Input>(), slots::<Output>());
    let (mut requests, mut answers) = (Channel::new(requests.each_mut()), Channel::new(answers.each_mut()));
    let (mut input, mut output) = (Channel::new(input.each_mut()), Channel::new(output.each_mut()));
    let (requests, of_loop_requests) = requests.split();
    let (of_loop_answers, answers) = answers.split();
    let (input, of_loop_input) = input.split();
    let (of_loop_output, output) = output.split();
    let channels = S3BurstLoopChannels {
        requests: of_loop_requests,
        answers: of_loop_answers,
        input: of_loop_input,
        output: of_loop_output,
    };
    let period = Duration::from_millis(1);
    let rate = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let mut waiting_input = Box::new(S3WaitingInput::new());
    let mut running = Box::pin(run_burst_loop::<Fiq, _, _, _, _, MOST_SMALL_AREAS, SIGNALS, FIRED>(
        s3,
        rate,
        channels,
        &mut waiting_input,
    ));
    // Until it waits for the clock. A wait for a time that has passed takes one more try
    let mut go_on = || (0..4).for_each(|_| assert!(running.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending()));

    let mut waiting = vec![WaitingSignals::default(); neurons.len()];
    let mut bursts = 0;
    let mut newest_input = None;
    for number in 1..=BURSTS as u32 {
        let what = format!("case {case}, step {number}");
        let mut message = input.try_send_ref().unwrap();
        message.number = number;
        if number == 1 {
            message.output = BurstOutputChoice::Watched;
            (0..neurons.len()).for_each(|index| message.watched.push(area(index)).unwrap());
        }
        for (index, neurons) in neurons.iter().enumerate() {
            if !random.chance(30) {
                continue;
            }
            let signals: Vec<NeuronSignal<Fiq>> = (0..random.below(6))
                .map(|_| NeuronSignal {
                    neuron: Neuron::quant_from_usize_unchecked(random.below(*neurons)),
                    potential: random.pick(&[1.0, 2.0, 0.3, 0.0, -0.0, -0.5, -2.0, 0.7]),
                })
                .collect();
            let is_held_for_a_burst = random.chance(30);
            let of_area = S3InputArea {
                area: area(index),
                number_signals: signals.len() as u32,
                is_held_for_a_burst,
            };
            message.areas.push(of_area).unwrap();
            message.signals.extend_from_slice(&signals).unwrap();
            waiting[index] = WaitingSignals {
                signals,
                is_waiting: true,
                is_held_for_a_burst,
            };
        }
        drop(message);

        let mut edits = vec![];
        for (index, is_legacy) in is_legacy.iter().enumerate() {
            if *is_legacy && random.chance(3) {
                edits.push((index, legacy_properties(random)));
            }
        }
        let is_paused = random.chance(5) || !edits.is_empty();
        if is_paused {
            seen.pauses += 1;
            if edits.is_empty() {
                requests.try_send(S3Request::Pause).unwrap();
            }
            let edit = |index: usize, properties: &NeuronModelEditableCorticalProperties<Legacy>| ConnectomeEditCorticalAreaProperties {
                engine_cortical_index: area(index),
                new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties.clone())),
            };
            for (index, properties) in &edits {
                requests.try_send(S3Request::CorticalAreaProperties(edit(*index, properties))).unwrap();
            }
            go_on();
            if edits.is_empty() {
                assert!(matches!(answers.try_recv(), Ok(S3Answer::Paused)), "{what}");
            }
            for (index, properties) in &edits {
                let Ok(S3Answer::CorticalAreaProperties(done)) = answers.try_recv() else {
                    panic!("{what}: no answer to an edit")
                };
                // Only the ESP32-S3 can lack a place for the new properties
                if let Err(error) = done {
                    assert_no_place(&error);
                    seen.refused_edits += 1;
                } else {
                    assert!(block_on_thread(cpu.run_connectome_edit(edit(*index, properties).into())).is_ok());
                    seen.edits += 1;
                }
            }
            for _ in 0..random.below(4) {
                MockDriver::get().advance(period);
                go_on();
            }
            assert!(output.is_empty(), "{what}: a burst ran while paused");
            seen.inputs_thrown_away += waiting.iter().filter(|area| area.is_waiting).count();
            waiting.fill(WaitingSignals::default());
            requests.try_send(S3Request::Resume).unwrap();
            MockDriver::get().advance(period);
            go_on();
            assert!(matches!(answers.try_recv(), Ok(S3Answer::Resumed)), "{what}");
        } else {
            newest_input = Some(number);
            go_on();
        }
        assert!(answers.is_empty(), "{what}: an answer too many");

        for (index, waiting) in waiting.iter_mut().enumerate() {
            if waiting.is_waiting {
                cpu.add_neuron_input(area(index), &waiting.signals).unwrap();
                seen.held_inputs += usize::from(waiting.is_held_for_a_burst);
                waiting.is_waiting = core::mem::take(&mut waiting.is_held_for_a_burst);
            }
        }
        block_on_thread(cpu.run_burst(false));
        bursts += 1;
        let given = output.try_recv().unwrap_or_else(|_| panic!("{what}: no output"));
        assert_eq!(
            (given.state, given.burst, given.is_incomplete),
            (BurstLoopState::Running, bursts, false),
            "{what}"
        );
        assert_eq!(given.newest_input, newest_input, "{what}");
        assert_eq!(given.areas.len(), neurons.len(), "{what}");
        let mut fired = given.fired.iter().map(|neuron| neuron.quant_to_usize());
        for (index, of_area) in given.areas.iter().enumerate() {
            let on_s3: Vec<usize> = fired.by_ref().take(of_area.number_fired as usize).collect();
            let mut on_cpu = vec![];
            cpu.for_each_fired_neuron(area(index), |neuron| on_cpu.push(neuron.quant_to_usize()))
                .unwrap();
            assert_eq!((of_area.area, on_s3), (area(index), on_cpu), "{what}");
        }
        seen.fires += given.fired.len();
        assert!(output.is_empty(), "{what}: more than one burst ran");
        MockDriver::get().advance(period);
    }
}

/// With input that waits, is held or thrown away, edits and pauses at random bursts. The only test here that uses the clock, as there is
/// one for all
#[test]
fn random_brains_fire_in_the_burst_loop_as_on_burst_cpu() {
    let (cases, are_all) = cases(LOOP_CASES);
    let mut seen = SeenByTheLoop::default();
    cases.for_each(|case| run_loop_case(case, &mut seen));
    println!("{seen:?}");
    if are_all && !cfg!(debug_assertions) {
        assert!(seen.edits >= 1_000 && seen.pauses >= 1_000 && seen.fires >= 100_000, "{seen:?}");
        assert!(
            seen.refused_edits >= 100 && seen.held_inputs >= 1_000 && seen.inputs_thrown_away >= 1_000,
            "{seen:?}"
        );
    }
}

//endregion

//region What it refuses

fn plain_area(random: &mut Random) -> Neurogenesis {
    legacy(legacy_properties(random), [4, 1, 1, 1], 0.0)
}

#[test]
fn a_mapping_it_cant_run_is_refused() {
    let random = &mut Random(1);
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let first = add_area(&mut filler, 0, &plain_area(random)).unwrap();
    let rule = |to| {
        ConnectivityRuleMapperAllToAll::init_generator(layout([4, 1, 1, 1]), layout(to), ())
            .unwrap()
            .into_enum()
    };
    let fits = || mapping(rule([4, 1, 1, 1]), 1.0);
    let late = SynapticDelay::new(2).unwrap();
    assert_eq!(
        add_mapping(&mut filler, first, first, fits(), late),
        Err(S3FillingError::UnsupportedDelay)
    );
    assert_eq!(
        add_mapping(&mut filler, first, area(1), fits(), SynapticDelay::SHORTEST),
        Err(S3FillingError::UnknownCorticalArea)
    );
    let too_big = mapping(rule([5, 1, 1, 1]), 1.0);
    assert_eq!(
        add_mapping(&mut filler, first, first, too_big, SynapticDelay::SHORTEST),
        Err(S3FillingError::MismatchedCorticalAreaSize)
    );
    let before = filler.memory_sizes();
    assert_eq!((before.cortical_areas, before.axon_bundles, before.axon_bundle_parts), (1, 0, 0));
    assert_eq!(add_mapping(&mut filler, first, first, fits(), SynapticDelay::SHORTEST), Ok(()));
    assert_eq!(filler.memory_sizes().axon_bundles, 1);
    assert_eq!(filler.finish().err(), Some(S3FillingError::UnsupportedDelay));
}

#[test]
fn a_mapping_of_a_refused_area_says_its_own_reason_first() {
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let mut properties = legacy_properties(&mut Random(1));
    properties.cortical_properties.constant_leak = Potential::new(0.1);
    let refused = add_area(&mut filler, 0, &legacy(properties, [4, 1, 1, 1], 0.0));
    assert_eq!(refused.err(), Some(S3FillingError::UnsupportedLeakRegulation));
    let mut add = |to, delay| {
        let rule = ConnectivityRuleMapperAllToAll::init_generator(layout([4, 1, 1, 1]), layout([4, 1, 1, 1]), ()).unwrap();
        add_mapping(&mut filler, area(0), to, mapping(rule.into_enum(), 1.0), delay).unwrap_err()
    };
    let late = SynapticDelay::new(2).unwrap();
    assert_eq!(add(area(0), SynapticDelay::SHORTEST), S3FillingError::RefusedCorticalArea);
    assert_eq!(add(area(0), late), S3FillingError::UnsupportedDelay);
    assert_eq!(add(area(1), late), S3FillingError::UnknownCorticalArea);
    assert_eq!(filler.memory_sizes(), S3MemorySizes::default());
}

/// To answer that nothing refuses the removal would mean that the engine would do it
#[test]
fn it_never_says_that_it_would_remove_something() {
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let there = add_area(&mut filler, 0, &plain_area(&mut Random(5))).unwrap();
    let rule = ConnectivityRuleMapperAllToAll::init_generator(layout([4, 1, 1, 1]), layout([4, 1, 1, 1]), ()).unwrap();
    add_mapping(&mut filler, there, there, mapping(rule.into_enum(), 1.0), SynapticDelay::SHORTEST).unwrap();
    let mut engine = S3Engine::new(filler.finish().unwrap(), 0, BurstEngineIndex(0)).unwrap();

    let mut check_axon_bundle = |index| {
        let edit = ConnectomeEditCheckAxonBundleRemoval {
            bundle: EngineAxonBundleIndex::quant_from_usize_unchecked(index),
        };
        block_on_thread(engine.connectome_allocator.handle_edit(edit, &mut engine.connectome))
    };
    assert!(check_axon_bundle(0).is_err_and(|error| !error.is_connectome_corrupted()));
    assert_eq!(check_axon_bundle(1).unwrap().0, Some(AxonBundleRemovalRefusal::Missing));
}

#[test]
fn more_neurons_than_the_index_counts_are_refused() {
    let random = &mut Random(2);
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let big = legacy(legacy_properties(random), [250, 250, 1, 1], 0.0);
    add_area(&mut filler, 0, &big).unwrap();
    assert!(matches!(
        add_area(&mut filler, 1, &big),
        Err(S3FillingError::ExceedsIndexQuantization {
            what: "neurons",
            needed: 125_000,
            most: 65_535
        })
    ));
    add_area(&mut filler, 2, &plain_area(random)).unwrap();
    assert!(matches!(filler.finish().err(), Some(S3FillingError::ExceedsIndexQuantization { .. })));
}

type Change = fn(&mut NeuronModelEditableCorticalProperties<Legacy>);

/// `burst-cpu` has rules of its own for each of these, so an area with one would fire in another way here
const LEAKS_IT_CANT_RUN: [Change; 3] = [
    |new| new.cortical_properties.constant_leak = Potential::new(0.1),
    |new| new.cortical_properties.leak_coefficient = Potential::new(f32::NAN),
    |new| {
        let share = 0.5;
        new.cortical_properties.homeostat = Some(LeakHomeostatSettings {
            rule: LeakRule::Proportional,
            target: LeakTarget::Coefficient,
            set_point: LeakSetPoint::Area,
            silent_neurons: SilentNeurons::OneSided,
            target_firing_per_burst: share,
            rate_ema_tau_bursts: 10.0,
            gain: share,
            min: share,
            max: share,
            update_every_n_bursts: 1.0,
            arm_bursts: 1.0,
            arm_tau_bursts: None,
            min_target_firing_per_burst: share,
            leak_levels: share,
            counter_timeout_bursts: 1.0,
        })
    },
];

#[test]
fn an_area_with_a_leak_it_cant_run_is_refused() {
    let plain = legacy_properties(&mut Random(7));
    for change in LEAKS_IT_CANT_RUN {
        let mut leaking = plain.clone();
        change(&mut leaking);
        let mut filler = S3ConnectomeFiller::<Fiq>::default();
        let added = add_area(&mut filler, 0, &legacy(leaking, [4, 1, 1, 1], 0.0));
        assert_eq!(added.err(), Some(S3FillingError::UnsupportedLeakRegulation));
        assert_eq!(filler.finish().err(), Some(S3FillingError::UnsupportedLeakRegulation));
    }
}

#[test]
fn a_refused_edit_says_why() {
    let mut plain = legacy_properties(&mut Random(7));
    plain.universal_properties.is_psp_uniform = true;
    plain.cortical_properties.refractory_period = Period::new(0.0);
    plain.cortical_properties.snooze_period = Period::new(0.0);
    plain.cortical_properties.consecutive_fire_count_max = 0;
    plain.cortical_variance = NMFeagiLegacyDataCorticalVariance {
        firing_threshold_increment_x: Potential::QUANT_ZERO,
        firing_threshold_increment_y: Potential::QUANT_ZERO,
        firing_threshold_increment_z: Potential::QUANT_ZERO,
    };
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    add_area(&mut filler, 0, &legacy(plain.clone(), [4, 1, 1, 1], 0.0)).unwrap();
    let mut engine = S3Engine::new(filler.finish().unwrap(), 0, BurstEngineIndex(0)).unwrap();
    let mut edit = |index: usize, new_properties| {
        let edit = ConnectomeEditCorticalAreaProperties {
            engine_cortical_index: area(index),
            new_properties,
        };
        block_on_thread(engine.connectome_allocator.handle_edit(edit, &mut engine.connectome)).map(|_| ())
    };
    let of_legacy = |properties| NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties));
    let changes: [(Change, &str); 4] = [
        (|new| new.cortical_properties.refractory_period = Period::new(1.0), "rests of its neurons"),
        (|new| new.universal_properties.is_psp_uniform = false, "shared potentials"),
        (
            |new| new.cortical_properties.consecutive_fire_count_max = 3,
            "shorter memory of its fires",
        ),
        (
            |new| new.cortical_variance.firing_threshold_increment_x = Potential::new(0.1),
            "threshold per neuron",
        ),
    ];
    let leaks = LEAKS_IT_CANT_RUN.map(|leak| (leak, "a constant leak or one that tunes itself"));
    for (change, reason) in changes.into_iter().chain(leaks) {
        let mut new = plain.clone();
        change(&mut new);
        let error = edit(0, of_legacy(new)).unwrap_err();
        assert!(matches!(error, ConnectomeEditError::GeneralEngineFailure(_, false)), "{error:?}");
        assert!(error.to_string().contains(reason), "{error}");
    }
    let there_is_none = edit(1, of_legacy(plain.clone()));
    assert!(matches!(there_is_none, Err(ConnectomeEditError::InvalidCorticalAreaIndex(index)) if index == area(1)));
    let of_power = NeuronModelEditableCorticalProperties::<Power> {
        universal_properties: universal_properties(&mut Random(8)),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
    };
    let another_model = edit(0, NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(of_power)));
    assert!(matches!(another_model, Err(ConnectomeEditError::MismatchedNeuronModel(index)) if index == area(0)));
    assert!(edit(0, of_legacy(plain)).is_ok());

    let mut reset = |index| {
        let edit = ConnectomeEditAreaReset { area: area(index) };
        block_on_thread(engine.connectome_allocator.handle_edit(edit, &mut engine.connectome)).unwrap_err()
    };
    let error = reset(0);
    assert!(matches!(error, ConnectomeEditError::GeneralEngineFailure(_, false)), "{error:?}");
    assert!(error.to_string().contains("to rest yet"), "{error}");
    assert!(matches!(reset(1), ConnectomeEditError::InvalidCorticalAreaIndex(index) if index == area(1)));
}

#[test]
fn arrays_the_vector_unit_cant_read_are_refused() {
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    add_area(&mut filler, 0, &plain_area(&mut Random(3))).unwrap();
    let mut connectome = filler.finish().unwrap();
    let one_off = vec![Potential::QUANT_ZERO; 16].leak();
    let start = one_off.as_ptr().align_offset(16) + 1;
    connectome.neurons.potentials = &mut one_off[start..start + 4];
    assert_eq!(connectome.check(), Err(S3ConnectomeError::NotAligned));
}

/// Two areas of 4 neurons that fire above 4. Those of the first keep their charge, those of the second don't
fn one_area_keeps_its_charge(random: &mut Random) -> Both {
    let areas = [true, false].map(|is_accumulating_charge| {
        let mut properties = legacy_properties(random);
        properties.cortical_properties = NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::new(0.0),
            firing_threshold: Potential::new(4.0),
            leak_coefficient: Potential::QUANT_ZERO,
            firing_threshold_limit: Potential::QUANT_ZERO,
            excitability: Potential::new(1.0),
            consecutive_fire_count_max: 0,
            is_accumulating_charge,
            ..properties.cortical_properties
        };
        (legacy(properties, [4, 1, 1, 1], 0.0), 4)
    });
    Both::new(&areas, &[], 0)
}

fn signals(signals: &[(usize, f32)]) -> Vec<NeuronSignal<Fiq>> {
    let signal = |&(neuron, potential)| NeuronSignal {
        neuron: Neuron::quant_from_usize_unchecked(neuron),
        potential,
    };
    signals.iter().map(signal).collect()
}

/// A neuron that keeps its charge leaves out what adds up to less than nothing, not each signal below zero
#[test]
fn the_signals_of_a_neuron_add_up_before_they_are_judged() {
    let random = &mut Random(11);
    let mut both = one_area_keeps_its_charge(random);
    // Adds up to 2, to less than nothing and to nothing, and one without input
    both.input(0, &signals(&[(0, 5.0), (1, 1.0), (2, 0.5), (0, -3.0), (1, -2.0), (2, -0.5)]));
    let neurons = &both.s3.connectome.neurons;
    let held: Vec<f32> = neurons.potentials[..4].iter().map(|potential| potential.quant_to_f32()).collect();
    assert_eq!(held, [2.0, 0.0, 0.0, 0.0]);
    let got_input: Vec<usize> = neurons.got_input[0].neurons().collect();
    assert_eq!(got_input, [0, 1, 2]);

    let mut fires = 0;
    for burst in 0..5000 {
        for index in 0..2 {
            let of_this_burst: Vec<(usize, f32)> = (0..random.below(20))
                .map(|_| (random.below(4), random.pick(&[1.0, 0.3, 0.7, 0.1, 0.0, -0.1, -0.3, -0.7, -2.0])))
                .collect();
            both.input(index, &signals(&of_this_burst));
        }
        assert!(both.s3.connectome.neurons.sums.iter().all(|sum| *sum == Potential::QUANT_ZERO));
        both.compare_charges(&format!("before burst {burst}"));
        fires += both.burst(&format!("burst {burst}"));
    }
    assert!(fires > 500, "only {fires} fires");
}

/// Each call is judged by itself, so +5 and then -3 leave 5 in a neuron that keeps its charge
#[test]
fn two_calls_for_an_area_in_a_burst_are_judged_apart() {
    let mut both = one_area_keeps_its_charge(&mut Random(12));
    for index in 0..2 {
        both.input(index, &signals(&[(0, 5.0), (1, 1.0), (2, -3.0), (3, 1.0), (3, -2.0)]));
        both.input(index, &signals(&[(0, -3.0), (1, 1.0), (1, -0.5), (2, 5.0), (3, 0.25)]));
    }
    let held = |both: &Both, index| -> Vec<f32> {
        let neurons = &both.s3.connectome.neurons;
        let area = &neurons.table_cortical[area(index)];
        neurons.potentials[area.potentials()][..4]
            .iter()
            .map(|potential| potential.quant_to_f32())
            .collect()
    };
    assert_eq!(held(&both, 0), [5.0, 1.5, 5.0, 0.25]);
    assert_eq!(held(&both, 1), [2.0, 1.5, 2.0, -0.75]);
    both.compare_charges("after two calls");
    assert!(both.burst("the burst after two calls") > 0);
    both.compare_charges("after the burst");
}

/// Sums that leave the range of `f32`, or aren't a number, come to the same on both engines, whatever the order
#[test]
fn signals_at_the_limit_of_f32_count_as_on_burst_cpu() {
    const MAX: f32 = f32::MAX;
    const INFINITY: f32 = f32::INFINITY;
    let extremes = [
        MAX,
        -MAX,
        INFINITY,
        -INFINITY,
        f32::NAN,
        f32::MIN_POSITIVE,
        -f32::MIN_POSITIVE,
        1.0,
        -1.0,
        0.0,
    ];
    let random = &mut Random(13);
    let mut cases = vec![
        vec![MAX, MAX, -MAX],
        vec![MAX, -MAX, MAX],
        vec![-MAX, -MAX, MAX],
        vec![INFINITY, -INFINITY],
        vec![f32::NAN, 1.0],
    ];
    cases.extend((0..500).map(|_| (0..1 + random.below(5)).map(|_| random.pick(&extremes)).collect()));
    for case in cases {
        let mut both = one_area_keeps_its_charge(random);
        let of_a_neuron: Vec<(usize, f32)> = case.iter().map(|potential| (1, *potential)).collect();
        for call in 0..2 {
            for index in 0..2 {
                both.input(index, &signals(&of_a_neuron));
            }
            both.compare_charges(&format!("{case:?}, call {call}"));
        }
        for burst in 0..3 {
            both.burst(&format!("{case:?}, burst {burst}"));
            both.compare_charges(&format!("{case:?}, after burst {burst}"));
        }
        assert!(
            both.s3.connectome.neurons.sums.iter().all(|sum| *sum == Potential::QUANT_ZERO),
            "{case:?}"
        );
    }
}

#[test]
fn input_for_what_isnt_there_is_refused() {
    let areas = [(plain_area(&mut Random(4)), 4)];
    let mut both = Both::new(&areas, &[], 0);
    let signal = |neuron| NeuronSignal {
        neuron: Neuron::quant_from_usize_unchecked(neuron),
        potential: 1.0,
    };
    assert_eq!(both.s3.add_neuron_input(area(1), &[signal(0)]), Err(NeuronIoError::UnknownArea));
    assert_eq!(
        both.s3.add_neuron_input(area(0), &[signal(0), signal(4)]),
        Err(NeuronIoError::UnknownNeuron)
    );
    assert!(both.s3.connectome.neurons.got_input.iter().all(|got_input| got_input.is_empty()));
    assert_eq!(both.s3.for_each_fired_neuron(area(1), |_| {}), Err(NeuronIoError::UnknownArea));
}

//endregion
