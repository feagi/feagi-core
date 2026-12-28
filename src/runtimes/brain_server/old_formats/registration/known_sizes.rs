//! Sizes that the old JSON can't say, from what FEAGI already keeps of the agent

use super::import::LegacyImport;
use crate::runtimes::brain_server::agent_unit::AgentUnit;
use crate::feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;

impl LegacyImport {
    /// Sides that are only a default are as the agent had them, if it had the unit with the same coding
    pub(in super::super) fn take_known_sizes(&mut self, known: &[AgentUnit]) {
        // The coding of the areas says the pose schema in effect, chosen or not
        let coding = |unit: &CorticalUnitSpawnRequest| {
            let areas = unit
                .check()
                .ok()
                .map(|checked| checked.areas(0).map(|area| area.unit_area().coding()).collect::<Vec<_>>());
            (unit.unit(), unit.group(), unit.frames(), unit.placement(), areas)
        };
        for read in &mut self.units {
            let before = known.iter().find(|known| coding(&known.request) == coding(&read.unit.request));
            if let Some(sized) = before.and_then(|before| sized_as_before(read.unit.request, before.request, &read.default_sides)) {
                read.unit.request = sized;
            }
        }
    }
}

/// `asked` with its default sides taken from `before`. None if that isn't allowed
fn sized_as_before(asked: CorticalUnitSpawnRequest, before: CorticalUnitSpawnRequest, default_sides: &[[bool; 3]]) -> Option<CorticalUnitSpawnRequest> {
    let of_a_channel = |unit: CorticalUnitSpawnRequest| {
        let areas = unit.check().ok()?.areas(0).map(|area| {
            let [width, height, depth] = area.size();
            [width / u32::from(unit.channels().get()), height, depth]
        });
        Some(areas.collect::<Vec<_>>())
    };
    let mut sized = asked;
    let sizes = of_a_channel(asked)?.into_iter().zip(of_a_channel(before)?).zip(default_sides);
    for (((new, old), sides), area) in sizes.zip(0..) {
        let size = core::array::from_fn(|side| if sides[side] { old[side] } else { new[side] });
        sized = sized.with_channel_size(area, size).ok()?;
    }
    sized.check().ok().map(|_| sized)
}

#[cfg(test)]
mod tests {
    use super::super::format::LegacyRegistration;
    use crate::runtimes::brain_server::agent_unit::AgentUnit;
    use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, MotorUnit, Unit};
    use crate::feagi_io_units::PoseSchema;
    use serde_json::json;

    const POSE: Unit = Unit::Motor(MotorUnit::PoseEstimation);

    /// The size of a pose whose JSON says no dimensions, after what was known of the agent
    fn size_read(schema: Option<&str>, known: Option<PoseSchema>) -> [u32; 3] {
        // A null schema is read as none
        let flags = json!({"frame_change_handling": "Absolute", "pose_schema": schema});
        let unit = json!({"cortical_unit_index": 0, "io_configuration_flags": flags, "device_grouping": [{}]});
        let blob = json!({"output_units_and_decoder_properties": {"PoseEstimation": [[unit, {}]]}});
        let mut import = serde_json::from_value::<LegacyRegistration>(blob).unwrap().units();
        let mut before = CorticalUnitSpawnRequest::new(POSE);
        if let Some(known) = known {
            before = before.with_pose_schema(known);
        }
        let depth = before.check().unwrap().areas(0).next().unwrap().size()[2];
        let before = before.with_channel_size(0, [32, 16, depth]).unwrap();
        import.take_known_sizes(&[AgentUnit::new(before)]);
        import.units[0].unit.request.check().unwrap().areas(0).next().unwrap().size()
    }

    #[test]
    fn known_sizes_are_those_of_the_same_effective_pose_schema() {
        // Not chosen and a human body are the same, either way round
        assert_eq!(size_read(Some("HumanBody"), None), [32, 16, 17]);
        assert_eq!(size_read(None, Some(PoseSchema::HumanBody)), [32, 16, 17]);
        assert_eq!(size_read(Some("Custom"), Some(PoseSchema::Custom)), [32, 16, 17]);
        // Another schema keeps its own size, also one of the same depth
        assert_eq!(size_read(Some("HumanHand"), Some(PoseSchema::HumanBody)), [64, 64, 21]);
        assert_eq!(size_read(Some("Custom"), Some(PoseSchema::HumanBody)), [64, 64, 17]);
        assert_eq!(size_read(None, Some(PoseSchema::Custom)), [64, 64, 17]);
    }
}
