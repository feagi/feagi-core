//! Labels, scales, defaults and skip reasons of the 7 to 8 step, each with its source.

use feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

//region Types named once

/// Index quantization of every migrated genome (`dev_notes.md`, "set the Feagi Index Quantization
/// to Feagi legacy")
pub type Fiq = FeagiIndexQuantizationLegacy;

/// Neuron model of every migrated processing area (`dev_notes.md`, same note)
pub type ProcessingNeuronModel = NMFeagiLegacyQuantStandard32Bit;

/// Neuron model of the Power area (`dev_notes.md`: "the power area has a unique Neuron Model")
/// The neuron model of memory areas
pub type MemoryNeuronModel = feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
pub type PowerNeuronModel = NMExclusivePowerQuantFloat32;

//endregion

//region Schema

/// The schema the chain of `feagi-evolutionary` ends at (`CURRENT_SCHEMA_VERSION` there)
pub const SCHEMA_VERSION_IN: u32 = 7;

/// The schema this step writes
pub const SCHEMA_VERSION_OUT: u32 = 8;

//endregion

//region Old ids

/// Bytes of an old cortical id (`feagi-structures` `CorticalID::CORTICAL_ID_LENGTH`)
pub const OLD_ID_BYTES: usize = 8;

/// First byte of the id of a custom area (old `CorticalType`)
pub const OLD_KIND_CUSTOM: u8 = b'c';
/// First byte of the id of a memory area
pub const OLD_KIND_MEMORY: u8 = b'm';
/// First byte of the id of a core area
pub const OLD_KIND_CORE: u8 = b'_';
/// First byte of the id of a sensor area
pub const OLD_KIND_SENSOR: u8 = b'i';
/// First byte of the id of a motor area
pub const OLD_KIND_MOTOR: u8 = b'o';
/// First byte of the id of a modulator area
pub const OLD_KIND_MODULATOR: u8 = b'g';

/// Inner id of the new Power area (`POWER_INNER_ID` in `feagi-genome` `foundation.rs`)
pub const NEW_POWER_ID_BYTES: [u8; 6] = *b"___pwr";

/// Old id of the Power area (`parser.rs`, `string_to_cortical_id`: `___power`)
pub const OLD_POWER_ID: [u8; OLD_ID_BYTES] = *b"___power";

//endregion

//region Defaults of a missing area setting

// Source of all of these: `get_default_neural_properties` in `feagi-evolutionary` `templates.rs`

/// Neurons per voxel
pub const DEFAULT_NEURONS_PER_VOXEL: f64 = 1.0;
/// Post synaptic current of the area
pub const DEFAULT_POSTSYNAPTIC_CURRENT: f64 = 500.0;
/// Highest post synaptic current
pub const DEFAULT_POSTSYNAPTIC_CURRENT_MAX: f64 = 10000.0;
/// Firing threshold
pub const DEFAULT_FIRING_THRESHOLD: f64 = 0.1;
/// Refractory period, in bursts
pub const DEFAULT_REFRACTORY_PERIOD: f64 = 0.0;
/// Leak coefficient
pub const DEFAULT_LEAK_COEFFICIENT: f64 = 0.0;
/// Leak variability
pub const DEFAULT_LEAK_VARIABILITY: f64 = 0.0;
/// Degeneration
pub const DEFAULT_DEGENERATION: f64 = 0.0;
/// Consecutive fire limit
pub const DEFAULT_CONSECUTIVE_FIRE_MAX: f64 = 0.0;
/// A consecutive fire limit of this size means no limit in old genomes. It is the largest number the old
/// 16 bit field holds. The new model only knows 0 for that, so the step writes 0
pub const OLD_NO_FIRE_LIMIT: u32 = 65_535;
/// Snooze length, in bursts
pub const DEFAULT_SNOOZE_LENGTH: f64 = 0.0;
/// Excitability (a fraction after `excitability_fraction`)
pub const DEFAULT_EXCITABILITY: f64 = 1.0;
/// Firing threshold limit (`NMFeagiLegacy` default, 0 is no limit)
pub const DEFAULT_FIRING_THRESHOLD_LIMIT: f64 = 0.0;
/// Firing threshold increment per axis
pub const DEFAULT_FIRING_THRESHOLD_INCREMENT: f64 = 0.0;
/// Uniform psp distribution
pub const DEFAULT_PSP_UNIFORM: bool = true;
/// Charge accumulation
pub const DEFAULT_CHARGE_ACCUMULATION: bool = false;
/// Psp driven by the membrane potential
pub const DEFAULT_PSP_FROM_POTENTIAL: bool = false;
/// Multiplier of a connection (`resolve_synapse_params_for_rule`: `unwrap_or(1.0)`)
pub const DEFAULT_MULTIPLIER: f64 = 1.0;
/// Seconds per burst when a genome names none (`PhysiologyConfig::default`)
pub const DEFAULT_SIMULATION_TIMESTEP: f64 = 0.025;

/// Attractivity at which the old core always creates the synapse
pub const FULL_ATTRACTIVITY: u8 = 100;

// The self regulating leak of an old area: the words the old core takes, and what it uses for a
// setting that is not given
pub const OLD_LEAK_ONE_SIDED: &str = "one_sided";
pub const OLD_LEAK_UNREGULATED: &str = "unregulated";
pub const OLD_LEAK_AREA: &str = "area";
pub const OLD_LEAK_PER_NEURON: &str = "per_neuron";
pub const OLD_LEAK_PROPORTIONAL: &str = "proportional";
pub const OLD_LEAK_COUNTER: &str = "counter";
pub const OLD_LEAK_COEFFICIENT: &str = "coefficient";
pub const OLD_LEAK_CURRENT: &str = "current";
pub const OLD_LEAK_TARGET_RATE: f32 = 0.1;
pub const OLD_LEAK_RATE_TAU: f32 = 50.0;
pub const OLD_LEAK_GAIN: f32 = 0.2;
pub const OLD_LEAK_MIN: f32 = 0.02;
pub const OLD_LEAK_MAX: f32 = 0.5;
pub const OLD_LEAK_UPDATE_EVERY: u32 = 1;
pub const OLD_LEAK_ARM_BURSTS: u32 = 500;
pub const OLD_LEAK_MIN_TARGET_RATE: f32 = 0.001;
pub const OLD_LEAK_LEVELS: u32 = 2;
pub const OLD_LEAK_COUNTER_TIMEOUT: u32 = 1;

//endregion

//region What the new type starts with

/// A neuron can fire on its first burst, as before (the old core has no countdown at start)
pub const START_REFRACTORY_COUNTDOWN: f32 = 0.0;

/// Name of the region the areas in the root region or in no region are put into
pub const ADDED_REGION_NAME: &str = "Recovered Areas";
/// Why a port of the old genome is not in the new one
pub const DROP_PORT_NOT_CONVERTED: &str = "the area is not in the converted genome";
pub const DROP_PORT_NOT_A_PORT: &str = "not a port: the area is neither a member of the region nor a port of a child region on that side";
pub const DROP_PORT_REMOVED_BY_CHAIN: &str = "the area is not in the genome: the old migration chain took the entry out";
pub const DROP_PORT_EXPORTED: &str = "the area is a port of a child region, which holds its signal type";
/// The lists of a region the old genome keeps ports in
pub const KEY_DESIGNATED_INPUTS: &str = "designated_inputs";
pub const KEY_DESIGNATED_OUTPUTS: &str = "designated_outputs";
pub const KEY_PORT_ENCODING: &str = "port_encoding";
/// Description of that region
pub const ADDED_REGION_DESCRIPTION: &str = "Areas that were in the root region or in no region";
/// Name of the root region when the genome has no title (the old files say "Untitled" or none)
pub const DEFAULT_ROOT_NAME: &str = "Migrated genome";
/// Description of a region that has none
pub const EMPTY_DESCRIPTION: &str = "";

/// Name of the Power area
pub const POWER_NAME: &str = "Power";
/// Description of the Power area
pub const POWER_DESCRIPTION: &str = "Power every burst";

//endregion

//region Id labels

/// Label of an area id
pub const ID_LABEL_AREA: &str = "area";
/// Label of a rule id
pub const ID_LABEL_TWIN: &str = "memory twin";
/// Label of the hash of the name of a modulator
pub const ID_LABEL_MODULATOR: &str = "modulator";
pub const ID_LABEL_RULE: &str = "rule";
/// Label of a mapping entry id
pub const ID_LABEL_ENTRY: &str = "entry";
/// Hashed with the two area ids and the position of a randomizer connection that has no seed
pub const ID_LABEL_SEED: &str = "seed";
/// Label of a region id that is not a version 7 UUID
pub const ID_LABEL_REGION: &str = "region";
/// Label of the root region made from nothing
pub const ID_LABEL_ROOT: &str = "root";
/// Label of the added region
pub const ID_LABEL_ADDED: &str = "added";
/// The part of a mapping entry (one old connection becomes one new entry)
pub const ENTRY_PART_WHOLE: u32 = 0;
/// Fixed time (unix millis) of a made up region id: 2026-01-01T00:00:00Z. It only has to be the
/// same every run
pub const MADE_UP_REGION_UNIX_MILLIS: u64 = 1_767_225_600_000;

//endregion

//region Labels of the report

pub const KIND_CUSTOM: &str = "custom";
pub const KIND_POWER: &str = "power";
pub const KIND_CORE: &str = "core";
pub const KIND_MEMORY: &str = "memory";
pub const KIND_SENSOR: &str = "sensor";
pub const KIND_MOTOR: &str = "motor";
pub const KIND_MODULATOR: &str = "modulator";
pub const KIND_UNKNOWN: &str = "unknown";
pub const KIND_BAD_ID: &str = "bad id";

pub const FORM_ALL_TO_ALL: &str = "all to all";
pub const FORM_ALL_TO_VOXEL: &str = "all to voxel";
pub const FORM_VOXEL_TO_ALL: &str = "voxel to all";
pub const FORM_SINGLE_VOXEL: &str = "single voxel";
pub const FORM_VECTOR: &str = "vector";
pub const FORM_PATTERN: &str = "pattern";
pub const FORM_PROJECTOR: &str = "projector";
pub const FORM_FUNCTION: &str = "function";
pub const FORM_KNOWN_LIST: &str = "known list";
pub const FORM_RANDOMIZER: &str = "randomizer";

pub const ROLE_ROOT: &str = "root";
pub const ROLE_INNER: &str = "inner";
pub const ROLE_ADDED: &str = "added";

/// How a rule of the built in kind is named in the report
pub const NAME_BUILT_IN_SUFFIX: &str = " (built in)";

//endregion

//region Rule names

/// Old morphology ids that the old core wires by name when the type is `functions`
/// (`apply_function_morphology` in `connectome_manager.rs`)
pub const OLD_PROJECTOR: &str = "projector";
pub const OLD_TRANSPOSE_XY: &str = "transpose_xy";
pub const OLD_TRANSPOSE_YZ: &str = "transpose_yz";
pub const OLD_TRANSPOSE_XZ: &str = "transpose_xz";
pub const OLD_LAST_TO_FIRST: &str = "last_to_first";
pub const OLD_FIRST_TO_LAST: &str = "first_to_last";
pub const OLD_SWEEPER: &str = "sweeper";
pub const OLD_RANDOMIZER: &str = "randomizer";
pub const OLD_ROTATOR_Z: &str = "rotator_z";
/// The one composite the old core wires (`apply_single_morphology_rule`, type composite), and the
/// name of a function it does not wire
pub const OLD_TILE: &str = "tile";
/// Old morphology type of the functions
pub const OLD_TYPE_FUNCTIONS: &str = "functions";
/// Old morphology type of the patterns
pub const OLD_TYPE_PATTERNS: &str = "patterns";
/// Old morphology type of the vectors
pub const OLD_TYPE_VECTORS: &str = "vectors";
/// Old morphology type of the composites
pub const OLD_TYPE_COMPOSITE: &str = "composite";
/// Added to a rule name that is already taken
pub const NAME_TAKEN_SUFFIX: &str = " (migrated)";
/// Description of a rule made from an old morphology
pub const DESCRIPTION_FROM_MORPHOLOGY: &str = "Migrated from the old morphology of this name";

/// The 30 morphology names the old core requires; if any is missing it replaces all of them with its own and adds the missing ones.
pub const CORE_RULE_NAMES: [&str; 30] = [
    "block_to_block",
    "projector",
    "centered_projector",
    "transpose_xy",
    "transpose_yz",
    "transpose_xz",
    "sweeper",
    "last_to_first",
    "first_to_last",
    "bitmask_encoder_x",
    "bitmask_encoder_y",
    "bitmask_encoder_z",
    "bitmask_decoder_x",
    "bitmask_decoder_y",
    "bitmask_decoder_z",
    "episodic_memory",
    "episodic_scan",
    "memory_replay",
    "associative_memory",
    "sequential_memory",
    "rotator_z",
    "all_to_0-0-0",
    "0-0-0_to_all",
    "tile",
    "lateral_+x",
    "lateral_-x",
    "lateral_+y",
    "lateral_-y",
    "lateral_+z",
    "lateral_-z",
];
/// Said in the notes of the report when the old core's definitions replaced the file's
pub const NOTE_CORE_RULES_REPLACED: &str =
    "the old core replaces all its core rule definitions with its own when one of the 30 is missing; the same was done here";

//endregion

//region Limits

/// The most pairs a connection is converted to a list of. That many take about 130 MB in the genome, and
/// several times that while converting
pub const MAX_LISTED_PAIRS: usize = 1 << 24;
/// The largest seed the old core makes or reads from a number with a decimal point: the largest whole
/// number that programs reading JSON as 64 bit floats keep
pub const OLD_MAX_SEED: u64 = (1 << 53) - 1;

//endregion

//region Skip reasons (areas)

pub const SKIP_AREA_IO_UNIT: &str = "the id names no sensor or motor unit of the new core";
pub const SKIP_AREA_IO_CODING: &str = "the id has a coding the new core does not know";
pub const SKIP_AREA_IO_AREA_NUMBER: &str = "the id names an area that its unit does not have";
pub const SKIP_AREA_MODULATOR_UNUSED: &str = "the driver area of a modulator, and no modulator that is carried names it";
pub const SKIP_AREA_MODULATOR_SIZE: &str = "the driver area of a modulator is not 1x1x1 with one neuron";
pub const SKIP_AREA_CORE: &str = "the id is of a core area that neither core knows";
pub const SKIP_AREA_UNKNOWN_KIND: &str = "the id does not start with a known area kind";
pub const SKIP_AREA_BAD_ID: &str = "the id is not 8 bytes of base64";
pub const SKIP_AREA_NO_SIZE: &str = "block_boundaries is missing or not 3 positive whole numbers";
pub const SKIP_AREA_TOO_BIG: &str = "the size does not fit the index size of the new core";
pub const SKIP_AREA_DENSITY: &str = "per_voxel_neuron_cnt is not a positive whole number";
pub const SKIP_AREA_SETTING: &str = "a setting is not a finite number in range";
pub const SKIP_POWER_SIZE: &str = "Power is not 1x1x1 with one neuron";
pub const SKIP_SIGNAL_SIZE: &str = "a core area (Death, Fatigue, Pain, Pleasure, Fear, Hope) is not 1x1x1 with one neuron";

//endregion

//region Memory areas

/// A memory area's settings when the file has none, or has one that is not a whole number
/// (`extract_memory_properties`, `plasticity_detector.rs:345`)
pub struct MemoryStart {
    pub temporal_depth: u16,
    pub initial_lifespan: u32,
    pub lifespan_growth: f64,
    pub longterm_threshold: u32,
}
pub const MEMORY_WHEN_MISSING: MemoryStart = MemoryStart {
    temporal_depth: 1,
    initial_lifespan: 9,
    lifespan_growth: 1.0,
    longterm_threshold: 100,
};
/// The same when the file has a 0 (growth: 0 or less), as the old core does while it runs (`sanitize_lifecycle_config`, `plasticity/src/service.rs`).
/// The new engine has no such rule
pub const MEMORY_WHEN_ZERO: MemoryStart = MemoryStart {
    temporal_depth: 1,
    initial_lifespan: 20,
    lifespan_growth: 3.0,
    longterm_threshold: 100,
};
/// What a memory neuron fires with when a pattern made it fire
pub const MEMORY_PATTERN_FIRING_POTENTIAL: f32 = 1.5;
/// Name of the `ltm_eviction` that stores nothing new when the area is full
pub const LTM_EVICTION_NONE: &str = "none";
pub const MP_CHANGE_MODE_NONE: &str = "none";
pub const REPLAY_TRIGGER_ANY_FIRE: &str = "any_fire";
/// The rules that make a memory input (`connectome_manager.rs:1999`)
pub const FEEDING_RULES: [&str; 3] = ["episodic_memory", "classifier_sample", "classifier_class"];
/// The rule the old core makes a twin for
pub const FEEDING_RULE_WITH_TWIN: &str = "episodic_memory";
/// The rules from a memory area to its twin
pub const REPLAY_RULES: [&str; 2] = ["episodic_memory", "memory_replay"];
pub const ASSOCIATIVE_RULE: &str = "associative_memory";
/// The label of a twin the converter makes
pub const KIND_MEMORY_TWIN: &str = "memory twin";
/// Label of the hash of the old id the converter gives a twin it makes
pub const TWIN_OLD_ID_SUFFIX: &str = "memory_twin";

pub const SKIP_AREA_MEMORY_CHANGE_MODE: &str = "the memory area encodes changes of potential (mp_change_mode), which the new core does not do";
pub const SKIP_AREA_MEMORY_MP_LEARNING: &str = "the memory area stores potentials with its replay (mp_learning_enabled), which the new core does not do";
pub const SKIP_AREA_MEMORY_REPLAY_TRIGGER: &str = "the memory area replays on other fires than any fire (replay_trigger), which the new core does not do";
pub const SKIP_AREA_MEMORY_DRIVEN_PSP: &str = "the memory area sends the potential of its neurons (mp_driven_psp), which the replay would need and the new core does not keep";
pub const SKIP_AREA_MEMORY_WINDOW_ACTIVITY: &str = "the memory area wants more than 1 fired voxel in a window (min_window_activity), which the new core does not check";
pub const SKIP_CONNECTION_LEARNED_SOURCE_NOT_MEMORY: &str = "a learned connection (associative_memory) leaves a memory area in the old core, and this source is not a memory area that is switched on";
pub const SKIP_CONNECTION_LEARNED_NO_WINDOW: &str = "the learned connection names no plasticity window, or one of 0 bursts, so the old core leaves it out";
pub const SKIP_CONNECTION_LEARNED_NUMBERS_REFUSED: &str =
    "a number of the learned connection is one the old core or the new learning rule refuses (a missing constant or multiplier, an unknown mode, a multiplier outside -128 to 127, an eta or maximum weight that is not above 0, an option that does not fit the mode, a window above 32767 bursts)";
pub const SKIP_CONNECTION_LEARNED_PAIR_DIFFERS: &str =
    "the learned connections between these two areas have different settings, and the old core uses the last one's for the pair";
pub const SKIP_CONNECTION_MEMORY_OTHER: &str = "the old core connects a memory area only by feeding rules, replay to its twins and learned connections; this connection does nothing there either";
pub const SKIP_CONNECTION_FEEDING_ORDINARY: &str = "a feeding rule into an area that is not a memory area makes no synapses and no input in the old core either";
pub const SKIP_CONNECTION_MEMORY_SOURCE_POWER: &str = "the old core makes a twin of Power, which the new core cannot (a twin must be an ordinary area)";
pub const SKIP_CONNECTION_INPUT_REFUSED: &str = "the genome refuses this memory input";
pub const SKIP_CONNECTION_TWIN_REFUSED: &str = "the genome refuses this twin, so the input has none";
pub const SKIP_CONNECTION_NOT_A_TWIN: &str = "the area is not the twin of an input of this memory area";
pub const SKIP_CONNECTION_REPLAY_CLASSIFIER: &str = "the memory area belongs to a classifier that does not name this area as its twin";

pub const NOTE_MEMORY_NOT_FLAGGED: &str = "the id says memory but the area is not switched on as memory (is_mem_type), and the old core runs it as an ordinary area";
pub const NOTE_MEMORY_CAPTURE: &str = "capture_max_bursts only limits recordings of the old core, and is not carried";
pub const NOTE_MEMORY_EXCITABILITY: &str = "neuron_excitability is not used by memory neurons and is not carried";
pub const NOTE_MEMORY_LIFESPAN_CUT: &str = "an initial lifespan, lifespan growth or long-term threshold is more bursts than a memory neuron counts, and is cut to that";
pub const NOTE_FEEDING_IGNORED: &str = "delay, strength, attractivity and modulators of a feeding rule mean nothing to the old core, and are not carried";
pub const NOTE_FEEDING_LIST_FORM: &str = "the connection is in the list form; the old core reads its first entry";
pub const NOTE_SECOND_FEEDING_RULE: &str = "a second feeding rule for the same pair: one input";
pub const NOTE_SECOND_LEARNED_RULE: &str = "another learned connection of the same pair has the same settings: one learned mapping";
pub const NOTE_TWIN_OF_INPUT: &str = "the replay twin of the input from the area it copies";
pub const NOTE_TWIN_MADE: &str = "the file has no twin for this input; the converter made one, as the old core does when it loads";
pub const NOTE_TWIN_NOT_OF_SIGNAL: &str = "the file has no twin for this input and none is made: the new core makes twins of ordinary areas only";
pub const NOTE_TWIN_OLD_ID: &str = "the old id of a twin made here is made up: <memory area id>/<source id>/memory_twin (the old core's hash is not available)";

//endregion

//region Skip reasons (connections)

pub const SKIP_CONNECTION_SOURCE: &str = "the source area is not converted";
pub const SKIP_CONNECTION_DESTINATION: &str = "the destination area is not converted";
pub const SKIP_CONNECTION_DENSITY: &str = "the destination has several neurons per voxel, which the new core wires differently";
pub const SKIP_CONNECTION_DELAY_ZERO: &str = "a delay of 0 bursts is refused by the old core, so it wires no synapse";
pub const SKIP_CONNECTION_MODULATORS: &str = "the connection lists a modulator that is not carried, so it would work differently";
pub const SKIP_CONNECTION_LEARNING_INTO_REWARD: &str =
    "the connection learns and ends at the area that gives the reward of a connection that learns, which the old core refuses";
pub const SKIP_CONNECTION_ATTRACTIVITY: &str = "attractivity below 100 wires a random part, which the new core does not do";
pub const SKIP_CONNECTION_ATTRACTIVITY_WRAPS: &str = "attractivity above 255 does not fit the old core's one byte, so it wires a random part or none";
pub const SKIP_CONNECTION_LEGACY_FORM: &str = "the connection is in the old list form";
pub const SKIP_CONNECTION_NO_MORPHOLOGY: &str = "the connection names no morphology";
pub const SKIP_CONNECTION_UNKNOWN_MORPHOLOGY: &str = "the morphology is not in the genome";
pub const SKIP_CONNECTION_MULTIPLIER: &str = "the multiplier is not a finite number";
pub const SKIP_CONNECTION_FUNCTION: &str = "this function morphology has no equal in the new core yet";
pub const SKIP_CONNECTION_TILE_AS_FUNCTION: &str = "the old core wires tile only as a composite; as a function it makes no synapses";
pub const SKIP_CONNECTION_COMPOSITE: &str = "the old core wires no composite other than tile";
pub const SKIP_CONNECTION_PATTERN: &str = "the pattern has no pairs";
pub const SKIP_CONNECTION_PATTERN_RANGE_BELOW_ZERO: &str =
    "a relative range ends below 0, which the old core turns into a range of billions and the new rule into none";
pub const SKIP_CONNECTION_PATTERN_TOO_LARGE: &str = "a pattern number is too large for the new core, or the old core's own arithmetic overflows on it";
pub const SKIP_CONNECTION_PATTERN_UNREADABLE: &str = "the pattern has a part the old core does not read either";
pub const SKIP_CONNECTION_PATTERN_NEGATIVE: &str = "the pattern has a negative position";
pub const SKIP_CONNECTION_VECTOR_EMPTY: &str = "the morphology has no vectors";
pub const SKIP_CONNECTION_VECTOR_BAD: &str = "a vector is too long for the new core";
pub const SKIP_CONNECTION_TYPE: &str = "the morphology type is not known";
pub const SKIP_CONNECTION_LIST_TOO_LONG: &str = "the old core rounds differently for these sizes, and there are too many pairs to list them";
pub const SKIP_CONNECTION_TOO_MANY_SYNAPSES: &str = "the connection has more synapses than the index size allows";
pub const SKIP_CONNECTION_PLASTIC_NO_WINDOW: &str = "the connection learns but names no plasticity window, or one of 0 bursts, so the old core leaves it out";
pub const SKIP_CONNECTION_PLASTIC_SOURCE_AREA: &str =
    "the connection still names a reward or punishment source area, which the old core turns into modulators when it upgrades a file";
pub const SKIP_CONNECTION_PLASTIC_CLASSIFIER_REWARD: &str = "the connection takes the reward of a classifier instance, and classifiers are not in the new core yet";
pub const SKIP_CONNECTION_PLASTIC_NUMBER_MISSING: &str = "the connection learns but a number the old core needs (constant, LTP or LTD multiplier) is missing or not a number, so the old core refuses it";
pub const SKIP_CONNECTION_PLASTIC_MODE_UNKNOWN: &str = "the plasticity mode is not off, stdp or rstdp, so the old core refuses it";
pub const SKIP_CONNECTION_PLASTIC_VALUE_REFUSED: &str =
    "a plasticity value is one the old core refuses (a multiplier outside -128 to 127, an eta or maximum weight that is not above 0, an option that is not decrement or ignore)";
pub const SKIP_CONNECTION_PLASTIC_DECAY_TOO_LONG: &str = "eligibility_decay_bursts is more than 32 bits hold";
pub const SKIP_CONNECTION_PLASTIC_OPTION_NOT_FOR_MODE: &str =
    "an eligibility decay is set without rstdp, or a maximum weight or eta is set with the mode off, which the old core refuses";
pub const SKIP_CONNECTION_PLASTIC_NEW_RULE_REFUSES: &str =
    "the new core's learning rule does not take these numbers (a window above 32767 bursts, or a limit or rate its weights cannot hold)";
pub const SKIP_CONNECTION_PLASTIC_PAIR_MIXED: &str =
    "another connection between the same two areas learns and this pair also holds one that does not, and the old core makes all of the pair learn";
pub const SKIP_CONNECTION_PLASTIC_PAIR_DIFFERS: &str =
    "the connections between these two areas learn with different settings, and the old core uses the last one's for all of them";

//endregion

//region Skip reasons (modulators)

pub const SKIP_MODULATOR_KIND: &str = "the kind is not one the old core knows";
pub const SKIP_MODULATOR_WAITS: &str = "memory capture and memory forget are not in the new core yet";
pub const SKIP_MODULATOR_SETTINGS: &str = "a setting is missing or one the old core refuses";
pub const SKIP_MODULATOR_DRIVER_LIMIT: &str = "its driver area has a fire limit but no spike train, so the limit is no duration";
pub const SKIP_MODULATOR_DRIVER_TAKEN: &str = "another modulator has the same driver area, which only one can have made";

//endregion

//region Notes

pub const NOTE_MODULATOR_NO_DRIVER: &str = "the area it watches is not in the file or not converted, so nothing starts it";
pub const NOTE_MODULATOR_EXISTING_DRIVER: &str =
    "it watches an existing area, so every fire counts for one burst. The old core ignores the duration and rest the file gives it too";
pub const NOTE_MODULATOR_OF_CLASSIFIER: &str = "a classifier takes its reward from it. Classifiers are not in the new core yet, so it can look unused";
pub const NOTE_MODULATOR_DRIVER_IS_READ: &str =
    "connections start at its driver area. That fires only as it is stimulated now, not for as long as the effect lasts";

/// Goes in the digest in place of a connection the built genome does not hold
pub const DIGEST_NOT_BUILT: &str = "not in the built genome";
pub const NOTE_LEAK_SWITCHED_OFF: &str = "its self-regulating leak was switched off, so its settings are not carried";
pub const NOTE_LEAK_REFUSED: &str = "the old core refuses the settings of its self-regulating leak, so it leaks without it, as there";
pub const NOTE_LEAK_NOT_CARRIED: &str = "arm_epoch and the smallest and largest leak of the other target are not carried, as they have no effect";
pub const NOTE_LEAK_BETWEEN_INPUTS: &str =
    "between inputs it leaks burst by burst; the old core used its newest leak for the whole pause, so fires can differ";
pub const NOTE_LEAK_NOT_OF_THIS_KIND: &str = "its leak settings are not carried, as this kind of area has none here";
pub const NOTE_SPIKE_TRAIN: &str = "its spike train is not carried: only the driver of a modulator has one, and there the modulator counts";
pub const NOTE_POSITIONS: &str = "positions are copied unchanged: the new type says relative to the parent region, the old one absolute";
pub const NOTE_POWER_MOVED: &str = "Power moved into the root region, the only place it may be";
pub const NOTE_SIGNAL_MOVED: &str = "the core area moved into the root region, the only place it may be";
pub const NOTE_POWER_PSP: &str = "Power keeps the post synaptic current of the file in cortical_level_psp";
pub const NOTE_PERCENT_EXCITABILITY: &str = "excitability was a percent and is now a fraction";
pub const NOTE_AREA_IN_ROOT: &str = "the area was in the root region or in no region and is in the added region";
pub const NOTE_IO_IN_NO_REGION: &str = "the area was in no region. A sensor or motor area goes into the root region, where the old core allows it";
pub const NOTE_IO_NO_CHANNELS: &str = "dev_count is not a whole number from 1 to 65535, so the number of channels is not known";
pub const NOTE_IO_LAYOUT_SAME: &str = "the sensor and motor ids read the same in both old id layouts";
pub const NOTE_IO_LAYOUT_TODAY: &str = "the sensor and motor ids were read in the old core's last id layout";
pub const NOTE_IO_LAYOUT_EARLIER: &str = "the sensor and motor ids are in the earlier id layout, which the old core misread; they are repaired";
pub const NOTE_IO_LAYOUT_UNDECIDED: &str = "the id layout of the sensor and motor ids could not be decided; they were read in the old core's last layout";
pub const NOTE_AREA_SEVERAL_REGIONS: &str = "the area is listed by several regions; the first by id keeps it";
pub const NOTE_REGION_NO_PARENT: &str = "the region has no known parent and is under the root";
pub const NOTE_SEVERAL_ROOTS: &str = "several regions have no parent; the first by id is the root";
pub const NOTE_ROOT_MADE_UP: &str = "the genome has no root region; one was made";
pub const NOTE_TYPE_INFERRED: &str = "the morphology has no type; it was taken from the parameters, as the old core does";
pub const NOTE_REPEATED_VECTORS: &str = "repeated vectors were removed";
pub const NOTE_PROJECTOR_LISTED: &str =
    "the old core rounds differently for these sizes, so the pairs are listed; the connection does not follow a change of size";
pub const NOTE_SEED_MADE_UP: &str = "the connection has no usable seed, so the old core draws other pairs at every load; one was made up and stays the same";
pub const NOTE_TIMESTEP_UNUSABLE: &str = "the burst time is not usable; the default was used";
pub const NOTE_REGION_ID_DERIVED: &str = "the region id is not a version 7 UUID and was derived";

//endregion

//region Ignored keys: where, key, why (every key that is read is not listed here)

pub const SCOPE_GENOME: &str = "genome";
pub const SCOPE_AREA: &str = "area";
pub const SCOPE_CONNECTION: &str = "connection";
pub const SCOPE_REGION: &str = "region";
pub const SCOPE_REGION_PROPERTIES: &str = "region properties";
pub const SCOPE_MORPHOLOGY: &str = "morphology";
pub const SCOPE_PHYSIOLOGY: &str = "physiology";
pub const SCOPE_MODULATOR: &str = "modulator";

const WHY_DERIVED: &str = "derived from the rest of the genome, written again on save";
const WHY_CLASSIFIERS: &str = "classifiers are not in the new core yet";
const WHY_PLATES: &str = "io plates are not in the new core yet";
const WHY_HISTORY: &str = "change history is not in the new core yet";
const WHY_HOSTS: &str = "hosts are not in the new core yet";
const WHY_LABEL: &str = "a label of the old file format";
const WHY_MEMORY_PART: &str = "only the memory ids and the class bindings are read; the rest is not in the new core yet";
const WHY_MEMORY_ENCODING: &str = "belongs to the change encoding of potentials, which a converted memory area does not use (those areas are skipped)";
const WHY_MEMORY_SCAN: &str = "a speed setting of the old pattern scan, the new core has no such scan";
const WHY_NOT_IN_MODEL: &str = "not in the new neuron model yet";
const WHY_OLD_PLACEMENT: &str = "placement of the old core, not needed";
const WHY_SAME_AS: &str = "says the same as a key that is read";
const WHY_IO: &str = "only read for sensor and motor areas";
const WHY_FROZEN_RULE: &str = "the old core ignores it in a rule, as the freeze belongs to a running brain";
const WHY_OLD_IGNORES: &str = "the old core does not use it for the forms that are converted";
const WHY_PORTS_DERIVED: &str = "derived from the mappings";
const WHY_RUN_SETTING: &str = "a setting of the old runtime, not in the new core yet";
const WHY_MORPHOLOGY_UNUSED: &str = "only read for the forms that are converted";
const WHY_DESCRIPTION_ORIGINAL: &str = "read from the original file";

/// Keys the step does not carry: (scope, key, reason). A key that is neither read nor listed here
/// is reported as unaccounted
pub const IGNORED_KEYS: &[(&str, &str, &str)] = &[
    (SCOPE_GENOME, "classifiers", WHY_MEMORY_PART),
    (SCOPE_GENOME, "io_plates", WHY_PLATES),
    (SCOPE_GENOME, "change_history", WHY_HISTORY),
    (SCOPE_GENOME, "hosts", WHY_HOSTS),
    (SCOPE_GENOME, "signatures", WHY_DERIVED),
    (SCOPE_GENOME, "stats", WHY_DERIVED),
    (SCOPE_GENOME, "timestamp", WHY_DERIVED),
    (SCOPE_GENOME, "version", WHY_LABEL),
    (SCOPE_GENOME, "genome_description", WHY_DESCRIPTION_ORIGINAL),
    (SCOPE_GENOME, "visualization_voxel_granularity_overrides", WHY_RUN_SETTING),
    (SCOPE_PHYSIOLOGY, "evolution_burst_count", WHY_RUN_SETTING),
    (SCOPE_PHYSIOLOGY, "ipu_idle_threshold", WHY_RUN_SETTING),
    (SCOPE_PHYSIOLOGY, "lifespan_mgmt_interval", WHY_RUN_SETTING),
    (SCOPE_PHYSIOLOGY, "max_age", WHY_RUN_SETTING),
    (SCOPE_PHYSIOLOGY, "plasticity_queue_depth", WHY_RUN_SETTING),
    (SCOPE_PHYSIOLOGY, "quantization_precision", WHY_RUN_SETTING),
    (SCOPE_PHYSIOLOGY, "sleep", WHY_RUN_SETTING),
    (SCOPE_AREA, "cortical_group", WHY_SAME_AS),
    (SCOPE_AREA, "group_id", WHY_SAME_AS),
    (SCOPE_AREA, "coordinates_3d", WHY_SAME_AS),
    (SCOPE_AREA, "cortical_dimensions", WHY_SAME_AS),
    (SCOPE_AREA, "location_generation_type", WHY_OLD_PLACEMENT),
    (SCOPE_AREA, "burst_engine_active", WHY_NOT_IN_MODEL),
    (SCOPE_AREA, "dev_count", WHY_IO),
    (SCOPE_AREA, "sensory_hold_last_frame", WHY_IO),
    (SCOPE_AREA, "io_plate_id", WHY_PLATES),
    (SCOPE_AREA, "synapse_attractivity", WHY_OLD_IGNORES),
    (SCOPE_AREA, "mp_delta_quantization", WHY_MEMORY_ENCODING),
    (SCOPE_AREA, "mp_ratio_quantization", WHY_MEMORY_ENCODING),
    (SCOPE_AREA, "scan_skip_density", WHY_MEMORY_SCAN),
    (SCOPE_CONNECTION, "morphology_scalar", WHY_OLD_IGNORES),
    (SCOPE_CONNECTION, "plasticity_frozen", WHY_FROZEN_RULE),
    (SCOPE_REGION, "region_type", WHY_LABEL),
    (SCOPE_REGION, "regions", WHY_SAME_AS),
    (SCOPE_REGION, "signature", WHY_DERIVED),
    (SCOPE_REGION, "inputs", WHY_PORTS_DERIVED),
    (SCOPE_REGION, "outputs", WHY_PORTS_DERIVED),
    (SCOPE_REGION_PROPERTIES, "inputs", WHY_PORTS_DERIVED),
    (SCOPE_REGION_PROPERTIES, "outputs", WHY_PORTS_DERIVED),
    (SCOPE_REGION_PROPERTIES, "classifier_circuit", WHY_CLASSIFIERS),
    (SCOPE_MORPHOLOGY, "class", WHY_LABEL),
    (SCOPE_MORPHOLOGY, "morphology_name", WHY_LABEL),
    (SCOPE_MORPHOLOGY, "mapper_morphology", WHY_MORPHOLOGY_UNUSED),
    (SCOPE_MORPHOLOGY, "src_pattern", WHY_MORPHOLOGY_UNUSED),
    (SCOPE_MORPHOLOGY, "src_seed", WHY_MORPHOLOGY_UNUSED),
];

//endregion
