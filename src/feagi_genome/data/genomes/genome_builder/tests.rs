//! Tests of memory areas and memory inputs in the genome builder: what it refuses, and what it makes
//! of a twin. Its helpers are shared with the tests of the genome file

use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use super::*;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRegulationError, LeakRegulationSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::feagi_genome::basis::cortical_area::processing::memory::{CSTProcessingMemory, CSTProcessingMemoryNMEnum};
use crate::feagi_genome::basis::cortical_area::processing::CTProcessingEnum;
use crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM;
use crate::basis::collections::spatial::integer_signed::SignedIntegerSpatial;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::feagi_connectome::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisByGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::MemoryCounters;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataNeuronInternal,
};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeError;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierDataAxonBundleProperties, V2VMultiplier};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{PlasticityMode, SMV2VPlasticPropertiesError};
use serde::Serialize;
use std::collections::HashSet;

pub(in crate::feagi_genome) type Fiq = FeagiIndexQuantizationLegacy;
pub(in crate::feagi_genome) type MemoryModel = NMFeagiLegacyMemoryQuantStandard32Bit;
pub(in crate::feagi_genome) type MemoryGenerator = NeurogenesisGeneratorUniformDefault<Fiq, MemoryModel>;

pub(in crate::feagi_genome) fn meta(name: &str) -> GenomeObjectMetadata {
    GenomeObjectMetadata::new(name.to_string(), format!("About {name}"))
}

/// An ID of the subtype, from a number
pub(in crate::feagi_genome) fn id_of<CST: CorticalSubType>(number: u16) -> CorticalIdentifier {
    let [low, high] = number.to_le_bytes();
    CorticalIdentifier::try_new_id_from_bytes::<CST>([low, high, 3, 4, 5, 9]).unwrap()
}

pub(in crate::feagi_genome) fn linear(slots: usize) -> NeuronLayoutLinear<Fiq> {
    NeuronLayoutLinear::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(slots))
}

/// A builder with a root region and one inner region
pub(in crate::feagi_genome) fn builder_with_region() -> (GenomeBuilder<Fiq>, BrainRegionID) {
    let mut builder = GenomeBuilder::<Fiq>::init_void(meta("Root"), TargetFrequency::new_from_frequency(30.0).unwrap(), BrainRegionIDBuilder::default());
    let root = *builder.get_root_region_id();
    let region = builder.add_brain_region(meta("Inner"), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
    (builder, region)
}

/// The generator a new memory area gets, with the given number of slots
pub(in crate::feagi_genome) fn memory_generator(slots: usize) -> MemoryGenerator {
    let mut generator = <MemoryModel as CorticalSubTypeNM<CSTProcessingMemory>>::spawn_neurogenesis_generator::<
        Fiq,
        <CSTProcessingMemory as CorticalSubType>::NeuronLayoutDefault<Fiq>,
    >();
    generator.neuron_layout = linear(slots);
    generator
}

fn memory_neurogenesis(generator: MemoryGenerator) -> CorticalTypedStorageOrGenerator<Fiq> {
    let wrapped = <MemoryModel as CorticalSubTypeNM<CSTProcessingMemory>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<Fiq>>(generator);
    CSTProcessingMemory::new_spawning_request::<Fiq, NMNeurogenesisGeneratorTag<Fiq>>(wrapped, ()).export_internal_neurogenesis()
}

pub(in crate::feagi_genome) fn add_memory_area(builder: &mut GenomeBuilder<Fiq>, region: BrainRegionID, number: u16, generator: MemoryGenerator) -> Result<CorticalIdentifier, GenomeBuilderError> {
    builder.add_cortical_area_with_neurogenesis_and_specific_id(
        meta(&format!("Memory {number}")),
        Default::default(),
        region,
        id_of::<CSTProcessingMemory>(number),
        memory_neurogenesis(generator),
    )
}

/// An Interconnect area of the legacy neuron model with the given size and 3D position
pub(in crate::feagi_genome) fn add_interconnect(
    builder: &mut GenomeBuilder<Fiq>,
    region: BrainRegionID,
    name: &str,
    number: u16,
    dimensions: [usize; 3],
    position_3d: [i64; 3],
) -> CorticalIdentifier {
    let mut generator = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator::<
        Fiq,
        <CSTProcessingInterconnect as CorticalSubType>::NeuronLayoutDefault<Fiq>,
    >();
    generator.neuron_layout = NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
        dimensions[0],
        dimensions[1],
        dimensions[2],
        1,
    ]));
    let wrapped = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<Fiq>>(generator);
    let neurogenesis = CSTProcessingInterconnect::new_spawning_request::<Fiq, NMNeurogenesisGeneratorTag<Fiq>>(wrapped, ()).export_internal_neurogenesis();
    builder
        .add_cortical_area_with_neurogenesis_and_specific_id(
            meta(name),
            GenomeObjectPositioning {
                position_2d: SignedIntegerSpatial::new_from_array_const([number as i64, -(number as i64)]),
                position_3d: SignedIntegerSpatial::new_from_array_const(position_3d),
            },
            region,
            id_of::<CSTProcessingInterconnect>(number),
            neurogenesis,
        )
        .unwrap()
}

/// A brain saved while the totals were `u64` loads unchanged: postcard writes a whole number the same way at both widths
#[test]
fn counters_saved_with_wider_totals_load_unchanged() {
    #[derive(Serialize)]
    struct Before(u32, u32, u32, u32, u32, u32, u32, u64, u64, u64, u64);
    let saved = postcard::to_allocvec(&Before(1, 2, 3, 4, 5, 6, 7, 8, 9, 300, u64::from(u32::MAX))).unwrap();
    let counters: MemoryCounters<u32> = postcard::from_bytes(&saved).unwrap();
    assert_eq!((counters.evicted, counters.no_room, counters.blocked, counters.matched), (8, 9, 300, u32::MAX));
    assert_eq!(postcard::to_allocvec(&counters).unwrap(), saved);
}

/// Counters that are none of their defaults, which can only be made through what they save as
pub(in crate::feagi_genome) fn counters_not_default() -> MemoryCounters<u32> {
    #[derive(Serialize)]
    struct Mirror(u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32);
    let bytes = postcard::to_allocvec(&Mirror(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11)).unwrap();
    let counters: MemoryCounters<u32> = postcard::from_bytes(&bytes).unwrap();
    assert_ne!(counters, MemoryCounters::default());
    counters
}

/// The internal data of a memory neuron that is not that of a slot without a neuron
pub(in crate::feagi_genome) fn neuron_not_default() -> NMFeagiLegacyMemoryDataNeuronInternal<MemoryModel> {
    let mut neuron = NMFeagiLegacyMemoryDataNeuronInternal::<MemoryModel>::default();
    neuron.memory.due_fires = 0b10;
    assert_ne!(neuron, NMFeagiLegacyMemoryDataNeuronInternal::default());
    neuron
}

/// A memory area generator holding what a genome does not: counters, a switched on learning freeze,
/// and neuron data
pub(in crate::feagi_genome) fn memory_generator_with_memories(slots: usize) -> MemoryGenerator {
    let mut generator = memory_generator(slots);
    generator.cortical_internal = NMFeagiLegacyMemoryDataCorticalInternal::new(counters_not_default(), true);
    generator.neuron_internal = neuron_not_default();
    generator
}

/// The generator of a memory area of a builder
fn generator_of(builder: &GenomeBuilder<Fiq>, id: &CorticalIdentifier) -> MemoryGenerator {
    let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(method)))) =
        &builder.cortical_areas[id].neurogenesis
    else {
        panic!("not a memory area")
    };
    match method {
        NeurogenesisStorageOrGenerator::Generator(generator) => generator.clone(),
        NeurogenesisStorageOrGenerator::Storage(_) => panic!("not a generator"),
    }
}

/// The name of the variant of an error
fn variant_name(error: &GenomeBuilderError) -> String {
    format!("{error:?}").split('(').next().unwrap().to_string()
}

//region Memory Areas

#[test]
fn a_memory_area_with_no_slots_or_too_many_is_refused() {
    let (mut builder, region) = builder_with_region();
    let refused = |result: Result<CorticalIdentifier, GenomeBuilderError>| result.unwrap_err();
    assert!(matches!(refused(add_memory_area(&mut builder, region, 1, memory_generator(0))), GenomeBuilderError::MemoryAreaHasNoSlots(id) if id == id_of::<CSTProcessingMemory>(1)));
    assert!(matches!(
        refused(add_memory_area(&mut builder, region, 2, memory_generator(u32::MAX as usize))),
        GenomeBuilderError::MemoryAreaHasTooManySlots(_)
    ));
    // Nothing was added by the refusals, and the ends of what is allowed are
    assert!(builder.cortical_areas.is_empty());
    add_memory_area(&mut builder, region, 1, memory_generator(1)).unwrap();
    add_memory_area(&mut builder, region, 2, memory_generator(u32::MAX as usize - 1)).unwrap();
}

#[test]
fn a_memory_area_with_a_potential_that_is_not_finite_is_refused() {
    let (mut builder, region) = builder_with_region();
    let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    let changes: [fn(&mut MemoryGenerator, f32); 4] = [
        |generator, value| generator.universal_properties.cortical_level_psp = CorticalAreaNeuronPotential::new(value),
        |generator, value| generator.cortical_properties.pattern_firing_potential = CorticalAreaNeuronPotential::new(value),
        |generator, value| generator.cortical_properties.recall_threshold = CorticalAreaNeuronPotential::new(value),
        |generator, value| generator.cortical_properties.recall_threshold_limit = CorticalAreaNeuronPotential::new(value),
    ];
    for change in changes {
        for value in bad {
            let mut generator = memory_generator(10);
            change(&mut generator, value);
            let error = add_memory_area(&mut builder, region, 1, generator).unwrap_err();
            assert!(matches!(error, GenomeBuilderError::MemoryAreaPotentialNotFinite(_)), "{error:?}");
        }
    }
    assert!(builder.cortical_areas.is_empty());
    add_memory_area(&mut builder, region, 1, memory_generator(10)).unwrap();
}

#[test]
fn a_memory_area_that_comes_as_a_generator_loses_its_memories_by_every_way_of_adding_it() {
    let (mut builder, region) = builder_with_region();
    let default = memory_generator(10);

    // By specific ID
    let by_id = add_memory_area(&mut builder, region, 1, memory_generator_with_memories(10)).unwrap();
    // By a spawning request
    let request = CSTProcessingMemory::new_spawning_request::<Fiq, NMNeurogenesisGeneratorTag<Fiq>>(
        <MemoryModel as CorticalSubTypeNM<CSTProcessingMemory>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<Fiq>>(memory_generator_with_memories(10)),
        (),
    );
    let by_request = builder.add_cortical_area_with_spawning_request(meta("By request"), Default::default(), region, request).unwrap();
    // By typed parameters
    let by_parameters = builder
        .add_cortical_area_with_typed_parameters::<CSTProcessingMemory>(
            meta("By parameters"),
            Default::default(),
            region,
            (),
            CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
                memory_generator_with_memories(10),
            ))),
        )
        .unwrap();

    for id in [by_id, by_request, by_parameters] {
        let added = generator_of(&builder, &id);
        assert_eq!(added.cortical_internal, default.cortical_internal, "the counters and the learning switch");
        assert!(!added.cortical_internal.is_learning_frozen);
        assert_eq!(added.cortical_internal.counters, MemoryCounters::default());
        assert_eq!(added.neuron_internal, default.neuron_internal, "the neuron data");
        // Everything that is a setting stays
        assert_eq!(format!("{:?}", added.cortical_properties), format!("{:?}", default.cortical_properties));
    }
}

#[test]
fn a_memory_area_with_stored_neuron_data_keeps_all_of_it() {
    let (mut builder, region) = builder_with_region();
    let default = memory_generator(3);
    let internal = NMFeagiLegacyMemoryDataCorticalInternal::<MemoryModel>::new(counters_not_default(), true);
    let storage = NeurogenesisByStorage::<Fiq, MemoryModel>::new(
        linear(3),
        default.universal_properties.clone(),
        default.cortical_properties.clone(),
        internal.clone(),
        default.cortical_variance.clone(),
        vec![neuron_not_default(), NMFeagiLegacyMemoryDataNeuronInternal::default(), neuron_not_default()],
        default.start_data(),
    );
    let neurogenesis = CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(
        NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage)),
    )));
    let id = builder
        .add_cortical_area_with_neurogenesis_and_specific_id(meta("Stored"), Default::default(), region, id_of::<CSTProcessingMemory>(1), neurogenesis)
        .unwrap();
    let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(
        NeurogenesisStorageOrGenerator::Storage(kept),
    )))) = &builder.cortical_areas[&id].neurogenesis
    else {
        panic!("the storage was not kept")
    };
    assert_eq!(*kept.get_model_cortical_internal(), internal);
    assert!(kept.get_model_cortical_internal().is_learning_frozen);
}

#[test]
fn a_memory_area_is_not_allowed_in_the_root_region() {
    let (mut builder, _) = builder_with_region();
    let root = *builder.get_root_region_id();
    let error = add_memory_area(&mut builder, root, 1, memory_generator(10)).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::DisallowedRegionForCorticalArea(..)));
}

#[test]
fn power_is_allowed_in_the_root_region_only() {
    let (mut builder, region) = builder_with_region();
    let root = *builder.get_root_region_id();
    let power = || CSTFoundationPower::new_default_spawning_request_for::<Fiq, NMExclusivePowerQuantFloat32>(());
    let error = builder.add_cortical_area_with_spawning_request(meta("Power"), Default::default(), region, power()).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::DisallowedRegionForCorticalArea(..)), "{error}");
    builder.add_cortical_area_with_spawning_request(meta("Power"), Default::default(), root, power()).unwrap();
}

//endregion

//region Memory Inputs

/// A genome of a few areas, and every refusal of `add_memory_input` for them in turn, one by one
struct Areas {
    builder: GenomeBuilder<Fiq>,
    region: BrainRegionID,
    /// Three areas of one size, a smaller one, two memory areas, and a number that is no area
    a: CorticalIdentifier,
    b: CorticalIdentifier,
    t: CorticalIdentifier,
    small: CorticalIdentifier,
    m1: CorticalIdentifier,
    m2: CorticalIdentifier,
    missing: CorticalIdentifier,
}

fn areas() -> Areas {
    let (mut builder, region) = builder_with_region();
    let a = add_interconnect(&mut builder, region, "A", 1, [4, 3, 2], [0, 0, 0]);
    let b = add_interconnect(&mut builder, region, "B", 2, [4, 3, 2], [10, 0, 0]);
    let t = add_interconnect(&mut builder, region, "T", 3, [4, 3, 2], [20, 0, 0]);
    let small = add_interconnect(&mut builder, region, "Small", 4, [2, 2, 1], [30, 0, 0]);
    let m1 = add_memory_area(&mut builder, region, 1, memory_generator(64)).unwrap();
    let m2 = add_memory_area(&mut builder, region, 2, memory_generator(64)).unwrap();
    Areas { builder, region, a, b, t, small, m1, m2, missing: id_of::<CSTProcessingInterconnect>(60_000) }
}

/// Every refusal of `add_memory_input` once, in the order they are tried, each from a builder that holds what the one before added
fn refusals() -> Vec<GenomeBuilderError> {
    let Areas { mut builder, a, b, t, small, m1, m2, missing, .. } = areas();
    let mut errors = Vec::new();
    let mut refuse = |builder: &mut GenomeBuilder<Fiq>, source, memory, twin| {
        let before = builder.memory_inputs.len();
        errors.push(builder.add_memory_input(source, memory, twin).unwrap_err());
        assert_eq!(builder.memory_inputs.len(), before, "a refusal added an input");
    };
    refuse(&mut builder, missing, m1, None);
    refuse(&mut builder, a, missing, None);
    refuse(&mut builder, a, b, None); // not a memory area
    refuse(&mut builder, m1, m1, None); // its own source
    builder.add_memory_input(a, m1, None).unwrap();
    refuse(&mut builder, a, m1, None); // twice
    refuse(&mut builder, a, m1, Some(t)); // twice, with a twin
    builder.add_memory_input(m2, m1, None).unwrap(); // from a memory area, which is allowed
    refuse(&mut builder, m2, m1, Some(t)); // already an input
    refuse(&mut builder, m1, m2, Some(t)); // a twin of what a memory area saw in a memory area
    refuse(&mut builder, b, m1, Some(missing));
    refuse(&mut builder, b, m1, Some(m2)); // a twin that is a memory area
    refuse(&mut builder, b, m1, Some(b)); // the twin is the source
    refuse(&mut builder, b, m1, Some(small)); // another size
    builder.add_memory_input(b, m1, Some(t)).unwrap();
    refuse(&mut builder, a, m2, Some(t)); // a twin already
    errors
}

#[test]
fn every_refusal_of_a_memory_input_is_its_own_error() {
    let Areas { a, b, t, small, m1, m2, missing, .. } = areas();
    let errors = refusals();
    let wanted = [
        "MissingCorticalID",
        "MissingCorticalID",
        "MemoryInputDestinationNotMemory",
        "MemoryInputIsOwnSource",
        "MemoryInputExists",
        "MemoryInputExists",
        "MemoryInputExists",
        "MemoryReplaySourceIsMemory",
        "MissingCorticalID",
        "MemoryReplayTwinNotInterconnect",
        "MemoryReplayTwinIsSource",
        "MemoryReplayTwinLayoutDiffers",
        "MemoryReplayTwinTaken",
    ];
    let names: Vec<String> = errors.iter().map(variant_name).collect();
    assert_eq!(names, wanted, "{errors:?}");
    // The errors hold the IDs of the areas they are about, and nothing else
    assert!(matches!(errors[0], GenomeBuilderError::MissingCorticalID(id) if id == missing));
    assert!(matches!(errors[2], GenomeBuilderError::MemoryInputDestinationNotMemory(id) if id == b));
    assert!(matches!(errors[3], GenomeBuilderError::MemoryInputIsOwnSource(id) if id == m1));
    assert!(matches!(errors[4], GenomeBuilderError::MemoryInputExists(source, memory) if source == a && memory == m1));
    assert!(matches!(errors[7], GenomeBuilderError::MemoryReplaySourceIsMemory(id) if id == m1));
    assert!(matches!(errors[9], GenomeBuilderError::MemoryReplayTwinNotInterconnect(id) if id == m2));
    assert!(matches!(errors[10], GenomeBuilderError::MemoryReplayTwinIsSource(id) if id == b));
    assert!(matches!(errors[11], GenomeBuilderError::MemoryReplayTwinLayoutDiffers(source, twin) if source == b && twin == small));
    assert!(matches!(errors[12], GenomeBuilderError::MemoryReplayTwinTaken(id) if id == t));
}

#[test]
fn a_memory_area_has_at_most_256_twins() {
    let (mut builder, region) = builder_with_region();
    let memory = add_memory_area(&mut builder, region, 1, memory_generator(64)).unwrap();
    let other = add_memory_area(&mut builder, region, 2, memory_generator(64)).unwrap();
    for number in 0..MOST_REPLAY_TWINS as u16 {
        let source = add_interconnect(&mut builder, region, "Source", 2 * number, [1, 1, 1], [0, 0, 0]);
        let twin = add_interconnect(&mut builder, region, "Twin", 2 * number + 1, [1, 1, 1], [0, 0, 0]);
        builder.add_memory_input(source, memory, Some(twin)).unwrap();
    }
    let number = MOST_REPLAY_TWINS as u16;
    let source = add_interconnect(&mut builder, region, "Source", 2 * number, [1, 1, 1], [0, 0, 0]);
    let twin = add_interconnect(&mut builder, region, "Twin", 2 * number + 1, [1, 1, 1], [0, 0, 0]);
    let error = builder.add_memory_input(source, memory, Some(twin)).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::MemoryReplayTooManyTwins(id) if id == memory), "{error:?}");
    // Another memory area has room, and the 257th input of the first one has no twin
    builder.add_memory_input(source, other, Some(twin)).unwrap();
    builder.add_memory_input(source, memory, None).unwrap();
}

/// Every refusal of the engine about memory has the refusal of the builder that comes first. The match has no catch-all, so a refusal added to
/// the engine does not compile until it is named here. The refusals that are in no way about memory are named too
#[test]
fn every_refusal_of_the_engine_about_memory_has_a_builder_error_that_comes_first() {
    fn builder_error_before(error: &ConnectomeReshapeError<Fiq>) -> Option<&'static str> {
        use ConnectomeReshapeError as Error;
        match error {
            Error::UnknownFailure | Error::NeuronModelNotRunnable | Error::InvalidCorticalAreaIndex(_) | Error::ExceedsIndexQuantization | Error::InvalidSynaptogenesis | Error::TooManySynapses => None,
            Error::ReadOutBundleMissing(_) | Error::ReadOutRangeOutsideBundle(_) => None,
            // Genomes hold no modulators yet
            Error::ModulationListUnknownModulator(_)
            | Error::ModulationUnknownMapping(_)
            | Error::ModulationUnknownLearnedMapping(..)
            | Error::ModulationUnknownPrevious(_)
            | Error::ModulationPreviousNamedTwice(_)
            | Error::ModulationNeuronModelHasNone(_)
            | Error::ModulationTargetListIsNone
            | Error::ModulationTargetListDoesNotFit
            | Error::ModulationTargetNamedTwice
            | Error::MemoriesForgetAreaNotMemory(_) => None,
            Error::MappingSourceIsMemory(_) => Some("MappingSourceIsMemory"),
            Error::LearnedMappingSourceNotMemory(_) => Some("LearnedMappingSourceNotMemory"),
            Error::LearnedMappingNotAssociative => Some("LearnedMappingNotAssociative"),
            Error::LearnedMappingSettingsRefused(_) => Some("LearnedMappingSettingsRefused"),
            Error::LearnedMappingExists => Some("LearnedMappingExists"),
            // A builder only adds
            Error::CorticalAreaStillConnected(_)
            | Error::MemoryInputMissing(_)
            | Error::LearnedMappingMissing
            | Error::LearnedMappingHasModulatorList
            | Error::RemoveAxonBundleMissing(_)
            | Error::RemoveAxonBundleHasMappingList(_)
            | Error::RemoveAxonBundleNamedTwice(_)
            | Error::PlasticityReplaceBundleMissing(_)
            | Error::PlasticityReplaceBundleNotPlastic(_)
            | Error::PlasticityReplaceInvalidSettings(..) => None,
            // A builder puts no saved links back
            Error::LearnedLinkOutsideArea(_) | Error::LearnedLinksOverLimit | Error::LearnedLinkNamedTwice => None,
            // A builder never resizes or gives another temporal depth, and has no memory limit of its own
            Error::TemporalDepthAreaNotMemory(_)
            | Error::TemporalDepthForgetsMemories(_)
            | Error::ResizeOtherNeuronModel(_)
            | Error::ResizeMemoryArea(_)
            | Error::ResizeInvalidNeurogenesis(_)
            | Error::ResizeTooManyNeurons(_)
            | Error::WouldExceedMemory { .. } => None,
            Error::MemoryInputDestinationNotMemory(_) => Some("MemoryInputDestinationNotMemory"),
            Error::MemoryInputIsOwnSource(_) => Some("MemoryInputIsOwnSource"),
            Error::MemoryInputExists => Some("MemoryInputExists"),
            // A twin is part of its input, and the input is checked first. A record holds no twin without it
            Error::MemoryReplayAreaNotMemory(_) => Some("MemoryInputDestinationNotMemory"),
            // The twin can't be named without its input, as it is a part of the record of the input
            Error::MemoryReplaySourceNotInput(_) => Some(BY_CONSTRUCTION),
            Error::MemoryReplaySourceIsMemory(_) => Some("MemoryReplaySourceIsMemory"),
            // A twin must be an Interconnect area, which a memory area is not
            Error::MemoryReplayTwinIsMemory(_) => Some("MemoryReplayTwinNotInterconnect"),
            Error::MemoryReplayTwinIsSource(_) => Some("MemoryReplayTwinIsSource"),
            Error::MemoryReplayTwinLayoutDiffers => Some("MemoryReplayTwinLayoutDiffers"),
            Error::MemoryReplayTwinTaken(_) => Some("MemoryReplayTwinTaken"),
            Error::MemoryReplayTooManyTwins => Some("MemoryReplayTooManyTwins"),
        }
    }
    const BY_CONSTRUCTION: &str = "by construction";

    let engine_errors: Vec<ConnectomeReshapeError<Fiq>> = {
        use ConnectomeReshapeError as Error;
        let index = |n| crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex::quant_from_usize_unchecked(n);
        vec![
            Error::UnknownFailure,
            Error::InvalidCorticalAreaIndex(index(0)),
            Error::ExceedsIndexQuantization,
            Error::InvalidSynaptogenesis,
            Error::TooManySynapses,
            Error::MemoryInputDestinationNotMemory(index(0)),
            Error::MemoryInputIsOwnSource(index(0)),
            Error::MemoryInputExists,
            Error::MemoryReplayAreaNotMemory(index(0)),
            Error::MemoryReplaySourceNotInput(index(0)),
            Error::MemoryReplaySourceIsMemory(index(0)),
            Error::MemoryReplayTwinIsMemory(index(0)),
            Error::MemoryReplayTwinIsSource(index(0)),
            Error::MemoryReplayTwinLayoutDiffers,
            Error::MemoryReplayTwinTaken(index(0)),
            Error::MemoryReplayTooManyTwins,
            Error::MappingSourceIsMemory(index(0)),
            Error::LearnedMappingSourceNotMemory(index(0)),
            Error::LearnedMappingNotAssociative,
            Error::LearnedMappingSettingsRefused(SMV2VPlasticPropertiesError::InvalidStartWeight(-1.0)),
            Error::LearnedMappingExists,
        ]
    };

    // What the builder refused in the tests above, and the one it refuses for too many twins
    let mut refused: HashSet<String> = refusals().iter().map(variant_name).collect();
    refused.insert("MemoryReplayTooManyTwins".to_string()); // `a_memory_area_has_at_most_256_twins`
    refused.extend(leak_refusals().iter().map(variant_name));
    refused.extend(learned_refusals().iter().map(variant_name));
    refused.insert("MappingSourceIsMemory".to_string()); // `a_voxel_mapping_out_of_a_memory_area_is_refused_with_its_own_error`
    for error in &engine_errors {
        if let Some(name) = builder_error_before(error) {
            assert!(name == BY_CONSTRUCTION || refused.contains(name), "no test makes the builder refuse with {name} for {error:?}");
        }
    }
}

#[test]
fn a_voxel_mapping_to_or_from_a_memory_area_is_refused() {
    let Areas { mut builder, a, b, m1, .. } = areas();
    let rule = ConnectivityRuleIdentifier::AllToAll;
    let layout = || NeuronLayoutVoxel::<Fiq>::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([4, 3, 2, 1]));
    let synaptogenesis = || {
        let mapper = ConnectivityRuleMapperEnumForTest::spawn(layout(), layout());
        let generator = VoxelToVoxelSynaptogenesisGenerator::new(
            mapper,
            VoxelToVoxelSynaptogenesisGeneratorParameters {
                axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::new(1.0) },
                axon_bundle_internal: (),
                axon_bundle_scratch: (),
                axon_bundle_variance: (),
            },
        );
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()))
    };
    let error = builder.add_cortical_mapping_entry_voxel_to_voxel(a, m1, rule, synaptogenesis(), None, SynapticDelay::SHORTEST).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::LinearAreaInVoxelMapping(id) if id == m1), "{error:?}");
    // Out of a memory area is its own refusal: a memory area sends through learned mappings only
    let error = builder.add_cortical_mapping_entry_voxel_to_voxel(m1, b, rule, synaptogenesis(), None, SynapticDelay::SHORTEST).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::MappingSourceIsMemory(id) if id == m1), "{error:?}");
    assert!(builder.mappings_voxel_to_voxel.is_empty());
    // The same mapping between areas with voxels is fine
    builder.add_cortical_mapping_entry_voxel_to_voxel(a, b, rule, synaptogenesis(), None, SynapticDelay::SHORTEST).unwrap();
}

/// An all to all mapper between two layouts
struct ConnectivityRuleMapperEnumForTest;

impl ConnectivityRuleMapperEnumForTest {
    fn spawn(source: NeuronLayoutVoxel<Fiq>, destination: NeuronLayoutVoxel<Fiq>) -> crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum<Fiq> {
        use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
        use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
        ConnectivityRuleMapperAllToAll::init_generator(source, destination, ()).unwrap().into_enum()
    }
}

//endregion

//region Learned Mappings

/// The settings of a learned mapping that the rule takes, with `is_associative` on
fn associative() -> SMV2VPlasticDataAxonBundleProperties {
    SMV2VPlasticDataAxonBundleProperties {
        start_weight: 1.5,
        is_inhibitory: false,
        mode: PlasticityMode::CoFiring,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(4).unwrap(),
            constant: 2,
            ltp_multiplier: 3,
            ltd_multiplier: 1,
            learning_rate: 0.5,
            trace_decay_bursts: 6,
            max_weight: Some(9.0),
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: true,
        },
    }
}

/// Every refusal of `add_learned_mapping` once, in the order they are tried, each from a builder that holds what the ones before added
fn learned_refusals() -> Vec<GenomeBuilderError> {
    let Areas { mut builder, a, small, m1, m2, missing, .. } = areas();
    let mut errors = Vec::new();
    let mut refuse = |builder: &mut GenomeBuilder<Fiq>, source, destination, properties: SMV2VPlasticDataAxonBundleProperties| {
        let before = builder.learned_mappings.len();
        errors.push(builder.add_learned_mapping(source, destination, properties, SynapticDelay::SHORTEST, None).unwrap_err());
        assert_eq!(builder.learned_mappings.len(), before, "a refusal added a mapping");
    };
    refuse(&mut builder, missing, small, associative()); // an unknown source
    refuse(&mut builder, m1, missing, associative()); // an unknown destination
    refuse(&mut builder, a, small, associative()); // not from a memory area
    builder.add_learned_mapping(m1, small, associative(), SynapticDelay::SHORTEST, None).unwrap();
    refuse(&mut builder, m1, small, associative()); // twice
    let mut plain = associative();
    plain.rule.is_associative = false;
    refuse(&mut builder, m1, a, plain.clone()); // not associative
    refuse(&mut builder, m1, m2, SMV2VPlasticDataAxonBundleProperties { start_weight: -1.0, ..associative() }); // a start weight the rule refuses
    let mut slow = associative();
    slow.rule.learning_rate = 0.0;
    refuse(&mut builder, m1, m2, slow); // a learning rate the rule refuses
    errors
}

#[test]
fn every_refusal_of_a_learned_mapping_is_its_own_error_that_holds_ids_only() {
    let Areas { a, small, m1, m2, missing, .. } = areas();
    let errors = learned_refusals();
    let names: Vec<String> = errors.iter().map(variant_name).collect();
    assert_eq!(
        names,
        [
            "MissingCorticalID",
            "MissingCorticalID",
            "LearnedMappingSourceNotMemory",
            "LearnedMappingExists",
            "LearnedMappingNotAssociative",
            "LearnedMappingSettingsRefused",
            "LearnedMappingSettingsRefused",
        ],
        "{errors:?}"
    );
    assert!(matches!(errors[0], GenomeBuilderError::MissingCorticalID(id) if id == missing));
    assert!(matches!(errors[1], GenomeBuilderError::MissingCorticalID(id) if id == missing));
    assert!(matches!(errors[2], GenomeBuilderError::LearnedMappingSourceNotMemory(id) if id == a));
    assert!(matches!(errors[3], GenomeBuilderError::LearnedMappingExists(source, destination) if source == m1 && destination == small));
    assert!(matches!(errors[4], GenomeBuilderError::LearnedMappingNotAssociative(source, destination) if source == m1 && destination == a));
    assert!(matches!(errors[5], GenomeBuilderError::LearnedMappingSettingsRefused(source, destination, SMV2VPlasticPropertiesError::InvalidStartWeight(_)) if source == m1 && destination == m2));
    assert!(matches!(errors[6], GenomeBuilderError::LearnedMappingSettingsRefused(_, _, SMV2VPlasticPropertiesError::Rule(_))));
}

#[test]
fn a_learned_mapping_is_kept_as_given_and_a_memory_area_may_map_to_itself_and_to_another() {
    let Areas { mut builder, a, small, m1, m2, .. } = areas();
    let properties = associative();
    for (destination, delay, most) in [(small, 1, None), (m2, 3, NonZeroU32::new(5)), (m1, 255, NonZeroU32::new(u32::MAX)), (a, 2, NonZeroU32::new(1))] {
        builder.add_learned_mapping(m1, destination, properties.clone(), SynapticDelay::new(delay).unwrap(), most).unwrap();
    }
    // The other direction is another pair
    builder.add_learned_mapping(m2, m1, properties.clone(), SynapticDelay::SHORTEST, None).unwrap();
    assert_eq!(builder.learned_mappings.len(), 5);
    let kept = &builder.learned_mappings[&CorticalMappingLearnedMappingIdentifier { source: m1, destination: m2 }];
    assert_eq!((kept.properties.clone(), kept.delay.bursts(), kept.most_links), (properties, 3, NonZeroU32::new(5)));
    // The storage holds them too
    assert_eq!(builder.export_as_storage_genome_lite().get_learned_mappings().len(), 5);
}

#[test]
fn a_voxel_mapping_out_of_a_memory_area_is_refused_with_its_own_error() {
    let Areas { mut builder, a, m1, m2, .. } = areas();
    let rule = ConnectivityRuleIdentifier::AllToAll;
    let layout = || NeuronLayoutVoxel::<Fiq>::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([4, 3, 2, 1]));
    let synaptogenesis = || {
        let mapper = ConnectivityRuleMapperEnumForTest::spawn(layout(), layout());
        let generator = VoxelToVoxelSynaptogenesisGenerator::new(
            mapper,
            VoxelToVoxelSynaptogenesisGeneratorParameters {
                axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::new(1.0) },
                axon_bundle_internal: (),
                axon_bundle_scratch: (),
                axon_bundle_variance: (),
            },
        );
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()))
    };
    for destination in [a, m2, m1] {
        let error = builder.add_cortical_mapping_entry_voxel_to_voxel(m1, destination, rule, synaptogenesis(), None, SynapticDelay::SHORTEST).unwrap_err();
        assert!(matches!(error, GenomeBuilderError::MappingSourceIsMemory(id) if id == m1), "{error:?}");
    }
    assert!(builder.mappings_voxel_to_voxel.is_empty());
}

//endregion

//region New Twin

fn twin_areas() -> (GenomeBuilder<Fiq>, BrainRegionID, BrainRegionID, CorticalIdentifier, CorticalIdentifier) {
    let (mut builder, region) = builder_with_region();
    let other_region = builder.add_brain_region(meta("Other"), Default::default(), *builder.get_root_region_id(), BrainRegionIDBuilder::default()).unwrap();
    let source = add_interconnect(&mut builder, region, "Source One", 1, [6, 3, 2], [10, 20, 30]);
    let memory = add_memory_area(&mut builder, other_region, 1, memory_generator(64)).unwrap();
    (builder, region, other_region, source, memory)
}

#[test]
fn a_new_twin_has_the_settings_name_place_region_and_size_of_its_source() {
    let (mut builder, region, other_region, source, memory) = twin_areas();
    let twin_id = id_of::<CSTProcessingInterconnect>(2);
    assert_eq!(builder.add_memory_input_with_new_twin(source, memory, twin_id).unwrap(), twin_id);

    let (source_area, twin) = (&builder.cortical_areas[&source], &builder.cortical_areas[&twin_id]);
    assert_eq!(twin.metadata.name, "Source_One_twin");
    // To the right of the source: its x, its width of 6, and a quarter of it rounded up, which is 2
    assert_eq!(twin.positioning.position_3d.as_slice(), &[10 + 6 + 2, 20, 30]);
    assert_eq!(twin.positioning.position_2d, source_area.positioning.position_2d);
    // The region of the source, not that of the memory area
    assert_eq!(twin.parent_region, region);
    assert_ne!(twin.parent_region, other_region);
    // The same settings and size
    assert_eq!(format!("{:?}", twin.neurogenesis), format!("{:?}", source_area.neurogenesis));
    assert!(is_same_layout(&twin.neurogenesis.get_layout_cortical_context::<Fiq>(), &source_area.neurogenesis.get_layout_cortical_context::<Fiq>()));
    // And the input holds it
    assert_eq!(builder.memory_inputs[&CorticalMappingMemoryInputIdentifier { source, memory }].twin, Some(twin_id));
}

#[test]
fn the_gap_to_a_new_twin_is_a_quarter_of_the_width_rounded_up() {
    for (width, gap) in [(1usize, 1i64), (4, 1), (5, 2), (8, 2), (10, 3)] {
        let (mut builder, region) = builder_with_region();
        let source = add_interconnect(&mut builder, region, "S", 1, [width, 1, 1], [0, 0, 0]);
        let memory = add_memory_area(&mut builder, region, 1, memory_generator(8)).unwrap();
        let twin = builder.add_memory_input_with_new_twin(source, memory, id_of::<CSTProcessingInterconnect>(2)).unwrap();
        assert_eq!(builder.cortical_areas[&twin].positioning.position_3d.as_slice()[0], width as i64 + gap, "width {width}");
    }
}

#[test]
fn nothing_is_added_when_a_new_twin_is_refused() {
    let (mut builder, _, _, source, memory) = twin_areas();
    let twin_id = id_of::<CSTProcessingInterconnect>(2);
    let memory_region = builder.cortical_areas[&memory].parent_region;
    let other_memory = add_memory_area(&mut builder, memory_region, 2, memory_generator(8)).unwrap();
    builder.add_memory_input(source, memory, None).unwrap();
    let state = |builder: &GenomeBuilder<Fiq>| (builder.cortical_areas.len(), builder.memory_inputs.len());
    let before = state(&builder);

    // The input exists already: the twin was made, and goes again
    let error = builder.add_memory_input_with_new_twin(source, memory, twin_id).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::MemoryInputExists(..)), "{error:?}");
    assert_eq!(state(&builder), before);
    // A memory area as the source, and as the destination being no memory area
    let error = builder.add_memory_input_with_new_twin(memory, other_memory, twin_id).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::NewTwinSourceNotInterconnect(id) if id == memory), "{error:?}");
    let error = builder.add_memory_input_with_new_twin(source, source, twin_id).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::MemoryInputDestinationNotMemory(id) if id == source), "{error:?}");
    // A twin ID of a memory area, which is no ID of an Interconnect area, and one that is in use
    let error = builder.add_memory_input_with_new_twin(source, other_memory, id_of::<CSTProcessingMemory>(9)).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::MismatchedCorticalIDType(_)), "{error:?}");
    let error = builder.add_memory_input_with_new_twin(source, other_memory, source).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::CollidingCorticalID(_)), "{error:?}");
    // Areas that are not in the genome
    let missing = id_of::<CSTProcessingInterconnect>(60_000);
    assert!(matches!(builder.add_memory_input_with_new_twin(missing, memory, twin_id).unwrap_err(), GenomeBuilderError::MissingCorticalID(_)));
    assert!(matches!(builder.add_memory_input_with_new_twin(source, missing, twin_id).unwrap_err(), GenomeBuilderError::MissingCorticalID(_)));
    assert_eq!(state(&builder), before);

    // After all that the twin can be made
    builder.add_memory_input_with_new_twin(source, other_memory, twin_id).unwrap();
    assert_eq!(state(&builder), (before.0 + 1, before.1 + 1));
}

#[test]
fn a_random_twin_id_is_not_needed() {
    // The twin ID is given, as the converter knows it. This is only to show an ID of the right kind can come from the same place IDs always come from
    let id = CSTProcessingInterconnect::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(()).roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD).unwrap();
    assert!(CSTProcessingInterconnect::owns_cortical_identifier(&id));
}

//endregion

//region Leak

/// One refusal of each kind that `set_area_leak` has about a leak
fn leak_refusals() -> [GenomeBuilderError; 2] {
    let Areas { mut builder, a, m1, .. } = areas();
    [builder.set_area_leak(a, constant_leak(-1.0)).unwrap_err(), builder.set_area_leak(m1, constant_leak(0.5)).unwrap_err()]
}

fn constant_leak(constant_leak: f32) -> LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit> {
    LeakRegulationSettings { constant_leak, homeostat: None }
}

#[test]
fn a_leak_is_held_as_given_and_none_if_it_does_nothing() {
    let (mut builder, region) = builder_with_region();
    let area = add_interconnect(&mut builder, region, "A", 1, [2, 2, 1], [0, 0, 0]);
    assert_eq!(builder.cortical_areas[&area].get_leak(), None);
    builder.set_area_leak(area, constant_leak(0.5)).unwrap();
    assert_eq!(builder.cortical_areas[&area].get_leak(), Some(constant_leak(0.5)));
    builder.set_area_leak(area, constant_leak(0.0)).unwrap();
    assert_eq!(builder.cortical_areas[&area].get_leak(), None);
}

#[test]
fn a_leak_share_that_is_not_finite_is_refused_for_an_area_without_other_leak() {
    let (mut builder, region) = builder_with_region();
    let plain = add_interconnect(&mut builder, region, "A", 1, [2, 2, 1], [0, 0, 0]);
    for (number, share) in [(2, f32::NAN), (3, f32::INFINITY), (4, f32::NEG_INFINITY)] {
        let neurogenesis = &builder.cortical_areas[&plain].neurogenesis;
        let properties = neurogenesis.copy_neurogenesis_as_generator::<Fiq>().copy_editable_cortical_properties();
        let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(mut properties)) = properties else { panic!("a legacy area") };
        properties.cortical_properties.leak_coefficient = CorticalAreaNeuronPotential::new(share);
        let neurogenesis = neurogenesis.with_editable_cortical_properties(NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties))).unwrap();
        let id = id_of::<CSTProcessingInterconnect>(number);
        let error = builder.add_cortical_area_with_neurogenesis_and_specific_id(meta("Bad"), Default::default(), region, id, neurogenesis).unwrap_err();
        assert!(matches!(error, GenomeBuilderError::LeakRefused(area, LeakRegulationError::BaseNotValid) if area == id), "{error}");
        assert!(!builder.cortical_areas.contains_key(&id), "nothing is added");
    }
}

#[test]
fn a_leak_that_is_not_valid_is_refused_and_changes_nothing() {
    let (mut builder, region) = builder_with_region();
    let area = add_interconnect(&mut builder, region, "A", 1, [2, 2, 1], [0, 0, 0]);
    builder.set_area_leak(area, constant_leak(0.5)).unwrap();
    for bad in [-1.0, f32::NAN] {
        let error = builder.set_area_leak(area, constant_leak(bad)).unwrap_err();
        assert!(matches!(error, GenomeBuilderError::LeakRefused(id, LeakRegulationError::BaseNotValid) if id == area), "{error}");
    }
    let settings = LeakHomeostatSettings {
        rule: LeakRule::Counter,
        target: LeakTarget::Current,
        set_point: LeakSetPoint::Area,
        silent_neurons: SilentNeurons::OneSided,
        target_firing_per_burst: 0.1,
        rate_ema_tau_bursts: 10.0,
        gain: 1.0,
        min: 0.0,
        max: 1.0,
        update_every_n_bursts: 1.0,
        arm_bursts: 1.0,
        arm_tau_bursts: None,
        min_target_firing_per_burst: 0.0,
        leak_levels: 1.0,
        counter_timeout_bursts: 1.0,
    };
    let error = builder.set_area_leak(area, LeakRegulationSettings { constant_leak: 0.0, homeostat: Some(settings) }).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::LeakRefused(_, LeakRegulationError::LevelsNotWhole)), "{error}");
    assert_eq!(builder.cortical_areas[&area].get_leak(), Some(constant_leak(0.5)));

    let missing = id_of::<CSTProcessingInterconnect>(77);
    assert!(matches!(builder.set_area_leak(missing, constant_leak(0.5)), Err(GenomeBuilderError::MissingCorticalID(id)) if id == missing));
    let memory = add_memory_area(&mut builder, region, 2, memory_generator(100)).unwrap();
    assert!(matches!(builder.set_area_leak(memory, constant_leak(0.5)), Err(GenomeBuilderError::LeakNotOfThisNeuronModel(id)) if id == memory));
}

#[test]
fn a_twin_that_is_made_has_the_leak_of_its_source() {
    let (mut builder, region) = builder_with_region();
    let source = add_interconnect(&mut builder, region, "A", 1, [2, 2, 1], [0, 0, 0]);
    let memory = add_memory_area(&mut builder, region, 2, memory_generator(100)).unwrap();
    builder.set_area_leak(source, constant_leak(0.5)).unwrap();
    let twin = builder.add_memory_input_with_new_twin(source, memory, id_of::<CSTProcessingInterconnect>(3)).unwrap();
    assert_eq!(builder.cortical_areas[&twin].get_leak(), Some(constant_leak(0.5)));
}

//endregion
