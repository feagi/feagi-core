//! Sizes that the old JSON can't say, from what FEAGI already keeps of the agent

use super::import::LegacyImport;
use crate::runtimes::brain_server::agent_unit::AgentUnit;
use crate::feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;

impl LegacyImport {
    /// Sides that are only a default are as the agent had them, if it had the unit with the same coding
    pub(in super::super) fn take_known_sizes(&mut self, known: &[AgentUnit]) {
        let coding = |unit: &CorticalUnitSpawnRequest| (unit.unit(), unit.group(), unit.frames(), unit.placement());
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
