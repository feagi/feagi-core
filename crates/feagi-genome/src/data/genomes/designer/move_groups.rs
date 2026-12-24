//! Giving areas of sensor and motor units another group number

use super::GenomeDesigner;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_unit::UnitArea;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;

/// Why areas could not be moved to other groups. Each is found before anything is changed
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum MoveGroupsError {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("Cortical area {0} is not of a sensor or motor unit")]
    NotOfAUnit(CorticalIdentifier),
    #[error("Cortical area {0} is listed more than once")]
    ListedTwice(CorticalIdentifier),
    #[error("Cortical area {0} would take the place of another area")]
    GroupTaken(CorticalIdentifier),
    #[error("Cortical area {0} is used by something connected to the brain")]
    AreaUsedByAgent(CorticalIdentifier),
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Moves areas to other groups, all or none, and gives those whose group changed. All move at once, so two can swap.
    ///
    /// Only what the area is for changes. Its ID, neurons and mappings stay, so the connectome isn't told
    pub(crate) fn move_unit_areas_to_groups(&mut self, moves: &[(CorticalIdentifier, u16)]) -> Result<Vec<CorticalIdentifier>, MoveGroupsError> {
        use MoveGroupsError as Error;
        let mut moved: HashMap<CorticalIdentifier, UnitArea> = HashMap::with_capacity(moves.len());
        let mut changed: Vec<CorticalIdentifier> = Vec::with_capacity(moves.len());
        for &(id, group) in moves {
            let (area, _) = self.cortical_areas.get(&id).ok_or(Error::CorticalAreaNotFound(id))?;
            let current = area.unit_area.ok_or(Error::NotOfAUnit(id))?;
            let unit_area =
                UnitArea::new(current.role(), current.area(), group, current.channels(), current.coding()).map_err(|_| Error::NotOfAUnit(id))?;
            if moved.insert(id, unit_area).is_some() {
                return Err(Error::ListedTwice(id));
            }
            if current.group() == group {
                continue;
            }
            // Whoever was given the area asked for it by its group
            if self.is_used_by_agent(&id) {
                return Err(Error::AreaUsedByAgent(id));
            }
            changed.push(id);
        }
        // As it is after the moves. Areas that don't move are only compared with those that do
        for id in &changed {
            let is_taken = self.cortical_areas.iter().any(|(other, (area, _))| {
                let after = moved.get(other).copied().or(area.unit_area);
                other != id && after.is_some_and(|after| after.occupies_same_place(&moved[id]))
            });
            if is_taken {
                return Err(Error::GroupTaken(*id));
            }
        }

        for id in &changed {
            if let Some((area, _)) = self.cortical_areas.get_mut(id) {
                area.unit_area = Some(moved[id]);
            }
        }
        Ok(changed)
    }
}
