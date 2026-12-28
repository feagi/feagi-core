//! Making the areas of a sensor or motor unit in the genome and the connectome together

use super::{
    free_position, voxel_dimensions, CreateCorticalAreaError, ForgettingMemoryArea, GenomeConnectomeEditError, GenomeDesigner,
    ResizeCorticalAreaError, ResizeMemories, ResizeNeeded, ResizedForMemories,
};
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_unit::{new_area, CorticalUnitSpawnRequest, NewArea, RequestError, Unit};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use core::num::NonZeroU16;
use std::collections::HashSet;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// A new area and the ID it goes by
pub(super) type NewContainer<FIQ> = (CorticalIdentifier, CorticalAreaContainer<FIQ, NMNeurogenesisStorageOrGeneratorTag<FIQ>>);

/// Where the new areas of a unit go
pub(in crate::feagi_genome) struct NewUnitPlace {
    pub parent_region: BrainRegionID,
    /// Each area is placed from here by what the table of units says
    pub anchor: GenomeObjectCoordinate3D,
    /// The place of every area in the circuit builder
    pub position_2d: GenomeObjectCoordinate2D,
}

/// What asking for a unit did
#[derive(Debug)]
pub(in crate::feagi_genome) struct UnitAreasMade {
    /// The areas of the unit that weren't there before
    pub created: Vec<CorticalIdentifier>,
    /// Those that had another size or number of channels, and were given the one asked for
    pub resized: Vec<CorticalIdentifier>,
    /// What those resizes did for memory areas
    pub for_memories: ResizedForMemories,
}

/// Why a unit could not be made. Each, except `Connectome`, is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum CreateCorticalUnitError<FIQ: FeagiIndexQuantization> {
    #[error(transparent)]
    Request(#[from] RequestError),
    #[error("Area {area} of the unit would have more neurons than can be indexed")]
    AreaTooLarge { area: u8 },
    #[error(transparent)]
    Create(#[from] CreateCorticalAreaError<FIQ>),
    #[error("Area {id} of the unit exists already and could not be resized: {error}")]
    Resize {
        id: CorticalIdentifier,
        error: ResizeCorticalAreaError<FIQ>,
    },
    /// Areas of the unit would have to be resized, which memory areas would forget for, and that was not allowed
    #[error("Resizing area {id} of the unit would make memory areas forget")]
    ForgetsMemories {
        /// The first area of the unit that memory areas would forget for
        id: CorticalIdentifier,
        /// The memory areas that would forget for any area of the unit, each once
        forgetting: Vec<ForgettingMemoryArea>,
    },
    #[error("The IDs given are not for the areas of the unit that are missing")]
    IdsDontFit,
}

impl<FIQ: FeagiIndexQuantization> From<GenomeConnectomeEditError<FIQ>> for CreateCorticalUnitError<FIQ> {
    fn from(error: GenomeConnectomeEditError<FIQ>) -> Self {
        Self::Create(error.into())
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Creates or resizes a unit's areas; existing ones keep name, place and settings. `memories` allows forgetting.
    /// All is checked first, forgetting refused last; resizes done before a later failure stay, new areas don't.
    pub(in crate::feagi_genome) async fn create_cortical_unit(
        &mut self,
        request: CorticalUnitSpawnRequest,
        place: NewUnitPlace,
        name: Option<&str>,
        memories: ResizeMemories,
        ids: Option<&[(u8, CorticalIdentifier)]>,
    ) -> Result<UnitAreasMade, CreateCorticalUnitError<FIQ>> {
        let result = self.create_cortical_unit_edit(request, place, name, memories, ids).await;
        self.refresh_ports();
        result
    }

    /// An area of a unit that is not in the genome yet, ready to be inserted. Its position is added to `taken`
    pub(super) fn new_unit_area(
        &self,
        new: &NewArea,
        place: NewUnitPlace,
        name: Option<&str>,
        taken: &mut HashSet<GenomeObjectCoordinate3D>,
        given: Option<CorticalIdentifier>,
    ) -> Result<NewContainer<FIQ>, CreateCorticalUnitError<FIQ>> {
        use CreateCorticalUnitError as Error;
        let unit_area = new.unit_area();
        let dimensions = new.size();
        if voxel_dimensions::<FIQ>(dimensions).is_none() {
            return Err(Error::AreaTooLarge { area: unit_area.area() });
        }
        let spawning_request = new_area::spawning_request::<FIQ>(unit_area.role(), dimensions, new.firing_threshold());
        let id = match given {
            Some(id) => id,
            None => spawning_request.roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD).map_err(CreateCorticalAreaError::from)?,
        };
        if self.contains_cortical_area_id(&id) {
            return Err(CreateCorticalAreaError::CollidingCorticalID(id).into());
        }
        let [x, y, z] = *place.anchor.as_data_slice();
        let [dx, dy, dz] = new.position();
        let asked = GenomeObjectCoordinate3D::new_from_array([
            x.saturating_add(i64::from(dx)),
            y.saturating_add(i64::from(dy)),
            z.saturating_add(i64::from(dz)),
        ]);
        let position_3d = free_position(asked, dimensions[0], taken);
        taken.insert(position_3d);
        let positioning = GenomeObjectPositioning {
            position_2d: place.position_2d,
            position_3d,
        };
        let name = name.map_or_else(|| new.name().to_string(), str::to_string);
        let container = CorticalAreaContainer::new(
            GenomeObjectMetadata::new(name, String::new()),
            positioning,
            place.parent_region,
            spawning_request.export_internal_neurogenesis(),
            Some(unit_area),
            Vec::new(),
        );
        Ok((id, container))
    }

    async fn create_cortical_unit_edit(
        &mut self,
        request: CorticalUnitSpawnRequest,
        place: NewUnitPlace,
        name: Option<&str>,
        memories: ResizeMemories,
        ids: Option<&[(u8, CorticalIdentifier)]>,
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

        let mut new_areas: Vec<NewContainer<FIQ>> = Vec::new();
        let mut resizes: Vec<(CorticalIdentifier, [u32; 3], Option<NonZeroU16>)> = Vec::new();
        let mut forgetting: Vec<ForgettingMemoryArea> = Vec::new();
        let mut first_forgetting = None;
        let mut taken = self.taken_positions();
        // The caller says where the unit goes, so it is the first of its row
        for new in checked.areas(0) {
            let unit_area = new.unit_area();
            let dimensions = new.size();
            let found = self
                .cortical_areas
                .iter()
                .find(|(_, (area, _))| area.unit_area.is_some_and(|other| other.occupies_same_place(&unit_area)));
            // With IDs given, exactly the areas they are for are made, and the others are left as they are
            let given = ids.map(|ids| ids.iter().find(|(area, _)| *area == unit_area.area()).map(|(_, id)| *id));
            if let Some((&id, (area, _))) = found {
                match given {
                    Some(Some(_)) => return Err(Error::IdsDontFit),
                    Some(None) => continue,
                    None => {}
                }
                let existing = area_size(area);
                let existing_channels = area.get_unit_area().and_then(|existing| existing.channels());
                // Channels that aren't known can't be said to differ
                let has_other_channels = existing_channels.is_some() && existing_channels != unit_area.channels();
                if existing != Some(dimensions) || has_other_channels {
                    let channels = unit_area.channels();
                    // As if they may forget, so that whatever else is wrong is what is refused
                    let needed = self
                        .check_resize(&id, dimensions, channels, None, ResizeMemories::Forget)
                        .map_err(|error| Error::Resize { id, error })?;
                    // Another number of channels alone leaves the neurons, and so the memories
                    if matches!(needed, ResizeNeeded::Neurons(_)) {
                        for area in self.memories_forgotten_with(&id) {
                            first_forgetting.get_or_insert(id);
                            match forgetting.iter_mut().find(|known| known.memory == area.memory) {
                                Some(known) if area.learned_directly && !known.learned_directly => *known = area,
                                Some(_) => {}
                                None => forgetting.push(area),
                            }
                        }
                    }
                    resizes.push((id, dimensions, channels));
                }
                continue;
            }
            let place = NewUnitPlace {
                parent_region: parent_region.clone(),
                anchor,
                position_2d,
            };
            let given = match given {
                Some(Some(id)) => Some(id),
                Some(None) => return Err(Error::IdsDontFit),
                None => None,
            };
            let (id, container) = self.new_unit_area(&new, place, name, &mut taken, given)?;
            if new_areas.iter().any(|(other, _)| *other == id) {
                return Err(CreateCorticalAreaError::CollidingCorticalID(id).into());
            }
            new_areas.push((id, container));
        }

        if let (ResizeMemories::Refuse, Some(id)) = (memories, first_forgetting) {
            // Those that learned from an area of the unit come first
            forgetting.sort_by_key(|area| !area.learned_directly);
            return Err(Error::ForgetsMemories { id, forgetting });
        }

        let mut resized = Vec::new();
        let mut for_memories = ResizedForMemories::default();
        for (id, dimensions, channels) in resizes {
            let done = self
                .resize_cortical_area(&id, dimensions, channels, None, None, memories)
                .await
                .map_err(|error| Error::Resize { id, error })?;
            for_memories.add(done);
            resized.push(id);
        }

        let mut created = Vec::new();
        if new_areas.is_empty() {
            return Ok(UnitAreasMade {
                created,
                resized,
                for_memories,
            });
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
        // A delete that stops half way marks the engine damaged itself. One that is refused as a whole only leaves the areas
        if inserted.is_err() && !created.is_empty() && !self.is_engine_damaged {
            let _ = self.delete_cortical_areas(&created).await;
        }
        // A connectome that may be corrupted stays paused
        let resumed = self.resume_after_edit(edit_paused).await;
        inserted?;
        resumed?;
        Ok(UnitAreasMade {
            created,
            resized,
            for_memories,
        })
    }
}

/// None if its neurons aren't in voxels
pub(super) fn area_size<FIQ: FeagiIndexQuantization>(area: &CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>) -> Option<[u32; 3]> {
    match area.neurogenesis.get_layout_cortical_context::<FIQ>() {
        CorticalLayoutContextEnum::Voxel(size) => {
            let size = size.as_slice();
            Some(core::array::from_fn(|axis| size[axis].quant_to_u32_unchecked()))
        }
        CorticalLayoutContextEnum::Linear(_) => None,
    }
}
