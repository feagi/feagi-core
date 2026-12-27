#![cfg(feature = "std")]

use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisByGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::wrapped::Period;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::NMFeagiSimpleDataNeuronInternal;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM, CorticalTypedSpawningRequest};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder, GenomeBuilderError};

type FIQ = FeagiIndexQuantizationStandard;

/// A spawning request of every cortical subtype
fn requests() -> [CorticalTypedSpawningRequest<FIQ>; 4] {
    [
        CSTFoundationPower::new_default_spawning_request_for::<FIQ, NMExclusivePowerQuantFloat32>(()),
        CSTProcessingInterconnect::new_default_spawning_request_for::<FIQ, NMFeagiSimpleQuantStandard32Bit>(()),
        CSTSensorUnitArea::new_default_spawning_request_for::<FIQ, NMFeagiSimpleQuantStandard32Bit>(()),
        CSTMotorUnitArea::new_default_spawning_request_for::<FIQ, NMFeagiSimpleQuantStandard32Bit>(()),
    ]
}

/// The index in [`requests`] of power
const POWER_INDEX: usize = 0;

/// Whether each [`requests`] subtype may sit in the root and in an inner region.
const ALLOWED_IN_ROOT_AND_INNER: [(bool, bool); 4] = [(true, false), (false, true), (true, true), (true, true)];

/// A builder with its root region, and one inner region
fn builder_with_regions() -> (GenomeBuilder<FIQ>, BrainRegionID, BrainRegionID) {
    let mut builder = GenomeBuilder::<FIQ>::init_void(
        GenomeObjectMetadata::new("Root".to_string(), String::new()),
        TargetFrequency::new_from_frequency(30.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root_id = builder.get_root_region_id().clone();
    let inner_id = builder.add_brain_region(
        GenomeObjectMetadata::new("Inner".to_string(), String::new()),
        Default::default(),
        root_id,
        BrainRegionIDBuilder::default(),
    ).unwrap();
    (builder, root_id, inner_id)
}

#[test]
fn specific_cortical_id_must_match_the_neurogenesis_type() {
    for id_index in 0..requests().len() {
        for (neurogenesis_index, request) in requests().into_iter().enumerate() {
            let cortical_id = requests()[id_index].roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD).unwrap();
            let (mut builder, root_id, inner_id) = builder_with_regions();
            let region_id = if neurogenesis_index == POWER_INDEX { root_id } else { inner_id };

            let result = builder.add_cortical_area_with_neurogenesis_and_specific_id(
                GenomeObjectMetadata::new("Area".to_string(), String::new()),
                Default::default(),
                region_id,
                cortical_id,
                request.export_internal_neurogenesis(),
            );

            if id_index == neurogenesis_index {
                assert_eq!(result.unwrap(), cortical_id);
            } else {
                assert!(
                    matches!(result, Err(GenomeBuilderError::MismatchedCorticalIDType(id)) if id == cortical_id),
                    "ID of type {id_index} was not rejected for neurogenesis of type {neurogenesis_index}"
                );
            }
        }
    }
}

#[test]
fn cortical_areas_must_be_in_an_allowed_region() {
    for index in 0..requests().len() {
        for in_root in [true, false] {
            let (mut builder, root_id, inner_id) = builder_with_regions();
            let region_id = if in_root { root_id } else { inner_id };
            let [by_request, by_neurogenesis] = [0, 1].map(|_| requests().into_iter().nth(index).unwrap());
            let cortical_id = by_neurogenesis.roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD).unwrap();

            let request_result = builder.add_cortical_area_with_spawning_request(
                GenomeObjectMetadata::new("Area".to_string(), String::new()),
                Default::default(),
                region_id,
                by_request,
            );
            // Another builder, as the power ID is always the same and would collide
            let (mut builder, root_id, inner_id) = builder_with_regions();
            let region_id = if in_root { root_id } else { inner_id };
            let specific_id_result = builder.add_cortical_area_with_neurogenesis_and_specific_id(
                GenomeObjectMetadata::new("Area".to_string(), String::new()),
                Default::default(),
                region_id,
                cortical_id,
                by_neurogenesis.export_internal_neurogenesis(),
            );

            for result in [request_result, specific_id_result] {
                let (root, inner) = ALLOWED_IN_ROOT_AND_INNER[index];
                if (in_root && root) || (!in_root && inner) {
                    result.unwrap();
                } else {
                    assert!(
                        matches!(result, Err(GenomeBuilderError::DisallowedRegionForCorticalArea(..))),
                        "Type {index} was not rejected with in_root = {in_root}"
                    );
                }
            }
        }
    }
}

#[test]
fn essentials_genome_maps_power_through_two_areas() {
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap())
        .export_as_storage_genome_lite();

    // The power ID is always the same, so any rolled one is the one in the genome
    let [power, ..] = requests();
    let power_id = power.roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD).unwrap();
    assert_eq!(genome.get_cortical_areas().len(), 3);
    assert!(genome.contains_cortical_area_id(&power_id));

    let mappings = genome.get_mappings_voxel_to_voxel();
    assert_eq!(mappings.len(), 2);
    let destination_of = |source| mappings.keys().find(|id| id.source == source).unwrap().destination;
    let first_area = destination_of(power_id);
    let second_area = destination_of(first_area);
    assert_ne!(first_area, second_area);
    for area in [first_area, second_area] {
        assert!(CSTProcessingInterconnect::owns_cortical_identifier(&area));
        assert!(genome.contains_cortical_area_id(&area));
    }

    for mapping in mappings.values() {
        let entry = mapping.get_mappings().values().next().unwrap();
        assert!(genome.get_connectivity_rules().contains_key(&entry.connectivity_rule_id()));
        let SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) = entry.synapse_model_parameters() else {
            panic!("not a multiplier mapping");
        };
        // A single voxel map generates a single synapse
        assert_eq!(generator.get_number_synapses_to_allocate().quant_to_usize(), 1);
    }
}

#[test]
fn only_a_full_export_keeps_stored_neuron_data() {
    type NM = NMFeagiSimpleQuantStandard32Bit;
    type CST = CSTProcessingInterconnect;

    // A builder with an area whose stored neurons differ from each other
    let builder = || {
        let defaults = <NM as CorticalSubTypeNM<CST>>::spawn_neurogenesis_generator::<FIQ, <CST as CorticalSubType>::NeuronLayoutDefault<FIQ>>();
        let start = defaults.start_data();
        let storage = NeurogenesisByStorage::<FIQ, NM>::new(
            defaults.neuron_layout,
            defaults.universal_properties,
            defaults.cortical_properties,
            defaults.cortical_internal,
            defaults.cortical_variance,
            [Period::QUANT_ZERO, Period::QUANT_ONE].map(|refractory_countdown| NMFeagiSimpleDataNeuronInternal { refractory_countdown }).to_vec(),
            start,
        );
        let stored_text = format!("{storage:?}");
        let (mut builder, _, inner_id) = builder_with_regions();
        let cortical_id = builder.add_cortical_area_with_typed_parameters::<CST>(
            GenomeObjectMetadata::new("Area".to_string(), String::new()),
            Default::default(),
            inner_id,
            (),
            <NM as CorticalSubTypeNM<CST>>::wrap_for_subtype::<NMNeurogenesisStorageOrGeneratorTag<FIQ>>(NeurogenesisStorageOrGenerator::Storage(storage)),
        ).unwrap();
        (builder, cortical_id, stored_text)
    };

    let (full, cortical_id, stored_text) = builder();
    let full = full.export_as_storage_genome_full();
    assert!(format!("{:?}", full.get_cortical_area(&cortical_id).unwrap()).contains(&stored_text));

    let (lite, cortical_id, _) = builder();
    let lite = lite.export_as_storage_genome_lite();
    assert!(!format!("{:?}", lite.get_cortical_area(&cortical_id).unwrap()).contains("NeurogenesisByStorage"));
}
