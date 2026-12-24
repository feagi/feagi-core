//! Runs random brains on the engine of the ESP32-S3 and on `burst-cpu`, burst by burst with the same input and edits. The same
//! neurons have to fire, with the same charge

use super::connectome::{S3Connectome, S3ConnectomeError, S3SynapsesShape};
use super::engine::S3BurstEngine;
use super::neuron_block::NeuronMask;
use super::on_computer::{S3ConnectomeFiller, S3FillingError};
use super::saving::{S3ConnectomeMemory, S3NeuronModelMemory};
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{
    AxonBundleRemovalRefusal, ConnectomeEditCheckAxonBundleRemoval, ConnectomeEditCheckRemovals, ConnectomeEditCorticalAreaProperties,
    ConnectomeEditHandler, CorticalAreaRemovalRefusal,
};
use burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronIoError, NeuronSignal};
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32 as Power;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit as Legacy;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{
    ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{
    ConnectivityRuleMapperPattern, ConnectivityRulePatternPair, ConnectivityRulePatternParameters, PatternElementValue,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::randomizer::{
    ConnectivityRuleMapperRandomizer, ConnectivityRuleRandomizerParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{
    ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{
    all_to_all::ConnectivityRuleMapperAllToAll, first_to_last::ConnectivityRuleMapperFirstToLast, last_to_first::ConnectivityRuleMapperLastToFirst,
    projector::ConnectivityRuleMapperProjector, rotator_z::ConnectivityRuleMapperRotatorZ, sweeper::ConnectivityRuleMapperSweeper,
    tile::ConnectivityRuleMapperTile, transpose_xy::ConnectivityRuleMapperTransposeXY, transpose_xz::ConnectivityRuleMapperTransposeXZ,
    transpose_yz::ConnectivityRuleMapperTransposeYZ, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
};
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use heapless::Vec as FixedVec;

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
const BURSTS: usize = 40;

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

/// Up to 100 neurons, now and then with several in a voxel
fn dimensions(random: &mut Random) -> [usize; 4] {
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
    NM: connectome_basis::neuron_models::model_basis::NeuronModel<MembranePotentialQuant = f32>,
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
    match random.below(14) {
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
        12 => {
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

fn mapping(rule: ConnectivityRuleMapperEnum<Fiq>, multiplier: f32) -> Mapping {
    let parameters = VoxelToVoxelSynaptogenesisGeneratorParameters {
        axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties {
            multiplier: V2VMultiplier::new(multiplier),
        },
        axon_bundle_internal: (),
        axon_bundle_scratch: (),
        axon_bundle_variance: (),
    };
    let synaptogenesis = VoxelToVoxelSynaptogenesisGenerator::<Fiq, Multiplier>::new(rule, parameters);
    SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into()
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
    fn new(areas: &[(Neurogenesis, usize)], mappings: &[(usize, usize, ConnectivityRuleMapperEnum<Fiq>, f32)], run_seed: u64) -> Self {
        let parameters = CPURayonBurstEngineInitParameters {
            run_seed,
            ..Default::default()
        };
        let engine_index = BurstEngineIndex(run_seed as u8 % 3);
        let mut cpu = block_on_thread(<CpuEngine as BurstEngine<Fiq, ()>>::init_burst_engine(parameters, engine_index, ())).unwrap();
        let mut filler = S3ConnectomeFiller::<Fiq>::default();
        for (neurogenesis, _) in areas {
            filler.add_cortical_area(neurogenesis).unwrap();
            let add = ConnectomeReshapeStepCorticalAreaAdd {
                cortical_area_neurogenesis: neurogenesis.clone(),
            };
            assert!(block_on_thread(cpu.run_connectome_edit(add.into())).is_ok());
        }
        for (source, destination, rule, multiplier) in mappings {
            let (source_index, destination_index) = (area(*source), area(*destination));
            filler
                .add_mapping(
                    source_index,
                    destination_index,
                    &mapping(rule.clone(), *multiplier),
                    SynapticDelay::SHORTEST,
                )
                .unwrap();
            let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
                source_index,
                destination_index,
                synaptogenesis: mapping(rule.clone(), *multiplier),
                delay: SynapticDelay::SHORTEST,
            };
            assert!(block_on_thread(cpu.run_connectome_edit(add.into())).is_ok());
        }
        let connectome = filler.finish();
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
        let memory = S3ConnectomeMemory {
            table_cortical: forever(FixedVec::<_, 8>::new()),
            exclusive_power_float_32: S3NeuronModelMemory {
                areas: forever(FixedVec::<_, 8>::new()),
                internal: forever(FixedVec::<_, 0>::new()),
                variance: forever(FixedVec::<_, 0>::new()),
            },
            feagi_legacy_32_bit: S3NeuronModelMemory {
                areas: forever(FixedVec::<_, 8>::new()),
                internal: forever(FixedVec::<_, 1024>::new()),
                variance: forever(FixedVec::<_, 1024>::new()),
            },
            potentials: &mut forever(Aligned([Potential::new(9.0); 2048])).0,
            shares: forever(FixedVec::<_, 1024>::new()),
            spike_trains: forever(FixedVec::<_, 4096>::new()),
            masks: forever(FixedVec::<_, 128>::new()),
            table_axon_bundle: forever(FixedVec::<_, 16>::new()),
            parts: forever(FixedVec::<_, 1024>::new()),
        };
        let connectome = S3Connectome::load(in_flash, memory).unwrap();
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
            assert!(!error.is_connectome_corrupted());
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
}

#[test]
fn random_brains_fire_as_on_burst_cpu() {
    let only = std::env::var("CASE").ok().map(|case| case.parse::<u32>().unwrap());
    let mut seen = Seen::default();
    for case in only.map_or(0..CASES, |case| case..case + 1) {
        let random = &mut Random(0xB2A1_u64 ^ u64::from(case).wrapping_mul(0xD6E8_FEB8_6659_FD93));
        let sizes: Vec<[usize; 4]> = (0..1 + random.below(6)).map(|_| dimensions(random)).collect();
        let mut is_legacy = vec![];
        let areas: Vec<(Neurogenesis, usize)> = sizes
            .iter()
            .map(|size| {
                is_legacy.push(random.chance(75));
                let neurogenesis = if is_legacy[is_legacy.len() - 1] {
                    let properties = legacy_properties(random);
                    legacy(properties, *size, random.pick(&[0.0, 0.0, 0.0, 2.0]))
                } else {
                    power(universal_properties(random), *size)
                };
                (neurogenesis, size.iter().product())
            })
            .collect();
        let mut mappings = vec![];
        for _ in 0..random.below(11) {
            let (source, destination) = (random.below(areas.len()), random.below(areas.len()));
            if let Some(rule) = connectivity_rule(random, sizes[source], sizes[destination]) {
                let multiplier = random.pick(&[1.0, 1.0, 0.5, 0.1, 0.7, -0.3, -1.0, 0.0]);
                mappings.push((source, destination, rule, multiplier));
            }
        }
        let run_seed = random.next();
        let mut both = Both::new(&areas, &mappings, run_seed);
        seen.count_shapes(&both.s3);

        if case % 20 == 0 {
            both.save_and_load(run_seed);
        }
        for burst in 0..BURSTS {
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
                if is_legacy[index] && random.chance(4) {
                    let is_done = both.edit(index, &legacy_properties(random));
                    seen.edits += usize::from(is_done);
                    seen.refused_edits += usize::from(!is_done);
                }
            }
            let neurons = &both.s3.connectome.neurons;
            let blocks = neurons.busy.iter().zip(neurons.got_input.iter());
            seen.passed_over_blocks += blocks.filter(|(busy, got_input)| (**busy | **got_input) == NeuronMask::NONE).count();
            seen.fires += both.burst(&format!("case {case}, burst {burst}"));
        }
        let sums = &both.s3.connectome.neurons.sums;
        assert!(sums.iter().all(|sum| *sum == Potential::QUANT_ZERO), "case {case}: a sum is left over");
    }
    println!("{seen:?}");
    if only.is_none() {
        seen.check();
    }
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
        ];
        assert!(counts.iter().all(|count| *count >= 50), "{self:?}");
    }
}

//region What it refuses

fn plain_area(random: &mut Random) -> Neurogenesis {
    legacy(legacy_properties(random), [4, 1, 1, 1], 0.0)
}

#[test]
fn a_mapping_it_cant_run_is_refused_and_leaves_the_rest_as_it_was() {
    let random = &mut Random(1);
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let first = filler.add_cortical_area(&plain_area(random)).unwrap();
    let rule = |to| {
        ConnectivityRuleMapperAllToAll::init_generator(layout([4, 1, 1, 1]), layout(to), ())
            .unwrap()
            .into_enum()
    };
    let fits = mapping(rule([4, 1, 1, 1]), 1.0);
    let late = SynapticDelay::new(2).unwrap();
    assert_eq!(filler.add_mapping(first, first, &fits, late), Err(S3FillingError::UnsupportedDelay));
    assert_eq!(
        filler.add_mapping(first, area(1), &fits, SynapticDelay::SHORTEST),
        Err(S3FillingError::UnknownCorticalArea)
    );
    let too_big = mapping(rule([5, 1, 1, 1]), 1.0);
    assert_eq!(
        filler.add_mapping(first, first, &too_big, SynapticDelay::SHORTEST),
        Err(S3FillingError::MismatchedCorticalAreaSize)
    );
    assert_eq!(filler.add_mapping(first, first, &fits, SynapticDelay::SHORTEST), Ok(()));
    let connectome = filler.finish();
    assert_eq!(connectome.check(), Ok(()));
    assert_eq!(connectome.axon_bundles.table_axon_bundle.len(), 1);
}

/// To answer that nothing refuses the removal would mean that the engine would do it
#[test]
fn it_never_says_that_it_would_remove_something() {
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let there = filler.add_cortical_area(&plain_area(&mut Random(5))).unwrap();
    let rule = ConnectivityRuleMapperAllToAll::init_generator(layout([4, 1, 1, 1]), layout([4, 1, 1, 1]), ()).unwrap();
    filler
        .add_mapping(there, there, &mapping(rule.into_enum(), 1.0), SynapticDelay::SHORTEST)
        .unwrap();
    let mut engine = S3Engine::new(filler.finish(), 0, BurstEngineIndex(0)).unwrap();

    let mut check_area = |area| {
        let edit = ConnectomeEditCheckRemovals { area };
        block_on_thread(engine.connectome_allocator.handle_edit(edit, &mut engine.connectome))
    };
    assert!(check_area(there).is_err_and(|error| !error.is_connectome_corrupted()));
    assert_eq!(check_area(area(1)).unwrap().0, Some(CorticalAreaRemovalRefusal::AreaMissing));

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
    filler.add_cortical_area(&big).unwrap();
    assert!(matches!(
        filler.add_cortical_area(&big),
        Err(S3FillingError::ExceedsIndexQuantization {
            what: "neurons",
            needed: 125_000,
            most: 65_535
        })
    ));
    filler.add_cortical_area(&plain_area(random)).unwrap();
    assert_eq!(filler.finish().check(), Ok(()));
}

#[test]
fn arrays_the_vector_unit_cant_read_are_refused() {
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    filler.add_cortical_area(&plain_area(&mut Random(3))).unwrap();
    let mut connectome = filler.finish();
    let one_off = vec![Potential::QUANT_ZERO; 16].leak();
    let start = one_off.as_ptr().align_offset(16) + 1;
    connectome.neurons.potentials = &mut one_off[start..start + 4];
    assert_eq!(connectome.check(), Err(S3ConnectomeError::NotAligned));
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
