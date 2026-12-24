//! The settings a new area of a unit starts with, written in one place.

use crate::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::basis::cortical_area::{CorticalSubType, CorticalSubTypeNM, CorticalTypedSpawningRequest};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_io_units::UnitAreaRole;

type Generator<FIQ> = <NMFeagiLegacyQuantStandard32Bit as NeuronModel>::NeurogenesisByGenerator<FIQ>;

/// The generator of a new area of a unit: FEAGI legacy neurons at 32 bits, as many voxels as `size`
/// and one neuron in each, and the firing threshold the unit says.
///
/// A new unit starts this way whatever the defaults of its area type are: those are for areas made
/// by hand, and differ in the refractory period and in holding the charge.
fn generator<FIQ: FeagiIndexQuantization>(mut generator: Generator<FIQ>, size: [u32; 3], firing_threshold: f32) -> Generator<FIQ> {
    let [x, y, z] = size.map(|side| side as usize);
    generator.universal_properties = NeuronModelUniversalCorticalProperties {
        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
        is_psp_uniform: false,
        is_psp_using_neuron_potential: true,
    };
    generator.neuron_layout =
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, y, z, 1]));
    generator.cortical_properties = NMFeagiLegacyDataCorticalProperties {
        refractory_period: Period::QUANT_ZERO,
        firing_threshold: CorticalAreaNeuronPotential::new(firing_threshold),
        leak_coefficient: CorticalAreaNeuronPotential::QUANT_ZERO,
        leak_variability: CorticalAreaNeuronPotential::QUANT_ZERO,
        postsynaptic_current: CorticalAreaNeuronPotential::QUANT_ZERO,
        postsynaptic_current_max: CorticalAreaNeuronPotential::QUANT_ZERO,
        degeneration: CorticalAreaNeuronPotential::QUANT_ZERO,
        firing_threshold_limit: CorticalAreaNeuronPotential::QUANT_ZERO,
        excitability: CorticalAreaNeuronPotential::QUANT_ONE,
        consecutive_fire_count_max: 0,
        snooze_period: Period::QUANT_ZERO,
        is_accumulating_charge: false,
    };
    generator.cortical_internal = Default::default();
    generator.cortical_variance = NMFeagiLegacyDataCorticalVariance {
        firing_threshold_increment_x: CorticalAreaNeuronPotential::QUANT_ZERO,
        firing_threshold_increment_y: CorticalAreaNeuronPotential::QUANT_ZERO,
        firing_threshold_increment_z: CorticalAreaNeuronPotential::QUANT_ZERO,
    };
    generator.neuron_internal = NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ZERO };
    generator
}

/// The request to make one new area of a sensor or a motor unit
pub(crate) fn spawning_request<FIQ: FeagiIndexQuantization>(role: UnitAreaRole, size: [u32; 3], firing_threshold: f32) -> CorticalTypedSpawningRequest<FIQ> {
    match role {
        UnitAreaRole::Sensor { .. } => {
            let base = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTSensorUnitArea>>::spawn_neurogenesis_generator::<
                FIQ,
                <CSTSensorUnitArea as CorticalSubType>::NeuronLayoutDefault<FIQ>,
            >();
            let wrapped = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTSensorUnitArea>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(generator(
                base,
                size,
                firing_threshold,
            ));
            CSTSensorUnitArea::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(wrapped, ())
        }
        UnitAreaRole::Motor { .. } => {
            let base = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTMotorUnitArea>>::spawn_neurogenesis_generator::<
                FIQ,
                <CSTMotorUnitArea as CorticalSubType>::NeuronLayoutDefault<FIQ>,
            >();
            let wrapped = <NMFeagiLegacyQuantStandard32Bit as CorticalSubTypeNM<CSTMotorUnitArea>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(generator(
                base,
                size,
                firing_threshold,
            ));
            CSTMotorUnitArea::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(wrapped, ())
        }
    }
}
