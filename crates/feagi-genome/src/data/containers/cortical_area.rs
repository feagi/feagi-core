use crate::basis::brain_region::BrainRegionID;
use crate::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::cortical_area::NMNeurogenesisSource;
// TODO move this trait to basis\cortical_area\mod.rs

#[derive(Debug)]
pub struct CorticalAreaContainer<FIQ, NeuronGenesisContext>
where
    FIQ: FeagiIndexQuantization,
    NeuronGenesisContext: NMNeurogenesisSource<FIQ>
{
    pub(crate) metadata: GenomeObjectMetadata,
    pub(crate) positioning: GenomeObjectPositioning,
    pub(crate) parent_region: BrainRegionID,
    pub(crate) neurogenesis: NeuronGenesisContext,
    _p: core::marker::PhantomData<FIQ>,
}

impl<FIQ, NeuronGenesisContext> CorticalAreaContainer<FIQ, NeuronGenesisContext>
where
    FIQ: FeagiIndexQuantization,
    NeuronGenesisContext: NMNeurogenesisSource<FIQ>,
{
    pub fn new(
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_id: BrainRegionID,
        neurogenesis: NeuronGenesisContext,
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
