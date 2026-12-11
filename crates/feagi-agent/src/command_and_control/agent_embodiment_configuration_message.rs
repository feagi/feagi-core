use feagi_sensorimotor::configuration::jsonable::JSONInputOutputDefinition;
use serde::{Deserialize, Serialize};

/// One declared IO area that FEAGI refused to give to the registering agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationClash {
    /// Base64 cortical id of the declared area.
    pub cortical_id: String,
    /// Live friendly name of the area.
    pub friendly_name: String,
    /// Permanent id of the agent that owns the area, when it has one.
    #[serde(default)]
    pub owner_agent_uuid: Option<String>,
    /// Label of the owner (its agent name), when known.
    #[serde(default)]
    pub owner_label: Option<String>,
}

/// One unit index FEAGI assigned to a declared IO unit of the agent.
///
/// The agent keeps addressing its device by `local_index`; FEAGI's area for it sits at
/// `assigned_index`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoIndexAssignment {
    /// `"input"` or `"output"`.
    pub direction: String,
    /// Unit code string (the unit part of the registration map key, for example `Servo`).
    pub unit: String,
    /// Index the agent declared.
    pub local_index: u16,
    /// Index FEAGI assigned.
    pub assigned_index: u16,
}

impl IoIndexAssignment {
    /// Build the assignments of the units named in `declared_keys` from a plate index map
    /// (keys like `"output/Servo/0"`). Entries of the map the agent did not declare are left
    /// out; malformed keys are skipped. Sorted by key (the map order).
    pub fn from_index_map(
        index_map: &std::collections::BTreeMap<String, u16>,
        declared_keys: &std::collections::BTreeSet<String>,
    ) -> Vec<Self> {
        index_map
            .iter()
            .filter(|(key, _)| declared_keys.contains(*key))
            .filter_map(|(key, assigned)| {
                let (is_input, unit, local_index) =
                    feagi_structures::genomic::io_plates::parse_io_index_key(key)?;
                Some(Self {
                    direction: if is_input { "input" } else { "output" }.to_string(),
                    unit: unit.to_string(),
                    local_index,
                    assigned_index: *assigned,
                })
            })
            .collect()
    }
}

/// Stable digest of an assignment list: FNV-1a (64 bit) over the sorted list, as 16 lower-case
/// hex digits. The list order does not matter. FEAGI puts it in `ConfigurationAccepted`; an
/// agent that applied the assignments sends it back in `AssignmentsApplied`.
pub fn assignment_digest(assignments: &[IoIndexAssignment]) -> String {
    let mut lines: Vec<String> = assignments
        .iter()
        .map(|a| {
            format!(
                "{}/{}/{}>{}",
                a.direction, a.unit, a.local_index, a.assigned_index
            )
        })
        .collect();
    lines.sort();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for line in &lines {
        for byte in line.as_bytes().iter().chain(std::iter::once(&b'\n')) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AgentEmbodimentConfigurationMessage {
    AgentConfigurationDetails(JSONInputOutputDefinition),
    /// FEAGI accepted the agent's device configuration and tells it the unit indexes it
    /// assigned. Unsolicited; sent only to sessions that declared
    /// `RegistrationRequest::IO_INDEX_ASSIGNMENT`.
    ConfigurationAccepted {
        assignments: Vec<IoIndexAssignment>,
        /// Plain developer messages (for example a declared index that could not be taken).
        notices: Vec<String>,
        /// [`assignment_digest`] of `assignments`. While the assignments differ from the
        /// declared indexes FEAGI drops the session's data until the agent answers with
        /// `AssignmentsApplied` carrying this digest.
        #[serde(default)]
        assignment_digest: String,
    },
    /// Agent to FEAGI: the agent applied the assignments of the `ConfigurationAccepted` whose
    /// digest this is (its encoders and decoders now use the assigned unit indexes).
    AssignmentsApplied {
        assignment_digest: String,
    },
    /// FEAGI refused the agent's device configuration; nothing was changed. The session stays
    /// registered. Unsolicited; sent only to sessions that declared
    /// `RegistrationRequest::IO_INDEX_ASSIGNMENT`.
    ConfigurationRefused {
        /// Stable machine code, for example `io_area_assigned_to_other_agent`.
        error_code: String,
        clashes: Vec<ConfigurationClash>,
    },
}

impl AgentEmbodimentConfigurationMessage {
    /// A `ConfigurationAccepted` whose digest is computed from `assignments`.
    pub fn accepted(assignments: Vec<IoIndexAssignment>, notices: Vec<String>) -> Self {
        let assignment_digest = assignment_digest(&assignments);
        Self::ConfigurationAccepted {
            assignments,
            notices,
            assignment_digest,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command_and_control::feagi_message::FeagiMessage;

    #[test]
    fn configuration_refused_round_trips_through_json() {
        let message = FeagiMessage::AgentConfiguration(
            AgentEmbodimentConfigurationMessage::ConfigurationRefused {
                error_code: "io_area_assigned_to_other_agent".to_string(),
                clashes: vec![
                    ConfigurationClash {
                        cortical_id: "aWlwdA==".to_string(),
                        friendly_name: "Input A".to_string(),
                        owner_agent_uuid: Some("0190a0b0-0000-7000-8000-000000000001".to_string()),
                        owner_label: Some("agent-one".to_string()),
                    },
                    ConfigurationClash {
                        cortical_id: "b3B1dA==".to_string(),
                        friendly_name: "Output B".to_string(),
                        owner_agent_uuid: None,
                        owner_label: None,
                    },
                ],
            },
        );
        let json = serde_json::to_value(&message).unwrap();
        assert_eq!(
            json["agent_configuration"]["ConfigurationRefused"]["error_code"],
            "io_area_assigned_to_other_agent"
        );
        let back: FeagiMessage = serde_json::from_value(json).unwrap();
        assert_eq!(back, message);
    }

    #[test]
    fn configuration_accepted_round_trips_through_json() {
        let message =
            FeagiMessage::AgentConfiguration(AgentEmbodimentConfigurationMessage::accepted(
                vec![IoIndexAssignment {
                    direction: "output".to_string(),
                    unit: "Servo".to_string(),
                    local_index: 0,
                    assigned_index: 3,
                }],
                vec!["index 0 was taken".to_string()],
            ));
        let json = serde_json::to_value(&message).unwrap();
        assert_eq!(
            json["agent_configuration"]["ConfigurationAccepted"]["assignments"][0]
                ["assigned_index"],
            3
        );
        let back: FeagiMessage = serde_json::from_value(json).unwrap();
        assert_eq!(back, message);
    }

    fn assignment(unit: &str, local: u16, assigned: u16) -> IoIndexAssignment {
        IoIndexAssignment {
            direction: "output".to_string(),
            unit: unit.to_string(),
            local_index: local,
            assigned_index: assigned,
        }
    }

    #[test]
    fn digest_is_stable_order_free_and_changes_with_content() {
        let a = vec![assignment("Servo", 0, 3), assignment("Servo", 1, 4)];
        let b = vec![assignment("Servo", 1, 4), assignment("Servo", 0, 3)];
        let c = vec![assignment("Servo", 0, 3), assignment("Servo", 1, 5)];
        assert_eq!(assignment_digest(&a), assignment_digest(&b));
        assert_ne!(assignment_digest(&a), assignment_digest(&c));
        // Fixed value: the digest is part of the wire contract, it must not drift.
        assert_eq!(assignment_digest(&[]), "cbf29ce484222325");
        assert_eq!(assignment_digest(&a).len(), 16);
    }

    #[test]
    fn assignments_applied_round_trips_and_accepted_digest_defaults_on_decode() {
        let ack = FeagiMessage::AgentConfiguration(
            AgentEmbodimentConfigurationMessage::AssignmentsApplied {
                assignment_digest: "00ff".to_string(),
            },
        );
        let back: FeagiMessage =
            serde_json::from_value(serde_json::to_value(&ack).unwrap()).unwrap();
        assert_eq!(back, ack);
        let old = serde_json::json!({"agent_configuration": {"ConfigurationAccepted": {
            "assignments": [], "notices": []}}});
        let decoded: FeagiMessage = serde_json::from_value(old).unwrap();
        let FeagiMessage::AgentConfiguration(
            AgentEmbodimentConfigurationMessage::ConfigurationAccepted {
                assignment_digest, ..
            },
        ) = decoded
        else {
            panic!("expected ConfigurationAccepted");
        };
        assert_eq!(assignment_digest, "");
    }

    #[test]
    fn assignments_come_only_from_declared_units() {
        let map: std::collections::BTreeMap<String, u16> = [
            ("input/Camera/0", 2u16),
            ("output/Servo/0", 3),
            ("output/Servo/1", 4),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let declared: std::collections::BTreeSet<String> =
            ["output/Servo/0".to_string()].into_iter().collect();
        let out = IoIndexAssignment::from_index_map(&map, &declared);
        assert_eq!(
            out,
            vec![IoIndexAssignment {
                direction: "output".to_string(),
                unit: "Servo".to_string(),
                local_index: 0,
                assigned_index: 3,
            }]
        );
    }

    #[test]
    fn existing_configuration_details_json_is_unchanged() {
        // Existing wire form keeps its tag and nesting: the definition sits directly under
        // the variant name.
        let definition = JSONInputOutputDefinition::new();
        let json = serde_json::json!({
            "agent_configuration": {
                "AgentConfigurationDetails": serde_json::to_value(&definition).unwrap()
            }
        });
        let decoded: FeagiMessage = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(
            decoded,
            FeagiMessage::AgentConfiguration(
                AgentEmbodimentConfigurationMessage::AgentConfigurationDetails(definition)
            )
        );
        assert_eq!(serde_json::to_value(&decoded).unwrap(), json);
    }

    #[test]
    fn refused_clash_owner_fields_are_optional_on_decode() {
        let json = serde_json::json!({
            "agent_configuration": {"ConfigurationRefused": {
                "error_code": "x",
                "clashes": [{"cortical_id": "a", "friendly_name": "n"}]
            }}
        });
        let decoded: FeagiMessage = serde_json::from_value(json).unwrap();
        let FeagiMessage::AgentConfiguration(
            AgentEmbodimentConfigurationMessage::ConfigurationRefused { clashes, .. },
        ) = decoded
        else {
            panic!("expected ConfigurationRefused");
        };
        assert_eq!(clashes[0].owner_agent_uuid, None);
    }
}
