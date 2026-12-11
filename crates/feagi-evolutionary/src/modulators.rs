// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Genome modulator instances.
//!
//! An instance is a named copy of a built-in [`ModulatorKind`] plus the cortical
//! id of the driver area that turns it on. The driver is either a 1x1x1 area the
//! instance owns, or an existing area it adopts. Areas and mapping rules subscribe
//! by instance id.

use feagi_structures::genomic::cortical_area::CorticalID;
use feagi_structures::genomic::{
    validate_instance_fields, ModulatorKind, ModulatorValidationError,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::types::{EvoError, EvoResult};

/// One user-defined modulator and the driver area that owns it.
#[derive(Debug, Clone, PartialEq)]
pub struct ModulatorInstance {
    pub kind: ModulatorKind,
    pub magnitude_percent: f32,
    pub effect_duration_bursts: u16,
    pub rest_bursts: u16,
    pub graded: bool,
    pub full_scale_potential: Option<f32>,
    pub driver_cortical_id: CorticalID,
    /// `memory.forget` only. Bursts of recall that still count as recent. `None` means the
    /// subscribed area's `initial_lifespan` at apply time.
    pub recency_window_bursts: Option<u32>,
}

impl ModulatorInstance {
    /// True when the driver is an existing area, not one created for this instance.
    /// An adopted driver keeps its own timing and is not deleted with the instance.
    pub fn adopts_driver(&self) -> bool {
        !self.driver_cortical_id.is_modulator_driver()
    }

    /// Reject fields that cannot produce a defined signal.
    pub fn validate(&self) -> Result<(), ModulatorValidationError> {
        validate_instance_fields(
            self.magnitude_percent,
            self.effect_duration_bursts,
            self.graded,
            self.full_scale_potential,
        )?;
        if self.kind == ModulatorKind::MemoryFreeze && self.magnitude_percent <= 0.0 {
            return Err(ModulatorValidationError(
                "memory.freeze requires magnitude_percent > 0".to_string(),
            ));
        }
        if self.kind == ModulatorKind::MemoryCapture
            && !(1.0..=100.0).contains(&self.magnitude_percent)
        {
            return Err(ModulatorValidationError(format!(
                "memory.capture requires magnitude_percent between 1 and 100 (got {})",
                self.magnitude_percent
            )));
        }
        if self.recency_window_bursts.is_some() && self.kind != ModulatorKind::MemoryForget {
            return Err(ModulatorValidationError(
                "recency_window_bursts is only valid on memory.forget".to_string(),
            ));
        }
        if self.kind == ModulatorKind::MemoryForget {
            if !(1.0..=100.0).contains(&self.magnitude_percent) {
                return Err(ModulatorValidationError(format!(
                    "memory.forget requires magnitude_percent between 1 and 100 (got {})",
                    self.magnitude_percent
                )));
            }
            if self.recency_window_bursts.is_some_and(|window| window < 1) {
                return Err(ModulatorValidationError(
                    "memory.forget recency_window_bursts must be >= 1".to_string(),
                ));
            }
        }
        Ok(())
    }

    /// Hierarchical genome object for this instance.
    pub fn to_json(&self) -> Value {
        let mut object = serde_json::Map::new();
        object.insert("type".to_string(), json!(self.kind.as_str()));
        object.insert(
            "magnitude_percent".to_string(),
            json!(self.magnitude_percent),
        );
        object.insert(
            "effect_duration_bursts".to_string(),
            json!(self.effect_duration_bursts),
        );
        object.insert("rest_bursts".to_string(), json!(self.rest_bursts));
        object.insert("graded".to_string(), json!(self.graded));
        if let Some(scale) = self.full_scale_potential {
            object.insert("full_scale_potential".to_string(), json!(scale));
        }
        object.insert(
            "driver_cortical_id".to_string(),
            json!(self.driver_cortical_id.as_base_64()),
        );
        if let Some(window) = self.recency_window_bursts {
            object.insert("recency_window_bursts".to_string(), json!(window));
        }
        Value::Object(object)
    }
}

/// All modulator instances in a genome, keyed by instance id.
#[derive(Debug, Clone, Default)]
pub struct ModulatorRegistry {
    modulators: HashMap<String, ModulatorInstance>,
}

impl ModulatorRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, id: String, instance: ModulatorInstance) {
        self.modulators.insert(id, instance);
    }

    pub fn get(&self, id: &str) -> Option<&ModulatorInstance> {
        self.modulators.get(id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut ModulatorInstance> {
        self.modulators.get_mut(id)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.modulators.contains_key(id)
    }

    pub fn remove(&mut self, id: &str) -> Option<ModulatorInstance> {
        self.modulators.remove(id)
    }

    pub fn rename(&mut self, old_id: &str, new_id: String) -> bool {
        if let Some(instance) = self.modulators.remove(old_id) {
            self.modulators.insert(new_id, instance);
            true
        } else {
            false
        }
    }

    pub fn len(&self) -> usize {
        self.modulators.len()
    }

    pub fn is_empty(&self) -> bool {
        self.modulators.is_empty()
    }

    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.modulators.keys().cloned().collect();
        ids.sort();
        ids
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &ModulatorInstance)> {
        self.modulators.iter()
    }

    /// Hierarchical `modulators` object.
    pub fn to_json(&self) -> Value {
        let mut object = serde_json::Map::new();
        let mut ids: Vec<&String> = self.modulators.keys().collect();
        ids.sort();
        for id in ids {
            if let Some(instance) = self.modulators.get(id) {
                object.insert(id.clone(), instance.to_json());
            }
        }
        Value::Object(object)
    }
}

/// Parse the top-level `modulators` object. An absent object is an empty registry.
pub fn parse_modulator_registry(value: Option<&Value>) -> EvoResult<ModulatorRegistry> {
    let Some(value) = value else {
        return Ok(ModulatorRegistry::new());
    };
    let Some(object) = value.as_object() else {
        return Err(EvoError::InvalidGenome(
            "modulators must be an object".to_string(),
        ));
    };
    let mut registry = ModulatorRegistry::new();
    for (id, body) in object {
        registry.insert(id.clone(), parse_modulator_instance(id, body)?);
    }
    Ok(registry)
}

fn parse_modulator_instance(id: &str, body: &Value) -> EvoResult<ModulatorInstance> {
    let object = body
        .as_object()
        .ok_or_else(|| EvoError::InvalidGenome(format!("modulator '{id}' must be an object")))?;
    let type_name = object
        .get("type")
        .and_then(|v| v.as_str())
        .ok_or_else(|| EvoError::InvalidGenome(format!("modulator '{id}' is missing type")))?;
    let kind = ModulatorKind::parse(type_name).map_err(|feature| EvoError::UnknownFeature {
        context: format!("modulator '{id}'"),
        feature,
    })?;
    let magnitude_percent = object
        .get("magnitude_percent")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| {
            EvoError::InvalidGenome(format!("modulator '{id}' is missing magnitude_percent"))
        })? as f32;
    let effect_duration_bursts = object
        .get("effect_duration_bursts")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| {
            EvoError::InvalidGenome(format!(
                "modulator '{id}' is missing effect_duration_bursts"
            ))
        })?;
    if effect_duration_bursts > u16::MAX as u64 {
        return Err(EvoError::InvalidGenome(format!(
            "modulator '{id}' effect_duration_bursts exceeds u16"
        )));
    }
    let rest_bursts = object
        .get("rest_bursts")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if rest_bursts > u16::MAX as u64 {
        return Err(EvoError::InvalidGenome(format!(
            "modulator '{id}' rest_bursts exceeds u16"
        )));
    }
    let graded = object
        .get("graded")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let full_scale_potential = object
        .get("full_scale_potential")
        .and_then(|v| v.as_f64())
        .map(|v| v as f32);
    let driver = object
        .get("driver_cortical_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            EvoError::InvalidGenome(format!("modulator '{id}' is missing driver_cortical_id"))
        })?;
    let driver_cortical_id = CorticalID::try_from_base_64(driver)
        .map_err(|err| EvoError::InvalidGenome(format!("modulator '{id}' driver id: {err}")))?;
    let recency_window_bursts = match object.get("recency_window_bursts") {
        None | Some(Value::Null) => None,
        Some(value) => {
            if kind != ModulatorKind::MemoryForget {
                return Err(EvoError::InvalidGenome(format!(
                    "modulator '{id}': recency_window_bursts is only valid on memory.forget"
                )));
            }
            let window = value.as_u64().ok_or_else(|| {
                EvoError::InvalidGenome(format!(
                    "modulator '{id}': recency_window_bursts must be an integer >= 1"
                ))
            })?;
            if window < 1 || window > u32::MAX as u64 {
                return Err(EvoError::InvalidGenome(format!(
                    "modulator '{id}': recency_window_bursts must be an integer >= 1"
                )));
            }
            Some(window as u32)
        }
    };
    let instance = ModulatorInstance {
        kind,
        magnitude_percent,
        effect_duration_bursts: effect_duration_bursts as u16,
        rest_bursts: rest_bursts as u16,
        graded,
        full_scale_potential,
        driver_cortical_id,
        recency_window_bursts,
    };
    instance
        .validate()
        .map_err(|err| EvoError::InvalidGenome(format!("modulator '{id}': {err}")))?;
    Ok(instance)
}

/// Locked neuron properties the instance writes onto its driver area.
pub fn driver_locked_properties(instance: &ModulatorInstance) -> HashMap<String, Value> {
    let mut properties = HashMap::new();
    properties.insert("refractory_period".to_string(), json!(0));
    properties.insert("spike_train".to_string(), json!(true));
    properties.insert(
        "consecutive_fire_cnt_max".to_string(),
        json!(instance.effect_duration_bursts),
    );
    properties.insert(
        "consecutive_fire_limit".to_string(),
        json!(instance.effect_duration_bursts),
    );
    properties.insert("snooze_length".to_string(), json!(instance.rest_bursts));
    properties.insert("snooze_period".to_string(), json!(instance.rest_bursts));
    properties.insert("mp_driven_psp".to_string(), json!(instance.graded));
    properties.insert("cortical_group".to_string(), json!("MODULATOR"));
    if let Some(scale) = instance.full_scale_potential {
        properties.insert("full_scale_potential".to_string(), json!(scale));
    }
    properties
}

/// Property names the API and Brain Visualizer must leave read-only on a driver.
pub fn driver_locked_property_names() -> &'static [&'static str] {
    &[
        "refractory_period",
        "spike_train",
        "consecutive_fire_cnt_max",
        "consecutive_fire_limit",
        "neuron_consecutive_fire_count",
        "consecutive_fire_count",
        "snooze_length",
        "snooze_period",
        "mp_driven_psp",
    ]
}

/// Request body shape shared by create and update. Serde is used by the API layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModulatorWrite {
    #[serde(rename = "type")]
    pub kind: String,
    pub magnitude_percent: f32,
    pub effect_duration_bursts: u16,
    pub rest_bursts: u16,
    #[serde(default)]
    pub graded: bool,
    #[serde(default)]
    pub full_scale_potential: Option<f32>,
    /// Existing area to adopt as the driver. Absent creates a new driver area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_cortical_id: Option<String>,
    /// `memory.forget` only. Absent means the area `initial_lifespan` at apply time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recency_window_bursts: Option<u32>,
}

impl ModulatorWrite {
    /// An adopted driver fires on its own schedule, so the instance cannot add duration or rest.
    pub fn validate_adopted_timing(&self) -> EvoResult<()> {
        if self.effect_duration_bursts != 1 || self.rest_bursts != 0 {
            return Err(EvoError::InvalidGenome(
                "a modulator on an existing area takes its timing from that area: \
                 effect_duration_bursts must be 1 and rest_bursts 0"
                    .to_string(),
            ));
        }
        Ok(())
    }

    pub fn into_instance(self, driver_cortical_id: CorticalID) -> EvoResult<ModulatorInstance> {
        let kind =
            ModulatorKind::parse(&self.kind).map_err(|feature| EvoError::UnknownFeature {
                context: "modulator".to_string(),
                feature,
            })?;
        let instance = ModulatorInstance {
            kind,
            magnitude_percent: self.magnitude_percent,
            effect_duration_bursts: self.effect_duration_bursts,
            rest_bursts: self.rest_bursts,
            graded: self.graded,
            full_scale_potential: self.full_scale_potential,
            driver_cortical_id,
            recency_window_bursts: self.recency_window_bursts,
        };
        instance
            .validate()
            .map_err(|err| EvoError::InvalidGenome(err.0))?;
        Ok(instance)
    }
}

#[cfg(test)]
mod memory_formation_tests {
    use super::*;

    #[test]
    fn memory_formation_instance_round_trips_through_genome_json() {
        let mut registry = ModulatorRegistry::new();
        registry.insert(
            "no_new_memory".to_string(),
            ModulatorInstance {
                kind: ModulatorKind::MemoryFormation,
                magnitude_percent: -100.0,
                effect_duration_bursts: 1,
                rest_bursts: 0,
                graded: false,
                full_scale_potential: None,
                driver_cortical_id: CorticalID::modulator_driver(0),

                recency_window_bursts: None,
            },
        );
        let json = registry.to_json();
        assert_eq!(json["no_new_memory"]["type"], "memory.formation");
        let parsed = parse_modulator_registry(Some(&json)).expect("parse");
        let instance = parsed.get("no_new_memory").expect("instance");
        assert_eq!(instance.kind, ModulatorKind::MemoryFormation);
        assert_eq!(instance.magnitude_percent, -100.0);
        assert_eq!(parsed.to_json(), json);
    }
}

#[cfg(test)]
mod memory_freeze_tests {
    use super::*;

    fn freeze_instance(magnitude_percent: f32) -> ModulatorInstance {
        ModulatorInstance {
            kind: ModulatorKind::MemoryFreeze,
            magnitude_percent,
            effect_duration_bursts: 1,
            rest_bursts: 0,
            graded: false,
            full_scale_potential: None,
            driver_cortical_id: CorticalID::modulator_driver(1),
            recency_window_bursts: None,
        }
    }

    #[test]
    fn memory_freeze_rejects_non_positive_magnitude() {
        assert!(freeze_instance(0.0).validate().is_err());
        assert!(freeze_instance(-50.0).validate().is_err());
        assert!(freeze_instance(100.0).validate().is_ok());
    }

    #[test]
    fn memory_freeze_round_trips_through_genome_json() {
        let mut registry = ModulatorRegistry::new();
        registry.insert("hold".to_string(), freeze_instance(100.0));
        let parsed = parse_modulator_registry(Some(&registry.to_json())).unwrap();
        assert_eq!(
            parsed.get("hold").unwrap().kind,
            ModulatorKind::MemoryFreeze
        );
    }
}

#[cfg(test)]
mod memory_capture_tests {
    use super::*;

    fn capture_instance(magnitude_percent: f32) -> ModulatorInstance {
        ModulatorInstance {
            kind: ModulatorKind::MemoryCapture,
            magnitude_percent,
            effect_duration_bursts: 1,
            rest_bursts: 0,
            graded: false,
            full_scale_potential: None,
            driver_cortical_id: CorticalID::modulator_driver(1),
            recency_window_bursts: None,
        }
    }

    #[test]
    fn memory_capture_magnitude_must_be_one_to_one_hundred() {
        assert!(capture_instance(0.0).validate().is_err());
        assert!(capture_instance(-1.0).validate().is_err());
        assert!(capture_instance(101.0).validate().is_err());
        assert!(capture_instance(1.0).validate().is_ok());
        assert!(capture_instance(100.0).validate().is_ok());
        let message = capture_instance(0.0).validate().unwrap_err().to_string();
        assert!(message.contains("between 1 and 100"), "{message}");
    }

    #[test]
    fn memory_capture_round_trips_through_genome_json() {
        let mut registry = ModulatorRegistry::new();
        registry.insert("rec".to_string(), capture_instance(50.0));
        let parsed = parse_modulator_registry(Some(&registry.to_json())).unwrap();
        assert_eq!(
            parsed.get("rec").unwrap().kind,
            ModulatorKind::MemoryCapture
        );
    }
}

#[cfg(test)]
mod memory_forget_tests {
    use super::*;

    fn forget(magnitude: f32, window: Option<u32>) -> ModulatorInstance {
        ModulatorInstance {
            kind: ModulatorKind::MemoryForget,
            magnitude_percent: magnitude,
            effect_duration_bursts: 1,
            rest_bursts: 0,
            graded: false,
            full_scale_potential: None,
            driver_cortical_id: CorticalID::modulator_driver(2),
            recency_window_bursts: window,
        }
    }

    #[test]
    fn magnitude_bounds_and_window_rules() {
        assert!(forget(0.0, None).validate().is_err());
        assert!(forget(100.1, None).validate().is_err());
        assert!(forget(-1.0, None).validate().is_err());
        assert!(forget(1.0, None).validate().is_ok());
        assert!(forget(100.0, Some(1)).validate().is_ok());
        assert!(forget(50.0, Some(0)).validate().is_err());
        let mut other = forget(50.0, Some(3));
        other.kind = ModulatorKind::MemoryFreeze;
        other.magnitude_percent = 100.0;
        assert!(other.validate().is_err());
    }

    #[test]
    fn omitted_window_stays_none_and_round_trips_when_set() {
        let mut registry = ModulatorRegistry::new();
        registry.insert("fade".to_string(), forget(80.0, None));
        let parsed = parse_modulator_registry(Some(&registry.to_json())).unwrap();
        assert_eq!(parsed.get("fade").unwrap().recency_window_bursts, None);
        assert!(parsed.to_json()["fade"]
            .get("recency_window_bursts")
            .is_none());
        registry.insert("fade".to_string(), forget(80.0, Some(12)));
        let parsed = parse_modulator_registry(Some(&registry.to_json())).unwrap();
        assert_eq!(parsed.get("fade").unwrap().recency_window_bursts, Some(12));
    }

    #[test]
    fn a_window_on_another_kind_is_rejected() {
        let mut body = forget(50.0, None).to_json();
        body["type"] = json!("memory.freeze");
        body["magnitude_percent"] = json!(100.0);
        body["recency_window_bursts"] = json!(4);
        let err = super::parse_modulator_instance("x", &body).unwrap_err();
        assert!(
            err.to_string().contains("only valid on memory.forget"),
            "{err}"
        );
    }
}
