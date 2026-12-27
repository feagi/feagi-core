//! The units of an agent as programs read and write them. FEAGI keeps them as they come over the network: the requests,
//! and the description beside them

use crate::feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;
use crate::feagi_agent_loop::description::{
    write_description, ChannelDescription, CommandStep, DescribedPlace, Description, DescriptionRecord, DescriptionRefused, PhysicalRange,
    UnitDescription, WriteDescriptionError, MAX_DESCRIBED_REGISTRATION_BYTES,
};
use serde::{Deserialize, Serialize};

/// A unit of an agent, with what the agent says about it
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentUnit {
    #[serde(flatten)]
    pub request: CorticalUnitSpawnRequest,
    /// Areas that are made for the unit are called after it
    #[serde(default)]
    pub name: Option<String>,
    /// The part of the range that one full command moves, for a servo
    #[serde(default)]
    pub step: Option<f32>,
    /// Those the agent says something about
    #[serde(default)]
    pub described_channels: Vec<AgentChannel>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentChannel {
    pub channel: u16,
    pub name: Option<String>,
    pub joint: Option<String>,
    pub source: Option<String>,
    pub actuator: Option<String>,
    pub range: Option<AgentRange>,
}

/// What the values 0 and 1 of a channel are on the body
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentRange {
    pub value_at_0: f32,
    pub value_at_1: f32,
    pub unit_of_measure: String,
}

impl AgentUnit {
    pub fn new(request: CorticalUnitSpawnRequest) -> Self {
        Self {
            request,
            name: None,
            step: None,
            described_channels: Vec::new(),
        }
    }

    /// What is said about the unit and its channels, for the unit at this place in the request
    fn records(&self, unit: u8) -> Result<Vec<DescriptionRecord<'_>>, DescriptionRefused> {
        let refused = |channel| {
            move |fault| DescriptionRefused {
                place: DescribedPlace { unit, channel },
                fault,
            }
        };
        let step = self.step.map(CommandStep::new).transpose().map_err(refused(None))?;
        let name = self.name.as_deref();
        let mut records = vec![DescriptionRecord::Unit(UnitDescription { unit, name, step })];
        for channel in &self.described_channels {
            let range = channel.range.as_ref();
            let range = range.map(|range| PhysicalRange::new(range.value_at_0, range.value_at_1, &range.unit_of_measure));
            records.push(DescriptionRecord::Channel(ChannelDescription {
                unit,
                channel: channel.channel,
                name: channel.name.as_deref(),
                joint: channel.joint.as_deref(),
                source: channel.source.as_deref(),
                actuator: channel.actuator.as_deref(),
                range: range.transpose().map_err(refused(Some(channel.channel)))?,
            }));
        }
        Ok(records)
    }
}

/// Checks what is said about the units, and writes it as it would come over the network
pub(super) fn description_of(units: &[AgentUnit]) -> Result<Vec<u8>, WriteDescriptionError> {
    let requests: Vec<CorticalUnitSpawnRequest> = units.iter().map(|unit| unit.request).collect();
    let mut records = Vec::new();
    for (unit, place) in units.iter().zip(0..) {
        records.extend(unit.records(place)?);
    }
    let mut description = vec![0; MAX_DESCRIBED_REGISTRATION_BYTES];
    let length = write_description(&mut description, 0, &requests, &records)?;
    description.truncate(length);
    description.shrink_to_fit();
    Ok(description)
}

/// The units with what a description says about them. It was checked when it came
pub(super) fn described_units(requests: &[CorticalUnitSpawnRequest], description: &[u8]) -> Vec<AgentUnit> {
    let mut units: Vec<AgentUnit> = requests.iter().copied().map(AgentUnit::new).collect();
    let records = Description::read(description, 0, requests).ok();
    for record in records.iter().flat_map(Description::records) {
        let Some(unit) = units.get_mut(usize::from(record.place().unit)) else {
            continue;
        };
        match record {
            DescriptionRecord::Unit(said) => {
                unit.name = said.name.map(str::to_owned);
                unit.step = said.step.map(CommandStep::get);
            }
            DescriptionRecord::Channel(said) => unit.described_channels.push(AgentChannel {
                channel: said.channel,
                name: said.name.map(str::to_owned),
                joint: said.joint.map(str::to_owned),
                source: said.source.map(str::to_owned),
                actuator: said.actuator.map(str::to_owned),
                range: said.range.map(|range| AgentRange {
                    value_at_0: range.value_at_0(),
                    value_at_1: range.value_at_1(),
                    unit_of_measure: range.unit_of_measure().to_owned(),
                }),
            }),
        }
    }
    units
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feagi_genome::basis::cortical_unit::{MotorUnit, Unit};

    #[test]
    fn units_are_the_same_after_being_kept() {
        let servo = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo)).with_channels(3.try_into().unwrap());
        let text = |text: &str| Some(text.to_owned());
        let units = [
            AgentUnit::new(servo.with_group(1)),
            AgentUnit {
                name: text("Left arm"),
                step: Some(0.05),
                described_channels: vec![
                    AgentChannel {
                        channel: 0,
                        name: text("Elbow"),
                        ..AgentChannel::default()
                    },
                    AgentChannel {
                        channel: 2,
                        joint: text("wrist"),
                        source: text("camera"),
                        actuator: text("tendon"),
                        range: Some(AgentRange {
                            value_at_0: -0.5,
                            value_at_1: 1.5,
                            unit_of_measure: "rad".to_owned(),
                        }),
                        ..AgentChannel::default()
                    },
                ],
                ..AgentUnit::new(servo)
            },
        ];
        let requests = units.each_ref().map(|unit| unit.request);
        assert_eq!(described_units(&requests, &description_of(&units).unwrap()), units);
        let json = serde_json::to_string(&units).unwrap();
        assert_eq!(serde_json::from_str::<Vec<AgentUnit>>(&json).unwrap(), units);
    }
}
