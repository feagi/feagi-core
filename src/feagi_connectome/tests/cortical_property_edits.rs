#![cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]

use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditCorticalAreaProperties, ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum};
use crate::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;

type FIQ = FeagiIndexQuantizationStandard;
type Engine = CPURayonBurstEngine<FIQ, ()>;

/// An engine with two small Feagi Legacy areas, their generator, and their indexes
fn engine_with_areas() -> (Engine, NeurogenesisGeneratorUniformDefault<FIQ, NMFeagiLegacyQuantStandard32Bit>, [EngineCorticalIndex<u16>; 2]) {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
            is_psp_uniform: false,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
            2, 3, 4, 1,
        ])),
        cortical_properties: NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::QUANT_ONE,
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
            is_accumulating_charge: true,
            constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
            homeostat: None,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: zero,
            firing_threshold_increment_y: zero,
            firing_threshold_increment_z: zero,
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
    };

    let mut engine: Engine = block_on_thread(<Engine as BurstEngine<FIQ, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters::default(), BurstEngineIndex(0), ())).unwrap();
    let mut add = || {
        let add = ConnectomeReshapeStepCorticalAreaAdd {
            cortical_area_neurogenesis: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator.clone()))),
        };
        match block_on_thread(engine.run_connectome_edit(add.into())).unwrap() {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => added.new_cortical_index,
            _ => panic!("wrong resultant"),
        }
    };
    let indexes = [add(), add()];
    (engine, generator, indexes)
}

#[test]
fn cortical_properties_are_edited_in_a_bursting_engine() {
    let (mut engine, generator, indexes) = engine_with_areas();
    block_on_thread(engine.run_burst(false));

    let mut properties = generator.copy_editable_cortical_properties();
    properties.universal_properties.is_psp_uniform = true;
    properties.cortical_properties.firing_threshold = CorticalAreaNeuronPotential::new(5.0);
    properties.cortical_variance.firing_threshold_increment_z = CorticalAreaNeuronPotential::new(0.5);

    for index in indexes {
        let edit = ConnectomeEditCorticalAreaProperties {
            engine_cortical_index: index,
            new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties.clone())),
        };
        let Ok(ConnectomeEditResultantEnum::CorticalAreaProperties(edited)) = block_on_thread(engine.run_connectome_edit(edit.into())) else {
            panic!("not edited")
        };
        assert_eq!(edited.engine_cortical_index, index);
        block_on_thread(engine.run_burst(false));
    }
}

#[test]
fn invalid_edits_are_refused_without_corruption() {
    let (mut engine, generator, indexes) = engine_with_areas();

    let absent = ConnectomeEditCorticalAreaProperties {
        engine_cortical_index: EngineCorticalIndex::new(7),
        new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(generator.copy_editable_cortical_properties())),
    };
    let Err(error) = block_on_thread(engine.run_connectome_edit(absent.into())) else { panic!("edited an absent area") };
    assert!(matches!(error, ConnectomeEditError::InvalidCorticalAreaIndex(_)));
    assert!(!error.is_connectome_corrupted());

    let other_model = ConnectomeEditCorticalAreaProperties {
        engine_cortical_index: indexes[0],
        new_properties: NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeuronModelEditableCorticalProperties {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        })),
    };
    let Err(error) = block_on_thread(engine.run_connectome_edit(other_model.into())) else { panic!("edited as another model") };
    assert!(matches!(error, ConnectomeEditError::MismatchedNeuronModel(_)));
    assert!(!error.is_connectome_corrupted());

    block_on_thread(engine.run_burst(false));
}
