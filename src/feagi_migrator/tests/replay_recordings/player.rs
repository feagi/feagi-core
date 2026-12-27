//! Plays a recorded input on a loaded engine using only ordinary edits: a Power area that fires
//! every burst, a player area with one neuron for every burst that has input, and known list
//! mappings from those neurons to the voxels the old core was given potential in.
//!
//! Each player neuron starts with a refractory countdown that ends one burst before its input is
//! due, and its refractory period is longer than any recording, so it fires once, on time. The
//! potential then arrives through a connection in the burst the old core got it.

use crate::feagi_migrator::tests::replay_recordings::brain::{voxel_layout, CorticalIndex, Engine, EngineArea, FIQ};
use crate::feagi_migrator::tests::replay_recordings::recording::RecordedInput;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::{
    NeurogenesisGeneratorUniformDefault, NeurogenesisStartData,
};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{
    ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use std::collections::{BTreeMap, BTreeSet};

type Neurogenesis = NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>;

/// A refractory period longer than any recording
const NEVER_AGAIN: f32 = 1_000_000.0;

/// Adds an area and checks the change counter it gives went up by one, as it counts the areas
fn add_area(engine: &mut Engine, neurogenesis: Neurogenesis, areas_before: usize) -> CorticalIndex {
    let add = ConnectomeReshapeStepCorticalAreaAdd {
        cortical_area_neurogenesis: neurogenesis,
        // Nothing in the player is left to chance
    };
    match block_on_thread(engine.run_connectome_edit(add.into())).expect("the engine refused to add an area of the player") {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => {
            assert_eq!(
                added.visualization_change_counter.0 as usize,
                areas_before + 1,
                "the change counter of the player's area"
            );
            added.new_cortical_index
        }
        _ => panic!("the engine answered an area add with another answer"),
    }
}

/// One neuron that fires every burst
fn add_power(engine: &mut Engine, areas_before: usize) -> CorticalIndex {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: voxel_layout([1, 1, 1]),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
    };
    add_area(
        engine,
        NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))),
        areas_before,
    )
}

/// A line of legacy neurons that fire on their first potential, each starting with its own countdown
fn add_player_area(engine: &mut Engine, countdowns: Vec<f32>, areas_before: usize) -> CorticalIndex {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let properties = NMFeagiLegacyDataCorticalProperties::<NMFeagiLegacyQuantStandard32Bit> {
        refractory_period: Period::new(NEVER_AGAIN),
        firing_threshold: CorticalAreaNeuronPotential::new(1.0),
        leak_coefficient: zero,
        leak_variability: zero,
        postsynaptic_current: zero,
        postsynaptic_current_max: zero,
        degeneration: zero,
        firing_threshold_limit: zero,
        excitability: CorticalAreaNeuronPotential::QUANT_ONE,
        consecutive_fire_count_max: 0,
        snooze_period: Period::QUANT_ZERO,
        is_accumulating_charge: false,
        constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
        homeostat: None,
    };
    let storage = NeurogenesisByStorage::<FIQ, NMFeagiLegacyQuantStandard32Bit>::new(
        voxel_layout([countdowns.len(), 1, 1]),
        NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        properties,
        Default::default(),
        NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: zero,
            firing_threshold_increment_y: zero,
            firing_threshold_increment_z: zero,
        },
        countdowns
            .into_iter()
            .map(|countdown| NMFeagiLegacyDataNeuronInternal::new(Period::new(countdown)))
            .collect(),
        NeurogenesisStartData {
            cortical_internal: Default::default(),
            neuron_internal: NMFeagiLegacyDataNeuronInternal {
                refractory_countdown: Period::QUANT_ONE,
            },
        },
    );
    add_area(
        engine,
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage))),
        areas_before,
    )
}

fn add_mapping(engine: &mut Engine, source: CorticalIndex, destination: CorticalIndex, mapper: ConnectivityRuleMapperEnum<FIQ>, strength: f32) {
    let generator = VoxelToVoxelSynaptogenesisGenerator::<FIQ, SMV2VMultiplierFloat32Definition>::new(
        mapper,
        VoxelToVoxelSynaptogenesisGeneratorParameters {
            axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties {
                multiplier: V2VMultiplier::new(strength),
            },
            axon_bundle_internal: (),
            axon_bundle_scratch: (),
            axon_bundle_variance: (),
        },
    );
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: source,
        destination_index: destination,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into(),
        delay: SynapticDelay::SHORTEST,
    };
    block_on_thread(engine.run_connectome_edit(add.into())).expect("the engine refused a mapping of the player");
}

/// Adds the player for `inputs`, after the `areas_before` areas of the genome. `area_of` gives the
/// area of an old area id; the player fails if an input is for an area that is not there
pub fn add_player(engine: &mut Engine, inputs: &[RecordedInput], area_of: &BTreeMap<String, EngineArea>, areas_before: usize) -> Result<(), String> {
    let bursts: Vec<usize> = inputs.iter().map(|input| input.burst).collect::<BTreeSet<_>>().into_iter().collect();
    if bursts.is_empty() {
        return Ok(());
    }
    // Power fires in burst 0 and its output reaches the player in burst 1 at the earliest. The player
    // fires then, and its output reaches the area in burst 2
    if bursts[0] < 2 {
        return Err(format!(
            "an input is due in burst {}, but Power's output reaches the player in burst 1 at the earliest, so the input would arrive in burst 2",
            bursts[0]
        ));
    }

    let power = add_power(engine, areas_before);
    let player = add_player_area(engine, bursts.iter().map(|burst| (burst - 1) as f32).collect(), areas_before + 1);
    let player_layout = voxel_layout([bursts.len(), 1, 1]);
    let every_burst = ConnectivityRuleMapperAllToAll::init_generator(voxel_layout([1, 1, 1]), player_layout.clone(), ())
        .expect("a rule from power to the player")
        .into_enum();
    add_mapping(engine, power, player, every_burst, 1.0);

    // The inputs of an area with the same potential share one mapping
    let mut pairs: BTreeMap<(&str, u32), Vec<(CorticalAreaNeuronLocalIndex<_>, CorticalAreaNeuronLocalIndex<_>)>> = BTreeMap::new();
    for input in inputs {
        let area = area_of
            .get(&input.old_area)
            .ok_or_else(|| format!("the recording has input for area {}, which is not in the new genome", input.old_area))?;
        let from = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(bursts.binary_search(&input.burst).expect("a burst of the inputs"));
        let layout = area.layout.as_ref().ok_or_else(|| format!("the recording has input for area {}, which is a memory area", input.old_area))?;
        let to = layout
            .voxel_neuron_to_index(&CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(input.voxel), 0);
        pairs
            .entry((input.old_area.as_str(), input.potential.to_bits()))
            .or_default()
            .push((from, to));
    }
    for ((old_area, potential), pairs) in pairs {
        let area = &area_of[old_area];
        let destination_layout = area.layout.clone().expect("checked above");
        let mapper =
            ConnectivityRuleMapperKnownList::init_generator(player_layout.clone(), destination_layout, ConnectivityRuleKnownListParameters(pairs))
                .map_err(|error| format!("a known list rule for area {old_area}: {error:?}"))?
                .into_enum();
        add_mapping(engine, player, area.index, mapper, f32::from_bits(potential));
    }
    Ok(())
}

/// The areas the player added after the genome's
pub const PLAYER_AREAS: usize = 2;
