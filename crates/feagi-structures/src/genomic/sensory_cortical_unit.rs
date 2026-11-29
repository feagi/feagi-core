use crate::genomic::cortical_area::descriptors::CorticalSubUnitIndex;
use crate::genomic::cortical_area::descriptors::CorticalUnitIndex;
use crate::genomic::cortical_area::io_cortical_area_configuration_flag::{
    FrameChangeHandling, PercentageNeuronPositioning,
};
use crate::genomic::cortical_area::{
    CorticalAreaType, CorticalID, IOCorticalAreaConfigurationFlag,
};
use crate::sensor_cortical_units;
use paste;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fmt::{Display, Formatter};

/// Title of one area of a multi-area unit whose areas have distinct roles. Shared by sensor and
/// motor units so both use one format.
///
/// With a unit label the title is `"<label> (<area display name>)"`; without one it is
/// `"<type display name> (<area display name>) Unit <unit_index>"`. The label is used as given
/// (not trimmed, escaped or length-limited here).
pub(crate) fn format_sub_unit_area_name(
    type_name: &str,
    area_name: &str,
    unit_label: Option<&str>,
    unit_index: u16,
) -> String {
    match unit_label {
        Some(label) => format!("{label} ({area_name})"),
        None => format!("{type_name} ({area_name}) Unit {unit_index}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)] // TODO move me!
pub struct UnitTopology {
    pub relative_position: [i32; 3],
    pub channel_dimensions_default: [u32; 3],
    pub channel_dimensions_min: [u32; 3],
    pub channel_dimensions_max: [u32; 3],
}

macro_rules! default_firing_threshold_impl {
    () => {
        None
    };
    ($value:expr) => {
        Some($value)
    };
}

macro_rules! default_mp_charge_accumulation_impl {
    () => {
        None
    };
    ($value:expr) => {
        Some($value)
    };
}

macro_rules! default_sensory_hold_last_frame_impl {
    () => {
        None
    };
    ($value:expr) => {
        Some($value)
    };
}

macro_rules! default_firing_threshold_increment_impl {
    () => {
        None
    };
    ([$x:expr, $y:expr, $z:expr]) => {
        Some([$x, $y, $z])
    };
}

macro_rules! define_sensory_cortical_units_enum {
    (
        SensoryCorticalUnit {
            $(
                $(#[doc = $doc:expr])?
                $variant_name:ident => {
                    friendly_name: $friendly_name:expr,
                    accepted_wrapped_io_data_type: $accepted_wrapped_io_data_type:expr,
                    cortical_id_unit_reference: $cortical_id_unit_reference:expr,
                    number_cortical_areas: $number_cortical_areas:expr,
                    $(default_firing_threshold: $default_firing_threshold:expr,)?
                    $(default_firing_threshold_increment: [$default_firing_threshold_increment_x:expr, $default_firing_threshold_increment_y:expr, $default_firing_threshold_increment_z:expr],)?
                    $(default_mp_charge_accumulation: $default_mp_charge_accumulation:expr,)?
                    $(default_sensory_hold_last_frame: $default_sensory_hold_last_frame:expr,)?
                    cortical_type_parameters: {
                        $($param_name:ident: $param_type:ty),* $(,)?
                    },
                    $(allowed_frame_change_handling: [$($allowed_frame:ident),* $(,)?],)? // TODO delete this!
                    cortical_area_properties: {
                        $($cortical_sub_unit_index:tt => ($io_cortical_area_configuration_flag_expr:expr, relative_position: [$rel_x:expr, $rel_y:expr, $rel_z:expr], channel_dimensions_default: [$dim_default_x:expr, $dim_default_y:expr, $dim_default_z:expr], channel_dimensions_min: [$dim_min_x:expr, $dim_min_y:expr, $dim_min_z:expr], channel_dimensions_max: [$dim_max_x:expr, $dim_max_y:expr, $dim_max_z:expr])),* $(,)?
                    }
                }
            ),* $(,)?
        }
    ) => {
        #[derive(Debug, Hash, PartialEq, Eq, Clone, Copy, serde::Serialize, serde::Deserialize)]
        pub enum SensoryCorticalUnit {
            $(
                $(#[doc = $doc])?
                $variant_name,
            )*
        }

        impl SensoryCorticalUnit {
            $(
                paste::paste! {
                    #[doc = "Get cortical area types array for " $friendly_name " using individual parameters."]
                    pub const fn [<get_cortical_area_types_array_for_ $variant_name:snake _with_parameters >](
                        $($param_name: $param_type),*) -> [CorticalAreaType; $number_cortical_areas] {
                        [
                            $(CorticalAreaType::BrainInput($io_cortical_area_configuration_flag_expr)),*
                        ]
                    }

                    #[doc = "Get cortical IDs array for " $friendly_name " using individual parameters."]
                    pub const fn [<get_cortical_ids_array_for_ $variant_name:snake _with_parameters >](
                        $($param_name: $param_type,)* cortical_unit_index: CorticalUnitIndex) -> [CorticalID; $number_cortical_areas] {
                        let cortical_unit_identifier: [u8; 3] = $cortical_id_unit_reference;
                        [
                            $(
                                $io_cortical_area_configuration_flag_expr .as_io_cortical_id(true, cortical_unit_identifier, cortical_unit_index, CorticalSubUnitIndex::from($cortical_sub_unit_index))
                            ),*
                        ]
                    }
                }
            )*

            pub const fn get_snake_case_name(&self) -> &'static str {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => paste::paste!{ stringify!([<$variant_name:snake>]) },
                    )*
                }
            }

            /// Parse a sensory cortical unit from its snake_case name
            ///
            /// # Arguments
            /// * `name` - The snake_case name (e.g., "simple_vision", "raw_i_m_u")
            ///
            /// # Returns
            /// * `Some(SensoryCorticalUnit)` - If name matches a known type
            /// * `None` - If name is not recognized
            pub fn from_snake_case_name(name: &str) -> Option<SensoryCorticalUnit> {
                match name {
                    $(
                        paste::paste!{ stringify!([<$variant_name:snake>]) } => Some(SensoryCorticalUnit::$variant_name),
                    )*
                    _ => None,
                }
            }

            /// Returns all available sensory cortical unit types.
            /// This is useful for enumerating all possible sensor types in the system.
            pub const fn list_all() -> &'static [SensoryCorticalUnit] {
                &[
                    $(
                        SensoryCorticalUnit::$variant_name,
                    )*
                ]
            }

            /// Returns the friendly (human-readable) name for this sensory cortical unit type.
            pub const fn get_friendly_name(&self) -> &'static str {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => $friendly_name,
                    )*
                }
            }

            /// Returns the 3-byte cortical ID unit reference for this type. // TODO delete me!
            pub const fn get_cortical_id_unit_reference(&self) -> [u8; 3] {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => $cortical_id_unit_reference,
                    )*
                }
            }

            /// Returns the number of cortical areas this type creates.
            pub const fn get_number_cortical_areas(&self) -> usize {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => $number_cortical_areas,
                    )*
                }
            }

            /// Returns the template-defined default firing threshold for auto-created areas.
            /// `None` means no template override is defined.
            pub const fn get_default_firing_threshold(&self) -> Option<f64> {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => {
                            default_firing_threshold_impl!($($default_firing_threshold)?)
                        }
                    )*
                }
            }

            /// Returns template-defined default per-axis firing threshold increment [x, y, z].
            /// `None` means no template override is defined.
            pub const fn get_default_firing_threshold_increment(&self) -> Option<[f64; 3]> {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => {
                            default_firing_threshold_increment_impl!(
                                $([$default_firing_threshold_increment_x, $default_firing_threshold_increment_y, $default_firing_threshold_increment_z])?
                            )
                        }
                    )*
                }
            }

            /// Returns the template-defined default mp_charge_accumulation for auto-created areas.
            /// `None` means no template override is defined.
            pub const fn get_default_mp_charge_accumulation(&self) -> Option<bool> {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => {
                            default_mp_charge_accumulation_impl!($($default_mp_charge_accumulation)?)
                        }
                    )*
                }
            }

            /// Returns the template-defined sensor-cadence hold default for this unit.
            /// `None` means the wrapped-IO-type rule of
            /// [`SensoryCorticalUnit::get_default_sensory_hold_last_frame`] applies.
            pub const fn get_template_sensory_hold_last_frame(&self) -> Option<bool> {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => {
                            default_sensory_hold_last_frame_impl!($($default_sensory_hold_last_frame)?)
                        }
                    )*
                }
            }

            /// Returns the accepted wrapped IO data type name for this sensory unit type.
            pub const fn get_accepted_wrapped_io_data_type(&self) -> &'static str { // TODO delete me!
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => stringify!($accepted_wrapped_io_data_type),
                    )*
                }
            }

            /// Returns the default topology for all units of this cortical type.
            pub fn get_unit_default_topology(&self) -> HashMap<CorticalSubUnitIndex, UnitTopology> {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => {
                            let mut topology = HashMap::new();
                            $(
                                topology.insert(
                                    CorticalSubUnitIndex::from($cortical_sub_unit_index),
                                    UnitTopology {
                                        relative_position: [$rel_x, $rel_y, $rel_z],
                                        channel_dimensions_default: [$dim_default_x, $dim_default_y, $dim_default_z],
                                        channel_dimensions_min: [$dim_min_x, $dim_min_y, $dim_min_z],
                                        channel_dimensions_max: [$dim_max_x, $dim_max_y, $dim_max_z],
                                    }
                                );
                            )*
                            topology
                        }
                    )*
                }
            }


            /// Returns the allowed frame change handling modes from the template, if restricted.
            /// If None is returned, all frame change handling modes are allowed.
            /// If Some is returned, only the specified modes are valid.
            pub fn get_allowed_frame_change_handling(&self) -> Option<&'static [FrameChangeHandling]> { // TODO delete me!
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => {
                            $crate::get_allowed_frame_change_handling_impl!($($($allowed_frame),*)?)
                        }
                    )*
                }
            }

            pub fn get_cortical_id_vector_from_index_and_serde_io_configuration_flags(&self, cortical_unit_index: CorticalUnitIndex, map: Map<String, Value>) -> Result<Vec<CorticalID>, crate::FeagiDataError> {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => {
                            paste::paste! {
                                let array = SensoryCorticalUnit::[<get_cortical_ids_array_for_ $variant_name:snake _with_parameters >](
                                    $($param_type::try_from_serde_map(&map)?,)*
                                    cortical_unit_index);
                                return Ok(array.to_vec());
                            }
                        }
                    )*
                }
            }



        }

        impl Display for SensoryCorticalUnit {
            fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
                match self {
                    $(
                        SensoryCorticalUnit::$variant_name => write!(f, $friendly_name),
                    )*
                }
    }
        }
    };

}
// Generate the SensoryCorticalUnit enum and all helper methods from the template
sensor_cortical_units!(define_sensory_cortical_units_enum);

/// Cortical area property key for the per-IPU sensor-cadence hold option.
///
/// When `true`, the burst engine re-injects the previous burst's frame for this input
/// area on a burst where no new frame arrived (exactly one extra burst). Areas without
/// the property use [`SensoryCorticalUnit::get_default_sensory_hold_last_frame`].
pub const SENSORY_HOLD_LAST_FRAME_PROPERTY: &str = "sensory_hold_last_frame";

/// Effective `sensory_hold_last_frame` for a cortical area: the explicit property when
/// present and boolean, otherwise the template default of its sensory unit. Non-input
/// areas and unknown input units resolve to `false`.
pub fn resolve_sensory_hold_last_frame(
    cortical_id: &CorticalID,
    properties: &HashMap<String, Value>,
) -> bool {
    if let Some(value) = properties
        .get(SENSORY_HOLD_LAST_FRAME_PROPERTY)
        .and_then(Value::as_bool)
    {
        return value;
    }
    SensoryCorticalUnit::try_from_cortical_id(cortical_id)
        .map(|unit| unit.get_default_sensory_hold_last_frame())
        .unwrap_or(false)
}

impl SensoryCorticalUnit {
    /// Consecutive-fire limit written only when a visual input area is first created.
    /// `None` means this unit has no override. `Some(0)` means unlimited.
    /// A value already stored on an area, including a non-zero one, is left alone.
    pub const fn get_default_consecutive_fire_count(&self) -> Option<u32> {
        match self {
            SensoryCorticalUnit::Vision
            | SensoryCorticalUnit::SegmentedVision
            | SensoryCorticalUnit::DepthMap
            | SensoryCorticalUnit::ObjectSegmentationInput => Some(0),
            _ => None,
        }
    }

    /// Value written only when an input area is first created.
    /// A later edit, including turning it off, is stored on the area and reloaded
    /// from the genome. Re-registration of an existing area must not call this.
    pub const fn get_default_mp_driven_psp(&self) -> bool {
        true
    }

    /// Display names of the areas of a unit whose areas have distinct roles, in
    /// sub-unit order. `None` for units that do not name their areas.
    pub const fn get_sub_unit_display_names(&self) -> Option<&'static [&'static str]> {
        match self {
            SensoryCorticalUnit::MidiInput => Some(&["Notes", "Expression"]),
            _ => None,
        }
    }

    /// Title for one area of a unit whose areas have distinct roles; same format as
    /// [`crate::genomic::MotorCorticalUnit::build_sub_unit_area_name`]. `None` for units
    /// without area display names, whose naming is unchanged.
    pub fn build_sub_unit_area_name(
        &self,
        unit_label: Option<&str>,
        sub_unit_index: usize,
        unit_index: u16,
    ) -> Option<String> {
        let area_name = self.get_sub_unit_display_names()?.get(sub_unit_index)?;
        Some(format_sub_unit_area_name(
            self.get_friendly_name(),
            area_name,
            unit_label,
            unit_index,
        ))
    }

    /// Template default for the `sensory_hold_last_frame` cortical area property:
    /// `true` for scalar sensor units (IMU, encoder, proximity, battery, analog, ...) and for the
    /// miscellaneous scalar-array input (`MiscData`); `false` for frame-based (vision, audio),
    /// boolean/digital and event-like inputs (text tokens share the `MiscData` wire type but
    /// must not repeat). A unit's own template value wins; otherwise it is derived from the
    /// unit's accepted wrapped IO data type.
    pub fn get_default_sensory_hold_last_frame(&self) -> bool {
        if let Some(declared) = self.get_template_sensory_hold_last_frame() {
            return declared;
        }
        matches!(
            self.get_accepted_wrapped_io_data_type(),
            "Percentage" | "Percentage_3D" | "SignedPercentage" | "SignedPercentage_4D" | "RawIMU"
        )
    }

    /// Resolve the sensory unit of an input (`i...`) cortical ID from its 3-byte unit reference.
    /// Returns `None` for non-input IDs and unknown unit references.
    pub fn try_from_cortical_id(cortical_id: &CorticalID) -> Option<SensoryCorticalUnit> {
        let bytes = cortical_id.as_bytes();
        if bytes[0] != b'i' {
            return None;
        }
        let unit_ref = [bytes[1], bytes[2], bytes[3]];
        Self::list_all()
            .iter()
            .copied()
            .find(|unit| unit.get_cortical_id_unit_reference() == unit_ref)
    }

    /// Check if a legacy 3-char subtype matches a supported IPU type and return its default CorticalID.
    /// Used by genome migrator to avoid converting unsupported legacy IPU areas to MiscData.
    pub fn try_from_legacy_subtype(subtype: &str) -> Option<CorticalID> {
        let subtype_bytes = subtype.as_bytes();
        if subtype_bytes.len() != 3 {
            return None;
        }
        let subtype_arr = [subtype_bytes[0], subtype_bytes[1], subtype_bytes[2]];
        for unit in Self::list_all() {
            if unit.get_cortical_id_unit_reference() == subtype_arr {
                return Some(unit.get_default_cortical_id_for_group(CorticalUnitIndex::from(0u16)));
            }
        }
        None
    }

    /// Get the default CorticalID for this unit with group index 0 (Absolute frame handling, Linear positioning).
    pub fn get_default_cortical_id_for_group(&self, group_index: CorticalUnitIndex) -> CorticalID {
        use crate::genomic::cortical_area::io_cortical_area_configuration_flag::{
            FrameChangeHandling, PercentageNeuronPositioning,
        };
        let fh = FrameChangeHandling::Absolute;
        let pos = PercentageNeuronPositioning::Linear;
        match self {
            SensoryCorticalUnit::Infrared => {
                Self::get_cortical_ids_array_for_infrared_with_parameters(fh, pos, group_index)[0]
            }
            SensoryCorticalUnit::Proximity => {
                Self::get_cortical_ids_array_for_proximity_with_parameters(fh, pos, group_index)[0]
            }
            SensoryCorticalUnit::Shock => {
                Self::get_cortical_ids_array_for_shock_with_parameters(fh, pos, group_index)[0]
            }
            SensoryCorticalUnit::Battery => {
                Self::get_cortical_ids_array_for_battery_with_parameters(fh, pos, group_index)[0]
            }
            SensoryCorticalUnit::Servo => {
                Self::get_cortical_ids_array_for_servo_with_parameters(fh, pos, group_index)[0]
            }
            SensoryCorticalUnit::Force => {
                Self::get_cortical_ids_array_for_force_with_parameters(fh, pos, group_index)[0]
            }
            SensoryCorticalUnit::AnalogGPIO => {
                Self::get_cortical_ids_array_for_analog_g_p_i_o_with_parameters(
                    fh,
                    pos,
                    group_index,
                )[0]
            }
            SensoryCorticalUnit::DigitalGPIO => {
                Self::get_cortical_ids_array_for_digital_g_p_i_o_with_parameters(group_index)[0]
            }
            SensoryCorticalUnit::MiscData => {
                Self::get_cortical_ids_array_for_misc_data_with_parameters(fh, group_index)[0]
            }
            SensoryCorticalUnit::TextEnglishInput => {
                Self::get_cortical_ids_array_for_text_english_input_with_parameters(fh, group_index)
                    [0]
            }
            SensoryCorticalUnit::CountInput => {
                Self::get_cortical_ids_array_for_count_input_with_parameters(fh, pos, group_index)
                    [0]
            }
            SensoryCorticalUnit::Vision => {
                Self::get_cortical_ids_array_for_vision_with_parameters(fh, group_index)[0]
            }
            SensoryCorticalUnit::DepthMap => {
                Self::get_cortical_ids_array_for_depth_map_with_parameters(fh, group_index)[0]
            }
            SensoryCorticalUnit::ObjectSegmentationInput => {
                Self::get_cortical_ids_array_for_object_segmentation_input_with_parameters(
                    fh,
                    group_index,
                )[0]
            }
            SensoryCorticalUnit::SegmentedVision => {
                Self::get_cortical_ids_array_for_segmented_vision_with_parameters(fh, group_index)
                    [0]
            }
            SensoryCorticalUnit::RawIMU => {
                // Default group index returns the accelerometer (sub-area 0) as
                // the canonical "primary" cortical id of a Raw IMU unit.
                Self::get_cortical_ids_array_for_raw_i_m_u_with_parameters(fh, pos, group_index)[0]
            }
            SensoryCorticalUnit::SmartIMU => {
                Self::get_cortical_ids_array_for_smart_i_m_u_with_parameters(fh, pos, group_index)
                    [0]
            }
            SensoryCorticalUnit::CartesianPosition => {
                Self::get_cortical_ids_array_for_cartesian_position_with_parameters(
                    fh,
                    pos,
                    group_index,
                )[0]
            }
            SensoryCorticalUnit::AudioInput => {
                Self::get_cortical_ids_array_for_audio_input_with_parameters(fh, group_index)[0]
            }
            SensoryCorticalUnit::MidiInput => {
                Self::get_cortical_ids_array_for_midi_input_with_parameters(fh, pos, group_index)[0]
            }
        }
    }
}

#[cfg(test)]
mod sensory_hold_default_tests {
    use super::*;

    #[test]
    fn scalar_units_hold_by_default_frame_units_do_not() {
        for unit in [
            SensoryCorticalUnit::RawIMU,
            SensoryCorticalUnit::SmartIMU,
            SensoryCorticalUnit::Servo,
            SensoryCorticalUnit::Force,
            SensoryCorticalUnit::Proximity,
            SensoryCorticalUnit::Battery,
            SensoryCorticalUnit::AnalogGPIO,
            SensoryCorticalUnit::CartesianPosition,
            SensoryCorticalUnit::MiscData,
        ] {
            assert!(unit.get_default_sensory_hold_last_frame(), "{unit:?}");
        }
        for unit in [
            SensoryCorticalUnit::Vision,
            SensoryCorticalUnit::SegmentedVision,
            SensoryCorticalUnit::AudioInput,
            SensoryCorticalUnit::MidiInput,
            SensoryCorticalUnit::DigitalGPIO,
            SensoryCorticalUnit::TextEnglishInput,
            SensoryCorticalUnit::DepthMap,
        ] {
            assert!(!unit.get_default_sensory_hold_last_frame(), "{unit:?}");
        }
    }

    #[test]
    fn resolve_uses_property_then_template_default() {
        let imu = SensoryCorticalUnit::RawIMU
            .get_default_cortical_id_for_group(CorticalUnitIndex::from(0u16));
        let vision = SensoryCorticalUnit::Vision
            .get_default_cortical_id_for_group(CorticalUnitIndex::from(0u16));
        assert_eq!(
            SensoryCorticalUnit::try_from_cortical_id(&imu),
            Some(SensoryCorticalUnit::RawIMU)
        );
        let empty = HashMap::new();
        assert!(resolve_sensory_hold_last_frame(&imu, &empty));
        assert!(!resolve_sensory_hold_last_frame(&vision, &empty));
        let off = HashMap::from([(
            SENSORY_HOLD_LAST_FRAME_PROPERTY.to_string(),
            Value::Bool(false),
        )]);
        assert!(!resolve_sensory_hold_last_frame(&imu, &off));
        let on = HashMap::from([(
            SENSORY_HOLD_LAST_FRAME_PROPERTY.to_string(),
            Value::Bool(true),
        )]);
        assert!(resolve_sensory_hold_last_frame(&vision, &on));
        let custom = CorticalID::try_from_bytes(b"cHOLD001").unwrap();
        assert!(!resolve_sensory_hold_last_frame(&custom, &empty));
    }
}
