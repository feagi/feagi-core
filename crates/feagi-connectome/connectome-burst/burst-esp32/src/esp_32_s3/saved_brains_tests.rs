//! Saves brains of the ESP32-S3 engine and loads them into memory of a fixed size, as the chip does. A loaded brain has to go on as
//! the saved one would without the signals it had in flight, and a damaged one has to be refused

use super::connectome::{Potential, S3Connectome, S3ConnectomeError, S3TableCorticalElement, NEURONS_PER_GROUP};
use super::engine::S3BurstEngine;
use super::memory_sizes::{S3MemorySizes, S3ModelMemorySizes, S3TooLittleMemory};
use super::neuron_block::NeuronMask;
use super::on_computer::S3ConnectomeFiller;
use super::saving::{S3ConnectomeMemory, S3LoadingError, S3NeuronModelMemory, S3SavingError, SAVED_VERSION};
use burst_basis::connectome_editing::{ConnectomeEditCorticalAreaProperties, ConnectomeEditError, ConnectomeEditHandler};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronSignal};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{
    ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum};
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

use super::test_brains::{add_area, add_mapping};
use heapless::Vec as FixedVec;

type Fiq = FeagiIndexQuantizationLow;
type Area = EngineCorticalIndex<<Fiq as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

const RUN_SEED: u64 = 7;
const SIZE: [usize; 4] = [7, 5, 1, 1];
const NEURONS: usize = 35;

//region A brain with something of everything

fn layout() -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(SIZE))
}

pub(super) fn power() -> NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>> {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::new(1.0),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
    };
    NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator)))
}

/// Rests, a limit of fires in a row, chance, a leak, and a potential that the synapses share. Has a threshold per neuron if
/// the threshold increases along x
pub(super) fn legacy(threshold_increment: f32, is_accumulating_charge: bool) -> NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>> {
    let potential = CorticalAreaNeuronPotential::new;
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: potential(2.0),
            is_psp_uniform: false,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(),
        cortical_properties: NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::new(1.0),
            firing_threshold: potential(1.0),
            leak_coefficient: potential(0.1),
            leak_variability: potential(0.0),
            postsynaptic_current: potential(0.0),
            postsynaptic_current_max: potential(0.0),
            degeneration: potential(0.0),
            firing_threshold_limit: potential(0.0),
            excitability: potential(0.7),
            consecutive_fire_count_max: 2,
            snooze_period: Period::new(3.0),
            is_accumulating_charge,
            constant_leak: potential(0.0),
            homeostat: None,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: potential(threshold_increment),
            firing_threshold_increment_y: potential(0.0),
            firing_threshold_increment_z: potential(0.0),
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal {
            refractory_countdown: Period::new(0.0),
        },
    };
    NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
        generator,
    )))
}

pub(super) fn brain() -> S3Connectome<Fiq> {
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let power = add_area(&mut filler, 0, &power()).unwrap();
    let first = add_area(&mut filler, 1, &legacy(0.25, true)).unwrap();
    let second = add_area(&mut filler, 2, &legacy(0.0, false)).unwrap();
    let mut connect = |source, destination, rule: ConnectivityRuleMapperEnum<Fiq>| {
        let generator: VoxelToVoxelSynaptogenesisGenerator<Fiq, _> = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(rule);
        let mapping = SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into();
        add_mapping(&mut filler, source, destination, mapping, SynapticDelay::SHORTEST).unwrap();
    };
    let to_the_right = |by: usize| ConnectivityRuleVectorElement {
        x: (true, QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(by)),
        y: (false, QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(0)),
        z: (false, QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(0)),
    };
    // Not in a row, so kept as lists. In this order each neuron gets its inputs from the first source to the last
    let another_and_itself = ConnectivityRuleVectorParameters(vec![to_the_right(2), to_the_right(0)]);
    connect(
        power,
        first,
        ConnectivityRuleMapperProjector::init_generator(layout(), layout(), ())
            .unwrap()
            .into_enum(),
    );
    connect(
        first,
        second,
        ConnectivityRuleMapperAllToAll::init_generator(layout(), layout(), ())
            .unwrap()
            .into_enum(),
    );
    connect(
        second,
        first,
        ConnectivityRuleMapperVector::init_generator(layout(), layout(), another_and_itself)
            .unwrap()
            .into_enum(),
    );
    let brain = filler.finish().unwrap();
    let bundles = &brain.axon_bundles;
    assert!(
        !bundles.rows.is_empty() && !bundles.list_destinations.is_empty(),
        "a kind of connection list isn't tested"
    );
    assert!(!brain.models.feagi_legacy_32_bit.variance.is_empty() && !brain.neurons.shares.is_empty());
    brain
}

//endregion

//region Memory and bytes

/// `value` where it stays, as a `static` of the firmware does
fn forever<V>(value: V) -> &'static mut V {
    &mut vec![value].leak()[0]
}

#[repr(align(16))]
struct Aligned([Potential; 240]);

/// Room for exactly the brain above, but for the axon bundles and their parts
fn memory() -> S3ConnectomeMemory<Fiq> {
    const POTENTIALS: usize = 3 * NEURONS.next_multiple_of(NEURONS_PER_GROUP);
    S3ConnectomeMemory {
        table_cortical: forever(FixedVec::<_, 3>::new()),
        exclusive_power_float_32: S3NeuronModelMemory {
            areas: forever(FixedVec::<_, 1>::new()),
            internal: forever(FixedVec::<_, 0>::new()),
            variance: forever(FixedVec::<_, 0>::new()),
        },
        feagi_legacy_32_bit: S3NeuronModelMemory {
            areas: forever(FixedVec::<_, 2>::new()),
            internal: forever(FixedVec::<_, { 2 * NEURONS }>::new()),
            variance: forever(FixedVec::<_, NEURONS>::new()),
        },
        // Not zeros, as after another brain
        potentials: &mut forever(Aligned([Potential::new(9.0); 240])).0[..2 * POTENTIALS],
        shares: forever(FixedVec::<_, { 2 * NEURONS }>::new()),
        spike_trains: forever(FixedVec::<_, { 2 * NEURONS }>::new()),
        masks: forever(FixedVec::<_, 18>::new()),
        table_axon_bundle: forever(FixedVec::<_, 8>::new()),
        parts: forever(FixedVec::<_, 64>::new()),
    }
}

/// `bytes`, starting so many behind a multiple of 8
fn in_flash(bytes: &[u8], behind: usize) -> &'static [u8] {
    let mut flash = vec![0xFF; bytes.len() + 16];
    let start = flash.as_ptr().align_offset(8) + behind;
    flash[start..start + bytes.len()].copy_from_slice(bytes);
    &flash.leak()[start..start + bytes.len()]
}

pub(super) fn save(brain: &S3Connectome<Fiq>) -> Vec<u8> {
    let mut bytes = vec![0; 1 << 16];
    let used = brain.save(&mut bytes).unwrap();
    bytes.truncate(used);
    bytes
}

fn load(bytes: &[u8]) -> Result<S3Connectome<Fiq>, S3LoadingError> {
    S3Connectome::load(in_flash(bytes, 0), memory())
}

/// With a length and a checksum that are right for what the bytes are now, so that the rest of loading has to find what is wrong
fn sealed(mut bytes: Vec<u8>) -> Vec<u8> {
    let length = bytes.len() as u32;
    bytes[8..12].copy_from_slice(&length.to_le_bytes());
    let checked: Vec<u8> = [&bytes[8..12], &bytes[16..]].concat();
    bytes[12..16].copy_from_slice(&crc32fast::hash(&checked).to_le_bytes());
    bytes
}

fn engine(brain: S3Connectome<Fiq>) -> Result<S3BurstEngine<Fiq>, S3ConnectomeError> {
    S3BurstEngine::new(brain, RUN_SEED, BurstEngineIndex(0))
}

/// Which neurons fire in each of the next bursts
fn run(engine: &mut S3BurstEngine<Fiq>, bursts: usize) -> Vec<Vec<usize>> {
    let areas = engine.connectome.neurons.table_cortical.len();
    (0..bursts)
        .map(|_| {
            engine.run_a_burst();
            let mut fired = vec![];
            for area in 0..areas {
                let index = Area::quant_from_usize_unchecked(area);
                engine
                    .for_each_fired_neuron(index, |neuron| fired.push(area * NEURONS + neuron.quant_to_usize()))
                    .unwrap();
            }
            fired
        })
        .collect()
}

//endregion

type LegacyProperties = NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit>;

/// Gives `area` the settings of the last area, with a change
fn edit(
    engine: &mut S3BurstEngine<Fiq>,
    engine_cortical_index: Area,
    change: impl FnOnce(&mut LegacyProperties),
) -> Result<(), ConnectomeEditError<Fiq>> {
    let last = engine.connectome.models.feagi_legacy_32_bit.areas.iter().last().unwrap();
    let mut new_properties = last.properties.clone();
    change(&mut new_properties.cortical_properties);
    let edit = ConnectomeEditCorticalAreaProperties {
        engine_cortical_index,
        new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(new_properties)),
    };
    block_on_thread(engine.connectome_allocator.handle_edit(edit, &mut engine.connectome)).map(|_| ())
}

/// Takes the signals in flight out of a running brain
fn forget_signals(brain: &mut S3Connectome<Fiq>) {
    let neurons = &mut brain.neurons;
    neurons.spike_trains.fill(0);
    neurons.fired.fill(NeuronMask::NONE);
    neurons.got_input.fill(NeuronMask::NONE);
    for (block, of_block) in neurons.table_cortical.iter().flat_map(|area| area.blocks_with_neurons()) {
        neurons.busy[block] = NeuronMask::first(of_block.len());
    }
}

#[test]
fn a_loaded_brain_goes_on_without_the_signals_in_flight() {
    let mut original = engine(brain()).unwrap();
    for bursts in [0, 1, 13, 40] {
        run(&mut original, bursts);
        let bytes = save(&original.connectome);
        let mut loaded = engine(load(&bytes).unwrap()).unwrap();
        assert_eq!(save(&loaded.connectome), bytes, "it doesn't hold the same");
        let [kept, was] = [&loaded.connectome.neurons, &original.connectome.neurons];
        assert_eq!(kept.potentials, was.potentials);
        assert!(kept.spike_trains.iter().all(|word| *word == 0));
        assert!(kept.fired.iter().chain(kept.got_input.iter()).all(|block| block.is_empty()));
        assert!(
            bursts == 0 || was.spike_trains.iter().any(|word| *word != 0),
            "there was nothing in flight"
        );
        // A brain that hasn't run has nothing in flight, so it has to go on as it is
        if bursts > 0 {
            forget_signals(&mut original.connectome);
        }
        // The original goes on too, so the next round starts later
        let expected = run(&mut original, 25);
        assert!(
            expected.iter().any(|fired| fired.iter().any(|neuron| *neuron >= NEURONS)),
            "nothing but Power fires"
        );
        assert_eq!(run(&mut loaded, 25), expected);
    }
}

/// What follows from the settings has to be that of the new ones, also what isn't in the file
#[test]
fn a_brain_saved_after_an_edit_fires_as_the_edited_one() {
    let area = Area::quant_from_usize_unchecked(2);
    let mut original = engine(brain()).unwrap();
    run(&mut original, 13);
    let before = save(&original.connectome);
    edit(&mut original, area, |properties| {
        properties.is_accumulating_charge = true;
        properties.firing_threshold = CorticalAreaNeuronPotential::new(0.5);
    })
    .unwrap();
    let after = save(&original.connectome);
    let mut loaded = engine(load(&after).unwrap()).unwrap();
    assert_eq!(save(&loaded.connectome), after, "it doesn't hold the same");
    forget_signals(&mut original.connectome);

    let run_with_input = |engine: &mut S3BurstEngine<Fiq>| -> Vec<_> {
        let signals: Vec<_> = (0..NEURONS)
            .map(|neuron| NeuronSignal {
                neuron: QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(neuron),
                potential: if neuron % 3 == 0 { -0.4 } else { 0.6 },
            })
            .collect();
        (0..25)
            .flat_map(|_| {
                engine.add_neuron_input(area, &signals).unwrap();
                run(engine, 1)
            })
            .collect()
    };
    let expected = run_with_input(&mut original);
    assert_eq!(run_with_input(&mut loaded), expected);
    assert_ne!(
        run_with_input(&mut engine(load(&before).unwrap()).unwrap()),
        expected,
        "the edit changes nothing"
    );
}

/// What `BurstEngine` passes on to, which only a chip has: it starts from a saved brain, runs it and changes it
#[test]
fn a_loaded_brain_runs_and_can_be_edited() {
    let mut original = engine(brain()).unwrap();
    let mut loaded = engine(load(&save(&original.connectome)).unwrap()).unwrap();
    assert_eq!(run(&mut loaded, 10), run(&mut original, 10));

    // An area whose neurons can't fire any more
    let area = Area::quant_from_usize_unchecked(2);
    let silent = |properties: &mut LegacyProperties| properties.firing_threshold = CorticalAreaNeuronPotential::new(1e9);
    assert!(edit(&mut loaded, area, silent).is_ok());
    assert!(run(&mut loaded, 20).iter().flatten().all(|neuron| *neuron < 2 * NEURONS));
    let unknown = edit(&mut loaded, Area::quant_from_usize_unchecked(3), silent);
    assert!(matches!(unknown, Err(ConnectomeEditError::InvalidCorticalAreaIndex(_))));
}

#[test]
fn saving_says_when_there_is_too_little_room() {
    let brain = brain();
    let bytes = save(&brain);
    let mut room = vec![0; bytes.len()];
    assert_eq!(brain.save(&mut room), Ok(bytes.len()));
    assert_eq!(room, bytes);
    for less in (0..bytes.len()).step_by(7).chain([bytes.len() - 1]) {
        assert_eq!(brain.save(&mut room[..less]), Err(S3SavingError::DoesntFit(less)));
    }
}

#[test]
fn what_is_no_saved_brain_is_refused() {
    let bytes = save(&brain());
    let refused = |bytes: &[u8]| load(bytes).err();
    assert_eq!(refused(&[]), Some(S3LoadingError::NotASavedBrain));
    assert_eq!(refused(&[0xFF; 4096]), Some(S3LoadingError::NotASavedBrain), "erased flash");
    assert_eq!(refused(&bytes[..7]), Some(S3LoadingError::NotASavedBrain), "the name without a version");
    for version in [0, SAVED_VERSION - 1, SAVED_VERSION + 1, u8::MAX] {
        let mut other_version = bytes.clone();
        other_version[7] = version;
        let error = S3LoadingError::AnotherVersion {
            saved: version,
            here: SAVED_VERSION,
        };
        assert_eq!(refused(&other_version), Some(error));
    }
    // The first number behind the mark, the length and the checksum is the size of an index
    let mut other_indexes = bytes.clone();
    other_indexes[16] = 4;
    let other_indexes = sealed(other_indexes);
    assert!(matches!(refused(&other_indexes), Some(S3LoadingError::AnotherIndexQuantization { .. })));
    assert_eq!(S3Connectome::load(in_flash(&bytes, 4), memory()).err(), Some(S3LoadingError::NotAligned));
    // Whatever is behind it doesn't matter, as the place for it in flash is larger
    let mut longer = bytes.clone();
    longer.extend([0xFF; 100]);
    assert_eq!(refused(&longer), None);
    // But its length has to be right
    for wrong in [bytes.len() - 4, bytes.len() + 4] {
        longer[8..12].copy_from_slice(&(wrong as u32).to_le_bytes());
        assert_eq!(refused(&longer), Some(S3LoadingError::Damaged));
    }
}

#[test]
fn every_shorter_one_is_refused() {
    let bytes = save(&brain());
    for length in 8..bytes.len() {
        assert_eq!(load(&bytes[..length]).err(), Some(S3LoadingError::Damaged), "the first {length} bytes");
        // Also if it says that this is all of it
        if length >= 16 {
            let shorter = sealed(bytes[..length].to_vec());
            assert_eq!(
                load(&shorter).err(),
                Some(S3LoadingError::Damaged),
                "the first {length} bytes as a whole brain"
            );
        }
    }
}

#[test]
fn one_that_is_too_big_is_refused_with_its_sizes() {
    let bytes = in_flash(&save(&brain()), 0);
    let refused = |change: fn(&mut S3ConnectomeMemory<Fiq>)| {
        let mut memory = memory();
        change(&mut memory);
        match S3Connectome::load(bytes, memory).err() {
            Some(S3LoadingError::DoesntFit(S3TooLittleMemory { what, needed, available })) => {
                assert!(needed > available);
                what
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(refused(|m| m.table_cortical = forever(FixedVec::<_, 2>::new())), "cortical areas");
    assert_eq!(
        refused(|m| m.exclusive_power_float_32.areas = forever(FixedVec::<_, 0>::new())),
        "cortical areas of the Power model"
    );
    assert_eq!(
        refused(|m| m.feagi_legacy_32_bit.areas = forever(FixedVec::<_, 1>::new())),
        "cortical areas of the FEAGI legacy model"
    );
    assert_eq!(
        refused(|m| m.feagi_legacy_32_bit.internal = forever(FixedVec::<_, 69>::new())),
        "neurons that can rest"
    );
    assert_eq!(
        refused(|m| m.feagi_legacy_32_bit.variance = forever(FixedVec::<_, 34>::new())),
        "neurons with a threshold of their own"
    );
    assert_eq!(refused(|m| m.potentials = &mut []), "neurons");
    assert_eq!(
        refused(|m| m.shares = forever(FixedVec::<_, 69>::new())),
        "neurons that share their potential"
    );
    assert_eq!(refused(|m| m.spike_trains = forever(FixedVec::<_, 69>::new())), "words of spike trains");
    assert_eq!(refused(|m| m.masks = forever(FixedVec::<_, 17>::new())), "blocks of neurons");
    assert_eq!(refused(|m| m.table_axon_bundle = forever(FixedVec::<_, 2>::new())), "mappings");
    assert_eq!(refused(|m| m.parts = forever(FixedVec::<_, 0>::new())), "parts of mappings");
}

/// What a computer needs to know before it gives a brain to a chip
#[test]
fn all_that_doesnt_fit_is_known_before_loading() {
    let needed = brain().memory_sizes();
    let mut room = memory().sizes();
    assert_eq!(needed.too_much_for(&room).count(), 0);
    assert_eq!(needed.too_much_for(&needed).count(), 0);
    room.cortical_areas = 2;
    room.feagi_legacy_32_bit.neurons_with_internal = 0;
    room.axon_bundles = 1;
    let too_much: Vec<_> = needed
        .too_much_for(&room)
        .map(|S3TooLittleMemory { what, needed, available }| (what, needed, available))
        .collect();
    assert_eq!(
        too_much,
        [
            ("cortical areas", 3, 2),
            ("neurons that can rest", 2 * NEURONS as u32, 0),
            ("mappings", 3, 1)
        ]
    );
}

/// Two areas that share memory would change each other's neurons
#[test]
fn areas_that_overlap_are_refused() {
    type Change = fn(&mut S3TableCorticalElement<Fiq>, &S3TableCorticalElement<Fiq>);
    let changes: [Change; 4] = [
        |area, before| area.first_potential = before.first_potential,
        |area, before| area.first_block = before.first_block,
        |area, before| area.first_spike_train_word = before.first_spike_train_word,
        |area, before| area.first_share = before.first_share,
    ];
    for (case, change) in changes.iter().enumerate() {
        let mut brain = brain();
        assert_eq!(brain.check(), Ok(()));
        let (before, last) = brain.neurons.table_cortical.store_mut().split_at_mut(2);
        change(&mut last[0], &before[1]);
        assert_eq!(brain.check(), Err(S3ConnectomeError::AreaOutOfBounds(2)), "case {case}");
    }
}

/// A program that knows more settings could have saved it
#[test]
fn a_brain_with_settings_it_cant_run_is_refused() {
    let mut brain = brain();
    let areas = brain.models.feagi_legacy_32_bit.areas.store_mut();
    let last = areas.last_mut().unwrap();
    last.properties.cortical_properties.constant_leak = CorticalAreaNeuronPotential::new(0.5);
    let index = last.cortical_index.quant_to_usize();
    assert_eq!(brain.check(), Err(S3ConnectomeError::UnsupportedSettings(index)));
    let loaded = load(&save(&brain)).unwrap();
    assert_eq!(engine(loaded).err(), Some(S3ConnectomeError::UnsupportedSettings(index)));
}

/// Else a program with less room of a kind that is new would seem to have enough
#[test]
fn room_of_an_unknown_kind_is_refused() {
    use serde::de::value::{Error, MapDeserializer};
    use serde::Deserialize;
    let told = || MapDeserializer::<_, Error>::new([("synapses_that_learn", 1u32)].into_iter());
    let reasons = [
        S3MemorySizes::deserialize(told()).unwrap_err(),
        S3ModelMemorySizes::deserialize(told()).unwrap_err(),
    ];
    for reason in reasons {
        assert!(reason.to_string().starts_with("unknown field"), "{reason}");
    }
}

/// Damaged brains, each with every byte by itself first, then several at once
fn damaged(bytes: &[u8]) -> impl Iterator<Item = Vec<u8>> + use<'_> {
    let mut random = 1u64;
    let mut below = move |n: usize| {
        random = random.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        ((random >> 33) % n as u64) as usize
    };
    let cases = if cfg!(debug_assertions) { 6_000 } else { 60_000 };
    (0..cases).map(move |case| {
        let mut damaged = bytes.to_vec();
        if case < bytes.len() {
            damaged[case] ^= 1 << below(8);
        } else {
            (0..1 + below(4)).for_each(|_| damaged[below(bytes.len())] = below(256) as u8);
        }
        damaged
    })
}

#[test]
fn every_damaged_one_is_refused() {
    let mut original = engine(brain()).unwrap();
    run(&mut original, 20);
    let bytes = save(&original.connectome);
    // Some bytes were drawn as they were
    for damaged in damaged(&bytes).filter(|damaged| *damaged != bytes) {
        assert!(load(&damaged).is_err());
    }
}

/// Also if the checksum is right for them, so whatever wrote them: loading them and running what was accepted never fails in a burst
#[test]
fn wrong_ones_with_a_right_checksum_are_refused_or_run() {
    let mut original = engine(brain()).unwrap();
    run(&mut original, 20);
    let bytes = save(&original.connectome);
    let (mut refused_when_loading, mut refused_by_the_check, mut ran) = (0, 0, 0);
    for damaged in damaged(&bytes) {
        match load(&sealed(damaged)).map(engine) {
            Err(_) => refused_when_loading += 1,
            Ok(Err(_)) => refused_by_the_check += 1,
            Ok(Ok(mut engine)) => {
                run(&mut engine, 4);
                ran += 1;
            }
        }
    }
    println!("{refused_when_loading} refused when loading, {refused_by_the_check} by the check, {ran} ran");
    assert!(refused_when_loading.min(refused_by_the_check).min(ran) > 50);
}
