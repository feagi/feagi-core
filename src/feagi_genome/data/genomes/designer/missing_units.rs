//! Makes the areas of a body that the genome does not have, all of them or none, in one pause

use super::units::{NewContainer, NewUnitPlace};
use super::{CreateCorticalAreaError, GenomeConnectomeEditError, GenomeDesigner};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, CreationFailure, UnitArea};
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditError;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeError;
use crate::feagi_io_units::GivenName;

/// Why the areas were not made, and the first one that stood in the way
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::feagi_genome) enum NotMade {
    /// This kind of area can't be connected yet, so it is not made
    NotSupportedYet {
        unit: u8,
        area: u8,
    },
    Failed {
        unit: u8,
        area: u8,
        reason: CreationFailure,
    },
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Gives the IDs of the areas made, where the table of units puts them in the root region. Everything that can be
    /// checked is checked before the bursts pause. After a later failure, those made so far are deleted again
    pub(in crate::feagi_genome) async fn create_missing_unit_areas(
        &mut self,
        units: &[CorticalUnitSpawnRequest],
        unit_names: &[Option<GivenName>],
        is_supported: fn(&UnitArea) -> bool,
    ) -> Result<Vec<CorticalIdentifier>, NotMade> {
        let mut new_areas: Vec<(u8, u8, NewContainer<FIQ>)> = Vec::new();
        let mut taken = self.taken_positions();
        for (unit, request) in units.iter().enumerate() {
            let given = unit_names.get(unit).and_then(Option::as_ref);
            let unit = unit as u8;
            let checked = request.check().expect("was checked when the areas were looked for");
            for new in checked.areas(request.group()) {
                let asked = new.unit_area();
                let area = asked.area();
                let is_same = |other: Option<UnitArea>| other.is_some_and(|other| other.occupies_same_place(&asked));
                let is_there = self.cortical_areas.values().any(|(other, _)| is_same(other.unit_area));
                if is_there || new_areas.iter().any(|(_, _, (_, other))| is_same(other.unit_area)) {
                    continue;
                }
                if !is_supported(&asked) {
                    return Err(NotMade::NotSupportedYet { unit, area });
                }
                let place = self.root_place();
                let failed = |reason| NotMade::Failed { unit, area, reason };
                let name = given.map(|given| new.name_from(given).to_string());
                let (id, container) = self.new_unit_area(&new, place, name.as_deref(), &mut taken, None).map_err(|error| {
                    failed(match error {
                        super::units::CreateCorticalUnitError::AreaTooLarge { .. } => CreationFailure::TooLarge,
                        super::units::CreateCorticalUnitError::Create(CreateCorticalAreaError::CollidingCorticalID(_)) => CreationFailure::IdTaken,
                        _ => CreationFailure::Failed,
                    })
                })?;
                if new_areas.iter().any(|(_, _, (other, _))| *other == id) {
                    return Err(failed(CreationFailure::IdTaken));
                }
                new_areas.push((unit, area, (id, container)));
            }
        }
        let result = self.insert_all_or_none(new_areas).await;
        self.refresh_ports();
        result
    }

    /// Where the areas of a unit that is made for a registration go
    pub(super) fn root_place(&self) -> NewUnitPlace {
        NewUnitPlace {
            parent_region: self.root_brain_region.0.hierarchy.root_id.clone(),
            anchor: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
            position_2d: GenomeObjectCoordinate2D::new_from_array([0, 0]),
        }
    }

    async fn insert_all_or_none(&mut self, new_areas: Vec<(u8, u8, NewContainer<FIQ>)>) -> Result<Vec<CorticalIdentifier>, NotMade> {
        let Some(&(unit, area, _)) = new_areas.first() else {
            return Ok(Vec::new());
        };
        let failed = |unit, area, reason| NotMade::Failed { unit, area, reason };
        if self.is_engine_damaged {
            return Err(failed(unit, area, CreationFailure::EngineDamaged));
        }
        let edit_paused = self.edit_will_pause();
        if self.hold_connectome().await.is_err() {
            return Err(failed(unit, area, CreationFailure::Failed));
        }
        let mut made = Vec::with_capacity(new_areas.len());
        let mut outcome = Ok(());
        for (unit, area, (id, container)) in new_areas {
            if let Err(error) = self.insert_cortical_area(id, container).await {
                outcome = Err(failed(unit, area, self.failure_of(&error)));
                break;
            }
            made.push(id);
        }
        if let Err(NotMade::Failed { unit, area, .. }) = outcome {
            // A delete that stops half way marks the engine damaged itself. One that is refused as a whole only leaves the areas
            if !made.is_empty() && !self.is_engine_damaged && self.delete_cortical_areas(&made).await.is_err() && self.is_engine_damaged {
                // What matters now is not why an area was refused, but that the engine is damaged
                outcome = Err(failed(unit, area, CreationFailure::EngineDamaged));
            }
        }
        if self.resume_after_edit(edit_paused).await.is_err() && outcome.is_ok() {
            outcome = Err(failed(unit, area, CreationFailure::EngineDamaged));
        }
        outcome.map(|()| made)
    }

    fn failure_of(&self, error: &GenomeConnectomeEditError<FIQ>) -> CreationFailure {
        const BYTES_PER_MB: u64 = 1024 * 1024;
        match error {
            GenomeConnectomeEditError::Edit(ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::WouldExceedMemory {
                needed_bytes,
                most_bytes,
            })) => CreationFailure::NotEnoughMemory {
                needed_mb: u32::try_from(needed_bytes.div_ceil(BYTES_PER_MB)).unwrap_or(u32::MAX),
                limit_mb: u32::try_from(most_bytes / BYTES_PER_MB).unwrap_or(u32::MAX),
            },
            _ if self.is_engine_damaged => CreationFailure::EngineDamaged,
            _ => CreationFailure::Failed,
        }
    }
}
