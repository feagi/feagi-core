//! Making the areas of a sensor or motor unit in the genome and the connectome together

use super::{voxel_dimensions, CreateCorticalAreaError, GenomeConnectomeEditError, GenomeDesigner};
use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::basis::cortical_area::CorticalSubType;
use crate::basis::cortical_unit::{new_area, CorticalUnitSpawnRequest, RequestError, Unit};
use crate::data::containers::cortical_area::CorticalAreaContainer;
use crate::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use core::num::NonZeroU16;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ResizeMemories;

/// Where the new areas of a unit go
pub(crate) struct NewUnitPlace {
    pub parent_region: BrainRegionID,
    /// Each area is placed from here by what the table of units says
    pub anchor: GenomeObjectCoordinate3D,
    /// The place of every area in the circuit builder
    pub position_2d: GenomeObjectCoordinate2D,
}

/// What asking for a unit did
#[derive(Debug)]
pub(crate) struct UnitAreasMade {
    /// Every area of the unit, in the order of the table of units
    pub all: Vec<CorticalIdentifier>,
    /// Those of them that weren't there before
    pub created: Vec<CorticalIdentifier>,
}

/// Why a unit could not be made. Each, except `Connectome`, is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(crate) enum CreateCorticalUnitError<FIQ: FeagiIndexQuantization> {
    #[error(transparent)]
    Request(#[from] RequestError),
    #[error("Area {area} of the unit would have more neurons than can be indexed")]
    AreaTooLarge { area: u8 },
    #[error(transparent)]
    Create(#[from] CreateCorticalAreaError<FIQ>),
    #[error("Area {id} of the unit exists already with the size {existing:?}, not {asked:?}, or with other channels")]
    ExistsWithOtherSize {
        id: CorticalIdentifier,
        existing: [u32; 3],
        existing_channels: Option<NonZeroU16>,
        asked: [u32; 3],
        asked_channels: Option<NonZeroU16>,
    },
}

impl<FIQ: FeagiIndexQuantization> From<GenomeConnectomeEditError<FIQ>> for CreateCorticalUnitError<FIQ> {
    fn from(error: GenomeConnectomeEditError<FIQ>) -> Self {
        Self::Create(error.into())
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Makes the areas of a unit, each with `name` if one is given or else its own. An area of the same group and coding that exists
    /// already is never changed: if it has the size asked for, only the areas that are missing are made, and if not, none is.
    ///
    /// All is checked first. If the connectome then fails one area, those before it stay
    pub(crate) async fn create_cortical_unit(
        &mut self,
        request: CorticalUnitSpawnRequest,
        place: NewUnitPlace,
        name: Option<&str>,
    ) -> Result<UnitAreasMade, CreateCorticalUnitError<FIQ>> {
        use CreateCorticalUnitError as Error;
        if self.is_engine_damaged {
            return Err(GenomeConnectomeEditError::EngineDamaged.into());
        }
        let checked = request.check()?;
        let NewUnitPlace {
            parent_region,
            anchor,
            position_2d,
        } = place;
        let allowed_regions = match checked.unit() {
            Unit::Sensor(_) => <CSTSensorUnitArea as CorticalSubType>::ALLOWED_REGIONS,
            Unit::Motor(_) => <CSTMotorUnitArea as CorticalSubType>::ALLOWED_REGIONS,
        };
        let is_allowed = match self.is_root_region_id(&parent_region) {
            Some(true) => allowed_regions.is_root_allowed(),
            Some(false) => allowed_regions.is_inner_allowed(),
            None => return Err(CreateCorticalAreaError::RegionNotFound(parent_region).into()),
        };
        if !is_allowed {
            return Err(CreateCorticalAreaError::RegionNotAllowed(allowed_regions).into());
        }

        let mut all: Vec<CorticalIdentifier> = Vec::new();
        let mut new_areas: Vec<(CorticalIdentifier, CorticalAreaContainer<FIQ, NMNeurogenesisStorageOrGeneratorTag<FIQ>>)> = Vec::new();
        // The caller says where the unit goes, so it is the first of its row
        for new in checked.areas(0) {
            let unit_area = new.unit_area();
            let dimensions = new.size();
            let found = self
                .cortical_areas
                .iter()
                .find(|(_, (area, _))| area.unit_area.is_some_and(|other| other.occupies_same_place(&unit_area)));
            if let Some((&id, (area, _))) = found {
                let existing = area_size(area);
                let existing_channels = area.get_unit_area().and_then(|existing| existing.channels());
                // Channels that aren't known can't be said to differ
                let has_other_channels = existing_channels.is_some() && existing_channels != unit_area.channels();
                if existing != Some(dimensions) || has_other_channels {
                    return Err(Error::ExistsWithOtherSize {
                        id,
                        existing: existing.unwrap_or_default(),
                        existing_channels,
                        asked: dimensions,
                        asked_channels: unit_area.channels(),
                    });
                }
                all.push(id);
                continue;
            }
            if voxel_dimensions::<FIQ>(dimensions).is_none() {
                return Err(Error::AreaTooLarge { area: unit_area.area() });
            }
            let spawning_request = new_area::spawning_request::<FIQ>(unit_area.role(), dimensions, new.firing_threshold());
            let id = spawning_request
                .roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD)
                .map_err(CreateCorticalAreaError::from)?;
            if self.contains_cortical_area_id(&id) || new_areas.iter().any(|(other, _)| *other == id) {
                return Err(CreateCorticalAreaError::CollidingCorticalID(id).into());
            }
            all.push(id);
            let [x, y, z] = *anchor.as_data_slice();
            let [dx, dy, dz] = new.position();
            let positioning = GenomeObjectPositioning {
                position_2d,
                position_3d: GenomeObjectCoordinate3D::new_from_array([
                    x.saturating_add(i64::from(dx)),
                    y.saturating_add(i64::from(dy)),
                    z.saturating_add(i64::from(dz)),
                ]),
            };
            let name = name.map_or_else(|| new.name().to_string(), str::to_string);
            let metadata = GenomeObjectMetadata::new(name, String::new());
            new_areas.push((
                id,
                CorticalAreaContainer::new(
                    metadata,
                    positioning,
                    parent_region,
                    spawning_request.export_internal_neurogenesis(),
                    Some(unit_area),
                    None,
                    Vec::new(),
                ),
            ));
        }

        let mut created = Vec::new();
        if new_areas.is_empty() {
            return Ok(UnitAreasMade { all, created });
        }
        // One pause for all of them
        let edit_paused = self.edit_will_pause();
        let mut inserted = Ok(());
        for (id, area) in new_areas {
            inserted = self.insert_cortical_area(id, area).await;
            if inserted.is_err() {
                break;
            }
            created.push(id);
        }
        // A connectome that may be corrupted stays paused
        let resumed = self.resume_after_edit(edit_paused).await;
        inserted?;
        resumed?;
        Ok(UnitAreasMade { all, created })
    }
}

/// None if its neurons aren't in voxels
fn area_size<FIQ: FeagiIndexQuantization>(area: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>) -> Option<[u32; 3]> {
    match area.neurogenesis.get_layout_cortical_context::<FIQ>() {
        CorticalLayoutContextEnum::Voxel(size) => {
            let size = size.as_slice();
            Some(core::array::from_fn(|axis| size[axis].quant_to_u32_unchecked()))
        }
        CorticalLayoutContextEnum::Linear(_) => None,
    }
}
