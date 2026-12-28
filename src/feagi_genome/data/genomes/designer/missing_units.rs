//! Where the areas that a registration makes go, and why a change for one was not made

use super::units::{CreateCorticalUnitError, NewUnitPlace};
use super::{CreateCorticalAreaError, FailedStep, GenomeConnectomeEditError, GenomeDesigner};
use crate::feagi_genome::basis::cortical_unit::CreationFailure;
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditError;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeError;

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Where the areas of a unit that is made for a registration go
    pub(super) fn root_place(&self) -> NewUnitPlace {
        NewUnitPlace {
            parent_region: self.root_brain_region.0.hierarchy.root_id.clone(),
            anchor: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
            position_2d: GenomeObjectCoordinate2D::new_from_array([0, 0]),
        }
    }

    pub(in crate::feagi_genome) fn failure_of_create(&self, error: &CreateCorticalUnitError<FIQ>) -> CreationFailure {
        match error {
            CreateCorticalUnitError::AreaTooLarge { .. } => CreationFailure::TooLarge,
            CreateCorticalUnitError::Create(CreateCorticalAreaError::CollidingCorticalID(_)) => CreationFailure::IdTaken,
            _ => CreationFailure::Failed,
        }
    }

    pub(in crate::feagi_genome) fn failure_of_step(&self, step: &FailedStep<FIQ>) -> CreationFailure {
        match step {
            FailedStep::Pause(error) | FailedStep::Make { error, .. } | FailedStep::Forget(error) => self.failure_of(error),
            _ if self.is_engine_damaged => CreationFailure::EngineDamaged,
            _ => CreationFailure::Failed,
        }
    }

    pub(in crate::feagi_genome) fn failure_of(&self, error: &GenomeConnectomeEditError<FIQ>) -> CreationFailure {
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
