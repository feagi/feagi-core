//! What an edit of a cortical area accepts: the list programs draw their settings from, and the limits the edit checks. Both come from here,
//! so that a program that follows the list is never refused for a value

use crate::genome_worker::genome_server::requests::categories::prelude::*;
use core::ops::RangeInclusive;
use feagi_basis::quantization::quantizable::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::NMFeagiLegacyMemoryTrait;

/// The limits of a part of a whole. Not a percentage
const FRACTION: RangeInclusive<f64> = 0.0..=1.0;
/// The most bursts a period can have, as it is held in 32 bits as a decimal, which has every whole number up to here
const MOST_PERIOD_BURSTS: u32 = 1 << f32::MANTISSA_DIGITS;

/// The highest lifespan, growth and long-term threshold: what the quantization of memory neurons counts exactly
pub(super) fn most_lifespan_bursts() -> u32 {
    <NMFeagiLegacyMemoryQuantStandard32Bit as NMFeagiLegacyMemoryTrait>::Period::MAX_CONSECUTIVE_INTEGER.quant_to_f64() as u32
}

/// The highest consecutive fire limit, as in the old core. The burst engine keeps a bit per neuron for each burst of such a run
const MOST_CONSECUTIVE_FIRES: u32 = u16::MAX as u32;

const EVERY_GROUP: &[&str] = &["IPU", "OPU", "CORE", "CUSTOM", "MEMORY", "MODULATOR"];
/// Those with neurons of the Feagi Legacy model. Of the core areas not all have them
const NEURAL_GROUPS: &[&str] = &["IPU", "OPU", "CORE", "CUSTOM", "MODULATOR"];
/// Those whose neurons can have a limit, a pause and a rest. The area a modulator made to start it has none, as the modulator has them
const TIMED_GROUPS: &[&str] = &["IPU", "OPU", "CORE", "CUSTOM", "MEMORY"];
const MEMORY_GROUP: &[&str] = &["MEMORY"];
const RESIZABLE_GROUPS: &[&str] = &["IPU", "OPU", "CUSTOM"];
const UNIT_GROUPS: &[&str] = &["IPU", "OPU"];

/// The parts of an editor, in order
pub(super) const AREA_PARAMETER_CATEGORIES: &[AreaParameterCategory] = &[
    AreaParameterCategory::Summary,
    AreaParameterCategory::NeuralCoding,
    AreaParameterCategory::Memory,
    AreaParameterCategory::NeuronFiring,
    AreaParameterCategory::PostSynapticPotential,
];

/// The value an area has now
type Held = fn(&CorticalAreaInfo) -> f64;

/// The names and values given that are outside the limits of [`area_parameters`]. Dimensions, the number of channels and the neurons per
/// voxel have errors of their own, so they are not checked here
pub(super) fn values_out_of_range(changes: &CorticalAreaChanges) -> Vec<(&'static str, f64, Held)> {
    let most_bursts = f64::from(MOST_PERIOD_BURSTS);
    let most_fires = f64::from(MOST_CONSECUTIVE_FIRES);
    let most_lifespan = f64::from(most_lifespan_bursts());
    [
        ("neuron_leak_coefficient", changes.neuron_leak_coefficient, FRACTION, (|area| area.neuron_leak_coefficient) as Held),
        ("neuron_leak_variability", changes.neuron_leak_variability, FRACTION, (|area| area.neuron_leak_variability) as Held),
        ("neuron_excitability", changes.neuron_excitability, FRACTION, (|area| area.neuron_excitability) as Held),
        (
            "neuron_refractory_period",
            changes.neuron_refractory_period.map(f64::from),
            0.0..=most_bursts,
            |area| area.neuron_refractory_period.into(),
        ),
        (
            "neuron_consecutive_fire_count",
            changes.neuron_consecutive_fire_count.map(f64::from),
            0.0..=most_fires,
            |area| area.neuron_consecutive_fire_count.into(),
        ),
        ("neuron_snooze_period", changes.neuron_snooze_period.map(f64::from), 0.0..=most_bursts, |area| area.neuron_snooze_period.into()),
        (
            "neuron_init_lifespan",
            changes.neuron_init_lifespan.map(f64::from),
            0.0..=most_lifespan,
            |area| area.neuron_init_lifespan.into(),
        ),
        (
            "neuron_lifespan_growth_rate",
            changes.neuron_lifespan_growth_rate.map(f64::from),
            0.0..=most_lifespan,
            |area| area.neuron_lifespan_growth_rate,
        ),
        (
            "neuron_longterm_mem_threshold",
            changes.neuron_longterm_mem_threshold.map(f64::from),
            0.0..=most_lifespan,
            |area| area.neuron_longterm_mem_threshold.into(),
        ),
    ]
    .into_iter()
    .filter_map(|(name, value, limits, held)| value.filter(|value| !limits.contains(value)).map(|value| (name, value, held)))
    .collect()
}

/// A parameter of [`CorticalAreaChanges`] without limits, for every area
fn parameter(key: &str, label: &str, parameter_type: MappingRuleFieldType, category: AreaParameterCategory, description: &str) -> AreaParameter {
    AreaParameter {
        key: key.to_string(),
        aliases: Vec::new(),
        label: label.to_string(),
        description: description.to_string(),
        parameter_type,
        unit: None,
        min: None,
        max: None,
        suggested_min: None,
        suggested_max: None,
        fields: None,
        enum_values: None,
        category,
        applies_to: texts(EVERY_GROUP),
        live_updatable: true,
        update_class: AreaParameterUpdateClass::Parameter,
        current_value: None,
    }
}

fn texts(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| text.to_string()).collect()
}

/// Those of the parameters for neurons that a memory area has too
const NEURAL_KEYS_OF_MEMORY_AREAS: [&str; 8] = [
    "neuron_fire_threshold",
    "neuron_firing_threshold_limit",
    "neuron_refractory_period",
    "neuron_consecutive_fire_count",
    "neuron_snooze_period",
    "neuron_post_synaptic_potential",
    "neuron_psp_uniform_distribution",
    "neuron_mp_driven_psp",
];

/// Narrows the limits to those of one memory area. Its edit takes periods of 16 bits, and it has room for `slots` memories. `may_be_uncapped` is
/// whether it accepts 0 as its cap
pub(super) fn narrow_to_memory_area(parameters: &mut [AreaParameter], slots: u32, may_be_uncapped: bool) {
    for parameter in parameters {
        match parameter.key.as_str() {
            "neuron_refractory_period" | "neuron_consecutive_fire_count" | "neuron_snooze_period" => parameter.max = Some(f64::from(u16::MAX)),
            "memory_neuron_cap" => {
                parameter.min = Some(if may_be_uncapped { 0.0 } else { 1.0 });
                parameter.max = Some(f64::from(slots));
            }
            _ => {}
        }
    }
}

/// Every parameter an edit accepts. Decimals have to fit 32 bits too, which is not given as a limit
pub(super) fn area_parameters() -> Vec<AreaParameter> {
    use AreaParameterCategory::{Memory, NeuralCoding, NeuronFiring, PostSynapticPotential, Summary};
    use AreaParameterUpdateClass::{Metadata, Structural};
    use MappingRuleFieldType::{Array, Boolean, Enum, Integer, Number, String};

    let neural = |key, label, parameter_type, category, description| AreaParameter {
        applies_to: texts(if NEURAL_KEYS_OF_MEMORY_AREAS.contains(&key) {
            EVERY_GROUP
        } else {
            NEURAL_GROUPS
        }),
        ..parameter(key, label, parameter_type, category, description)
    };
    let fraction = |key, label, description| AreaParameter {
        unit: Some("fraction".to_string()),
        min: Some(*FRACTION.start()),
        max: Some(*FRACTION.end()),
        ..neural(key, label, Number, NeuronFiring, description)
    };
    let bursts = |key, label, most: u32, description| AreaParameter {
        unit: Some("bursts".to_string()),
        min: Some(0.0),
        max: Some(f64::from(most)),
        suggested_min: Some(0.0),
        suggested_max: Some(64.0),
        applies_to: texts(TIMED_GROUPS),
        ..neural(key, label, Integer, NeuronFiring, description)
    };
    let potential = |key, label, category, suggested: [f64; 2], description| AreaParameter {
        unit: Some("membrane potential".to_string()),
        suggested_min: Some(suggested[0]),
        suggested_max: Some(suggested[1]),
        ..neural(key, label, Number, category, description)
    };
    let memory = |key, label, min: u32, max: u32, description| AreaParameter {
        applies_to: texts(MEMORY_GROUP),
        min: Some(f64::from(min)),
        max: Some(f64::from(max)),
        ..parameter(key, label, Integer, Memory, description)
    };
    let metadata = |key, label, parameter_type, description| AreaParameter {
        update_class: Metadata,
        ..parameter(key, label, parameter_type, Summary, description)
    };
    // Makes the neurons and synapses of the area afresh
    let structural = |key, label, parameter_type, category, groups, description| AreaParameter {
        applies_to: texts(groups),
        live_updatable: false,
        update_class: Structural,
        ..parameter(key, label, parameter_type, category, description)
    };
    // The one kind of item of a list
    let items = |label: &str, item_type, min| {
        Some(vec![AreaParameterItem {
            key: "item".to_string(),
            label: label.to_string(),
            item_type,
            min,
        }])
    };

    vec![
        metadata("cortical_name", "Name", String, "Display name of the area."),
        metadata("visible", "Visible", Boolean, "Whether the area is drawn in visualizers."),
        metadata("cortical_sub_group", "Sub group", String, "Free text kept with the area. Empty for none."),
        AreaParameter { fields: items("Position", Integer, None), ..metadata("coordinates_3d", "3D position", Array, "Position in 3D, [x, y, z].") },
        AreaParameter {
            aliases: texts(&["coordinate_2d"]),
            fields: items("Position", Integer, None),
            ..metadata("coordinates_2d", "2D position", Array, "Position in the circuit builder, [x, y].")
        },
        AreaParameter {
            aliases: texts(&["dimensions"]),
            fields: items("Voxels", Integer, Some(1.0)),
            ..structural("cortical_dimensions", "Dimensions", Array, Summary, RESIZABLE_GROUPS, "Size of the area, [x, y, z]. The width of a sensor or motor area is shared evenly by its channels. Memory areas that learned from it have to forget, which the edit must allow. What the synapses learned is lost.")
        },
        AreaParameter {
            fields: items("Voxels", Integer, Some(1.0)),
            ..structural("cortical_dimensions_per_device", "Dimensions per channel", Array, Summary, UNIT_GROUPS, "Size of one channel, [x, y, z]. What the synapses learned is lost.")
        },
        AreaParameter {
            min: Some(1.0),
            max: Some(f64::from(u16::MAX)),
            ..structural("dev_count", "Channels", Integer, NeuralCoding, UNIT_GROUPS, "Number of channels. Each keeps its size if no other is given. What the synapses learned is lost.")
        },
        AreaParameter {
            aliases: texts(&["cortical_neuron_per_vox_count"]),
            min: Some(1.0),
            max: Some(1.0),
            ..structural("neurons_per_voxel", "Neurons per voxel", Integer, Summary, EVERY_GROUP, "Only 1 is supported.")
        },
        AreaParameter {
            unit: Some("bursts".to_string()),
            ..memory("neuron_init_lifespan", "Initial lifespan", 1, most_lifespan_bursts(), "Bursts a new memory lasts if its pattern isn't seen again.")
        },
        memory("neuron_lifespan_growth_rate", "Lifespan growth rate", 0, most_lifespan_bursts(), "How much the lifespan of a memory grows each time its pattern is seen again."),
        memory("neuron_longterm_mem_threshold", "Long-term threshold", 1, most_lifespan_bursts(), "Lifespan at which a memory becomes long-term."),
        AreaParameter {
            unit: Some("bursts".to_string()),
            ..memory("temporal_depth", "Temporal depth", 1, u32::from(u16::MAX), "Number of bursts a pattern spans. Another one makes the area forget its memories, and with it the areas that learned from it, which needs forget_memories.")
        },
        memory("memory_neuron_cap", "Memory neuron cap", 0, u32::MAX, "Most memories the area keeps. 0 for as many as it has room for. An area accepts no more than it has room for."),
        AreaParameter {
            parameter_type: Enum,
            min: None,
            max: None,
            enum_values: Some(texts(&["lru", "none"])),
            ..memory("ltm_eviction", "Long-term eviction", 0, 0, "What a full area does with a new pattern: lru lets go of the memory seen longest ago, none doesn't store the pattern.")
        },
        AreaParameter {
            fields: items("Name", String, None),
            ..parameter("modulators", "Modulators", Array, Summary, "Names of the modulators that act on the area, in the order their effects are combined. Only those that act on this kind of area.")
        },
        potential("neuron_fire_threshold", "Fire threshold", NeuronFiring, [0.0, 20.0], "Membrane potential a neuron must reach to fire."),
        AreaParameter {
            unit: Some("membrane potential per voxel".to_string()),
            fields: items("Increment", Number, None),
            ..neural("neuron_fire_threshold_increment", "Threshold increment", Array, NeuronFiring, "Added to the fire threshold per voxel along [x, y, z].")
        },
        potential("neuron_firing_threshold_limit", "Threshold limit", NeuronFiring, [0.0, 100.0], "Highest membrane potential a neuron still fires at. 0 for no limit."),
        bursts("neuron_refractory_period", "Refractory period", MOST_PERIOD_BURSTS, "Bursts a neuron stays silent after it fires."),
        fraction("neuron_leak_coefficient", "Leak", "Part of the membrane potential lost each burst. Not a percentage."),
        fraction("neuron_leak_variability", "Leak variability", "Spread of the leak across neurons. Kept with the area, but the burst engine doesn't use it."),
        bursts("neuron_consecutive_fire_count", "Consecutive fire limit", MOST_CONSECUTIVE_FIRES, "How many times in a row a neuron may fire before it snoozes. 0 for no limit. A high limit with a long refractory period is refused if it needs too much memory."),
        bursts("neuron_snooze_period", "Snooze period", MOST_PERIOD_BURSTS, "Bursts a neuron waits after the consecutive fire limit, on top of the refractory period."),
        neural("neuron_mp_charge_accumulation", "Charge accumulation", Boolean, NeuronFiring, "Whether a neuron that didn't fire keeps its charge for the next burst."),
        fraction("neuron_excitability", "Excitability", "Chance that a neuron able to fire does. Not a percentage."),
        potential("neuron_post_synaptic_potential", "Postsynaptic potential", PostSynapticPotential, [-5.0, 5.0], "Membrane potential a firing neuron gives to its targets."),
        potential(
            "neuron_post_synaptic_potential_max",
            "Postsynaptic potential limit",
            PostSynapticPotential,
            [0.0, 10000.0],
            "Highest postsynaptic potential. Kept with the area, but the burst engine doesn't use it.",
        ),
        AreaParameter {
            suggested_min: Some(0.0),
            suggested_max: Some(1.0),
            ..neural("neuron_degeneracy_coefficient", "Degeneracy", Number, PostSynapticPotential, "Degeneracy of the area. Kept with the area, but the burst engine doesn't use it.")
        },
        neural(
            "neuron_psp_uniform_distribution",
            "Uniform postsynaptic potential",
            Boolean,
            PostSynapticPotential,
            "Whether every target gets the whole postsynaptic potential. Otherwise they share it.",
        ),
        neural(
            "neuron_mp_driven_psp",
            "Potential driven postsynaptic potential",
            Boolean,
            PostSynapticPotential,
            "Whether a firing neuron gives its own membrane potential in place of the postsynaptic potential of the area.",
        ),
    ]
}
