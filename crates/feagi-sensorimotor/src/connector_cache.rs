use crate::caching::MotorDeviceCache;
use crate::caching::SensorDeviceCache;
use crate::configuration::jsonable::JSONInputOutputDefinition;
use crate::feedbacks::{FeedBackRegistration, FeedbackRegistrar, FeedbackRegistrationTargets};
use feagi_structures::genomic::cortical_area::descriptors::CorticalUnitIndex;
use feagi_structures::genomic::{MotorCorticalUnit, SensoryCorticalUnit};
use feagi_structures::FeagiDataError;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

// TODO this file may be redudant, we may want to clear it

fn lock_recover<'a, T>(mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            mutex.clear_poison();
            poisoned.into_inner()
        }
    }
}

/// One unit index FEAGI assigned to a unit this connector registered under a local index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IoIndexOverride {
    /// `true` for a sensor (input) unit, `false` for a motor (output) unit.
    pub is_input: bool,
    /// Unit key as in the registration JSON (the serialized unit name, for example `Servo`).
    pub unit_key: String,
    pub local_index: u16,
    pub assigned_index: u16,
}

#[derive(Debug)]
pub struct ConnectorCache {
    sensor_cache: Arc<Mutex<SensorDeviceCache>>,
    motor_cache: Arc<Mutex<MotorDeviceCache>>,
    feedback_registrar: FeedbackRegistrar,
}

impl Default for ConnectorCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ConnectorCache {
    pub fn new() -> Self {
        ConnectorCache {
            sensor_cache: Arc::new(Mutex::new(SensorDeviceCache::new())),
            motor_cache: Arc::new(Mutex::new(MotorDeviceCache::new())),
            feedback_registrar: FeedbackRegistrar::new(),
        }
    }

    pub fn get_sensor_cache(&self) -> MutexGuard<'_, SensorDeviceCache> {
        lock_recover(&self.sensor_cache)
    }

    pub fn get_sensor_cache_ref(&self) -> Arc<Mutex<SensorDeviceCache>> {
        self.sensor_cache.clone()
    }

    pub fn get_motor_cache(&self) -> MutexGuard<'_, MotorDeviceCache> {
        lock_recover(&self.motor_cache)
    }

    pub fn get_motor_cache_ref(&self) -> Arc<Mutex<MotorDeviceCache>> {
        self.motor_cache.clone()
    }

    /// Bakes every registered encoder and decoder with the assigned unit indexes. The connector
    /// keeps addressing its devices by their local index; only the cortical ids on the wire
    /// change. Replaces earlier overrides, so an empty list restores the local indexes. Entries
    /// naming a unit that is not registered are ignored (they apply if it registers later).
    pub fn apply_io_index_overrides(
        &self,
        overrides: &[IoIndexOverride],
    ) -> Result<(), FeagiDataError> {
        let mut sensor_overrides = std::collections::HashMap::new();
        let mut motor_overrides = std::collections::HashMap::new();
        for entry in overrides {
            let local = CorticalUnitIndex::from(entry.local_index);
            let assigned = CorticalUnitIndex::from(entry.assigned_index);
            let key = serde_json::Value::String(entry.unit_key.clone());
            if entry.is_input {
                let unit: SensoryCorticalUnit = serde_json::from_value(key).map_err(|e| {
                    FeagiDataError::BadParameters(format!(
                        "Unknown sensor unit '{}': {e}",
                        entry.unit_key
                    ))
                })?;
                sensor_overrides.insert((unit, local), assigned);
            } else {
                let unit: MotorCorticalUnit = serde_json::from_value(key).map_err(|e| {
                    FeagiDataError::BadParameters(format!(
                        "Unknown motor unit '{}': {e}",
                        entry.unit_key
                    ))
                })?;
                motor_overrides.insert((unit, local), assigned);
            }
        }
        self.get_sensor_cache()
            .set_unit_index_overrides(sensor_overrides)?;
        self.get_motor_cache()
            .set_unit_index_overrides(motor_overrides)?;
        Ok(())
    }

    pub fn register_feedback(
        &mut self,
        feedback: FeedBackRegistration,
        target: FeedbackRegistrationTargets,
    ) -> Result<(), FeagiDataError> {
        let sensors = self.get_sensor_cache_ref();
        let motors = self.get_motor_cache_ref();

        feedback.try_registering_feedback_and_save(
            &mut self.feedback_registrar,
            sensors,
            motors,
            target,
        )?;
        Ok(())
    }

    pub fn export_device_registrations_as_config_json(
        &self,
    ) -> Result<serde_json::Value, FeagiDataError> {
        let mut output = JSONInputOutputDefinition::new();
        self.get_sensor_cache()
            .export_to_input_definition(&mut output)?;
        self.get_motor_cache()
            .export_to_output_definition(&mut output)?;
        output.set_feedbacks(self.feedback_registrar.clone());
        serde_json::to_value(output)
            .map_err(|err| FeagiDataError::SerializationError(err.to_string()))
    }

    pub fn import_device_registrations_as_config_json(
        &mut self,
        json: serde_json::Value,
    ) -> Result<(), FeagiDataError> {
        // NOTE: Wipes all registered devices
        let definition: JSONInputOutputDefinition = serde_json::from_value(json)
            .map_err(|err| FeagiDataError::DeserializationError(err.to_string()))?;
        self.get_motor_cache()
            .import_from_output_definition(&definition)?;
        self.get_sensor_cache()
            .import_from_input_definition(&definition)?;
        self.feedback_registrar = definition.get_feedbacks().clone();
        // Re-activate imported feedback registrations by wiring callbacks against the newly
        // imported motor/sensor caches.
        self.feedback_registrar
            .reload_all_from_self(self.get_sensor_cache_ref(), self.get_motor_cache_ref())?;
        Ok(())
    }
}

impl fmt::Display for ConnectorCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ConnectorAgent")
    }
}

#[cfg(test)]
mod io_index_override_tests {
    use super::*;
    use crate::data_types::descriptors::MiscDataDimensions;
    use crate::data_types::MiscData;
    use crate::wrapped_io_data::WrappedIOData;
    use feagi_structures::genomic::cortical_area::descriptors::{
        CorticalChannelCount, CorticalChannelIndex,
    };
    use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::FrameChangeHandling;
    use feagi_structures::neuron_voxels::xyzp::{
        CorticalMappedXYZPNeuronVoxels, NeuronVoxelXYZPArrays,
    };
    use std::time::Instant;

    const HANDLING: FrameChangeHandling = FrameChangeHandling::Absolute;

    fn override_for(is_input: bool, unit_key: &str, local: u16, assigned: u16) -> IoIndexOverride {
        IoIndexOverride {
            is_input,
            unit_key: unit_key.to_string(),
            local_index: local,
            assigned_index: assigned,
        }
    }

    /// The sensor encoder writes the assigned cortical id; the local index still addresses the
    /// device; clearing the overrides restores the local id; exported JSON stays local.
    #[test]
    fn sensor_encoder_writes_the_assigned_index() {
        let dims = MiscDataDimensions::new(1, 1, 1).unwrap();
        let channels = CorticalChannelCount::new(1).unwrap();
        let local = CorticalUnitIndex::from(0u16);
        let id_of = |index: u16| {
            SensoryCorticalUnit::get_cortical_ids_array_for_misc_data_with_parameters(
                HANDLING,
                CorticalUnitIndex::from(index),
            )[0]
        };
        let cache = ConnectorCache::new();
        cache
            .get_sensor_cache()
            .misc_data_register(local, channels, HANDLING, dims)
            .unwrap();
        let send = |cache: &ConnectorCache| {
            let mut sensors = cache.get_sensor_cache();
            sensors
                .misc_data_write(
                    local,
                    CorticalChannelIndex::from(0u32),
                    WrappedIOData::MiscData(MiscData::new_from_f32(1.0).unwrap()),
                )
                .unwrap();
            sensors
                .encode_all_sensors_to_neurons(Instant::now())
                .unwrap();
            let neurons = sensors.get_neurons();
            let fired = |index: u16| {
                neurons
                    .get_neurons_of(&id_of(index))
                    .is_some_and(|arrays| !arrays.is_empty())
            };
            (fired(0), fired(5))
        };

        assert_eq!(send(&cache), (true, false));
        cache
            .apply_io_index_overrides(&[override_for(true, "MiscData", 0, 5)])
            .unwrap();
        assert_eq!(send(&cache), (false, true), "assigned index on the wire");
        let json = cache.export_device_registrations_as_config_json().unwrap();
        assert!(
            json.to_string().contains("\"cortical_unit_index\":0"),
            "declared JSON stays local: {json}"
        );
        cache.apply_io_index_overrides(&[]).unwrap();
        assert_eq!(send(&cache), (true, false), "empty list restores local");
    }

    /// The motor decoder reads the assigned cortical id and ignores the local one.
    #[test]
    fn motor_decoder_reads_the_assigned_index() {
        let dims = MiscDataDimensions::new(4, 1, 1).unwrap();
        let channels = CorticalChannelCount::new(1).unwrap();
        let local = CorticalUnitIndex::from(0u16);
        let id_of = |index: u16| {
            MotorCorticalUnit::get_cortical_ids_array_for_misc_data_with_parameters(
                HANDLING,
                CorticalUnitIndex::from(index),
            )[0]
        };
        let cache = ConnectorCache::new();
        cache
            .get_motor_cache()
            .misc_data_register(local, channels, HANDLING, dims)
            .unwrap();
        cache
            .apply_io_index_overrides(&[override_for(false, "MiscData", 0, 7)])
            .unwrap();
        let updated = |cache: &ConnectorCache, index: u16| {
            let mut arrays = NeuronVoxelXYZPArrays::new();
            arrays.push_raw(2, 0, 0, 1.0);
            let mut neurons = CorticalMappedXYZPNeuronVoxels::new();
            neurons.insert(id_of(index), arrays);
            let mut motors = cache.get_motor_cache();
            motors
                .ingest_neuron_data_and_run_callbacks(neurons, Instant::now())
                .unwrap();
            motors
                .motor_channel_updated_last_decode(MotorCorticalUnit::MiscData, local, 0)
                .unwrap()
        };
        assert!(!updated(&cache, 0), "local id is ignored once assigned");
        assert!(updated(&cache, 7), "assigned id decodes");
    }

    #[test]
    fn unknown_unit_key_is_an_error() {
        let cache = ConnectorCache::new();
        assert!(cache
            .apply_io_index_overrides(&[override_for(true, "NoSuchUnit", 0, 1)])
            .is_err());
    }
}
