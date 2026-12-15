use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::{CSTNeurogenesisTag, CorticalTypedEnum};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
use crate::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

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
    ) -> Self {
        Self {
            metadata,
            positioning,
            parent_region: parent_id,
            neurogenesis,
            _p: Default::default()
        }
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
            .finish()
    }
}
