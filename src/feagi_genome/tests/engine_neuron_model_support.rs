//! The CPU engine refuses an area whose neuron model it can't run, before anything changes. Such an area would panic it on its next
//! burst, or take charge and never fire

use super::common::FIQ;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedElementBase;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_bfloat_16::NMExclusiveDeathQuantBFloat16;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_16::NMExclusiveDeathQuantFloat16;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_32::NMExclusiveDeathQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::quant_float_64::NMExclusiveDeathQuantFloat64;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_death::quantizations::NMExclusiveDeathQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_death::{
    NMExclusiveDeathDataCorticalInternal, NMExclusiveDeathDataCorticalProperties, NMExclusiveDeathDataCorticalVariance,
    NMExclusiveDeathDataNeuronInternal,
};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_bfloat_16::NMExclusivePowerQuantBFloat16;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_64::NMExclusivePowerQuantFloat64;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeStepCorticalAreaAdd;
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::feagi_connectome::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::genome_worker::genome_load::engine_runs;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;

type Engine = CPURayonBurstEngine<FIQ, ()>;
type Neurogenesis = NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>;

macro_rules! death {
    ($NM:ty, $quant:ident) => {
        NMEnum::ExclusiveDeath(NMExclusiveDeathQuantEnum::$quant(NeurogenesisStorageOrGenerator::Generator(
            NeurogenesisGeneratorUniformDefault::<FIQ, $NM> {
                universal_properties: NeuronModelUniversalCorticalProperties {
                    cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ZERO,
                    is_psp_uniform: true,
                    is_psp_using_neuron_potential: false,
                },
                neuron_layout: NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(
                    DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([2, 1, 1, 1]),
                ),
                cortical_properties: NMExclusiveDeathDataCorticalProperties::new(),
                cortical_internal: NMExclusiveDeathDataCorticalInternal::new(),
                cortical_variance: NMExclusiveDeathDataCorticalVariance::new(),
                neuron_internal: NMExclusiveDeathDataNeuronInternal::new(),
            },
        )))
    };
}

macro_rules! spawned {
    ($Area:ident, $NM:ty) => {
        Neurogenesis::from($Area::new_default_spawning_request_for::<FIQ, $NM>(()).export_internal_neurogenesis())
    };
}

fn engine() -> Engine {
    block_on_thread(<Engine as BurstEngine<FIQ, ()>>::init_burst_engine(
        CPURayonBurstEngineInitParameters::default(),
        BurstEngineIndex(0),
        (),
    ))
    .unwrap()
}

fn add(engine: &mut Engine, neurogenesis: Neurogenesis) -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {
    let step = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis };
    block_on_thread(engine.run_connectome_edit(step.into()))
}

#[test]
fn an_area_the_engine_cant_run_is_refused_and_the_brain_goes_on() {
    let cases: [(&str, Neurogenesis); 9] = [
        ("power f16", spawned!(CSTFoundationPower, NMExclusivePowerQuantFloat16)),
        ("power bf16", spawned!(CSTFoundationPower, NMExclusivePowerQuantBFloat16)),
        ("power f64", spawned!(CSTFoundationPower, NMExclusivePowerQuantFloat64)),
        ("death f16", death!(NMExclusiveDeathQuantFloat16, Float16)),
        ("death bf16", death!(NMExclusiveDeathQuantBFloat16, BFloat16)),
        ("death f32", death!(NMExclusiveDeathQuantFloat32, Float32)),
        ("death f64", death!(NMExclusiveDeathQuantFloat64, Float64)),
        ("simple", spawned!(CSTProcessingInterconnect, NMFeagiSimpleQuantStandard32Bit)),
        ("advanced", spawned!(CSTProcessingInterconnect, NMFeagiAdvancedQuantStandard32Bit)),
    ];
    // A load asks this before it drops the old brain, so both have to say the same
    let runs = |neurogenesis: &Neurogenesis| engine_runs(neurogenesis.kind());
    assert!(runs(&spawned!(CSTFoundationPower, NMExclusivePowerQuantFloat32)));
    assert!(runs(&spawned!(CSTProcessingInterconnect, NMFeagiLegacyQuantStandard32Bit)));
    for (name, neurogenesis) in cases {
        assert!(!runs(&neurogenesis), "{name}");
        let mut engine = engine();
        add(&mut engine, spawned!(CSTFoundationPower, NMExclusivePowerQuantFloat32)).unwrap();
        add(&mut engine, spawned!(CSTProcessingInterconnect, NMFeagiLegacyQuantStandard32Bit)).unwrap();
        let refused = add(&mut engine, neurogenesis);
        assert!(
            matches!(&refused, Err(error @ ConnectomeEditError::ConnectomeReshapingError(_)) if !error.is_connectome_corrupted()),
            "{name} was not refused"
        );
        assert_eq!(engine.get_connectome_allocator_and_connectome_data().1.table_cortical.cortical_lookups.len(), 2, "{name}");
        block_on_thread(BurstEngine::<FIQ, ()>::run_burst(&mut engine, false));
    }
}
