//! Genome file tests: a made up genome of every kind, a stored file that must keep loading, and damaged files. Run with overflow checks.

use super::*;
use crate::feagi_genome::basis::brain_region::BrainRegionAncestryID;
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM, SizedVoxelLayoutDefault};
use crate::feagi_genome::basis::cortical_unit::{AreaCoding, Frames, MotorUnit, Placement, SensorUnit, Unit, UnitArea, UnitAreaRole, ValueCount};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{
    ConnectivityRuleMapperUserDefined, ConnectivityRuleMappingInnateAllToAll, ConnectivityRuleMappingInnateProjector, ConnectivityRuleMappingInnateTransposeXY, ConnectivityRuleMappingInnateTransposeYZ, ConnectivityRuleMappingInnateTransposeXZ, ConnectivityRuleMappingInnateLastToFirst, ConnectivityRuleMappingInnateFirstToLast, ConnectivityRuleMappingInnateSweeper, ConnectivityRuleMappingInnateTile, ConnectivityRuleMappingInnateRotatorZ,
    UserDefinedConnectivityRuleID,
};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::voxels::{CorticalAreaVoxelCoordinates, CorticalAreaVoxelLinearIndex};
use std::collections::HashSet;
use crate::feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;
use crate::feagi_genome::data::containers::GenomeObjectCoordinate3D;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use core::num::NonZeroU16;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::quantization_levels::{FeagiIndexQuantizationLegacy, FeagiIndexQuantizationStandard};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::{ConnectivityRuleAllToVoxelParameters, ConnectivityRuleMapperAllToVoxel};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{
    ConnectivityRuleMapperPattern, ConnectivityRulePatternPair, ConnectivityRulePatternParameters, PatternElementValue,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::randomizer::{ConnectivityRuleMapperRandomizer, ConnectivityRuleRandomizerParameters};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::{ConnectivityRuleMapperSingleVoxelMap, ConnectivityRuleSingleVoxelMapParameters};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::voxel_to_all::{ConnectivityRuleMapperVoxelToAll, ConnectivityRuleVoxelToAllParameters};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierDataAxonBundleProperties, V2VMultiplier};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use std::panic::{catch_unwind, AssertUnwindSafe};
use crate::feagi_genome::basis::cortical_area::processing::memory::{CSTProcessingMemory, CSTProcessingMemoryNMEnum};
use crate::feagi_genome::basis::cortical_area::processing::CTProcessingEnum;
use crate::feagi_genome::data::genomes::genome_builder::tests::{
    add_interconnect, add_memory_area, builder_with_region, id_of, linear, memory_generator, memory_generator_with_memories, meta,
};
use core::num::NonZeroU32;
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMapping;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRegulationError, LeakRegulationSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleError, PlasticityRuleSettings, PlasticityWindow};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleProperties,
};
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::feagi_genome::basis::brain_region_ports::{PortKind, PortSignal, PortSignalSource, RegionPorts};

#[path = "../../../tests/genome_file_support/mod.rs"]
mod support;

type Fiq = FeagiIndexQuantizationLegacy;

//region Made Up Genome

const STORED_FILE: &[u8] = include_bytes!("../../../tests/data/made_up_genome.bin");
const STORED_FILE_BEFORE_PLASTICITY: &[u8] = include_bytes!("../../../tests/data/made_up_genome_before_plasticity.bin");
const STORED_FILE_BEFORE_UNIT_AREA: &[u8] = include_bytes!("../../../tests/data/made_up_genome_before_randomizer.bin");
const STORED_FILE_PATH: &str = "src/feagi_genome/tests/data/made_up_genome.bin";
const WRITE_STORED_FILE_VARIABLE: &str = "FEAGI_WRITE_STORED_GENOME";
const REGION_TIME: u64 = 1_700_000_000_000;

fn region_id(number: u8) -> BrainRegionID {
    BrainRegionID::new_from_unix_millis(REGION_TIME, &[number; 10])
}

fn metadata(name: &str) -> GenomeObjectMetadata {
    GenomeObjectMetadata::new(name.to_string(), format!("About {name}"))
}

fn position(number: i64) -> GenomeObjectPositioning {
    GenomeObjectPositioning {
        position_2d: crate::basis::collections::spatial::integer_signed::SignedIntegerSpatial::new_from_array_const([number, -number]),
        position_3d: crate::basis::collections::spatial::integer_signed::SignedIntegerSpatial::new_from_array_const([number, 2 * number, -3 * number]),
    }
}

fn layout(dimensions: [usize; 4]) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn neuron(number: usize) -> CorticalAreaNeuronLocalIndex<u32> {
    CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(number)
}

fn voxel(x: usize, y: usize, z: usize) -> CorticalAreaVoxelCoordinates<u32> {
    CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([x, y, z])
}

fn step(forward: bool, size: usize) -> (bool, CorticalAreaVoxelLinearIndex<u32>) {
    (forward, CorticalAreaVoxelLinearIndex::quant_from_usize_unchecked(size))
}

fn area_id<CST: CorticalSubType>(number: u8) -> CorticalIdentifier {
    CorticalIdentifier::try_new_id_from_bytes::<CST>([number, 2, 3, 4, 5, number]).unwrap()
}

/// The power area has the same ID in every genome
fn power_id() -> CorticalIdentifier {
    use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
    CSTFoundationPower::new_default_spawning_request_for::<Fiq, NMExclusivePowerQuantFloat32>(())
        .roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD)
        .unwrap()
}

const BIG: [usize; 4] = [4, 3, 2, 2];
/// The numbers of the two memory areas
const MEMORY: u16 = 14;
const CAPPED: u16 = 15;
const SMALL: [usize; 4] = [2, 2, 1, 2];

/// Adds the area of one kind and neuron model, by the layout the kind holds by default
macro_rules! add_area {
    ($builder:expr, $region:expr, $name:expr, $number:expr, $cst:ty, $nm:ty) => {
        add_area!($builder, $region, $name, $number, $cst, $nm, area_id::<$cst>($number))
    };
    ($builder:expr, $region:expr, $name:expr, $number:expr, $cst:ty, $nm:ty, $id:expr) => {{
        let neurogenesis = <$cst>::new_default_spawning_request_for::<Fiq, $nm>(()).export_internal_neurogenesis();
        $builder
            .add_cortical_area_with_neurogenesis_and_specific_id(
                metadata($name),
                position($number as i64),
                $region,
                $id,
                neurogenesis,
            )
            .unwrap()
    }};
}

/// Adds an area of a sensor or motor type, by the layout the type holds by default, with the facts of a unit area
macro_rules! add_unit_area {
    ($builder:expr, $region:expr, $name:expr, $number:expr, $cst:ty, $unit_area:expr) => {{
        let neurogenesis = <$cst>::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis();
        $builder
            .add_unit_area_with_neurogenesis_and_specific_id(metadata($name), position($number as i64), $region, area_id::<$cst>($number), neurogenesis, $unit_area)
            .unwrap()
    }};
}

/// Adds an interconnect area of the given size
fn add_sized_area(builder: &mut GenomeBuilder<Fiq>, region: BrainRegionID, name: &str, number: u8, dimensions: [usize; 4]) -> CorticalIdentifier {
    macro_rules! sized {
        ($x:literal, $y:literal, $z:literal, $p:literal) => {
            <NMFeagiSimpleQuantStandard32Bit as CorticalSubTypeNM<CSTProcessingInterconnect>>::spawn_neurogenesis_generator_wrapped::<
                Fiq,
                SizedVoxelLayoutDefault<Fiq, SpatialIndexerWriterIncrementing, $x, $y, $z, $p>,
            >()
        };
    }
    let generator = match dimensions {
        BIG => sized!(4, 3, 2, 2),
        SMALL => sized!(2, 2, 1, 2),
        other => panic!("no area of size {other:?} in this test"),
    };
    let neurogenesis = CSTProcessingInterconnect::new_spawning_request::<Fiq, NMNeurogenesisGeneratorTag<Fiq>>(generator, ()).export_internal_neurogenesis();
    builder
        .add_cortical_area_with_neurogenesis_and_specific_id(
            metadata(name),
            position(number as i64),
            region,
            area_id::<CSTProcessingInterconnect>(number),
            neurogenesis,
        )
        .unwrap()
}

/// Adds a rule of one user defined kind, returning its ID and its container
fn add_rule<CRM: ConnectivityRuleMapperUserDefined<Fiq>>(
    builder: &mut GenomeBuilder<Fiq>,
    number: u8,
    name: &str,
    parameters: CRM::InitParameters,
) -> (ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<Fiq>) {
    let container = CRM::parameters_into_container_enum(metadata(name), parameters.clone());
    let id = builder
        .add_connectivity_rule_with_typed_parameters::<CRM>(metadata(name), parameters, Some(UserDefinedConnectivityRuleID::from_id_bytes([number; 8])))
        .unwrap();
    (id, container)
}

/// The delay of the entry of a number: the longest there is, a short one above the shortest, and else the shortest
fn delay_of(entry_number: u8) -> SynapticDelay {
    SynapticDelay::new(match entry_number {
        60 => 255,
        40 => 2,
        _ => 1,
    })
    .unwrap()
}

/// Settings of a homeostat with a different number in every field
fn homeostat(rule: LeakRule, target: LeakTarget, set_point: LeakSetPoint, silent_neurons: SilentNeurons) -> LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit> {
    LeakHomeostatSettings {
        rule,
        target,
        set_point,
        silent_neurons,
        target_firing_per_burst: 0.125,
        rate_ema_tau_bursts: 16.0,
        gain: 0.25,
        min: 0.375,
        max: 0.75,
        update_every_n_bursts: 3.0,
        arm_bursts: 200.0,
        arm_tau_bursts: Some(40.0),
        min_target_firing_per_burst: 0.0625,
        leak_levels: 5.0,
        counter_timeout_bursts: 7.0,
    }
}

/// The leaks of the made up genome, one of each form, by the area that has it: a constant leak only, a homeostat only, and both
fn made_up_leaks() -> [(CorticalIdentifier, LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>); 3] {
    [
        (area_id::<CSTProcessingInterconnect>(4), LeakRegulationSettings { constant_leak: 0.5, homeostat: None }),
        (
            area_id::<CSTSensorUnitArea>(7),
            LeakRegulationSettings {
                constant_leak: 0.0,
                homeostat: Some(homeostat(LeakRule::Proportional, LeakTarget::Coefficient, LeakSetPoint::PerNeuron, SilentNeurons::Unregulated)),
            },
        ),
        (
            area_id::<CSTMotorUnitArea>(10),
            LeakRegulationSettings {
                constant_leak: 2.0,
                homeostat: Some(homeostat(LeakRule::Counter, LeakTarget::Current, LeakSetPoint::Area, SilentNeurons::OneSided)),
            },
        ),
    ]
}

/// Adds a mapping entry of the rule between areas of the given sizes
fn add_entry(
    builder: &mut GenomeBuilder<Fiq>,
    (source, source_size): (CorticalIdentifier, [usize; 4]),
    (destination, destination_size): (CorticalIdentifier, [usize; 4]),
    (rule_id, rule): &(ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<Fiq>),
    multiplier: f32,
    entry_number: u8,
) {
    let mapper = rule.spawn_mapper(layout(source_size), layout(destination_size)).unwrap();
    let generator = VoxelToVoxelSynaptogenesisGenerator::new(
        mapper,
        VoxelToVoxelSynaptogenesisGeneratorParameters {
            axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::new(multiplier) },
            axon_bundle_internal: (),
            axon_bundle_scratch: (),
            axon_bundle_variance: (),
        },
    );
    let synaptogenesis = SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()));
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(source, destination, *rule_id, synaptogenesis, Some(MappingEntryID::from_id_bytes([entry_number; 8])), delay_of(entry_number))
        .unwrap();
}

/// The properties of the three plastic entries of the made up genome, one for each mode. Every field of each holds a
/// number that is not the default, and no two entries share a number, so that swapped fields show
fn made_up_plastic_properties() -> [(u8, SMV2VPlasticDataAxonBundleProperties); 3] {
    let settings = |window, constant, ltp_multiplier, ltd_multiplier, learning_rate, trace_decay_bursts, max_weight, one_sided_firing| PlasticityRuleSettings {
        window: PlasticityWindow::new(window).unwrap(),
        constant,
        ltp_multiplier,
        ltd_multiplier,
        learning_rate,
        trace_decay_bursts,
        max_weight,
        one_sided_firing,
        is_associative: false,
    };
    [
        (
            70,
            SMV2VPlasticDataAxonBundleProperties {
                start_weight: 0.75,
                is_inhibitory: false,
                mode: PlasticityMode::Off,
                rule: settings(3, 7, 2, 3, 0.125, 9, Some(8.5), OneSidedFiring::Weakens),
            },
        ),
        (
            71,
            SMV2VPlasticDataAxonBundleProperties {
                start_weight: 2.5,
                is_inhibitory: true,
                mode: PlasticityMode::CoFiring,
                rule: settings(11, 5, 2, 1, 0.375, 33, None, OneSidedFiring::IsIgnored),
            },
        ),
        (
            72,
            SMV2VPlasticDataAxonBundleProperties {
                start_weight: 1.25,
                is_inhibitory: false,
                mode: PlasticityMode::RewardGated,
                rule: settings(PlasticityWindow::MAX_BURSTS, 1 << 40, 127, -128, 0.0625, 70_000, Some(100.5), OneSidedFiring::Weakens),
            },
        ),
    ]
}

/// Three learned mappings with all fields non-default and distinct, so swapped fields show; the third has no limit.
fn made_up_learned_mappings() -> [(&'static str, &'static str, SMV2VPlasticDataAxonBundleProperties, u8, Option<NonZeroU32>); 3] {
    let settings = |window, constant, ltp_multiplier, ltd_multiplier, learning_rate, trace_decay_bursts, max_weight, one_sided_firing| PlasticityRuleSettings {
        window: PlasticityWindow::new(window).unwrap(),
        constant,
        ltp_multiplier,
        ltd_multiplier,
        learning_rate,
        trace_decay_bursts,
        max_weight,
        one_sided_firing,
        is_associative: true,
    };
    [
        (
            "memory",
            "small",
            SMV2VPlasticDataAxonBundleProperties {
                start_weight: 0.625,
                is_inhibitory: false,
                mode: PlasticityMode::CoFiring,
                rule: settings(9, 13, 6, 4, 0.1875, 12, Some(7.75), OneSidedFiring::Weakens),
            },
            4,
            NonZeroU32::new(77),
        ),
        (
            "capped",
            "big",
            SMV2VPlasticDataAxonBundleProperties {
                start_weight: 3.5,
                is_inhibitory: true,
                mode: PlasticityMode::RewardGated,
                rule: settings(21, -9, 5, -3, 0.4375, 58, None, OneSidedFiring::IsIgnored),
            },
            6,
            None,
        ),
        (
            "capped",
            "memory",
            SMV2VPlasticDataAxonBundleProperties {
                start_weight: 1.75,
                is_inhibitory: false,
                mode: PlasticityMode::Off,
                rule: settings(PlasticityWindow::MAX_BURSTS, 1 << 41, 100, 27, 0.03125, 3, Some(55.5), OneSidedFiring::Weakens),
            },
            255,
            NonZeroU32::new(4_000_000_000),
        ),
    ]
}

/// The data of a mapping entry that learns, with the part that belongs to a brain as it is given
fn plastic_synaptogenesis(
    mapper: ConnectivityRuleMapperEnum<Fiq>,
    properties: SMV2VPlasticDataAxonBundleProperties,
    is_frozen: bool,
) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<Fiq>> {
    let mut parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties).unwrap();
    parameters.axon_bundle_internal.is_frozen = is_frozen;
    SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(VoxelToVoxelSynaptogenesisGenerator::new(mapper, parameters)))
}

/// Adds a mapping entry that learns, between areas of the given sizes
fn add_plastic_entry(
    builder: &mut GenomeBuilder<Fiq>,
    (source, source_size): (CorticalIdentifier, [usize; 4]),
    (destination, destination_size): (CorticalIdentifier, [usize; 4]),
    (rule_id, rule): &(ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<Fiq>),
    properties: SMV2VPlasticDataAxonBundleProperties,
    entry_number: u8,
) {
    let mapper = rule.spawn_mapper(layout(source_size), layout(destination_size)).unwrap();
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(
            source,
            destination,
            *rule_id,
            plastic_synaptogenesis(mapper, properties, false).into(),
            Some(MappingEntryID::from_id_bytes([entry_number; 8])),
            delay_of(entry_number),
        )
        .unwrap();
}

/// Every built in rule other than all to all
fn built_in_rules() -> Vec<(ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<Fiq>)> {
    use {ConnectivityRuleIdentifier as Id, ConnectivityRuleMappingContainerEnum as Rule};
    vec![
        (Id::Projector, Rule::Projector(ConnectivityRuleMappingInnateProjector)),
        (Id::TransposeXY, Rule::TransposeXY(ConnectivityRuleMappingInnateTransposeXY)),
        (Id::TransposeYZ, Rule::TransposeYZ(ConnectivityRuleMappingInnateTransposeYZ)),
        (Id::TransposeXZ, Rule::TransposeXZ(ConnectivityRuleMappingInnateTransposeXZ)),
        (Id::LastToFirst, Rule::LastToFirst(ConnectivityRuleMappingInnateLastToFirst)),
        (Id::FirstToLast, Rule::FirstToLast(ConnectivityRuleMappingInnateFirstToLast)),
        (Id::Sweeper, Rule::Sweeper(ConnectivityRuleMappingInnateSweeper)),
        (Id::Tile, Rule::Tile(ConnectivityRuleMappingInnateTile)),
        (Id::RotatorZ, Rule::RotatorZ(ConnectivityRuleMappingInnateRotatorZ)),
    ]
}

/// A genome with fixed IDs holding every area type, neuron model and rule the builder supports (not Death, memory neuron or linear areas).
pub(super) fn made_up_genome() -> GenomeStorageLiteOrFull<Fiq> {
    let root = region_id(1);
    let mut builder = GenomeBuilder::<Fiq>::init_void(
        metadata("Made up root"),
        TargetFrequency::new_from_frequency(37.5).unwrap(),
        BrainRegionIDBuilder::Specific(root, BrainRegionAncestryID::from(region_id(99))),
    );
    let (outer, inner, sibling) = (region_id(7), region_id(3), region_id(5));
    builder.add_brain_region(metadata("Outer"), position(1), root, BrainRegionIDBuilder::Specific(outer, BrainRegionAncestryID::from(region_id(98)))).unwrap();
    builder.add_brain_region(metadata("Inner"), position(2), outer, BrainRegionIDBuilder::Specific(inner, BrainRegionAncestryID::from(inner))).unwrap();
    builder.add_brain_region(metadata("Sibling"), position(3), root, BrainRegionIDBuilder::Specific(sibling, BrainRegionAncestryID::from(sibling))).unwrap();

    add_area!(builder, root, "Power", 1, CSTFoundationPower, NMExclusivePowerQuantFloat32, power_id());
    add_area!(builder, inner, "Advanced", 2, CSTProcessingInterconnect, NMFeagiAdvancedQuantStandard32Bit);
    add_area!(builder, inner, "Simple", 3, CSTProcessingInterconnect, NMFeagiSimpleQuantStandard32Bit);
    add_area!(builder, sibling, "Legacy", 4, CSTProcessingInterconnect, NMFeagiLegacyQuantStandard32Bit);
    add_area!(builder, inner, "Area advanced", 5, CSTSensorUnitArea, NMFeagiAdvancedQuantStandard32Bit);
    add_area!(builder, inner, "Area simple", 6, CSTSensorUnitArea, NMFeagiSimpleQuantStandard32Bit);
    add_area!(builder, sibling, "Area legacy", 7, CSTSensorUnitArea, NMFeagiLegacyQuantStandard32Bit);
    add_area!(builder, outer, "Emitter advanced", 8, CSTMotorUnitArea, NMFeagiAdvancedQuantStandard32Bit);
    add_area!(builder, outer, "Emitter simple", 9, CSTMotorUnitArea, NMFeagiSimpleQuantStandard32Bit);
    add_area!(builder, sibling, "Emitter legacy", 10, CSTMotorUnitArea, NMFeagiLegacyQuantStandard32Bit);
    for (area, leak) in made_up_leaks() {
        builder.set_area_leak(area, leak).unwrap();
    }
    builder.set_area_display(area_id::<CSTProcessingInterconnect>(4), false, Some("Made up group".to_string())).unwrap();
    // Areas of units, one of each kind of coding, and a motor with channels
    add_unit_area!(
        builder,
        inner,
        "Percentage input",
        13,
        CSTSensorUnitArea,
        UnitArea::new(
            UnitAreaRole::Sensor { unit: SensorUnit::ServoEncoder, hold_last_frame: true },
            0,
            0x0102,
            None,
            AreaCoding::Percentage { values: ValueCount::Three, signed: true, frames: Frames::Incremental, placement: Placement::Fractional },
        )
        .unwrap()
    );
    add_unit_area!(
        builder,
        inner,
        "Boolean input",
        14,
        CSTSensorUnitArea,
        UnitArea::new(UnitAreaRole::Sensor { unit: SensorUnit::DigitalGpio, hold_last_frame: false }, 0, 1, NonZeroU16::new(4), AreaCoding::Boolean).unwrap()
    );
    add_unit_area!(
        builder,
        sibling,
        "Picture input",
        15,
        CSTSensorUnitArea,
        UnitArea::new(UnitAreaRole::Sensor { unit: SensorUnit::SimpleVision, hold_last_frame: false }, 0, 0, NonZeroU16::new(1), AreaCoding::Picture { frames: Frames::Absolute })
            .unwrap()
    );
    add_unit_area!(
        builder,
        outer,
        "Motor with channels",
        16,
        CSTMotorUnitArea,
        UnitArea::new(
            UnitAreaRole::Motor { unit: MotorUnit::RotaryMotor },
            0,
            2,
            NonZeroU16::new(300),
            AreaCoding::Percentage { values: ValueCount::One, signed: false, frames: Frames::Absolute, placement: Placement::Linear },
        )
        .unwrap()
    );
    let big = add_sized_area(&mut builder, inner, "Big", 11, BIG);
    let small = add_sized_area(&mut builder, sibling, "Small", 12, SMALL);
    // Two memory areas, one of them capped, and four inputs: with a twin, without one, from a memory area, and to the capped area
    let big_twin = add_sized_area(&mut builder, inner, "Big twin", 13, BIG);
    let memory = add_memory_area(&mut builder, inner, MEMORY, memory_generator(100)).unwrap();
    let mut capped_generator = memory_generator(60);
    capped_generator.cortical_properties.most_neurons = Some(40);
    let capped = add_memory_area(&mut builder, sibling, CAPPED, capped_generator).unwrap();
    builder.add_memory_input(big, memory, Some(big_twin)).unwrap();
    builder.add_memory_input(small, memory, None).unwrap();
    builder.add_memory_input(memory, capped, None).unwrap();
    builder.add_memory_input(big, capped, None).unwrap();

    let rules = [
        add_rule::<ConnectivityRuleMapperAllToVoxel<Fiq>>(&mut builder, 20, "To one voxel", ConnectivityRuleAllToVoxelParameters(voxel(1, 1, 0))),
        add_rule::<ConnectivityRuleMapperVoxelToAll<Fiq>>(&mut builder, 21, "From one voxel", ConnectivityRuleVoxelToAllParameters(voxel(2, 1, 1))),
        add_rule::<ConnectivityRuleMapperSingleVoxelMap<Fiq>>(
            &mut builder,
            22,
            "One voxel",
            ConnectivityRuleSingleVoxelMapParameters { source: voxel(3, 2, 1), destination: voxel(1, 1, 0) },
        ),
        add_rule::<ConnectivityRuleMapperVector<Fiq>>(
            &mut builder,
            23,
            "Offsets",
            ConnectivityRuleVectorParameters(vec![
                ConnectivityRuleVectorElement { x: step(true, 1), y: step(false, 0), z: step(true, 0) },
                ConnectivityRuleVectorElement { x: step(false, 1), y: step(true, 1), z: step(true, 0) },
            ]),
        ),
        // The last pair is outside both layouts, and is skipped
        add_rule::<ConnectivityRuleMapperKnownList<Fiq>>(
            &mut builder,
            24,
            "Listed pairs",
            ConnectivityRuleKnownListParameters(vec![(neuron(0), neuron(0)), (neuron(5), neuron(3)), (neuron(47), neuron(7)), (neuron(100_000), neuron(0))]),
        ),
        // Two pairs with different kinds of elements, so that every part of the rule is saved
        add_rule::<ConnectivityRuleMapperPattern<Fiq>>(
            &mut builder,
            25,
            "Pattern",
            ConnectivityRulePatternParameters(vec![
                ConnectivityRulePatternPair {
                    source: [PatternElementValue::Wildcard, PatternElementValue::Number(1), PatternElementValue::NumberRange(0, 1)],
                    destination: [PatternElementValue::SameAsSource, PatternElementValue::SourceOffset(-1), PatternElementValue::Wildcard],
                },
                ConnectivityRulePatternPair {
                    source: [PatternElementValue::Number(2), PatternElementValue::Wildcard, PatternElementValue::Wildcard],
                    destination: [PatternElementValue::SourceOffsetRange(-1, 1), PatternElementValue::ExceptSource, PatternElementValue::AboveSource],
                },
            ]),
        ),
    ];
    let all_to_all = (ConnectivityRuleIdentifier::AllToAll, ConnectivityRuleMappingContainerEnum::AllToAll(ConnectivityRuleMappingInnateAllToAll));
    // Both halves of the seed are used
    let rule = add_rule::<ConnectivityRuleMapperRandomizer<Fiq>>(&mut builder, 26, "Random", ConnectivityRuleRandomizerParameters { seed: (3 << 32) + 7 });
    add_entry(&mut builder, (big, BIG), (small, SMALL), &rule, 6.5, 60);

    for (number, rule) in rules.iter().enumerate() {
        add_entry(&mut builder, (big, BIG), (small, SMALL), rule, 0.5 + number as f32, 30 + number as u8);
    }
    add_entry(&mut builder, (big, BIG), (small, SMALL), &all_to_all, -1.25, 40);
    add_entry(&mut builder, (small, SMALL), (big, BIG), &rules[4], 2.0, 41);
    add_entry(&mut builder, (big, BIG), (big, BIG), &rules[2], -0.75, 42);
    // The built in rules other than all to all: none is stored, and each entry names its rule
    for (number, rule) in built_in_rules().iter().enumerate() {
        add_entry(&mut builder, (big, BIG), (small, SMALL), rule, 1.5 + number as f32, 50 + number as u8);
    }

    // Entries that learn, one of each mode
    for (number, properties) in made_up_plastic_properties() {
        add_plastic_entry(&mut builder, (big, BIG), (small, SMALL), &rules[1], properties, number);
    }

    // Learned mappings: out of a memory area, onto an ordinary area and onto a memory area
    let named = |name: &str| match name {
        "memory" => memory,
        "capped" => capped,
        "big" => big,
        "small" => small,
        other => panic!("no area called {other}"),
    };
    for (source, destination, properties, delay, most_links) in made_up_learned_mappings() {
        builder.add_learned_mapping(named(source), named(destination), properties, SynapticDelay::new(delay).unwrap(), most_links).unwrap();
    }

    modulators::add_made_up_modulators(&mut builder);

    // Ports with every field of a signal type, and both sources
    let stated = PortSignal {
        kind: Some(PortKind::SignedPercentage3D),
        signed: Some(true),
        frame: Some(Frames::Incremental),
        positioning: Some(Placement::Fractional),
        source: PortSignalSource::Author,
    };
    let unknown = PortSignal {
        kind: None,
        signed: None,
        frame: None,
        positioning: None,
        source: PortSignalSource::Wiring,
    };
    builder
        .set_region_ports(
            inner,
            RegionPorts::new(vec![big, big_twin], vec![big], vec![(big, stated), (big_twin, unknown)]),
        )
        .unwrap();
    builder
        .set_region_ports(root, RegionPorts::new(vec![], vec![power_id()], vec![]))
        .unwrap();

    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
}

//endregion

//region Round Trip

#[test]
fn made_up_genome_survives_save_and_load_with_identical_bytes() {
    let genome = made_up_genome();
    let first = genome.to_file_bytes().unwrap();
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&first).unwrap();
    support::assert_same_genome(&genome, &loaded);
    assert_eq!(first, loaded.to_file_bytes().unwrap());
    assert_eq!(first, made_up_genome().to_file_bytes().unwrap(), "a second build of the same genome gives other bytes");
}

#[test]
fn a_genome_that_names_every_built_in_rule_loads_with_the_same_pairs() {
    let GenomeStorageLiteOrFull::Lite(genome) = made_up_genome() else { unreachable!() };
    let wanted = built_in_rules().len();
    let used: HashSet<ConnectivityRuleIdentifier> = genome
        .get_mappings_voxel_to_voxel()
        .values()
        .flat_map(|mapping| mapping.get_mappings().values().map(|entry| entry.connectivity_rule_id()))
        .filter(|id| id.is_built_in_connectivity_rule() && *id != ConnectivityRuleIdentifier::AllToAll)
        .collect();
    assert_eq!(used.len(), wanted, "the made up genome does not name every built in rule");
    let genome = GenomeStorageLiteOrFull::Lite(genome);
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&genome.to_file_bytes().unwrap()).unwrap();
    support::assert_same_genome(&genome, &loaded);
}

#[test]
fn every_power_quantization_survives_save_and_load() {
    macro_rules! power_genome {
        ($nm:ty) => {{
            let mut builder = GenomeBuilder::<Fiq>::init_void(metadata("Root"), TargetFrequency::new_from_frequency(10.0).unwrap(), BrainRegionIDBuilder::default());
            let root = *builder.get_root_region_id();
            add_area!(builder, root, "Power", 1, CSTFoundationPower, $nm, power_id());
            GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
        }};
    }
    for genome in [
        power_genome!(NMExclusivePowerQuantFloat16),
        power_genome!(NMExclusivePowerQuantBFloat16),
        power_genome!(NMExclusivePowerQuantFloat32),
        power_genome!(NMExclusivePowerQuantFloat64),
    ] {
        let bytes = genome.to_file_bytes().unwrap();
        let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&bytes).unwrap();
        support::assert_same_genome(&genome, &loaded);
    }
}

#[test]
fn lite_genome_survives_serde_without_the_header() {
    let GenomeStorageLiteOrFull::Lite(genome) = made_up_genome() else { unreachable!() };
    let bytes = postcard::to_allocvec(&genome).unwrap();
    let loaded: GenomeStorageLite<Fiq> = postcard::from_bytes(&bytes).unwrap();
    support::assert_same_lite(&genome, &loaded);
}

#[test]
fn an_empty_genome_survives_save_and_load() {
    let builder = GenomeBuilder::<Fiq>::init_void(metadata("Nothing"), TargetFrequency::new_from_frequency(1.0).unwrap(), BrainRegionIDBuilder::default());
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&genome.to_file_bytes().unwrap()).unwrap();
    support::assert_same_genome(&genome, &loaded);
}

#[test]
fn a_full_genome_cannot_be_saved_yet() {
    let builder = GenomeBuilder::<Fiq>::init_void(metadata("Nothing"), TargetFrequency::new_from_frequency(1.0).unwrap(), BrainRegionIDBuilder::default());
    let genome = GenomeStorageLiteOrFull::Full(builder.export_as_storage_genome_full());
    assert!(matches!(genome.to_file_bytes(), Err(GenomeFileSaveError::FullGenomeNotSupported)));
}

//endregion

//region Stored File

/// The stored file is kept so that a changed layout (a reordered or inserted enum variant, as
/// `postcard` stores no names) cannot change the meaning of old files unnoticed
#[test]
fn the_stored_file_still_loads_with_the_same_values() {
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(STORED_FILE).unwrap_or_else(|error| {
        panic!("The stored file no longer loads ({error}). Released files stay readable: give a changed layout a new schema number, keep the reader of this one and never make this file again")
    });
    support::assert_same_genome(&made_up_genome(), &loaded);
    assert_eq!(as_schema_13(STORED_FILE), loaded.to_file_bytes().unwrap(), "The stored file loads, but saving it gives other bytes: the layout changed, which needs a new schema number");
}

/// A file of an older layout is refused for its schema number, and also when its number says it is of this one
fn assert_refused_as_older(stored: &[u8]) {
    let error = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(stored)
        .err()
        .expect("an older file loaded");
    assert!(matches!(error, GenomeFileLoadError::UnsupportedSchema { found: 8, .. }), "{error}");
    let mut renumbered = stored.to_vec();
    renumbered[MARKER_LENGTH..MARKER_LENGTH + SCHEMA_LENGTH].copy_from_slice(&GENOME_FILE_SCHEMA.to_le_bytes());
    let error = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&renumbered)
        .err()
        .expect("an older file loaded");
    assert!(matches!(error, GenomeFileLoadError::Decode(_)), "{error}");
}

/// Never regenerate: a stored file from before the learned mapping list, which must be refused and never load with other values.
#[test]
fn the_stored_file_from_before_plasticity_is_refused_since_the_file_got_its_list_of_learned_mappings() {
    assert_refused_as_older(STORED_FILE_BEFORE_PLASTICITY);
}

/// This one is never made again. After it was made, the area record got its last field and the file its list of memory inputs. So it
/// can't be read any more: it is refused with an error, and never loads with other values
#[test]
fn a_stored_file_from_before_the_area_record_got_its_last_field_is_refused() {
    assert_refused_as_older(STORED_FILE_BEFORE_UNIT_AREA);
}

/// Schema 11 is released with 0.1.2, so its stored file is never made again
#[test]
fn the_stored_file_of_schema_11_is_the_released_one() {
    use sha2::{Digest, Sha256};
    assert_eq!(format!("{:x}", Sha256::digest(STORED_FILE)), "93c5e55d12cf0ab7dfd1fc73a71021b4002a2f1d48c681103dceb4aaf9dfa050");
}

#[test]
#[ignore = "writes the stored file of a new schema: point STORED_FILE_PATH at a new file first, never at a released one"]
fn write_the_stored_file() {
    assert!(std::env::var(WRITE_STORED_FILE_VARIABLE).is_ok(), "set {WRITE_STORED_FILE_VARIABLE} to write {STORED_FILE_PATH}");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(STORED_FILE_PATH);
    std::fs::write(path, made_up_genome().to_file_bytes().unwrap()).unwrap();
}

//endregion

//region Damage

/// The file with its checksum made valid again for the given content
fn resealed(file: &[u8], content: &[u8]) -> Vec<u8> {
    let mut bytes = file[..CHECKSUM_OFFSET].to_vec();
    bytes.extend_from_slice(&crc32fast::hash(content).to_le_bytes());
    bytes.extend_from_slice(content);
    bytes
}

fn load(bytes: &[u8]) -> Result<GenomeStorageLiteOrFull<Fiq>, GenomeFileLoadError> {
    GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(bytes)
}

fn load_without_panic(bytes: &[u8]) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let _ = load(bytes);
    }))
    .is_ok()
}

#[test]
fn damaged_headers_are_errors() {
    let file = made_up_genome().to_file_bytes().unwrap();
    assert!(matches!(load(&[]), Err(GenomeFileLoadError::TooShort { length: 0 })));
    for length in 1..GENOME_FILE_HEADER_LENGTH {
        assert!(matches!(load(&file[..length]), Err(GenomeFileLoadError::TooShort { .. })), "length {length}");
    }
    let mut changed = file.clone();
    changed[0] ^= 0xFF;
    assert!(matches!(load(&changed), Err(GenomeFileLoadError::WrongMarker)));
    assert!(matches!(load(b"{\"blueprint\": {}, \"padding\": \"............\"}"), Err(GenomeFileLoadError::WrongMarker)));
    let mut changed = file.clone();
    changed[MARKER_LENGTH] += 1;
    assert!(matches!(
        load(&changed),
        Err(GenomeFileLoadError::UnsupportedSchema { found: 14, expected: 13 })
    ));
    let mut changed = file.clone();
    changed[INDEX_SIZE_OFFSET] = FeagiIndexQuantizationStandard::LEVEL as u8;
    assert!(matches!(load(&changed), Err(GenomeFileLoadError::IndexSizeLevelMismatch { .. })));
    assert!(matches!(
        GenomeStorageLiteOrFull::<FeagiIndexQuantizationStandard>::from_file_bytes(&file),
        Err(GenomeFileLoadError::IndexSizeLevelMismatch { .. })
    ));
    let mut changed = file.clone();
    changed[KIND_OFFSET] = GenomeFileKind::GenomePlus.byte();
    assert!(matches!(load(&changed), Err(GenomeFileLoadError::IsAGenomePlus)));
    changed[KIND_OFFSET] = 77;
    assert!(matches!(load(&changed), Err(GenomeFileLoadError::UnknownKind(77))));
    let mut changed = file.clone();
    changed[CHECKSUM_OFFSET] ^= 0x01;
    assert!(matches!(load(&changed), Err(GenomeFileLoadError::ChecksumMismatch { .. })));
    let mut changed = file.clone();
    *changed.last_mut().unwrap() ^= 0x01;
    assert!(matches!(load(&changed), Err(GenomeFileLoadError::ChecksumMismatch { .. })));
}

#[test]
fn extra_bytes_are_an_error_even_with_a_valid_checksum() {
    let file = made_up_genome().to_file_bytes().unwrap();
    let mut content = file[GENOME_FILE_HEADER_LENGTH..].to_vec();
    content.extend_from_slice(&[1, 2, 3]);
    assert!(matches!(load(&resealed(&file, &content)), Err(GenomeFileLoadError::TrailingBytes(3))));
}

#[test]
fn a_file_cut_at_any_length_is_an_error_and_never_a_panic() {
    let file = made_up_genome().to_file_bytes().unwrap();
    let content = &file[GENOME_FILE_HEADER_LENGTH..];
    for length in 0..content.len() {
        // Cut, with the checksum made valid again, and cut with the old checksum
        assert!(matches!(load(&resealed(&file, &content[..length])), Err(GenomeFileLoadError::Decode(_))), "content cut at {length}");
        assert!(matches!(load(&file[..GENOME_FILE_HEADER_LENGTH + length]), Err(GenomeFileLoadError::ChecksumMismatch { .. })), "file cut at {length}");
    }
}

#[test]
fn any_single_changed_byte_is_never_a_panic() {
    let file = made_up_genome().to_file_bytes().unwrap();
    let content = &file[GENOME_FILE_HEADER_LENGTH..];
    let mut panicked = Vec::new();
    let mut loaded_anyway = 0usize;
    let mut tried = 0usize;
    for position in 0..content.len() {
        for change in [content[position] ^ 0xFF, 0x00, 0x01, 0x7F, 0x80, content[position].wrapping_add(1)] {
            if change == content[position] {
                continue;
            }
            let mut damaged = content.to_vec();
            damaged[position] = change;
            let bytes = resealed(&file, &damaged);
            tried += 1;
            match catch_unwind(AssertUnwindSafe(|| load(&bytes).is_ok())) {
                Ok(loaded) => loaded_anyway += usize::from(loaded),
                Err(_) => panicked.push((position, change)),
            }
        }
    }
    println!("{tried} damaged files tried, {loaded_anyway} still loaded as another valid genome");
    assert!(panicked.is_empty(), "panics at (position, byte): {panicked:?}");
}

/// The saved form of the made up genome, changed, and written as a file with a valid checksum
fn damaged_by(change: impl FnOnce(&mut GenomeStorageSaved<Fiq>)) -> Result<GenomeStorageLiteOrFull<Fiq>, GenomeFileLoadError> {
    let file = made_up_genome().to_file_bytes().unwrap();
    let (mut saved, ownership) = postcard::take_from_bytes::<GenomeStorageSaved<Fiq>>(&file[GENOME_FILE_HEADER_LENGTH..]).unwrap();
    change(&mut saved);
    load(&resealed(&file, &[postcard::to_allocvec(&saved).unwrap(), ownership.to_vec()].concat()))
}

fn region_index(saved: &GenomeStorageSaved<Fiq>, name: &str) -> usize {
    saved.inner_regions.iter().position(|region| region.metadata.name == name).unwrap()
}

fn builder_error(error: GenomeFileLoadError) -> GenomeBuilderError {
    match error {
        GenomeFileLoadError::BrainRegion { error, .. }
        | GenomeFileLoadError::CorticalArea { error, .. }
        | GenomeFileLoadError::ConnectivityRule { error, .. }
        | GenomeFileLoadError::Modulator { error, .. }
        | GenomeFileLoadError::MappingEntry { error, .. }
        | GenomeFileLoadError::MemoryInput { error, .. }
        | GenomeFileLoadError::LearnedMapping { error, .. } => error,
        other => panic!("not a builder error: {other}"),
    }
}

#[test]
fn an_unchanged_saved_form_loads() {
    damaged_by(|_| {}).unwrap();
}

#[test]
fn a_region_with_a_missing_parent_is_an_error() {
    let error = damaged_by(|saved| {
        let index = region_index(saved, "Inner");
        saved.inner_regions[index].parent = region_id(200);
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::NonexistentParentBrainRegionID(_)));
}

#[test]
fn a_parent_that_comes_later_is_an_error() {
    let error = damaged_by(|saved| {
        let (outer, inner) = (region_index(saved, "Outer"), region_index(saved, "Inner"));
        saved.inner_regions.swap(outer, inner);
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::NonexistentParentBrainRegionID(_)));
}

#[test]
fn a_loop_of_regions_is_an_error() {
    let error = damaged_by(|saved| {
        let (outer, inner) = (region_index(saved, "Outer"), region_index(saved, "Inner"));
        saved.inner_regions[outer].parent = saved.inner_regions[inner].id;
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::NonexistentParentBrainRegionID(_)));
    // A region that is its own parent
    let error = damaged_by(|saved| saved.inner_regions[0].parent = saved.inner_regions[0].id).err().unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::NonexistentParentBrainRegionID(_)));
}

#[test]
fn a_mapping_entry_with_a_missing_rule_is_an_error() {
    let error = damaged_by(|saved| saved.mappings[0].rule = ConnectivityRuleIdentifier::KnownList(UserDefinedConnectivityRuleID::from_id_bytes([250; 8])))
        .err()
        .unwrap();
    assert!(matches!(error, GenomeFileLoadError::MappingMissingConnectivityRule { .. }));
}

#[test]
fn a_mapping_entry_with_a_missing_area_is_an_error() {
    let error = damaged_by(|saved| saved.mappings[0].destination = area_id::<CSTProcessingInterconnect>(250)).err().unwrap();
    assert!(matches!(error, GenomeFileLoadError::MappingMissingCorticalArea { .. }));
}

#[test]
fn an_area_whose_id_is_of_another_type_is_an_error() {
    let error = damaged_by(|saved| saved.areas[0].id = area_id::<CSTMotorUnitArea>(200)).err().unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::MismatchedCorticalIDType(_)));
}

#[test]
fn two_areas_in_one_place_are_an_error() {
    let error = damaged_by(|saved| {
        let index = saved.areas.iter().position(|area| area.metadata.name == "Percentage input").unwrap();
        let mut copy = clone_area(&saved.areas[index]);
        copy.id = area_id::<CSTSensorUnitArea>(201);
        copy.metadata.name = "Same place".to_string();
        saved.areas.push(copy);
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::UnitAreaPlaceTaken { area: 0, group: 0x0102, .. }));
}

#[test]
fn a_sensor_unit_on_a_motor_area_is_an_error() {
    let error = damaged_by(|saved| {
        let sensor = saved.areas.iter().find(|area| area.metadata.name == "Boolean input").unwrap().unit_area;
        let index = saved.areas.iter().position(|area| area.metadata.name == "Motor with channels").unwrap();
        saved.areas[index].unit_area = sensor;
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::UnitAreaOnWrongKindOfArea(_)));
}

#[test]
fn an_area_in_a_missing_region_or_a_disallowed_one_is_an_error() {
    let error = damaged_by(|saved| saved.areas[0].parent = region_id(200)).err().unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::NonexistentParentBrainRegionID(_)));
    let root = region_id(1);
    let error = damaged_by(|saved| {
        let index = saved.areas.iter().position(|area| area.metadata.name == "Simple").unwrap();
        saved.areas[index].parent = root;
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::DisallowedRegionForCorticalArea(..)));
}

#[test]
fn duplicate_ids_are_errors() {
    let error = damaged_by(|saved| {
        let copy = SavedInnerRegion { id: saved.inner_regions[0].id, ..clone_region(&saved.inner_regions[0]) };
        saved.inner_regions.push(copy);
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::CollidingBrainRegionID(_)));
    // The root ID used again
    let root = region_id(1);
    let error = damaged_by(|saved| saved.inner_regions[0].id = root).err().unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::CollidingBrainRegionID(_)));
    let error = damaged_by(|saved| {
        let mut copy = SavedArea { id: saved.areas[1].id, ..clone_area(&saved.areas[1]) };
        copy.metadata.name = "Another name".to_string();
        saved.areas.push(copy);
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::CollidingCorticalID(_)));
    let error = damaged_by(|saved| {
        let mut copy = SavedRule { id: saved.rules[0].id, container: saved.rules[0].container.clone() };
        copy.container.edit_metadata().unwrap().name = "Another rule name".to_string();
        saved.rules.push(copy);
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::CollidingConnectivityRuleID(_)));
    let error = damaged_by(|saved| {
        let copy = clone_mapping(&saved.mappings[0]);
        saved.mappings.push(copy);
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::CorticalMappingAlreadyContainsMappingEntryID(_)));
}

#[test]
fn duplicate_rule_names_are_errors() {
    let error = damaged_by(|saved| {
        let mut copy = SavedRule { id: ConnectivityRuleIdentifier::AllToVoxel(UserDefinedConnectivityRuleID::from_id_bytes([201; 8])), container: saved.rules[0].container.clone() };
        // Same name and kind, other ID
        copy.container = saved.rules.iter().find(|rule| matches!(rule.id, ConnectivityRuleIdentifier::AllToVoxel(_))).unwrap().container.clone();
        saved.rules.push(copy);
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::CollidingConnectivityRuleName(_)));
}

#[test]
fn a_rule_that_is_built_in_or_of_another_kind_than_its_id_is_an_error() {
    let error = damaged_by(|saved| {
        saved.rules.push(SavedRule {
            id: ConnectivityRuleIdentifier::AllToAll,
            container: ConnectivityRuleMappingContainerEnum::AllToAll(ConnectivityRuleMappingInnateAllToAll),
        })
    })
    .err()
    .unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::BuiltInConnectivityRule(_)));
    let error = damaged_by(|saved| saved.rules[0].id = ConnectivityRuleIdentifier::Vector(UserDefinedConnectivityRuleID::from_id_bytes([202; 8]))).err().unwrap();
    assert!(matches!(builder_error(error), GenomeBuilderError::MismatchedConnectivityRuleKind(_)));
}

#[test]
fn a_layout_without_the_dimensions_of_its_area_is_an_error() {
    let error = damaged_by(|saved| saved.mappings[0].source_layout = layout([1, 1, 1, 1])).err().unwrap();
    assert!(matches!(error, GenomeFileLoadError::MappingLayoutDoesNotMatchArea { end: MappingEnd::Source, .. }));
    let error = damaged_by(|saved| saved.mappings[0].destination_layout = layout([9, 9, 9, 9])).err().unwrap();
    assert!(matches!(error, GenomeFileLoadError::MappingLayoutDoesNotMatchArea { end: MappingEnd::Destination, .. }));
}

#[test]
fn a_linear_area_has_no_voxel_dimensions() {
    use crate::basis::neurons::CorticalAreaNeuronCount;
    let linear = CorticalLayoutContextEnum::<Fiq>::Linear(CorticalAreaNeuronCount::quant_from_usize_unchecked(10));
    assert!(voxel_dimensions(&linear).is_none());
    let voxel = CorticalLayoutContextEnum::<Fiq>::Voxel(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(BIG));
    assert!(voxel_dimensions(&voxel).is_some());
}

#[test]
fn sizes_whose_product_overflows_are_errors() {
    // Every occurrence of the layout of the big area in the content is made as large as can be
    // Written by hand, as building such a layout would overflow in the unchecked product
    let layout_bytes = |dimensions: [u32; 4]| postcard::to_allocvec(&(0u8, dimensions)).unwrap();
    let reference = postcard::to_allocvec(&layout(BIG)).unwrap();
    assert_eq!(reference, layout_bytes([4, 3, 2, 2]), "the layout is not written as its order and dimensions");
    let huge = layout_bytes([u32::MAX; 4]);
    let file = made_up_genome().to_file_bytes().unwrap();
    let content = &file[GENOME_FILE_HEADER_LENGTH..];
    let positions: Vec<usize> = (0..content.len() - reference.len()).filter(|&at| content[at..at + reference.len()] == reference[..]).collect();
    assert!(positions.len() > 2, "the layout of the big area is not in the file");
    for at in positions {
        let mut damaged = content[..at].to_vec();
        damaged.extend_from_slice(&huge);
        damaged.extend_from_slice(&content[at + reference.len()..]);
        assert!(matches!(load(&resealed(&file, &damaged)), Err(GenomeFileLoadError::Decode(_))), "layout at {at}");
    }
    assert!(postcard::from_bytes::<NeuronLayoutVoxel<Fiq>>(&huge).is_err());
    // A product just over what 32 bits can count, and one just under
    assert!(postcard::from_bytes::<NeuronLayoutVoxel<Fiq>>(&layout_bytes([65_536, 65_536, 1, 1])).is_err());
    assert!(postcard::from_bytes::<NeuronLayoutVoxel<Fiq>>(&layout_bytes([65_535, 65_537, 1, 1])).is_ok());
}

#[test]
fn a_mapping_entry_that_cannot_be_rebuilt_cannot_be_saved() {
    let GenomeStorageLiteOrFull::Lite(mut genome) = made_up_genome() else { unreachable!() };
    // The rule of an entry swapped for one that connects other pairs
    let wrong = genome
        .connectivity_rules
        .iter()
        .find(|(id, _)| matches!(id, ConnectivityRuleIdentifier::SingleVoxel(_)))
        .map(|(_, container)| container.clone())
        .unwrap();
    let all_to_voxel_id = *genome.connectivity_rules.keys().find(|id| matches!(id, ConnectivityRuleIdentifier::AllToVoxel(_))).unwrap();
    // The rule of the AllToVoxel ID is now of another kind that connects other pairs
    genome.connectivity_rules.insert(all_to_voxel_id, wrong);
    let result = GenomeStorageLiteOrFull::Lite(genome).to_file_bytes();
    assert!(matches!(result, Err(GenomeFileSaveError::MapperNotReproducible { .. })), "{result:?}");
}

//endregion

//region Mappings That Learn

/// The properties of the entry of a number, as a genome holds them
fn properties_of_entry(genome: &GenomeStorageLiteOrFull<Fiq>, entry_number: u8) -> SMV2VPlasticDataAxonBundleProperties {
    let GenomeStorageLiteOrFull::Lite(genome) = genome else { unreachable!() };
    let id = MappingEntryID::from_id_bytes([entry_number; 8]);
    let entry = genome.mappings_voxel_to_voxel.values().find_map(|container| container.get_mappings().get(&id)).expect("the entry is not there");
    let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) = entry.synapse_model_parameters() else {
        panic!("not a mapping that learns");
    };
    generator.copy_properties()
}

/// The made up genome with the entries that learn frozen, or with a change of their properties
fn made_up_genome_with_plastic_entries_changed(change: impl Fn(&mut SMV2VPlasticDataAxonBundleProperties) -> bool) -> GenomeStorageLiteOrFull<Fiq> {
    use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingEntryContainer;
    let GenomeStorageLiteOrFull::Lite(mut genome) = made_up_genome() else { unreachable!() };
    for container in genome.mappings_voxel_to_voxel.values_mut() {
        for entry in container.get_mappings_mut().values_mut() {
            let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) = entry.synapse_model_parameters() else { continue };
            let mut properties = generator.copy_properties();
            let is_frozen = change(&mut properties);
            let data = plastic_synaptogenesis(generator.connectivity_rule().clone(), properties, is_frozen);
            let (rule, delay) = (entry.connectivity_rule_id(), entry.delay());
            *entry = CorticalMappingEntryContainer::new(rule, data, delay, entry.modulators().to_vec());
        }
    }
    GenomeStorageLiteOrFull::Lite(genome)
}

#[test]
fn one_entry_of_each_mode_saves_loads_and_gives_the_same_bytes() {
    let genome = made_up_genome();
    let first = genome.to_file_bytes().unwrap();
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&first).unwrap();
    assert_eq!(first, loaded.to_file_bytes().unwrap());
    let modes: Vec<PlasticityMode> = made_up_plastic_properties().iter().map(|(number, _)| properties_of_entry(&loaded, *number).mode).collect();
    assert_eq!(modes, [PlasticityMode::Off, PlasticityMode::CoFiring, PlasticityMode::RewardGated]);
}

#[test]
fn every_field_of_every_plastic_entry_survives() {
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&made_up_genome().to_file_bytes().unwrap()).unwrap();
    for (number, properties) in made_up_plastic_properties() {
        assert_eq!(properties_of_entry(&loaded, number), properties, "entry {number}");
    }
}

#[test]
fn the_constant_and_the_multipliers_come_back_as_they_were_typed() {
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&made_up_genome().to_file_bytes().unwrap()).unwrap();
    // 5 times 2 and 5 times 1, which learn as 10 and 5 do with a constant of 1
    let rule = properties_of_entry(&loaded, 71).rule;
    assert_eq!((rule.constant, rule.ltp_multiplier, rule.ltd_multiplier), (5, 2, 1));
}

#[test]
fn a_frozen_mapping_gives_the_same_bytes_as_one_that_is_not() {
    let free = made_up_genome().to_file_bytes().unwrap();
    let frozen = made_up_genome_with_plastic_entries_changed(|_| true);
    assert_eq!(free, frozen.to_file_bytes().unwrap());
    // And loading gives a mapping that is not frozen
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&free).unwrap();
    let GenomeStorageLiteOrFull::Lite(genome) = &loaded else { unreachable!() };
    let id = MappingEntryID::from_id_bytes([71; 8]);
    let entry = genome.mappings_voxel_to_voxel.values().find_map(|container| container.get_mappings().get(&id)).unwrap();
    let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) = entry.synapse_model_parameters() else { panic!("not a mapping that learns") };
    assert!(!generator.copy_parameters().axon_bundle_internal.is_frozen);
}

#[test]
fn a_mapping_that_learns_with_a_start_weight_below_0_or_not_a_number_is_an_error_at_load() {
    for start_weight in [-0.5, f32::NAN, f32::NEG_INFINITY] {
        let result = damaged_by(|saved| plastic_entry_of(saved).start_weight = start_weight);
        assert!(matches!(result, Err(GenomeFileLoadError::MappingPlasticSettings { error: SMV2VPlasticPropertiesError::InvalidStartWeight(_), .. })), "{start_weight}: {:?}", result.err());
    }
}

#[test]
fn a_mapping_that_learns_with_a_learning_rate_of_0_is_an_error_at_load_and_names_its_entry() {
    let result = damaged_by(|saved| plastic_entry_of(saved).rule.learning_rate = 0.0);
    let Err(GenomeFileLoadError::MappingPlasticSettings { entry, error }) = result else { panic!("{:?}", result.err()) };
    assert!(matches!(error, SMV2VPlasticPropertiesError::Rule(PlasticityRuleError::InvalidLearningRate(_))), "{error}");
    assert_eq!(entry.entry, MappingEntryID::from_id_bytes([70; 8]));
    assert!(GenomeFileLoadError::MappingPlasticSettings { entry, error }.to_string().contains(&entry.to_string()));
}

#[test]
fn an_associative_mapping_is_an_error_at_load_and_at_save() {
    let result = damaged_by(|saved| plastic_entry_of(saved).rule.is_associative = true);
    assert!(matches!(result, Err(GenomeFileLoadError::MappingAssociativeNotSupported { .. })), "{:?}", result.err());

    let genome = made_up_genome_with_plastic_entries_changed(|properties| {
        properties.rule.is_associative = true;
        false
    });
    let error = genome.to_file_bytes().unwrap_err();
    let GenomeFileSaveError::AssociativeMappingNotSupported { entry } = error else { panic!("{error}") };
    assert!(error.to_string().contains(&entry.to_string()), "{error}");
}

/// The properties of the first entry that learns, in the saved form of a made up genome
fn plastic_entry_of(saved: &mut GenomeStorageSaved<Fiq>) -> &mut SMV2VPlasticDataAxonBundleProperties {
    let mapping = saved.mappings.iter_mut().find(|mapping| mapping.entry == MappingEntryID::from_id_bytes([70; 8])).unwrap();
    let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(properties)) = &mut mapping.synapse else { panic!("not a mapping that learns") };
    properties
}

//endregion

//region Learned Mappings

/// The learned mappings of a loaded genome, by the names of the areas of the made up genome
fn learned_of(genome: &GenomeStorageLiteOrFull<Fiq>) -> Vec<(CorticalIdentifier, CorticalIdentifier, CorticalMappingLearnedMapping)> {
    let GenomeStorageLiteOrFull::Lite(genome) = genome else { unreachable!() };
    let mut found: Vec<_> = genome.get_learned_mappings().iter().map(|(id, learned)| (id.source, id.destination, learned.clone())).collect();
    found.sort_by_key(|(source, destination, _)| (source.to_bytes(), destination.to_bytes()));
    found
}

fn made_up_area(name: &str) -> CorticalIdentifier {
    match name {
        "memory" => id_of::<CSTProcessingMemory>(MEMORY),
        "capped" => id_of::<CSTProcessingMemory>(CAPPED),
        "big" => area_id::<CSTProcessingInterconnect>(11),
        "small" => area_id::<CSTProcessingInterconnect>(12),
        other => panic!("no area called {other}"),
    }
}

#[test]
fn every_field_of_every_learned_mapping_survives_a_save_and_a_load() {
    let loaded = load(&made_up_genome().to_file_bytes().unwrap()).unwrap();
    let found = learned_of(&loaded);
    assert_eq!(found.len(), 3);
    for (source, destination, properties, delay, most_links) in made_up_learned_mappings() {
        let (_, _, learned) = found
            .iter()
            .find(|(from, to, _)| *from == made_up_area(source) && *to == made_up_area(destination))
            .unwrap_or_else(|| panic!("the mapping from {source} to {destination} is gone"));
        // Field by field, so that the failure names the one that moved
        assert_eq!(learned.properties.start_weight, properties.start_weight, "start weight {source} {destination}");
        assert_eq!(learned.properties.is_inhibitory, properties.is_inhibitory, "inhibitory {source} {destination}");
        assert_eq!(learned.properties.mode, properties.mode, "mode {source} {destination}");
        let (kept, wanted) = (&learned.properties.rule, &properties.rule);
        assert_eq!(kept.window, wanted.window, "window {source} {destination}");
        assert_eq!(kept.constant, wanted.constant, "constant {source} {destination}");
        assert_eq!(kept.ltp_multiplier, wanted.ltp_multiplier, "ltp {source} {destination}");
        assert_eq!(kept.ltd_multiplier, wanted.ltd_multiplier, "ltd {source} {destination}");
        assert_eq!(kept.learning_rate, wanted.learning_rate, "learning rate {source} {destination}");
        assert_eq!(kept.trace_decay_bursts, wanted.trace_decay_bursts, "trace decay {source} {destination}");
        assert_eq!(kept.max_weight, wanted.max_weight, "maximum weight {source} {destination}");
        assert_eq!(kept.one_sided_firing, wanted.one_sided_firing, "one sided firing {source} {destination}");
        assert!(kept.is_associative, "associative {source} {destination}");
        assert_eq!(learned.delay.bursts(), delay, "delay {source} {destination}");
        assert_eq!(learned.most_links, most_links, "limit {source} {destination}");
    }
    // Saved again, the same bytes
    assert!(loaded.to_file_bytes().unwrap() == made_up_genome().to_file_bytes().unwrap());
}

#[test]
fn the_stored_file_holds_the_learned_mappings_in_the_order_of_their_ids() {
    let GenomeStorageLiteOrFull::Lite(genome) = load(STORED_FILE).unwrap() else { unreachable!() };
    assert_eq!(genome.get_learned_mappings().len(), 3);
    let file = made_up_genome().to_file_bytes().unwrap();
    let saved = postcard::from_bytes::<GenomeStorageSaved<Fiq>>(&file[GENOME_FILE_HEADER_LENGTH..]).unwrap();
    let keys: Vec<Vec<u8>> = saved.learned_mappings.iter().map(|learned| postcard::to_allocvec(&(learned.source, learned.destination)).unwrap()).collect();
    assert!(keys.windows(2).all(|two| two[0] < two[1]), "not sorted by their IDs");
    // The list is followed only by the modulators, the owners and what was learned, so a list that is cut off is an error and never a genome with
    // fewer mappings
    let mut shorter = saved;
    shorter.learned_mappings.pop();
    assert!(load(&resealed(&file, &[postcard::to_allocvec(&shorter).unwrap(), vec![0; 5]].concat())).is_ok());
    let without_the_list = postcard::to_allocvec(&shorter).unwrap();
    assert!(matches!(load(&resealed(&file, &without_the_list[..without_the_list.len() - 1])), Err(GenomeFileLoadError::Decode(_))));
}

#[test]
fn the_order_the_learned_mappings_were_added_in_does_not_change_the_file() {
    let GenomeStorageLiteOrFull::Lite(genome) = made_up_genome() else { unreachable!() };
    let first = GenomeStorageLiteOrFull::Lite(genome).to_file_bytes().unwrap();
    let file = made_up_genome().to_file_bytes().unwrap();
    let mut saved = postcard::from_bytes::<GenomeStorageSaved<Fiq>>(&file[GENOME_FILE_HEADER_LENGTH..]).unwrap();
    saved.learned_mappings.reverse();
    // A list in another order is no error, and saving what loads gives the sorted list again
    // Without owners, a scope or learned data behind it
    let reordered = load(&resealed(&file, &[postcard::to_allocvec(&saved).unwrap(), vec![0; 5]].concat())).unwrap();
    assert!(reordered.to_file_bytes().unwrap() == first);
}

#[test]
fn a_learned_mapping_the_builder_would_refuse_is_an_error_at_load_and_names_its_ends() {
    let (memory, small, big) = (made_up_area("memory"), made_up_area("small"), made_up_area("big"));
    // The one from the memory area to the small area, found by its ends as the saved list is in the order of the IDs
    let place = |saved: &GenomeStorageSaved<Fiq>| saved.learned_mappings.iter().position(|learned| learned.source == memory && learned.destination == small).unwrap();
    fn load_error(
        place: impl FnOnce(&GenomeStorageSaved<Fiq>) -> usize,
        change: impl FnOnce(&mut SavedLearnedMapping),
    ) -> (CorticalIdentifier, CorticalIdentifier, GenomeBuilderError) {
        let result = damaged_by(|saved| {
            let first = place(saved);
            change(&mut saved.learned_mappings[first]);
        });
        let Err(GenomeFileLoadError::LearnedMapping { source_area, destination, error }) = result else { panic!("{:?}", result.err()) };
        (source_area, destination, error)
    }
    // A source that is not a memory area, and the error names the ends of the record as they were saved
    let (source_area, destination, error) = load_error(place, |learned| learned.source = big);
    assert_eq!((source_area, destination), (big, small));
    assert!(matches!(error, GenomeBuilderError::LearnedMappingSourceNotMemory(id) if id == big), "{error}");
    // An area that is not in the genome
    let (_, _, error) = load_error(place, |learned| learned.destination = id_of::<CSTProcessingInterconnect>(60_000));
    assert!(matches!(error, GenomeBuilderError::MissingCorticalID(_)), "{error}");
    // Settings that are not associative, and settings the rule refuses
    let (_, _, error) = load_error(place, |learned| learned.properties.rule.is_associative = false);
    assert!(matches!(error, GenomeBuilderError::LearnedMappingNotAssociative(..)), "{error}");
    let (_, _, error) = load_error(place, |learned| learned.properties.start_weight = -1.0);
    assert!(matches!(error, GenomeBuilderError::LearnedMappingSettingsRefused(..)), "{error}");
    let (_, _, error) = load_error(place, |learned| learned.properties.rule.learning_rate = 0.0);
    assert!(matches!(error, GenomeBuilderError::LearnedMappingSettingsRefused(..)), "{error}");
    // A pair twice
    let result = damaged_by(|saved| {
        let first = place(saved);
        let copy = SavedLearnedMapping {
            source: saved.learned_mappings[first].source,
            destination: saved.learned_mappings[first].destination,
            properties: saved.learned_mappings[first].properties.clone(),
            delay: saved.learned_mappings[first].delay,
            most_links: saved.learned_mappings[first].most_links,
            modulators: vec![],
        };
        saved.learned_mappings.push(copy);
    });
    let Err(GenomeFileLoadError::LearnedMapping { error, .. }) = result else { panic!("{:?}", result.err()) };
    assert!(matches!(error, GenomeBuilderError::LearnedMappingExists(..)), "{error}");
}

//endregion

//region Damage To The Header

#[test]
fn damage_to_the_header_alone_never_panics() {
    let file = made_up_genome().to_file_bytes().unwrap();
    for position in 0..GENOME_FILE_HEADER_LENGTH {
        for change in [0x00u8, 0x01, 0x7F, 0xFF] {
            let mut damaged = file.clone();
            damaged[position] = change;
            assert!(load_without_panic(&damaged), "position {position}");
        }
    }
}

//endregion


//region Memory

fn memory_id() -> CorticalIdentifier {
    id_of::<CSTProcessingMemory>(MEMORY)
}

fn capped_id() -> CorticalIdentifier {
    id_of::<CSTProcessingMemory>(CAPPED)
}

/// The saved form of the made up genome changed in its list of memory inputs, and the builder error it gives
fn memory_input_error(change: impl FnOnce(&mut Vec<SavedMemoryInput>)) -> GenomeBuilderError {
    builder_error(damaged_by(|saved| change(&mut saved.memory_inputs)).err().unwrap())
}

fn saved_input(source: CorticalIdentifier, memory: CorticalIdentifier, twin: Option<CorticalIdentifier>) -> SavedMemoryInput {
    SavedMemoryInput { source, memory, twin }
}

#[test]
fn the_made_up_genome_holds_two_memory_areas_and_four_inputs() {
    let GenomeStorageLiteOrFull::Lite(genome) = made_up_genome() else { unreachable!() };
    assert!(genome.contains_cortical_area_id(&memory_id()) && genome.contains_cortical_area_id(&capped_id()));
    let inputs = genome.get_memory_inputs();
    assert_eq!(inputs.len(), 4);
    let big = area_id::<CSTProcessingInterconnect>(11);
    let twin = area_id::<CSTProcessingInterconnect>(13);
    assert_eq!(inputs[&crate::feagi_genome::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier { source: big, memory: memory_id() }].twin, Some(twin));
    assert_eq!(inputs.values().filter(|input| input.twin.is_some()).count(), 1);
    assert!(inputs.keys().any(|input| input.source == memory_id() && input.memory == capped_id()), "an input from a memory area");
    // The saved form lists them in the order of their encoded IDs
    let file = made_up_genome().to_file_bytes().unwrap();
    let saved = postcard::from_bytes::<GenomeStorageSaved<Fiq>>(&file[GENOME_FILE_HEADER_LENGTH..]).unwrap();
    let keys: Vec<Vec<u8>> = saved
        .memory_inputs
        .iter()
        .map(|input| postcard::to_allocvec(&crate::feagi_genome::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier { source: input.source, memory: input.memory }).unwrap())
        .collect();
    assert!(keys.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn every_kind_of_broken_memory_input_is_its_own_error() {
    let (big, small, big_twin) = (area_id::<CSTProcessingInterconnect>(11), area_id::<CSTProcessingInterconnect>(12), area_id::<CSTProcessingInterconnect>(13));
    let (memory, capped) = (memory_id(), capped_id());

    let error = memory_input_error(|inputs| inputs[0].source = area_id::<CSTProcessingInterconnect>(250));
    assert!(matches!(error, GenomeBuilderError::MissingCorticalID(_)), "{error:?}");
    let error = memory_input_error(|inputs| inputs[0].memory = big);
    assert!(matches!(error, GenomeBuilderError::MemoryInputDestinationNotMemory(id) if id == big), "{error:?}");
    let error = memory_input_error(|inputs| inputs.push(saved_input(memory, memory, None)));
    assert!(matches!(error, GenomeBuilderError::MemoryInputIsOwnSource(id) if id == memory), "{error:?}");
    let error = memory_input_error(|inputs| {
        let copy = saved_input(inputs[0].source, inputs[0].memory, inputs[0].twin);
        inputs.push(copy);
    });
    assert!(matches!(error, GenomeBuilderError::MemoryInputExists(..)), "{error:?}");
    // The twin of another size, used twice, and of a memory source
    let error = memory_input_error(|inputs| {
        let with_twin = inputs.iter_mut().find(|input| input.twin.is_some()).unwrap();
        with_twin.twin = Some(small);
    });
    assert!(matches!(error, GenomeBuilderError::MemoryReplayTwinLayoutDiffers(source, twin) if source == big && twin == small), "{error:?}");
    let error = memory_input_error(|inputs| {
        inputs.push(saved_input(big_twin, memory, Some(big)));
        inputs.push(saved_input(big_twin, capped, Some(big)));
    });
    assert!(matches!(error, GenomeBuilderError::MemoryReplayTwinTaken(id) if id == big), "{error:?}");
    let error = memory_input_error(|inputs| {
        let from_memory = inputs.iter_mut().find(|input| input.source == memory).unwrap();
        from_memory.twin = Some(small);
    });
    assert!(matches!(error, GenomeBuilderError::MemoryReplaySourceIsMemory(id) if id == memory), "{error:?}");
}

/// The generator of a saved memory area
fn saved_memory_generator<'a>(saved: &'a mut GenomeStorageSaved<Fiq>, id: CorticalIdentifier) -> &'a mut crate::feagi_genome::data::genomes::genome_builder::tests::MemoryGenerator {
    let area = saved.areas.iter_mut().find(|area| area.id == id).unwrap();
    let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(generator)))) =
        &mut area.neurogenesis
    else {
        panic!("not a memory area")
    };
    generator
}

#[test]
fn a_file_whose_memory_area_holds_memories_loads_with_the_defaults() {
    // Counters, a birth number in the neuron data, and the switch that freezes learning, all set
    let loaded = damaged_by(|saved| *saved_memory_generator(saved, memory_id()) = memory_generator_with_memories(100)).unwrap();
    // Equal to the genome the file was made from, whose area holds none of it
    support::assert_same_genome(&made_up_genome(), &loaded);
    assert_eq!(made_up_genome().to_file_bytes().unwrap(), loaded.to_file_bytes().unwrap());
}

#[test]
fn a_memory_area_with_no_slots_or_a_potential_that_is_not_finite_in_a_file_is_an_error() {
    let error = builder_error(damaged_by(|saved| saved_memory_generator(saved, memory_id()).neuron_layout = linear(0)).err().unwrap());
    assert!(matches!(error, GenomeBuilderError::MemoryAreaHasNoSlots(id) if id == memory_id()), "{error:?}");
    let error = builder_error(damaged_by(|saved| saved_memory_generator(saved, capped_id()).neuron_layout = linear(u32::MAX as usize)).err().unwrap());
    assert!(matches!(error, GenomeBuilderError::MemoryAreaHasTooManySlots(_)), "{error:?}");
    for value in [f32::NAN, f32::INFINITY] {
        let error = builder_error(
            damaged_by(|saved| saved_memory_generator(saved, memory_id()).cortical_properties.pattern_firing_potential = CorticalAreaNeuronPotential::new(value))
                .err()
                .unwrap(),
        );
        assert!(matches!(error, GenomeBuilderError::MemoryAreaPotentialNotFinite(_)), "{error:?}");
    }
}

#[test]
fn a_memory_area_with_a_lifespan_it_cannot_count_in_a_file_is_an_error() {
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped::Period;
    let new_memory = damaged_by(|saved| saved_memory_generator(saved, memory_id()).cortical_properties.initial_lifespan = Period::new(0.0));
    let long_term = damaged_by(|saved| saved_memory_generator(saved, memory_id()).cortical_properties.longterm_threshold = Period::new(0.0));
    // 2^24 is the last number up to which `f32` has every whole number
    let too_long = damaged_by(|saved| saved_memory_generator(saved, memory_id()).cortical_properties.initial_lifespan = Period::new((1 << 25) as f32));
    let not_whole = damaged_by(|saved| saved_memory_generator(saved, memory_id()).cortical_properties.lifespan_growth = Period::new(0.5));
    let negative = damaged_by(|saved| saved_memory_generator(saved, memory_id()).cortical_properties.longterm_threshold = Period::new(-1.0));
    for loaded in [new_memory, long_term, too_long, not_whole, negative] {
        let error = builder_error(loaded.err().unwrap());
        assert!(
            matches!(error, GenomeBuilderError::MemoryAreaLifespanOutOfRange(id) if id == memory_id()),
            "{error:?}"
        );
    }
}

/// A genome that is only a source, a memory area and the twin of the source
fn small_memory_genome() -> GenomeStorageLiteOrFull<Fiq> {
    let (mut builder, region) = builder_with_region();
    let source = add_interconnect(&mut builder, region, "Source", 1, [2, 2, 1], [0, 0, 0]);
    let memory = add_memory_area(&mut builder, region, 1, memory_generator(8)).unwrap();
    builder.add_memory_input_with_new_twin(source, memory, id_of::<CSTProcessingInterconnect>(2)).unwrap();
    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
}

#[test]
fn the_small_memory_genome_survives_save_and_load_with_identical_bytes() {
    let genome = small_memory_genome();
    let bytes = genome.to_file_bytes().unwrap();
    let loaded = load(&bytes).unwrap();
    support::assert_same_genome(&genome, &loaded);
    assert_eq!(bytes, loaded.to_file_bytes().unwrap());
}

#[test]
fn any_single_changed_byte_of_a_file_with_memory_inputs_is_never_a_panic() {
    let file = small_memory_genome().to_file_bytes().unwrap();
    let content = &file[GENOME_FILE_HEADER_LENGTH..];
    let mut panicked = Vec::new();
    let mut tried = 0usize;
    for position in 0..content.len() {
        for change in [content[position] ^ 0xFF, 0x00, 0x01, 0x7F, 0x80, content[position].wrapping_add(1)] {
            if change == content[position] {
                continue;
            }
            let mut damaged = content.to_vec();
            damaged[position] = change;
            let bytes = resealed(&file, &damaged);
            tried += 1;
            if catch_unwind(AssertUnwindSafe(|| load(&bytes).is_ok())).is_err() {
                panicked.push((position, change));
            }
        }
    }
    println!("{tried} damaged files with memory inputs tried");
    assert!(panicked.is_empty(), "panics at (position, byte): {panicked:?}");
    // A file cut anywhere is an error
    for length in 0..content.len() {
        assert!(matches!(load(&resealed(&file, &content[..length])), Err(GenomeFileLoadError::Decode(_))), "content cut at {length}");
    }
}

//endregion

//region Copies For The Damage Tests

fn clone_region(region: &SavedInnerRegion) -> SavedInnerRegion {
    SavedInnerRegion {
        id: region.id,
        ancestor: region.ancestor,
        metadata: region.metadata.clone(),
        positioning: region.positioning,
        parent: region.parent,
        ports: region.ports.clone(),
    }
}

fn clone_area(area: &SavedArea<Fiq>) -> SavedArea<Fiq> {
    SavedArea { id: area.id, metadata: area.metadata.clone(), positioning: area.positioning, parent: area.parent, neurogenesis: area.neurogenesis.clone(), unit_area: area.unit_area, modulators: area.modulators.clone(), visible: area.visible, sub_group: area.sub_group.clone() }
}

fn clone_mapping(mapping: &SavedMappingEntry<Fiq>) -> SavedMappingEntry<Fiq> {
    SavedMappingEntry {
        source: mapping.source,
        destination: mapping.destination,
        entry: mapping.entry,
        rule: mapping.rule,
        source_layout: mapping.source_layout.clone(),
        destination_layout: mapping.destination_layout.clone(),
        synapse: mapping.synapse.clone(),
        delay: mapping.delay,
        modulators: mapping.modulators.clone(),
        stored: (),
    }
}

//endregion

//region Leak and Delay

/// The bytes the file holds for leak settings. They name no field, so a field or a variant that moved would otherwise load
/// as another one without an error. Each case sets one of the four choices to its second variant
#[test]
fn the_leak_settings_are_these_bytes_in_a_file() {
    let cases = [
        (homeostat(LeakRule::Counter, LeakTarget::Coefficient, LeakSetPoint::Area, SilentNeurons::OneSided), [1, 0, 0, 0]),
        (homeostat(LeakRule::Proportional, LeakTarget::Current, LeakSetPoint::Area, SilentNeurons::OneSided), [0, 1, 0, 0]),
        (homeostat(LeakRule::Proportional, LeakTarget::Coefficient, LeakSetPoint::PerNeuron, SilentNeurons::OneSided), [0, 0, 1, 0]),
        (homeostat(LeakRule::Proportional, LeakTarget::Coefficient, LeakSetPoint::Area, SilentNeurons::Unregulated), [0, 0, 0, 1]),
    ];
    for (settings, choices) in cases {
        let leak = LeakRegulationSettings { constant_leak: 0.5, homeostat: Some(settings) };
        let mut wanted = vec![0, 0, 0, 0x3F, 1];
        wanted.extend_from_slice(&choices);
        for number in [0.125f32, 16.0, 0.25, 0.375, 0.75] {
            wanted.extend_from_slice(&number.to_le_bytes());
        }
        // update_every_n_bursts and arm_bursts, which are periods
        for period in [3.0f32, 200.0] {
            wanted.extend_from_slice(&period.to_le_bytes());
        }
        wanted.push(1);
        wanted.extend_from_slice(&40.0f32.to_le_bytes());
        wanted.extend_from_slice(&0.0625f32.to_le_bytes());
        wanted.extend_from_slice(&5.0f32.to_le_bytes());
        wanted.extend_from_slice(&7.0f32.to_le_bytes());
        assert_eq!(postcard::to_allocvec(&leak).unwrap(), wanted, "{choices:?}");
        assert_eq!(postcard::from_bytes::<LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>>(&wanted).unwrap(), leak, "{choices:?}");
    }
}

#[test]
fn the_stored_file_holds_every_form_of_leak_and_delays_of_1_2_and_255() {
    let GenomeStorageLiteOrFull::Lite(genome) = load(STORED_FILE).unwrap() else { unreachable!() };
    for (area, leak) in made_up_leaks() {
        assert_eq!(genome.get_cortical_areas()[&area].get_leak(), Some(leak), "{area}");
    }
    assert_eq!(genome.get_cortical_areas().values().filter(|area| area.get_leak().is_some()).count(), made_up_leaks().len());
    let delays: HashSet<u8> = genome.get_mappings_voxel_to_voxel().values().flat_map(|mapping| mapping.get_mappings().values().map(|entry| entry.delay().bursts())).collect();
    assert_eq!(delays, HashSet::from([1, 2, 255]));
}

/// The place in the saved form of the area that has the first of the made up leaks
fn leaking_area(saved: &GenomeStorageSaved<Fiq>) -> usize {
    saved.areas.iter().position(|area| area.id == made_up_leaks()[0].0).unwrap()
}

#[test]
fn a_delay_of_0_in_a_file_is_an_error() {
    let file = made_up_genome().to_file_bytes().unwrap();
    let saved = || postcard::from_bytes::<GenomeStorageSaved<Fiq>>(&file[GENOME_FILE_HEADER_LENGTH..]).unwrap();
    let mut changed = saved();
    // The byte of the delay of one entry, found by changing it
    changed.mappings[0].delay = SynapticDelay::new(if changed.mappings[0].delay.bursts() == 200 { 201 } else { 200 }).unwrap();
    let (before, after) = (postcard::to_allocvec(&saved()).unwrap(), postcard::to_allocvec(&changed).unwrap());
    let places: Vec<usize> = (0..before.len()).filter(|&place| before[place] != after[place]).collect();
    assert_eq!(places.len(), 1);
    let mut content = before;
    content[places[0]] = 0;
    assert!(matches!(load(&resealed(&file, &content)), Err(GenomeFileLoadError::Decode(_))));
}

/// Writes a leak into the properties of a saved area of the legacy model, past what the builder checks
fn set_saved_leak(area: &mut SavedArea<Fiq>, leak: LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>) {
    let properties = area.neurogenesis.copy_editable_cortical_properties();
    let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(mut properties)) = properties else { panic!("not of the legacy model") };
    properties.cortical_properties.constant_leak = CorticalAreaNeuronPotential::new(leak.constant_leak);
    properties.cortical_properties.homeostat = leak.homeostat;
    let properties = NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties));
    area.neurogenesis = area.neurogenesis.with_editable_cortical_properties(properties).unwrap();
}

#[test]
fn a_leak_the_engine_would_refuse_is_an_error() {
    let refused = |leak: LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>| builder_error(damaged_by(|saved| {
        let area = leaking_area(saved);
        set_saved_leak(&mut saved.areas[area], leak);
    })
    .err()
    .unwrap());
    let mut wrong_way_round = homeostat(LeakRule::Proportional, LeakTarget::Current, LeakSetPoint::Area, SilentNeurons::OneSided);
    (wrong_way_round.min, wrong_way_round.max) = (2.0, 1.0);
    assert!(matches!(
        refused(LeakRegulationSettings { constant_leak: 0.0, homeostat: Some(wrong_way_round) }),
        GenomeBuilderError::LeakRefused(_, LeakRegulationError::BoundsNotValid)
    ));
    for constant_leak in [-0.5, f32::NAN, f32::INFINITY] {
        assert!(matches!(
            refused(LeakRegulationSettings { constant_leak, homeostat: None }),
            GenomeBuilderError::LeakRefused(_, LeakRegulationError::BaseNotValid)
        ), "{constant_leak}");
    }
}

//endregion

mod modulators;

#[test]
fn a_port_that_names_no_area_is_an_error() {
    let stranger = area_id::<CSTProcessingInterconnect>(200);
    let mut builder = GenomeBuilder::<Fiq>::init_void(
        metadata("Root"),
        TargetFrequency::new_from_frequency(10.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let signal = PortSignal {
        kind: None,
        signed: None,
        frame: None,
        positioning: None,
        source: PortSignalSource::Author,
    };
    for ports in [
        RegionPorts::new(vec![stranger], vec![], vec![]),
        RegionPorts::new(vec![], vec![stranger], vec![]),
        RegionPorts::new(vec![], vec![], vec![(stranger, signal)]),
    ] {
        let error = builder.set_region_ports(root, ports.clone()).unwrap_err();
        assert!(
            matches!(error, GenomeBuilderError::PortOfUnknownArea(area) if area == stranger),
            "{error}"
        );
        // And in a file, where the region is named
        let result = damaged_by(|saved| saved.root_region.ports = ports);
        assert!(
            matches!(
                result,
                Err(GenomeFileLoadError::BrainRegion {
                    error: GenomeBuilderError::PortOfUnknownArea(_),
                    ..
                })
            ),
            "{:?}",
            result.err()
        );
    }
}

#[test]
fn a_memory_area_takes_only_whole_periods_of_0_or_more_from_a_file() {
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped::Period;
    for value in [-1.0, 0.5, f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        let refractory = damaged_by(|saved| saved_memory_generator(saved, memory_id()).cortical_properties.refractory_period = Period::new(value));
        let snooze = damaged_by(|saved| saved_memory_generator(saved, memory_id()).cortical_properties.snooze_period = Period::new(value));
        for loaded in [refractory, snooze] {
            let error = builder_error(loaded.err().unwrap());
            assert!(
                matches!(error, GenomeBuilderError::MemoryAreaPeriodNotWhole(id) if id == memory_id()),
                "{value}: {error:?}"
            );
        }
    }
    // No upper limit
    for value in [0.0, 1.0, 65_536.0, 1.0e9] {
        let loaded = damaged_by(|saved| {
            let properties = &mut saved_memory_generator(saved, memory_id()).cortical_properties;
            properties.refractory_period = Period::new(value);
            properties.snooze_period = Period::new(value);
        });
        assert!(loaded.is_ok(), "{value}");
    }
}

//region Owners

const OWNED_UNIT: Unit = Unit::Motor(MotorUnit::RotaryMotor);

/// What a schema 11 file holds, as schema 12 saved it: no scope and no owners behind it
fn as_schema_12(schema_11: &[u8]) -> Vec<u8> {
    let mut bytes = resealed(schema_11, &[&schema_11[GENOME_FILE_HEADER_LENGTH..], &[0, 0]].concat());
    bytes[MARKER_LENGTH..MARKER_LENGTH + SCHEMA_LENGTH].copy_from_slice(&12u16.to_le_bytes());
    bytes
}

/// The same as this core saves it: and nothing left out, no links and no replay patterns
fn as_schema_13(schema_11: &[u8]) -> Vec<u8> {
    let schema_12 = as_schema_12(schema_11);
    let mut bytes = resealed(&schema_12, &[&schema_12[GENOME_FILE_HEADER_LENGTH..], &[0, 0, 0]].concat());
    bytes[MARKER_LENGTH..MARKER_LENGTH + SCHEMA_LENGTH].copy_from_slice(&GENOME_FILE_SCHEMA.to_le_bytes());
    bytes
}

#[test]
fn genome_files_of_schema_12_load_and_a_genome_that_holds_learned_data_is_damaged() {
    support::assert_same_genome(&made_up_genome(), &load(&as_schema_12(STORED_FILE)).unwrap());
    let current = as_schema_13(STORED_FILE);
    let content = &current[GENOME_FILE_HEADER_LENGTH..];
    // Data to play memories back left out, and a replay pattern that no version writes yet
    for (tail, held) in [([1, 0, 0], true), ([0, 0, 1], false)] {
        let changed = resealed(&current, &[&content[..content.len() - 3], &tail].concat());
        let refused = load(&changed).err().expect("loaded");
        assert_eq!(matches!(refused, GenomeFileLoadError::LearnedDataInGenome), held, "{refused}");
    }
}

fn owner_uuid(number: u8) -> AgentUuidBytes {
    AgentUuidBytes::try_from_id_bytes([number; 16]).unwrap()
}

fn record(kind: Unit, group: u16, areas: &[CorticalIdentifier]) -> OwnerRecord {
    let unit = OwnedUnit { kind, asked_group: 0, group, areas: heapless::Vec::from_slice(areas).unwrap() };
    OwnerRecord { label: heapless::String::try_from("Ümit's camera").unwrap(), units: vec![unit] }
}

/// The record of the made up motor with channels, which is in group 2
fn motor_record() -> OwnerRecord {
    record(OWNED_UNIT, 2, &[area_id::<CSTMotorUnitArea>(16)])
}

fn made_up_lite() -> GenomeStorageLite<Fiq> {
    let GenomeStorageLiteOrFull::Lite(genome) = made_up_genome() else { unreachable!() };
    genome
}

fn lite(bytes: &[u8]) -> GenomeStorageLite<Fiq> {
    let GenomeStorageLiteOrFull::Lite(genome) = load(bytes).unwrap() else { unreachable!() };
    genome
}

fn bytes_of(genome: GenomeStorageLite<Fiq>) -> Vec<u8> {
    GenomeStorageLiteOrFull::Lite(genome).to_file_bytes().unwrap()
}

/// The made up genome with two owners of one area each, made in the scope `here`
fn owned_genome() -> (GenomeStorageLite<Fiq>, [CorticalIdentifier; 2]) {
    let mut genome = made_up_lite();
    let areas = [area_id::<CSTMotorUnitArea>(16), area_id::<CSTSensorUnitArea>(14)];
    genome.unit_owners.insert(owner_uuid(2), record(Unit::Sensor(SensorUnit::DigitalGpio), 1, &areas[1..]));
    genome.unit_owners.insert(owner_uuid(1), motor_record());
    genome.owner_scope = Some("here".to_string());
    (genome, areas)
}

/// A file of a brain that the engine runs, with a sensor and a motor, each kept for an agent, in the scope `here`
pub(crate) fn owned_file() -> Vec<u8> {
    let mut builder = GenomeBuilder::<Fiq>::init_essentials_genome(TargetFrequency::new_from_frequency(100.0).unwrap());
    let root = *builder.get_root_region_id();
    let mut add = |unit: Unit, x: i64| {
        let anchor = GenomeObjectCoordinate3D::new_from_array([x, 0, 0]);
        let response = builder.add_cortical_unit(CorticalUnitSpawnRequest::new(unit), anchor, root).unwrap();
        response.generated_cortical_identifiers().to_vec()
    };
    let (motor, sensor) = (add(OWNED_UNIT, 40), add(Unit::Sensor(SensorUnit::MiscInput), -40));
    let mut genome = builder.export_as_storage_genome_lite();
    genome.unit_owners.insert(owner_uuid(1), record(OWNED_UNIT, 0, &motor));
    genome.unit_owners.insert(owner_uuid(2), record(Unit::Sensor(SensorUnit::MiscInput), 0, &sensor));
    genome.owner_scope = Some("here".to_string());
    bytes_of(genome)
}

/// What leads from where to where, which dropping owners must not change
fn connections(genome: &GenomeStorageLite<Fiq>) -> Vec<String> {
    let mut all: Vec<String> = genome
        .mappings_voxel_to_voxel
        .iter()
        .map(|(pair, mapping)| format!("mapping {} {} {}", pair.source, pair.destination, mapping.get_mappings().len()))
        .chain(genome.memory_inputs.keys().map(|input| format!("memory {} {}", input.source, input.memory)))
        .chain(genome.learned_mappings.keys().map(|pair| format!("learned {} {}", pair.source, pair.destination)))
        .collect();
    all.sort();
    all
}

#[test]
fn a_file_of_schema_11_loads_without_owners_and_with_every_connection() {
    assert_eq!(STORED_FILE[MARKER_LENGTH], 11);
    let genome = lite(STORED_FILE);
    assert!(genome.unit_owners.is_empty() && genome.owner_scope.is_none());
    assert!(!connections(&genome).is_empty());
    assert_eq!(connections(&genome), connections(&made_up_lite()));
}

#[test]
fn owners_and_their_scope_survive_save_and_load() {
    let (genome, _) = owned_genome();
    let (owners, scope, expected) = (genome.unit_owners.clone(), genome.owner_scope.clone(), connections(&genome));
    let file = bytes_of(genome);
    assert_eq!(file[MARKER_LENGTH], 13);
    let loaded = lite(&file);
    assert_eq!(loaded.unit_owners, owners);
    assert_eq!(loaded.owner_scope, scope);
    assert_eq!(connections(&loaded), expected);
    assert_eq!(bytes_of(loaded), file);
}

#[test]
fn a_copy_to_share_and_an_exported_circuit_have_no_owners_and_every_connection() {
    let (mut genome, _) = owned_genome();
    let scope = "a-scope-nothing-else-says";
    genome.owner_scope = Some(scope.to_string());
    let has_scope = |bytes: &[u8]| bytes.windows(scope.len()).any(|part| part == scope.as_bytes());
    let (mut whole, _) = owned_genome();
    whole.owner_scope = Some(scope.to_string());
    assert!(has_scope(&bytes_of(whole)), "or the search says nothing");
    let expected = connections(&genome);
    let bytes = bytes_of(genome.without_owners());
    assert!(!has_scope(&bytes), "the scope is in the file to share");
    let shared = lite(&bytes);
    assert!(shared.unit_owners.is_empty() && shared.owner_scope.is_none());
    assert_eq!(connections(&shared), expected);

    let (genome, _) = owned_genome();
    let root = *genome.get_root_brain_region_id();
    let whole = genome.into_region(&root).unwrap();
    assert!(whole.unit_owners.is_empty() && whole.owner_scope.is_none());
    assert_eq!(connections(&whole), expected);

    let (genome, _) = owned_genome();
    let region = *genome.inner_brain_regions.keys().next().unwrap();
    let part = genome.into_region(&region).unwrap();
    assert!(part.unit_owners.is_empty() && part.owner_scope.is_none());
}

#[test]
fn a_wrong_list_of_owners_is_refused() {
    let refused = |change: fn(&mut GenomeStorageLite<Fiq>, [CorticalIdentifier; 2])| {
        let (mut genome, areas) = owned_genome();
        change(&mut genome, areas);
        load(&bytes_of(genome)).err().expect("a wrong list loaded")
    };
    let missing = refused(|genome, _| {
        genome.unit_owners.insert(owner_uuid(3), record(OWNED_UNIT, 2, &[area_id::<CSTProcessingInterconnect>(200)]));
    });
    assert!(matches!(missing, GenomeFileLoadError::OwnedAreaMissing(_)), "{missing}");
    let two_owners = refused(|genome, _| {
        genome.unit_owners.insert(owner_uuid(3), motor_record());
    });
    assert!(matches!(two_owners, GenomeFileLoadError::AreaOwnedTwice(_)), "{two_owners}");
    let other_kind = refused(|genome, _| genome.unit_owners.get_mut(&owner_uuid(1)).unwrap().units[0].kind = Unit::Sensor(SensorUnit::DigitalGpio));
    assert!(matches!(other_kind, GenomeFileLoadError::OwnedAreaDiffers(_)), "{other_kind}");
    let other_group = refused(|genome, _| genome.unit_owners.get_mut(&owner_uuid(1)).unwrap().units[0].group = 3);
    assert!(matches!(other_group, GenomeFileLoadError::OwnedAreaDiffers(_)), "{other_group}");
    let no_unit = refused(|genome, _| {
        genome.unit_owners.insert(owner_uuid(3), record(OWNED_UNIT, 2, &[area_id::<CSTProcessingInterconnect>(4)]));
    });
    assert!(matches!(no_unit, GenomeFileLoadError::OwnedAreaDiffers(_)), "{no_unit}");
    let empty = refused(|genome, _| genome.unit_owners.get_mut(&owner_uuid(1)).unwrap().units[0].areas.clear());
    assert!(matches!(empty, GenomeFileLoadError::OwnedUnitWithoutAreas), "{empty}");
    let unit_twice = refused(|genome, _| {
        let owner = genome.unit_owners.get_mut(&owner_uuid(1)).unwrap();
        let mut again = owner.units[0].clone();
        again.areas.clear();
        owner.units.push(again);
    });
    assert!(matches!(unit_twice, GenomeFileLoadError::OwnerListedTwice), "{unit_twice}");

    // The second UUID written over with the first, then with zeros
    let file = bytes_of(owned_genome().0);
    let content = &file[GENOME_FILE_HEADER_LENGTH..];
    let at = content.windows(16).rposition(|window| window == [2; 16]).unwrap();
    let written_over = |byte: u8| {
        let mut changed = content.to_vec();
        changed[at..at + 16].fill(byte);
        load(&resealed(&file, &changed)).err().expect("a wrong UUID loaded")
    };
    assert!(matches!(written_over(1), GenomeFileLoadError::OwnerListedTwice));
    assert!(matches!(written_over(0), GenomeFileLoadError::Decode(_)));
}

#[test]
fn a_list_of_owners_cut_short_or_under_the_other_number_is_refused() {
    let file = bytes_of(owned_genome().0);
    let content = &file[GENOME_FILE_HEADER_LENGTH..];
    let owners_start = bytes_of(made_up_lite()).len() - GENOME_FILE_HEADER_LENGTH - 2;
    for length in owners_start..content.len() {
        assert!(matches!(load(&resealed(&file, &content[..length])), Err(GenomeFileLoadError::Decode(_))), "cut at {length}");
    }
    assert!(matches!(load(&resealed(&file, &[content, &[0]].concat())), Err(GenomeFileLoadError::TrailingBytes(1))));
    let mut renumbered = file.clone();
    renumbered[MARKER_LENGTH] = 11;
    assert!(matches!(load(&renumbered), Err(GenomeFileLoadError::TrailingBytes(_))));
    let mut renumbered = STORED_FILE.to_vec();
    renumbered[MARKER_LENGTH] = 12;
    assert!(matches!(load(&renumbered), Err(GenomeFileLoadError::Decode(_))));
}

//endregion
