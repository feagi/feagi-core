//! Converts old areas by their id. All settings of custom areas are written out, as the cores' defaults differ.

use crate::migrator_legacy_v7::constants::*;
use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::migrator_legacy_v7::input::{AreaV7, Lenient, read, read_text};
use crate::migrator_legacy_v7::io_ids::{IdLayout, LegacyIdError, unit_area_from_id};
use crate::feagi_genome::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::feagi_io_units::{UnitArea, UnitAreaRole};
use crate::migrator_legacy_v7::leak::{ConvertedLeak, convert_leak};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::LeakRegulationSettings;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use core::num::{NonZeroU16, NonZeroU32};
use crate::basis::neurons::CorticalAreaNeuronCount;
use crate::feagi_connectome::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::NMFeagiLegacyMemoryDataCorticalVariance;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{wrapped as memory_wrapped, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryTrait};
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_area::processing::memory::{CSTProcessingMemory, MEMORIES_OF_AN_UNCAPPED_AREA};
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use crate::basis::collections::spatial::integer_signed::SignedIntegerSpatial;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use feagi_evolutionary::units::excitability_fraction;
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::foundation::signal::{CSTFoundationSignal, CoreSignal};
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::{CorticalSubTypeNM, CorticalTypedStorageOrGenerator};
use crate::feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use serde::Serialize;

//region Kind

/// What an old id says the area is (the first byte of its 8 bytes)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaKind {
    Custom,
    Power,
    /// Death, Fatigue, Pain, Pleasure, Fear or Hope: an ordinary neuron in the old core
    CoreSignal(CoreSignal),
    /// A core id the old core has no area for
    OtherCore,
    Memory,
    Sensor,
    Motor,
    Modulator,
    Unknown,
    BadId,
}

impl AreaKind {
    /// The name in the report
    pub fn label(self) -> &'static str {
        match self {
            AreaKind::Custom => KIND_CUSTOM,
            AreaKind::Power => KIND_POWER,
            AreaKind::CoreSignal(_) | AreaKind::OtherCore => KIND_CORE,
            AreaKind::Memory => KIND_MEMORY,
            AreaKind::Sensor => KIND_SENSOR,
            AreaKind::Motor => KIND_MOTOR,
            AreaKind::Modulator => KIND_MODULATOR,
            AreaKind::Unknown => KIND_UNKNOWN,
            AreaKind::BadId => KIND_BAD_ID,
        }
    }

    /// Why this kind is not converted, if it is not
    pub fn skip_reason(self) -> Option<SkipReason> {
        match self {
            AreaKind::Custom
            | AreaKind::Power
            | AreaKind::CoreSignal(_)
            | AreaKind::Memory
            | AreaKind::Sensor
            | AreaKind::Motor
            | AreaKind::Modulator => None,
            AreaKind::OtherCore => Some(SkipReason::AreaCore),
            AreaKind::Unknown => Some(SkipReason::AreaUnknownKind),
            AreaKind::BadId => Some(SkipReason::AreaBadId),
        }
    }
}

/// The 8 bytes of an old id, if it is 8 bytes of standard base64
pub fn old_id_bytes(old_id: &str) -> Option<[u8; OLD_ID_BYTES]> {
    let mut bytes = [0u8; OLD_ID_BYTES];
    matches!(BASE64_STANDARD.decode_slice(old_id.as_bytes(), &mut bytes), Ok(OLD_ID_BYTES)).then_some(bytes)
}

/// An area whose id says memory (`m`), but whose `is_mem_type` is off
pub fn is_unflagged_memory_id(old_id: &str, raw: &AreaV7) -> bool {
    raw.is_mem_type != Some(true) && old_id_bytes(old_id).is_some_and(|bytes| bytes[0] == OLD_KIND_MEMORY)
}

/// The signal of an old core id: `__` and the 6 bytes the new id has too
fn core_signal_of(bytes: &[u8; OLD_ID_BYTES]) -> Option<CoreSignal> {
    let [OLD_KIND_CORE, OLD_KIND_CORE, inner @ ..] = bytes else {
        return None;
    };
    CoreSignal::from_inner_bytes(inner)
}

/// The area kind from the old id's 8 base64 bytes and its switch: only `is_mem_type` on with an `m` or `c` id works as memory.
pub fn classify(old_id: &str, raw: &AreaV7) -> AreaKind {
    let Some(bytes) = old_id_bytes(old_id) else {
        return AreaKind::BadId;
    };
    if bytes == OLD_POWER_ID {
        return AreaKind::Power;
    }
    let is_memory = raw.is_mem_type == Some(true);
    match bytes[0] {
        OLD_KIND_CUSTOM | OLD_KIND_MEMORY if is_memory => AreaKind::Memory,
        OLD_KIND_CUSTOM | OLD_KIND_MEMORY => AreaKind::Custom,
        OLD_KIND_CORE => core_signal_of(&bytes).map_or(AreaKind::OtherCore, AreaKind::CoreSignal),
        OLD_KIND_SENSOR => AreaKind::Sensor,
        OLD_KIND_MOTOR => AreaKind::Motor,
        OLD_KIND_MODULATOR => AreaKind::Modulator,
        _ => AreaKind::Unknown,
    }
}

//endregion

//region Settings

/// The settings of a converted area, as the new neuron model holds them
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AreaSettings {
    /// The psp the neurons of the area fire with (`cortical_level_psp`)
    pub cortical_level_psp: f32,
    pub is_psp_uniform: bool,
    pub is_psp_using_neuron_potential: bool,
    /// What a sensor or motor area is for
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_area: Option<UnitArea>,
    /// The leak besides the leak share of the model
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leak: Option<LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>>,
    /// The rest is the legacy neuron model, which Power does not have
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelSettings>,
    /// The settings of a memory area, which has no legacy model
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryAreaSettings>,
}

/// The settings of a memory area as the new core holds them
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MemoryAreaSettings {
    pub temporal_depth: u16,
    pub initial_lifespan: u32,
    pub lifespan_growth: u32,
    pub longterm_threshold: u32,
    /// How many memory neurons the area has room for
    pub slots: u32,
    pub most_neurons: Option<u32>,
    pub makes_room: bool,
    pub pattern_firing_potential: f32,
    pub recall_threshold: f32,
    pub recall_threshold_limit: f32,
    pub refractory_period: u16,
    pub consecutive_fire_limit: u16,
    pub snooze_period: u16,
}

/// The settings of the legacy neuron model
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelSettings {
    pub refractory_period: f32,
    pub firing_threshold: f32,
    pub firing_threshold_limit: f32,
    pub firing_threshold_increment: [f32; 3],
    pub leak_coefficient: f32,
    pub leak_variability: f32,
    pub postsynaptic_current_max: f32,
    pub degeneration: f32,
    pub excitability: f32,
    pub consecutive_fire_count_max: u32,
    pub snooze_period: f32,
    pub is_accumulating_charge: bool,
}

//endregion

//region Building

/// What is needed to put an area into the builder, and to describe it afterwards
pub struct BuiltArea {
    pub metadata: GenomeObjectMetadata,
    pub positioning: GenomeObjectPositioning,
    pub neurogenesis: CorticalTypedStorageOrGenerator<Fiq>,
    pub layout: NeuronLayoutVoxel<Fiq>,
    pub dimensions: [u32; 3],
    pub neurons_per_voxel: u32,
    pub settings: AreaSettings,
    pub is_power: bool,
    /// Which signal, if it is a core area that stands for one
    pub signal: Option<CoreSignal>,
    pub notes: Vec<String>,
    /// A memory area. Its `layout` is made up and no connection may read it
    pub is_memory: bool,
    /// For the area a modulator made to be its driver: the timing it had, which goes to the modulator
    pub own_driver: Option<OwnDriverTiming>,
}

/// The timing of the area a modulator of the old core made to be its driver. The new area has none
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OwnDriverTiming {
    pub has_spike_train: bool,
    /// The most fires in a row. 0: no limit
    pub fire_limit: u32,
    /// The bursts it rests after the last of them
    pub rest_bursts: u16,
}

/// An old area as the new one, or the reason it is skipped. `io_layout` is the layout of the
/// genome's sensor and motor ids (`io_layout::find_layout`)
pub fn build_area(old_id: &str, raw: &AreaV7, kind: AreaKind, io_layout: IdLayout) -> Result<BuiltArea, SkipReason> {
    if let Some(reason) = kind.skip_reason() {
        return Err(reason);
    }
    if kind == AreaKind::Memory {
        return build_memory_area(old_id, raw);
    }
    let (unit_area, unit_note) = match kind {
        AreaKind::Sensor | AreaKind::Motor => {
            let (unit_area, note) = read_unit_area(old_id, raw, io_layout)?;
            (Some(unit_area), note)
        }
        _ => (None, None),
    };
    let leak = match kind {
        AreaKind::Custom | AreaKind::CoreSignal(_) | AreaKind::Sensor | AreaKind::Motor | AreaKind::Modulator => {
            convert_leak(raw.neuron_constant_leak, raw.rate_modulated_leak.as_ref())?
        }
        _ => ConvertedLeak {
            settings: None,
            notes: note_of_leak_left_out(raw).into_iter().collect(),
        },
    };

    let [x, y, z] = size_of(raw)?;
    let density = whole_number(raw.per_voxel_neuron_cnt.unwrap_or(DEFAULT_NEURONS_PER_VOXEL), 1.0).ok_or(SkipReason::AreaDensity)?;
    let is_power = kind == AreaKind::Power;
    if is_power && (x, y, z, density) != (1, 1, 1, 1) {
        return Err(SkipReason::PowerSize);
    }
    if kind == AreaKind::Modulator && (x, y, z, density) != (1, 1, 1, 1) {
        return Err(SkipReason::AreaModulatorSize);
    }
    let signal = match kind {
        AreaKind::CoreSignal(signal) => Some(signal),
        _ => None,
    };
    if signal.is_some() && (x, y, z, density) != (1, 1, 1, 1) {
        return Err(SkipReason::SignalSize);
    }
    let layout = make_layout([x, y, z, density])?;

    let name = raw.cortical_name.clone().unwrap_or_else(|| old_id.to_string());
    let metadata = GenomeObjectMetadata::new(
        if is_power { POWER_NAME.to_string() } else { name },
        if is_power {
            POWER_DESCRIPTION.to_string()
        } else {
            EMPTY_DESCRIPTION.to_string()
        },
    );
    let positioning = positioning_of(raw);

    let mut notes = leak.notes;
    notes.extend(unit_note);
    if kind != AreaKind::Modulator && read(&raw.spike_train) == Some(true) {
        notes.push(NOTE_SPIKE_TRAIN.to_string());
    }
    let mut own_driver = None;
    let psp = setting(raw.postsynaptic_current, DEFAULT_POSTSYNAPTIC_CURRENT)?;
    let is_psp_uniform = raw.psp_uniform_distribution.unwrap_or(DEFAULT_PSP_UNIFORM);
    let is_psp_using_neuron_potential = raw.mp_driven_psp.unwrap_or(DEFAULT_PSP_FROM_POTENTIAL);
    let universal_properties = NeuronModelUniversalCorticalProperties::<ProcessingNeuronModel> {
        cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
        is_psp_uniform,
        is_psp_using_neuron_potential,
    };

    let (neurogenesis, settings) = if is_power {
        notes.push(NOTE_POWER_PSP.to_string());
        let power_universal = NeuronModelUniversalCorticalProperties::<PowerNeuronModel> {
            cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
            is_psp_uniform,
            is_psp_using_neuron_potential,
        };
        let settings = AreaSettings {
            cortical_level_psp: psp,
            is_psp_uniform,
            is_psp_using_neuron_potential,
            unit_area: None,
            leak: None,
            model: None,
            memory: None,
        };
        let generator = NeurogenesisGeneratorUniformDefault::<Fiq, PowerNeuronModel> {
            universal_properties: power_universal,
            neuron_layout: layout.clone(),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        };
        let wrapped = <PowerNeuronModel as CorticalSubTypeNM<CSTFoundationPower>>::wrap_generator::<Fiq>(generator);
        (wrapped.into_storage_or_generator::<Fiq>(), settings)
    } else {
        let raw_excitability = raw.neuron_excitability.unwrap_or(DEFAULT_EXCITABILITY);
        if raw_excitability > 1.0 {
            notes.push(NOTE_PERCENT_EXCITABILITY.to_string());
        }
        let excitability = setting(Some(excitability_fraction(raw_excitability)), DEFAULT_EXCITABILITY)?;
        let mut model = ModelSettings {
            refractory_period: period(raw.refractory_period, DEFAULT_REFRACTORY_PERIOD)?,
            firing_threshold: setting(raw.firing_threshold, DEFAULT_FIRING_THRESHOLD)?,
            firing_threshold_limit: setting(raw.firing_threshold_limit, DEFAULT_FIRING_THRESHOLD_LIMIT)?,
            firing_threshold_increment: [
                setting(raw.firing_threshold_increment_x, DEFAULT_FIRING_THRESHOLD_INCREMENT)?,
                setting(raw.firing_threshold_increment_y, DEFAULT_FIRING_THRESHOLD_INCREMENT)?,
                setting(raw.firing_threshold_increment_z, DEFAULT_FIRING_THRESHOLD_INCREMENT)?,
            ],
            leak_coefficient: setting(raw.leak_coefficient, DEFAULT_LEAK_COEFFICIENT)?,
            leak_variability: setting(raw.leak_variability, DEFAULT_LEAK_VARIABILITY)?,
            postsynaptic_current_max: setting(raw.postsynaptic_current_max, DEFAULT_POSTSYNAPTIC_CURRENT_MAX)?,
            degeneration: setting(raw.degeneration, DEFAULT_DEGENERATION)?,
            excitability,
            consecutive_fire_count_max: whole_number(raw.consecutive_fire_cnt_max.unwrap_or(DEFAULT_CONSECUTIVE_FIRE_MAX), 0.0)
                .map(|limit| if limit == OLD_NO_FIRE_LIMIT { 0 } else { limit })
                .ok_or(SkipReason::AreaSetting)?,
            snooze_period: period(raw.snooze_length, DEFAULT_SNOOZE_LENGTH)?,
            is_accumulating_charge: raw.mp_charge_accumulation.unwrap_or(DEFAULT_CHARGE_ACCUMULATION),
        };
        if kind == AreaKind::Modulator {
            // The duration and the pause have one owner, the modulator
            own_driver = Some(OwnDriverTiming {
                has_spike_train: read(&raw.spike_train) == Some(true),
                fire_limit: model.consecutive_fire_count_max,
                // Periods are whole numbers of bursts from 0 on
                rest_bursts: (model.refractory_period + model.snooze_period) as u16,
            });
            (model.consecutive_fire_count_max, model.refractory_period, model.snooze_period) = (0, 0.0, 0.0);
        }
        let generator = NeurogenesisGeneratorUniformDefault::<Fiq, ProcessingNeuronModel> {
            universal_properties,
            neuron_layout: layout.clone(),
            cortical_properties: NMFeagiLegacyDataCorticalProperties {
                refractory_period: Period::new(model.refractory_period),
                firing_threshold: CorticalAreaNeuronPotential::new(model.firing_threshold),
                leak_coefficient: CorticalAreaNeuronPotential::new(model.leak_coefficient),
                leak_variability: CorticalAreaNeuronPotential::new(model.leak_variability),
                // The model's own psp stays 0: the psp of the area is `cortical_level_psp`
                postsynaptic_current: CorticalAreaNeuronPotential::QUANT_ZERO,
                postsynaptic_current_max: CorticalAreaNeuronPotential::new(model.postsynaptic_current_max),
                degeneration: CorticalAreaNeuronPotential::new(model.degeneration),
                firing_threshold_limit: CorticalAreaNeuronPotential::new(model.firing_threshold_limit),
                excitability: CorticalAreaNeuronPotential::new(model.excitability),
                consecutive_fire_count_max: model.consecutive_fire_count_max,
                snooze_period: Period::new(model.snooze_period),
                is_accumulating_charge: model.is_accumulating_charge,
                constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
                homeostat: None,
            },
            cortical_internal: Default::default(),
            cortical_variance: NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: CorticalAreaNeuronPotential::new(model.firing_threshold_increment[0]),
                firing_threshold_increment_y: CorticalAreaNeuronPotential::new(model.firing_threshold_increment[1]),
                firing_threshold_increment_z: CorticalAreaNeuronPotential::new(model.firing_threshold_increment[2]),
            },
            neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::new(START_REFRACTORY_COUNTDOWN)),
        };
        let settings = AreaSettings {
            cortical_level_psp: psp,
            is_psp_uniform,
            is_psp_using_neuron_potential,
            unit_area,
            leak: leak.settings,
            model: Some(model),
            memory: None,
        };
        let neurogenesis = match unit_area.map(|unit_area| unit_area.role()) {
            None if kind == AreaKind::Modulator => <ProcessingNeuronModel as CorticalSubTypeNM<CSTProcessingModulatorDriver>>::wrap_generator::<Fiq>(generator)
                .into_storage_or_generator::<Fiq>(),
            None if signal.is_some() => {
                <ProcessingNeuronModel as CorticalSubTypeNM<CSTFoundationSignal>>::wrap_generator::<Fiq>(generator).into_storage_or_generator::<Fiq>()
            }
            None => <ProcessingNeuronModel as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_generator::<Fiq>(generator)
                .into_storage_or_generator::<Fiq>(),
            Some(UnitAreaRole::Sensor { .. }) => {
                <ProcessingNeuronModel as CorticalSubTypeNM<CSTSensorUnitArea>>::wrap_generator::<Fiq>(generator).into_storage_or_generator::<Fiq>()
            }
            Some(UnitAreaRole::Motor { .. }) => {
                <ProcessingNeuronModel as CorticalSubTypeNM<CSTMotorUnitArea>>::wrap_generator::<Fiq>(generator).into_storage_or_generator::<Fiq>()
            }
        };
        (neurogenesis, settings)
    };

    Ok(BuiltArea {
        metadata,
        positioning,
        neurogenesis,
        layout,
        dimensions: [x, y, z],
        neurons_per_voxel: density,
        settings,
        is_power,
        signal,
        notes,
        is_memory: false,
        own_driver,
    })
}

/// A memory area read as the old core does; unsupported settings skip it. Its 1x1x1 layout is made up and never read.
fn build_memory_area(old_id: &str, raw: &AreaV7) -> Result<BuiltArea, SkipReason> {
    if read_text(&raw.mp_change_mode).is_some_and(|mode| mode != MP_CHANGE_MODE_NONE) {
        return Err(SkipReason::AreaMemoryChangeMode);
    }
    if raw.mp_learning_enabled.as_ref().and_then(Lenient::get) == Some(&true) {
        return Err(SkipReason::AreaMemoryMpLearning);
    }
    if read_text(&raw.replay_trigger).is_some_and(|trigger| trigger != REPLAY_TRIGGER_ANY_FIRE) {
        return Err(SkipReason::AreaMemoryReplayTrigger);
    }
    if raw.mp_driven_psp == Some(true) {
        return Err(SkipReason::AreaMemoryDrivenPsp);
    }
    if read(&raw.min_window_activity).is_some_and(|activity| activity > 1) {
        return Err(SkipReason::AreaMemoryWindowActivity);
    }

    // A missing setting and a zero one start differently (`MEMORY_WHEN_MISSING`, `MEMORY_WHEN_ZERO`)
    let pick = |value: Option<u64>, missing: u64, zero: u64| match value {
        None => missing,
        Some(0) => zero,
        Some(value) => value,
    };
    let depth = read(&raw.temporal_depth).unwrap_or(0).max(1);
    let temporal_depth = u16::try_from(depth).ok().and_then(NonZeroU16::new).ok_or(SkipReason::AreaSetting)?;
    let lifespan = pick(
        read(&raw.init_lifespan),
        u64::from(MEMORY_WHEN_MISSING.initial_lifespan),
        u64::from(MEMORY_WHEN_ZERO.initial_lifespan),
    );
    // Lifespans above what memory neurons count are cut to it, not a reason to lose the area
    let most_bursts = <MemoryNeuronModel as NMFeagiLegacyMemoryTrait>::Period::MAX_CONSECUTIVE_INTEGER.quant_to_f64() as u64;
    let initial_lifespan = u32::try_from(lifespan.min(most_bursts)).ok().and_then(NonZeroU32::new).ok_or(SkipReason::AreaSetting)?;
    let growth = match read(&raw.lifespan_growth_rate) {
        None => MEMORY_WHEN_MISSING.lifespan_growth,
        Some(growth) if growth <= 0.0 => MEMORY_WHEN_ZERO.lifespan_growth,
        Some(growth) => growth,
    };
    if !growth.is_finite() {
        return Err(SkipReason::AreaSetting);
    }
    let lifespan_growth = growth.min(most_bursts as f64) as u32;
    let threshold = pick(
        read(&raw.longterm_mem_threshold),
        u64::from(MEMORY_WHEN_MISSING.longterm_threshold),
        u64::from(MEMORY_WHEN_ZERO.longterm_threshold),
    );
    let longterm_threshold = u32::try_from(threshold.min(most_bursts)).ok().and_then(NonZeroU32::new).ok_or(SkipReason::AreaSetting)?;
    let is_lifespan_cut = lifespan > most_bursts || growth >= (most_bursts + 1) as f64 || threshold > most_bursts;

    // A cap is the number of slots. Without one the area has the slots of an uncapped area
    let cap = read(&raw.memory_neuron_cap).unwrap_or(0);
    let (slots, most_neurons) = match cap {
        0 => (MEMORIES_OF_AN_UNCAPPED_AREA, None),
        cap => {
            let cap = u32::try_from(cap).ok().filter(|cap| *cap < u32::MAX).ok_or(SkipReason::AreaSetting)?;
            (cap as usize, Some(cap))
        }
    };
    let makes_room = read_text(&raw.ltm_eviction) != Some(LTM_EVICTION_NONE);

    let potential = |value: Option<f64>, default: f64| setting(value, default);
    let recall_threshold = potential(raw.firing_threshold, DEFAULT_FIRING_THRESHOLD)?;
    let recall_threshold_limit = potential(raw.firing_threshold_limit, DEFAULT_FIRING_THRESHOLD_LIMIT)?;
    let small = |value: f32| value.clamp(0.0, f32::from(u16::MAX)) as u16;
    let refractory_period = small(period(raw.refractory_period, DEFAULT_REFRACTORY_PERIOD)?);
    let snooze_period = small(period(raw.snooze_length, DEFAULT_SNOOZE_LENGTH)?);
    let consecutive_fire_limit = u16::try_from(whole_number(raw.consecutive_fire_cnt_max.unwrap_or(DEFAULT_CONSECUTIVE_FIRE_MAX), 0.0).ok_or(SkipReason::AreaSetting)?)
        .unwrap_or(u16::MAX);

    let mut notes: Vec<String> = note_of_leak_left_out(raw).into_iter().collect();
    if raw.capture_max_bursts.is_some() {
        notes.push(NOTE_MEMORY_CAPTURE.to_string());
    }
    if raw.neuron_excitability.is_some_and(|excitability| excitability != 1.0 && excitability != 100.0) {
        notes.push(NOTE_MEMORY_EXCITABILITY.to_string());
    }
    if is_lifespan_cut {
        notes.push(NOTE_MEMORY_LIFESPAN_CUT.to_string());
    }

    // What the neurons of the area send. `mp_driven_psp` is off here, as an area with it is skipped above
    let psp = setting(raw.postsynaptic_current, DEFAULT_POSTSYNAPTIC_CURRENT)?;
    let is_psp_uniform = raw.psp_uniform_distribution.unwrap_or(DEFAULT_PSP_UNIFORM);
    let universal_properties = NeuronModelUniversalCorticalProperties::<MemoryNeuronModel> {
        cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
        is_psp_uniform,
        is_psp_using_neuron_potential: false,
    };
    let cortical_properties = NMFeagiLegacyMemoryDataCorticalProperties::new(
        temporal_depth,
        memory_wrapped::Period::new(initial_lifespan.get() as f32),
        memory_wrapped::Period::new(lifespan_growth as f32),
        memory_wrapped::Period::new(longterm_threshold.get() as f32),
        most_neurons,
        makes_room,
        CorticalAreaNeuronPotential::new(MEMORY_PATTERN_FIRING_POTENTIAL),
        CorticalAreaNeuronPotential::new(recall_threshold),
        CorticalAreaNeuronPotential::new(recall_threshold_limit),
        memory_wrapped::Period::new(f32::from(refractory_period)),
        consecutive_fire_limit,
        memory_wrapped::Period::new(f32::from(snooze_period)),
    );
    let generator = NeurogenesisGeneratorUniformDefault::<Fiq, MemoryNeuronModel> {
        universal_properties,
        neuron_layout: NeuronLayoutLinear::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(slots)),
        cortical_properties,
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
        neuron_internal: Default::default(),
    };
    let wrapped = <MemoryNeuronModel as CorticalSubTypeNM<CSTProcessingMemory>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<Fiq>>(generator);
    let neurogenesis = CSTProcessingMemory::new_spawning_request::<Fiq, NMNeurogenesisGeneratorTag<Fiq>>(wrapped, ()).export_internal_neurogenesis();

    let settings = AreaSettings {
        cortical_level_psp: psp,
        is_psp_uniform,
        is_psp_using_neuron_potential: false,
        unit_area: None,
        leak: None,
        model: None,
        memory: Some(MemoryAreaSettings {
            temporal_depth: temporal_depth.get(),
            initial_lifespan: initial_lifespan.get(),
            lifespan_growth,
            longterm_threshold: longterm_threshold.get(),
            slots: slots as u32,
            most_neurons,
            makes_room,
            pattern_firing_potential: MEMORY_PATTERN_FIRING_POTENTIAL,
            recall_threshold,
            recall_threshold_limit,
            refractory_period,
            consecutive_fire_limit,
            snooze_period,
        }),
    };
    Ok(BuiltArea {
        metadata: GenomeObjectMetadata::new(raw.cortical_name.clone().unwrap_or_else(|| old_id.to_string()), EMPTY_DESCRIPTION.to_string()),
        positioning: positioning_of(raw),
        neurogenesis,
        layout: make_layout([1, 1, 1, 1])?,
        dimensions: [1, 1, 1],
        neurons_per_voxel: 1,
        settings,
        is_power: false,
        signal: None,
        notes,
        is_memory: true,
        own_driver: None,
    })
}

/// What a sensor or motor area is for, from its old id and the two keys that go with it. The
/// second value is a note for the report
fn read_unit_area(old_id: &str, raw: &AreaV7, io_layout: IdLayout) -> Result<(UnitArea, Option<String>), SkipReason> {
    let bytes = old_id_bytes(old_id).ok_or(SkipReason::AreaBadId)?;
    let channels = read(&raw.dev_count)
        .and_then(|count| u16::try_from(count).ok())
        .and_then(NonZeroU16::new);
    let note = (raw.dev_count.is_some() && channels.is_none()).then(|| NOTE_IO_NO_CHANNELS.to_string());
    let unit_area = unit_area_from_id(bytes, io_layout, channels, read(&raw.sensory_hold_last_frame)).map_err(|error| match error {
        LegacyIdError::WrongDirection(_) => SkipReason::AreaBadId,
        LegacyIdError::UnknownUnit(_) => SkipReason::AreaIoUnit,
        LegacyIdError::UnknownCoding(_) => SkipReason::AreaIoCoding,
        LegacyIdError::NoSuchArea(_) => SkipReason::AreaIoAreaNumber,
    })?;
    Ok((unit_area, note))
}

/// For an area of a neuron model that has no leak here
fn note_of_leak_left_out(raw: &AreaV7) -> Option<String> {
    let has_leak = raw.neuron_constant_leak.is_some_and(|leak| leak != 0.0) || raw.rate_modulated_leak.is_some();
    has_leak.then(|| NOTE_LEAK_NOT_OF_THIS_KIND.to_string())
}

/// The 3 sizes of `block_boundaries`
fn size_of(raw: &AreaV7) -> Result<[u32; 3], SkipReason> {
    let sizes = raw.block_boundaries.as_deref().ok_or(SkipReason::AreaNoSize)?;
    let [x, y, z] = <[i64; 3]>::try_from(sizes).map_err(|_| SkipReason::AreaNoSize)?;
    let mut out = [0u32; 3];
    for (slot, size) in out.iter_mut().zip([x, y, z]) {
        *slot = u32::try_from(size).ok().filter(|size| *size > 0).ok_or(SkipReason::AreaNoSize)?;
    }
    Ok(out)
}

/// The layout of the area. Fails if the neurons do not fit the index size
pub fn make_layout([x, y, z, density]: [u32; 4]) -> Result<NeuronLayoutVoxel<Fiq>, SkipReason> {
    [x, y, z, density]
        .iter()
        .try_fold(1u64, |total, size| total.checked_mul(u64::from(*size)))
        .filter(|total| *total <= u64::from(u32::MAX))
        .ok_or(SkipReason::AreaTooBig)?;
    let dimensions = DimensionalCorticalAreaDimensions::<u32>::new_from_usizes_unchecked([x as usize, y as usize, z as usize, density as usize]);
    Ok(NeuronLayoutVoxel::<Fiq>::new_with_writer::<SpatialIndexerWriterIncrementing>(dimensions))
}

/// Where the old file placed the area, copied unchanged (see `NOTE_POSITIONS`)
fn positioning_of(raw: &AreaV7) -> GenomeObjectPositioning {
    GenomeObjectPositioning {
        position_2d: SignedIntegerSpatial::new_from_array_const(pair_or_zero(raw.coordinate_2d.as_deref())),
        position_3d: SignedIntegerSpatial::new_from_array_const(triple_or_zero(raw.relative_coordinate.as_deref())),
    }
}

/// Two coordinates, or zeros if the list is not of two
pub fn pair_or_zero(values: Option<&[i64]>) -> [i64; 2] {
    values.and_then(|values| <[i64; 2]>::try_from(values).ok()).unwrap_or([0; 2])
}

/// Three coordinates, or zeros if the list is not of three
pub fn triple_or_zero(values: Option<&[i64]>) -> [i64; 3] {
    values.and_then(|values| <[i64; 3]>::try_from(values).ok()).unwrap_or([0; 3])
}

/// A setting as a finite f32, or its default
fn setting(value: Option<f64>, default: f64) -> Result<f32, SkipReason> {
    let value = value.unwrap_or(default) as f32;
    value.is_finite().then_some(value).ok_or(SkipReason::AreaSetting)
}

/// A period in bursts: a finite number that is not negative
fn period(value: Option<f64>, default: f64) -> Result<f32, SkipReason> {
    let value = setting(value, default)?;
    (value >= 0.0).then_some(value).ok_or(SkipReason::AreaSetting)
}

/// A whole number of at least `min` that fits 32 bits
fn whole_number(value: f64, min: f64) -> Option<u32> {
    (value.is_finite() && value.fract() == 0.0 && value >= min && value <= f64::from(u32::MAX)).then_some(value as u32)
}

//endregion
