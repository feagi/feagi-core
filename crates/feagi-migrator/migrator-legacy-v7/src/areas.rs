//! Cortical areas: which kind an old id says, and the new area built from the old settings.
//! Custom areas become `CSTProcessingInterconnect` areas of the legacy neuron model, with every
//! setting written out, because the defaults of the two cores differ (refractory 0 against 1,
//! charge accumulation off against on). Power becomes a `CSTFoundationPower` area.

use crate::constants::*;
use crate::input::AreaV7;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use feagi_basis::collections::spatial::integer_signed::SignedIntegerSpatial;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use feagi_evolutionary::units::excitability_fraction;
use feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use feagi_genome::basis::cortical_area::{CorticalSubTypeNM, CorticalTypedStorageOrGenerator};
use feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use serde::Serialize;

//region Kind

/// What an old id says the area is (the first byte of its 8 bytes)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaKind {
    Custom,
    Power,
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
            AreaKind::OtherCore => KIND_OTHER_CORE,
            AreaKind::Memory => KIND_MEMORY,
            AreaKind::Sensor => KIND_SENSOR,
            AreaKind::Motor => KIND_MOTOR,
            AreaKind::Modulator => KIND_MODULATOR,
            AreaKind::Unknown => KIND_UNKNOWN,
            AreaKind::BadId => KIND_BAD_ID,
        }
    }

    /// Why this kind is not converted, if it is not
    pub fn skip_reason(self) -> Option<&'static str> {
        match self {
            AreaKind::Custom | AreaKind::Power => None,
            AreaKind::OtherCore => Some(SKIP_AREA_CORE),
            AreaKind::Memory => Some(SKIP_AREA_MEMORY),
            AreaKind::Sensor => Some(SKIP_AREA_SENSOR),
            AreaKind::Motor => Some(SKIP_AREA_MOTOR),
            AreaKind::Modulator => Some(SKIP_AREA_MODULATOR),
            AreaKind::Unknown => Some(SKIP_AREA_UNKNOWN_KIND),
            AreaKind::BadId => Some(SKIP_AREA_BAD_ID),
        }
    }
}

/// The kind an old id says, from its 8 bytes of standard base64
pub fn classify(old_id: &str) -> AreaKind {
    let mut bytes = [0u8; OLD_ID_BYTES];
    match BASE64_STANDARD.decode_slice(old_id.as_bytes(), &mut bytes) {
        Ok(OLD_ID_BYTES) => {}
        _ => return AreaKind::BadId,
    }
    if bytes == OLD_POWER_ID {
        return AreaKind::Power;
    }
    match bytes[0] {
        OLD_KIND_CUSTOM => AreaKind::Custom,
        OLD_KIND_CORE => AreaKind::OtherCore,
        OLD_KIND_MEMORY => AreaKind::Memory,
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
    /// The rest is the legacy neuron model, which Power does not have
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelSettings>,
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
    pub notes: Vec<String>,
}

/// An old area as the new one, or the reason it is skipped
pub fn build_area(old_id: &str, raw: &AreaV7, kind: AreaKind) -> Result<BuiltArea, &'static str> {
    if let Some(reason) = kind.skip_reason() {
        return Err(reason);
    }
    if kind == AreaKind::Custom {
        if raw.is_mem_type == Some(true) {
            return Err(SKIP_AREA_MEMORY_FLAG);
        }
        if raw.neuron_constant_leak.is_some_and(|leak| leak != 0.0) {
            return Err(SKIP_AREA_CONSTANT_LEAK);
        }
        if raw.rate_modulated_leak.is_some() {
            return Err(SKIP_AREA_RATE_LEAK);
        }
    }

    let [x, y, z] = size_of(raw)?;
    let density = whole_number(raw.per_voxel_neuron_cnt.unwrap_or(DEFAULT_NEURONS_PER_VOXEL), 1.0).ok_or(SKIP_AREA_DENSITY)?;
    let is_power = kind == AreaKind::Power;
    if is_power && (x, y, z, density) != (1, 1, 1, 1) {
        return Err(SKIP_POWER_SIZE);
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

    let mut notes = Vec::new();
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
            model: None,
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
        let model = ModelSettings {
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
                .ok_or(SKIP_AREA_SETTING)?,
            snooze_period: period(raw.snooze_length, DEFAULT_SNOOZE_LENGTH)?,
            is_accumulating_charge: raw.mp_charge_accumulation.unwrap_or(DEFAULT_CHARGE_ACCUMULATION),
        };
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
            },
            cortical_internal: Default::default(),
            cortical_variance: NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: CorticalAreaNeuronPotential::new(model.firing_threshold_increment[0]),
                firing_threshold_increment_y: CorticalAreaNeuronPotential::new(model.firing_threshold_increment[1]),
                firing_threshold_increment_z: CorticalAreaNeuronPotential::new(model.firing_threshold_increment[2]),
            },
            neuron_internal: NMFeagiLegacyDataNeuronInternal {
                refractory_countdown: Period::new(START_REFRACTORY_COUNTDOWN),
            },
        };
        let settings = AreaSettings {
            cortical_level_psp: psp,
            is_psp_uniform,
            is_psp_using_neuron_potential,
            model: Some(model),
        };
        let wrapped = <ProcessingNeuronModel as CorticalSubTypeNM<CSTProcessingInterconnect>>::wrap_generator::<Fiq>(generator);
        (wrapped.into_storage_or_generator::<Fiq>(), settings)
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
        notes,
    })
}

/// The 3 sizes of `block_boundaries`
fn size_of(raw: &AreaV7) -> Result<[u32; 3], &'static str> {
    let sizes = raw.block_boundaries.as_deref().ok_or(SKIP_AREA_NO_SIZE)?;
    let [x, y, z] = <[i64; 3]>::try_from(sizes).map_err(|_| SKIP_AREA_NO_SIZE)?;
    let mut out = [0u32; 3];
    for (slot, size) in out.iter_mut().zip([x, y, z]) {
        *slot = u32::try_from(size).ok().filter(|size| *size > 0).ok_or(SKIP_AREA_NO_SIZE)?;
    }
    Ok(out)
}

/// The layout of the area. Fails if the neurons do not fit the index size
pub fn make_layout([x, y, z, density]: [u32; 4]) -> Result<NeuronLayoutVoxel<Fiq>, &'static str> {
    [x, y, z, density]
        .iter()
        .try_fold(1u64, |total, size| total.checked_mul(u64::from(*size)))
        .filter(|total| *total <= u64::from(u32::MAX))
        .ok_or(SKIP_AREA_TOO_BIG)?;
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
fn setting(value: Option<f64>, default: f64) -> Result<f32, &'static str> {
    let value = value.unwrap_or(default) as f32;
    value.is_finite().then_some(value).ok_or(SKIP_AREA_SETTING)
}

/// A period in bursts: a finite number that is not negative
fn period(value: Option<f64>, default: f64) -> Result<f32, &'static str> {
    let value = setting(value, default)?;
    (value >= 0.0).then_some(value).ok_or(SKIP_AREA_SETTING)
}

/// A whole number of at least `min` that fits 32 bits
fn whole_number(value: f64, min: f64) -> Option<u32> {
    (value.is_finite() && value.fract() == 0.0 && value >= min && value <= f64::from(u32::MAX)).then_some(value as u32)
}

//endregion
