//! Charges and fires of legacy neurons with a self-tuning leak, over 500 bursts for each of its 8 kinds of settings. Recorded with
//! the leak kept apart from the neuron model: moving or reshaping it must give the same bits

use super::leak_regulation_tests::leak_edit;
use super::plastic_synapses_tests::{add_cortical_area, add_mapping, all_to_all, area_neurogenesis_with, layout, new_engine, run_burst, Area, Engine};
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd};
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

const NEURONS: usize = 16;
const BURSTS: usize = 500;

/// Digest of all fires and charges, and the number of fires: by rule, then set point, then target
const RECORDED: [(u64, u32); 8] = [
    (7946695648450979685, 792),
    (8604382975751560676, 413),
    (13428024977530837004, 736),
    (8369244480098138691, 269),
    (5196344853497564985, 931),
    (17499142200782443127, 531),
    (5719200230983800995, 813),
    (15568781974220367374, 308),
];

fn set_leak(engine: &mut Engine, area: Area, constant_leak: f32, homeostat: LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>) {
    let edit = leak_edit(&engine.rayon_data, area, constant_leak, Some(homeostat));
    block_on_thread(engine.run_connectome_edit(edit.into())).expect("the engine takes the leak");
}

fn add_power(engine: &mut Engine, psp: f32) -> Area {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(1),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
    };
    let neurogenesis = NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator)));
    add_cortical_area(engine, ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis })
}

/// Neurons with thresholds from 1 to 3.25, so that they fire at different rates and the highest not at all
fn add_neurons(engine: &mut Engine) -> Area {
    let mut neurogenesis = area_neurogenesis_with(NEURONS, 1.0, |properties| {
        properties.firing_threshold = CorticalAreaNeuronPotential::new(1.0);
        properties.leak_coefficient = CorticalAreaNeuronPotential::new(0.1);
    });
    if let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))) =
        &mut neurogenesis
    {
        generator.cortical_variance.firing_threshold_increment_x = CorticalAreaNeuronPotential::new(0.15);
    }
    add_cortical_area(engine, ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis })
}

/// FNV-1a over which neurons fired and the bits of every charge, burst after burst
fn record(rule: LeakRule, set_point: LeakSetPoint, target: LeakTarget) -> (u64, u32) {
    let is_current = target == LeakTarget::Current;
    let homeostat = LeakHomeostatSettings {
        rule,
        target,
        set_point,
        silent_neurons: if is_current { SilentNeurons::Unregulated } else { SilentNeurons::OneSided },
        target_firing_per_burst: 0.1,
        rate_ema_tau_bursts: 20.0,
        gain: 0.05,
        min: if is_current { 0.0 } else { 0.02 },
        max: if is_current { 0.2 } else { 0.5 },
        update_every_n_bursts: 3.0,
        arm_bursts: 100.0,
        arm_tau_bursts: None,
        min_target_firing_per_burst: 0.01,
        leak_levels: 8.0,
        counter_timeout_bursts: 5.0,
    };
    let mut engine = new_engine();
    let power = add_power(&mut engine, 0.3);
    let neurons = add_neurons(&mut engine);
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(all_to_all(1, NEURONS));
    add_mapping(&mut engine, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: power,
        destination_index: neurons,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(),
        delay: SynapticDelay::SHORTEST,
    });
    set_leak(&mut engine, neurons, 0.01, homeostat);

    let (mut digest, mut fires) = (0xcbf2_9ce4_8422_2325_u64, 0);
    for _ in 0..BURSTS {
        run_burst(&mut engine);
        let data = &engine.rayon_data;
        let table = data.table_cortical.cortical_lookups.get(neurons).unwrap();
        let flags = &data.phase_2_neuron_dynamics.neuron_flags.store()[table.engine_neuron_start.quant_to_usize()..][..NEURONS];
        let charges = &data.neuron_potentials.feagi_legacy_32_bit.store()[table.model_neuron_quant_start.quant_to_usize()..][..NEURONS];
        for (flags, charge) in flags.iter().zip(charges) {
            fires += u32::from(flags.scratch_is_firing());
            for byte in core::iter::once(u8::from(flags.scratch_is_firing())).chain(charge.deref().to_bits().to_le_bytes()) {
                digest = (digest ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    (digest, fires)
}

#[test]
fn charges_and_fires_over_500_bursts_are_as_recorded_for_every_kind_of_homeostat() {
    let mut got = Vec::new();
    for rule in [LeakRule::Proportional, LeakRule::Counter] {
        for set_point in [LeakSetPoint::Area, LeakSetPoint::PerNeuron] {
            for target in [LeakTarget::Coefficient, LeakTarget::Current] {
                got.push(record(rule, set_point, target));
            }
        }
    }
    // Settings that change nothing would record nothing
    let different: std::collections::HashSet<_> = got.iter().map(|(digest, _)| digest).collect();
    assert_eq!(different.len(), 8, "{got:?}");
    assert_eq!(got, RECORDED);
}
