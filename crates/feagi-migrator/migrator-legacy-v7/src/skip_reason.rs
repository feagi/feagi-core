//! Why a part of an old genome isn't in the new one

use serde::Serialize;
use std::fmt::{Display, Formatter};

/// Written into reports by its name in snake case, so a name that is taken away is never used again for something else
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SkipReason {
    AreaIoUnit,
    AreaIoCoding,
    AreaIoAreaNumber,
    AreaModulatorUnused,
    AreaModulatorSize,
    AreaCore,
    AreaUnknownKind,
    AreaBadId,
    AreaNoSize,
    AreaTooBig,
    AreaDensity,
    AreaSetting,
    PowerSize,
    SignalSize,
    AreaMemoryChangeMode,
    AreaMemoryMpLearning,
    AreaMemoryReplayTrigger,
    AreaMemoryDrivenPsp,
    AreaMemoryWindowActivity,
    ConnectionLearnedSourceNotMemory,
    ConnectionLearnedNoWindow,
    ConnectionLearnedNumbersRefused,
    ConnectionLearnedPairDiffers,
    ConnectionMemoryOther,
    /// The old core did nothing with it
    ConnectionFeedingWithoutEffect,
    /// The same, but it may have done something: see `is_feeding_without_effect`
    ConnectionFeedingOrdinary,
    /// Into an area that is not a memory area
    ConnectionFeedingFromMemory,
    ConnectionMemorySourcePower,
    ConnectionInputRefused,
    ConnectionTwinRefused,
    ConnectionNotATwin,
    ConnectionReplayClassifier,
    ConnectionSource,
    ConnectionDestination,
    ConnectionDensity,
    ConnectionDelayZero,
    ConnectionModulators,
    ConnectionLearningIntoReward,
    ConnectionAttractivity,
    ConnectionAttractivityWraps,
    ConnectionLegacyForm,
    ConnectionNoMorphology,
    ConnectionUnknownMorphology,
    ConnectionMultiplier,
    ConnectionFunction,
    ConnectionTileAsFunction,
    ConnectionComposite,
    ConnectionPattern,
    ConnectionPatternRangeBelowZero,
    ConnectionPatternTooLarge,
    ConnectionPatternUnreadable,
    ConnectionPatternNegative,
    ConnectionVectorEmpty,
    ConnectionVectorBad,
    ConnectionType,
    ConnectionListTooLong,
    ConnectionTooManySynapses,
    ConnectionPlasticNoWindow,
    ConnectionPlasticSourceArea,
    ConnectionPlasticClassifierReward,
    ConnectionPlasticNumberMissing,
    ConnectionPlasticModeUnknown,
    ConnectionPlasticValueRefused,
    ConnectionPlasticDecayTooLong,
    ConnectionPlasticOptionNotForMode,
    ConnectionPlasticNewRuleRefuses,
    ConnectionPlasticPairMixed,
    ConnectionPlasticPairDiffers,
    ModulatorKind,
    ModulatorWaits,
    ModulatorSettings,
    ModulatorDriverLimit,
    ModulatorDriverTaken,
    Classifier,
}

impl SkipReason {
    /// It had no effect on firing in the old FEAGI either. True only where the code of the old core shows that
    pub fn did_nothing_before(self) -> bool {
        match self {
            // 0 synapses (`feagi-brain-development` 0.0.72, `connectome_manager.rs:7098`), and learning is set up only for a rule that learns (`:6862`)
            SkipReason::ConnectionFeedingWithoutEffect => true,
            SkipReason::AreaIoUnit
            | SkipReason::AreaIoCoding
            | SkipReason::AreaIoAreaNumber
            | SkipReason::AreaModulatorUnused
            | SkipReason::AreaModulatorSize
            | SkipReason::AreaCore
            | SkipReason::AreaUnknownKind
            | SkipReason::AreaBadId
            | SkipReason::AreaNoSize
            | SkipReason::AreaTooBig
            | SkipReason::AreaDensity
            | SkipReason::AreaSetting
            | SkipReason::PowerSize
            | SkipReason::SignalSize
            | SkipReason::AreaMemoryChangeMode
            | SkipReason::AreaMemoryMpLearning
            | SkipReason::AreaMemoryReplayTrigger
            | SkipReason::AreaMemoryDrivenPsp
            | SkipReason::AreaMemoryWindowActivity
            | SkipReason::ConnectionLearnedSourceNotMemory
            | SkipReason::ConnectionLearnedNoWindow
            | SkipReason::ConnectionLearnedNumbersRefused
            | SkipReason::ConnectionLearnedPairDiffers
            | SkipReason::ConnectionMemoryOther
            | SkipReason::ConnectionFeedingOrdinary
            | SkipReason::ConnectionFeedingFromMemory
            | SkipReason::ConnectionMemorySourcePower
            | SkipReason::ConnectionInputRefused
            | SkipReason::ConnectionTwinRefused
            | SkipReason::ConnectionNotATwin
            | SkipReason::ConnectionReplayClassifier
            | SkipReason::ConnectionSource
            | SkipReason::ConnectionDestination
            | SkipReason::ConnectionDensity
            | SkipReason::ConnectionDelayZero
            | SkipReason::ConnectionModulators
            | SkipReason::ConnectionLearningIntoReward
            | SkipReason::ConnectionAttractivity
            | SkipReason::ConnectionAttractivityWraps
            | SkipReason::ConnectionLegacyForm
            | SkipReason::ConnectionNoMorphology
            | SkipReason::ConnectionUnknownMorphology
            | SkipReason::ConnectionMultiplier
            | SkipReason::ConnectionFunction
            | SkipReason::ConnectionTileAsFunction
            | SkipReason::ConnectionComposite
            | SkipReason::ConnectionPattern
            | SkipReason::ConnectionPatternRangeBelowZero
            | SkipReason::ConnectionPatternTooLarge
            | SkipReason::ConnectionPatternUnreadable
            | SkipReason::ConnectionPatternNegative
            | SkipReason::ConnectionVectorEmpty
            | SkipReason::ConnectionVectorBad
            | SkipReason::ConnectionType
            | SkipReason::ConnectionListTooLong
            | SkipReason::ConnectionTooManySynapses
            | SkipReason::ConnectionPlasticNoWindow
            | SkipReason::ConnectionPlasticSourceArea
            | SkipReason::ConnectionPlasticClassifierReward
            | SkipReason::ConnectionPlasticNumberMissing
            | SkipReason::ConnectionPlasticModeUnknown
            | SkipReason::ConnectionPlasticValueRefused
            | SkipReason::ConnectionPlasticDecayTooLong
            | SkipReason::ConnectionPlasticOptionNotForMode
            | SkipReason::ConnectionPlasticNewRuleRefuses
            | SkipReason::ConnectionPlasticPairMixed
            | SkipReason::ConnectionPlasticPairDiffers
            | SkipReason::ModulatorKind
            | SkipReason::ModulatorWaits
            | SkipReason::ModulatorSettings
            | SkipReason::ModulatorDriverLimit
            | SkipReason::ModulatorDriverTaken
            | SkipReason::Classifier => false,
        }
    }
}

impl Display for SkipReason {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            SkipReason::AreaIoUnit => "the id names no sensor or motor unit of the new core",
            SkipReason::AreaIoCoding => "the id has a coding the new core does not know",
            SkipReason::AreaIoAreaNumber => "the id names an area that its unit does not have",
            SkipReason::AreaModulatorUnused => "the driver area of a modulator, and no modulator that is carried names it",
            SkipReason::AreaModulatorSize => "the driver area of a modulator is not 1x1x1 with one neuron",
            SkipReason::AreaCore => "the id is of a core area that neither core knows",
            SkipReason::AreaUnknownKind => "the id does not start with a known area kind",
            SkipReason::AreaBadId => "the id is not 8 bytes of base64",
            SkipReason::AreaNoSize => "block_boundaries is missing or not 3 positive whole numbers",
            SkipReason::AreaTooBig => "the size does not fit the index size of the new core",
            SkipReason::AreaDensity => "per_voxel_neuron_cnt is not a positive whole number",
            SkipReason::AreaSetting => "a setting is not a finite number in range",
            SkipReason::PowerSize => "Power is not 1x1x1 with one neuron",
            SkipReason::SignalSize => "a core area (Death, Fatigue, Pain, Pleasure, Fear, Hope) is not 1x1x1 with one neuron",
            SkipReason::AreaMemoryChangeMode => "the memory area encodes changes of potential (mp_change_mode), which the new core does not do",
            SkipReason::AreaMemoryMpLearning => "the memory area stores potentials with its replay (mp_learning_enabled), which the new core does not do",
            SkipReason::AreaMemoryReplayTrigger => "the memory area replays on other fires than any fire (replay_trigger), which the new core does not do",
            SkipReason::AreaMemoryDrivenPsp => "the memory area sends the potential of its neurons (mp_driven_psp), which the replay would need and the new core does not keep",
            SkipReason::AreaMemoryWindowActivity => "the memory area wants more than 1 fired voxel in a window (min_window_activity), which the new core does not check",
            SkipReason::ConnectionLearnedSourceNotMemory => "a learned connection (associative_memory) leaves a memory area in the old core, and this source is not a memory area that is switched on",
            SkipReason::ConnectionLearnedNoWindow => "the learned connection names no plasticity window, or one of 0 bursts, so the old core leaves it out",
            SkipReason::ConnectionLearnedNumbersRefused => "a number of the learned connection is one the old core or the new learning rule refuses (a missing constant or multiplier, an unknown mode, a multiplier outside -128 to 127, an eta or maximum weight that is not above 0, an option that does not fit the mode, a window above 32767 bursts)",
            SkipReason::ConnectionLearnedPairDiffers => "the learned connections between these two areas have different settings, and the old core uses the last one's for the pair",
            SkipReason::ConnectionMemoryOther => "the old core connects a memory area only by feeding rules, replay to its twins and learned connections; this connection does nothing there either",
            SkipReason::ConnectionFeedingWithoutEffect => "a feeding rule into an area that is not a memory area makes no synapses and no input in the old core either",
            SkipReason::ConnectionFeedingOrdinary => "a feeding rule into an area that is not a memory area makes no synapses and no input in the old core either",
            SkipReason::ConnectionFeedingFromMemory => "a feeding rule from a memory area into an area that is not a memory area is not converted",
            SkipReason::ConnectionMemorySourcePower => "the old core makes a twin of Power, which the new core cannot (a twin must be an ordinary area)",
            SkipReason::ConnectionInputRefused => "the genome refuses this memory input",
            SkipReason::ConnectionTwinRefused => "the genome refuses this twin, so the input has none",
            SkipReason::ConnectionNotATwin => "the area is not the twin of an input of this memory area",
            SkipReason::ConnectionReplayClassifier => "the memory area belongs to a classifier that does not name this area as its twin",
            SkipReason::ConnectionSource => "the source area is not converted",
            SkipReason::ConnectionDestination => "the destination area is not converted",
            SkipReason::ConnectionDensity => "the destination has several neurons per voxel, which the new core wires differently",
            SkipReason::ConnectionDelayZero => "a delay of 0 bursts is refused by the old core, so it wires no synapse",
            SkipReason::ConnectionModulators => "the connection lists a modulator that is not carried, so it would work differently",
            SkipReason::ConnectionLearningIntoReward => "the connection learns and ends at the area that gives the reward of a connection that learns, which the old core refuses",
            SkipReason::ConnectionAttractivity => "attractivity below 100 wires a random part, which the new core does not do",
            SkipReason::ConnectionAttractivityWraps => "attractivity above 255 does not fit the old core's one byte, so it wires a random part or none",
            SkipReason::ConnectionLegacyForm => "the connection is in the old list form",
            SkipReason::ConnectionNoMorphology => "the connection names no morphology",
            SkipReason::ConnectionUnknownMorphology => "the morphology is not in the genome",
            SkipReason::ConnectionMultiplier => "the multiplier is not a finite number",
            SkipReason::ConnectionFunction => "this function morphology has no equal in the new core yet",
            SkipReason::ConnectionTileAsFunction => "the old core wires tile only as a composite; as a function it makes no synapses",
            SkipReason::ConnectionComposite => "the old core wires no composite other than tile",
            SkipReason::ConnectionPattern => "the pattern has no pairs",
            SkipReason::ConnectionPatternRangeBelowZero => "a relative range ends below 0, which the old core turns into a range of billions and the new rule into none",
            SkipReason::ConnectionPatternTooLarge => "a pattern number is too large for the new core, or the old core's own arithmetic overflows on it",
            SkipReason::ConnectionPatternUnreadable => "the pattern has a part the old core does not read either",
            SkipReason::ConnectionPatternNegative => "the pattern has a negative position",
            SkipReason::ConnectionVectorEmpty => "the morphology has no vectors",
            SkipReason::ConnectionVectorBad => "a vector is too long for the new core",
            SkipReason::ConnectionType => "the morphology type is not known",
            SkipReason::ConnectionListTooLong => "the old core rounds differently for these sizes, and there are too many pairs to list them",
            SkipReason::ConnectionTooManySynapses => "the connection has more synapses than the index size allows",
            SkipReason::ConnectionPlasticNoWindow => "the connection learns but names no plasticity window, or one of 0 bursts, so the old core leaves it out",
            SkipReason::ConnectionPlasticSourceArea => "the connection still names a reward or punishment source area, which the old core turns into modulators when it upgrades a file",
            SkipReason::ConnectionPlasticClassifierReward => "the connection takes the reward of a classifier instance, and classifiers are not in the new core yet",
            SkipReason::ConnectionPlasticNumberMissing => "the connection learns but a number the old core needs (constant, LTP or LTD multiplier) is missing or not a number, so the old core refuses it",
            SkipReason::ConnectionPlasticModeUnknown => "the plasticity mode is not off, stdp or rstdp, so the old core refuses it",
            SkipReason::ConnectionPlasticValueRefused => "a plasticity value is one the old core refuses (a multiplier outside -128 to 127, an eta or maximum weight that is not above 0, an option that is not decrement or ignore)",
            SkipReason::ConnectionPlasticDecayTooLong => "eligibility_decay_bursts is more than 32 bits hold",
            SkipReason::ConnectionPlasticOptionNotForMode => "an eligibility decay is set without rstdp, or a maximum weight or eta is set with the mode off, which the old core refuses",
            SkipReason::ConnectionPlasticNewRuleRefuses => "the new core's learning rule does not take these numbers (a window above 32767 bursts, or a limit or rate its weights cannot hold)",
            SkipReason::ConnectionPlasticPairMixed => "another connection between the same two areas learns and this pair also holds one that does not, and the old core makes all of the pair learn",
            SkipReason::ConnectionPlasticPairDiffers => "the connections between these two areas learn with different settings, and the old core uses the last one's for all of them",
            SkipReason::ModulatorKind => "the kind is not one the old core knows",
            SkipReason::ModulatorWaits => "memory capture and memory forget are not in the new core yet",
            SkipReason::ModulatorSettings => "a setting is missing or one the old core refuses",
            SkipReason::ModulatorDriverLimit => "its driver area has a fire limit but no spike train, so the limit is no duration",
            SkipReason::ModulatorDriverTaken => "another modulator has the same driver area, which only one can have made",
            SkipReason::Classifier => "classifiers are not in the new core yet",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::SkipReason::{self, *};

    /// Programs read these codes, and a brain passes if all of its missing parts had no effect
    #[test]
    fn the_codes_stay_and_only_one_reason_had_no_effect() {
        let codes = [
            (AreaIoUnit, "area_io_unit"),
            (AreaIoCoding, "area_io_coding"),
            (AreaIoAreaNumber, "area_io_area_number"),
            (AreaModulatorUnused, "area_modulator_unused"),
            (AreaModulatorSize, "area_modulator_size"),
            (AreaCore, "area_core"),
            (AreaUnknownKind, "area_unknown_kind"),
            (AreaBadId, "area_bad_id"),
            (AreaNoSize, "area_no_size"),
            (AreaTooBig, "area_too_big"),
            (AreaDensity, "area_density"),
            (AreaSetting, "area_setting"),
            (PowerSize, "power_size"),
            (SignalSize, "signal_size"),
            (AreaMemoryChangeMode, "area_memory_change_mode"),
            (AreaMemoryMpLearning, "area_memory_mp_learning"),
            (AreaMemoryReplayTrigger, "area_memory_replay_trigger"),
            (AreaMemoryDrivenPsp, "area_memory_driven_psp"),
            (AreaMemoryWindowActivity, "area_memory_window_activity"),
            (ConnectionLearnedSourceNotMemory, "connection_learned_source_not_memory"),
            (ConnectionLearnedNoWindow, "connection_learned_no_window"),
            (ConnectionLearnedNumbersRefused, "connection_learned_numbers_refused"),
            (ConnectionLearnedPairDiffers, "connection_learned_pair_differs"),
            (ConnectionMemoryOther, "connection_memory_other"),
            (ConnectionFeedingWithoutEffect, "connection_feeding_without_effect"),
            (ConnectionFeedingOrdinary, "connection_feeding_ordinary"),
            (ConnectionFeedingFromMemory, "connection_feeding_from_memory"),
            (ConnectionMemorySourcePower, "connection_memory_source_power"),
            (ConnectionInputRefused, "connection_input_refused"),
            (ConnectionTwinRefused, "connection_twin_refused"),
            (ConnectionNotATwin, "connection_not_a_twin"),
            (ConnectionReplayClassifier, "connection_replay_classifier"),
            (ConnectionSource, "connection_source"),
            (ConnectionDestination, "connection_destination"),
            (ConnectionDensity, "connection_density"),
            (ConnectionDelayZero, "connection_delay_zero"),
            (ConnectionModulators, "connection_modulators"),
            (ConnectionLearningIntoReward, "connection_learning_into_reward"),
            (ConnectionAttractivity, "connection_attractivity"),
            (ConnectionAttractivityWraps, "connection_attractivity_wraps"),
            (ConnectionLegacyForm, "connection_legacy_form"),
            (ConnectionNoMorphology, "connection_no_morphology"),
            (ConnectionUnknownMorphology, "connection_unknown_morphology"),
            (ConnectionMultiplier, "connection_multiplier"),
            (ConnectionFunction, "connection_function"),
            (ConnectionTileAsFunction, "connection_tile_as_function"),
            (ConnectionComposite, "connection_composite"),
            (ConnectionPattern, "connection_pattern"),
            (ConnectionPatternRangeBelowZero, "connection_pattern_range_below_zero"),
            (ConnectionPatternTooLarge, "connection_pattern_too_large"),
            (ConnectionPatternUnreadable, "connection_pattern_unreadable"),
            (ConnectionPatternNegative, "connection_pattern_negative"),
            (ConnectionVectorEmpty, "connection_vector_empty"),
            (ConnectionVectorBad, "connection_vector_bad"),
            (ConnectionType, "connection_type"),
            (ConnectionListTooLong, "connection_list_too_long"),
            (ConnectionTooManySynapses, "connection_too_many_synapses"),
            (ConnectionPlasticNoWindow, "connection_plastic_no_window"),
            (ConnectionPlasticSourceArea, "connection_plastic_source_area"),
            (ConnectionPlasticClassifierReward, "connection_plastic_classifier_reward"),
            (ConnectionPlasticNumberMissing, "connection_plastic_number_missing"),
            (ConnectionPlasticModeUnknown, "connection_plastic_mode_unknown"),
            (ConnectionPlasticValueRefused, "connection_plastic_value_refused"),
            (ConnectionPlasticDecayTooLong, "connection_plastic_decay_too_long"),
            (ConnectionPlasticOptionNotForMode, "connection_plastic_option_not_for_mode"),
            (ConnectionPlasticNewRuleRefuses, "connection_plastic_new_rule_refuses"),
            (ConnectionPlasticPairMixed, "connection_plastic_pair_mixed"),
            (ConnectionPlasticPairDiffers, "connection_plastic_pair_differs"),
            (ModulatorKind, "modulator_kind"),
            (ModulatorWaits, "modulator_waits"),
            (ModulatorSettings, "modulator_settings"),
            (ModulatorDriverLimit, "modulator_driver_limit"),
            (ModulatorDriverTaken, "modulator_driver_taken"),
            (Classifier, "classifier"),
        ];
        for (reason, code) in codes {
            assert_eq!(serde_json::to_value(reason).unwrap(), code);
        }
        let without_effect: Vec<SkipReason> = codes.map(|(reason, _)| reason).into_iter().filter(|reason| reason.did_nothing_before()).collect();
        assert_eq!(without_effect, [ConnectionFeedingWithoutEffect]);
    }
}
