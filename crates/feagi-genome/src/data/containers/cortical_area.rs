use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::{CSTNeurogenesisTag, CorticalTypedEnum};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
use crate::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_io_units::UnitArea;

/// A cortical area as held by a genome. `NeurogenesisTag` selects what form of neurogenesis it
/// holds: the generator, the storage, or either
pub struct CorticalAreaContainer<FIQ, NeurogenesisTag>
where
    FIQ: FeagiIndexQuantization,
    NeurogenesisTag: NMNeurogenesisTagType<FIQ>,
{
    pub(crate) metadata: GenomeObjectMetadata,
    pub(crate) positioning: GenomeObjectPositioning,
    pub(crate) parent_region: BrainRegionID,
    pub(crate) neurogenesis: CorticalTypedEnum<CSTNeurogenesisTag<NeurogenesisTag>>,
    /// What a sensor or motor area is for. None for any other area
    pub(crate) unit_area: Option<UnitArea>,
    _p: core::marker::PhantomData<FIQ>,
}

impl<FIQ, NeurogenesisTag> CorticalAreaContainer<FIQ, NeurogenesisTag>
where
    FIQ: FeagiIndexQuantization,
    NeurogenesisTag: NMNeurogenesisTagType<FIQ>,
{
    pub fn new(
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_id: BrainRegionID,
        neurogenesis: CorticalTypedEnum<CSTNeurogenesisTag<NeurogenesisTag>>,
        unit_area: Option<UnitArea>,
    ) -> Self {
        Self {
            metadata,
            positioning,
            parent_region: parent_id,
            neurogenesis,
            unit_area,
            _p: Default::default()
        }
    }

    /// What this area is for, if it is an area of a sensor or motor unit
    pub fn get_unit_area(&self) -> Option<UnitArea> {
        self.unit_area
    }
}

impl<FIQ, NeurogenesisTag> core::fmt::Debug for CorticalAreaContainer<FIQ, NeurogenesisTag>
where
    FIQ: FeagiIndexQuantization,
    NeurogenesisTag: NMNeurogenesisTagType<FIQ>,
    CorticalTypedEnum<CSTNeurogenesisTag<NeurogenesisTag>>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CorticalAreaContainer")
            .field("metadata", &self.metadata)
            .field("positioning", &self.positioning)
            .field("parent_region", &self.parent_region)
            .field("neurogenesis", &self.neurogenesis)
            .field("unit_area", &self.unit_area)
            .finish()
    }
}
