use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::{CorticalTypedGenerator, CorticalTypedStorage, CorticalTypedStorageOrGenerator};
use crate::genome::genome_object::{GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_connectome::connectome_basis::neuron_model::wrapped_indexing::CorticalAreaEngineIndex;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::visualization::{CorticalAreaVisualizationContext, NeuronVisualizationVoxelByteIndex};
use feagi_connectome::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use std::collections::{HashSet};

//region Contexts

/// Specific Data for specific Genome Contexts
pub trait GenomeCorticalAreaContext {}

/// In the case of runtime, we will use memory to offer rapid lookups along with npu data caching
pub struct GenomeCorticalAreaContextDesigner<FIQ: FeagiIndexQuantization> {
    pub incoming_mappings: HashSet<CorticalIdentifier>,
    pub outgoing_mappings: HashSet<CorticalIdentifier>,
    /// What index is the cortical area saved under within the engine
    pub cortical_area_index: CorticalAreaEngineIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Where to start reading the information in the visualization feed
    pub visualization_array_read_start_index: CorticalAreaVisualizationContext<FIQ>,
    /// What engine is the cortical area under
    pub engine_index: BurstEngineIndex,
}

impl<FIQ: FeagiIndexQuantization> GenomeCorticalAreaContext for GenomeCorticalAreaContextDesigner<FIQ> {}

/// In the case of dense storage, we dont want to store additional data
#[derive(Default, Clone)]
pub struct GenomeCorticalAreaContextStorage;

impl GenomeCorticalAreaContext for GenomeCorticalAreaContextStorage {}


/// If we only allow storage, Generator, or Either
pub trait NeuroGenesisContext<FIQ: FeagiIndexQuantization> {
    // TODO Get / Set Properties
}

impl<FIQ: FeagiIndexQuantization> NeuroGenesisContext<FIQ> for CorticalTypedGenerator<FIQ> {}

impl<FIQ: FeagiIndexQuantization> NeuroGenesisContext<FIQ> for CorticalTypedStorage<FIQ> {}

impl<FIQ: FeagiIndexQuantization> NeuroGenesisContext<FIQ> for CorticalTypedStorageOrGenerator<FIQ> {}



//endregion

#[derive(Debug)]
pub struct CorticalAreaContainer<FIQ, GenomeContext, NeuronGenesisContext>
where
    FIQ: FeagiIndexQuantization,
    GenomeContext: GenomeCorticalAreaContext,
    NeuronGenesisContext: NeuroGenesisContext<FIQ>,
{
    metadata: GenomeObjectMetadata,
    positioning: GenomeObjectPositioning,
    parent_id: BrainRegionID,
    neurogenesis: NeuronGenesisContext,
    genome_context: GenomeContext,
    _p: core::marker::PhantomData<FIQ>,
}

impl<FIQ, GenomeContext, NeuronGenesisContext> CorticalAreaContainer<FIQ, GenomeContext, NeuronGenesisContext>
where
    FIQ: FeagiIndexQuantization,
    GenomeContext: GenomeCorticalAreaContext,
    NeuronGenesisContext: NeuroGenesisContext<FIQ>,
{
    pub fn new(
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_id: BrainRegionID,
        neurogenesis: NeuronGenesisContext,
        genome_context: GenomeContext,
    ) -> Self {
        Self {
            metadata,
            positioning,
            parent_id,
            neurogenesis,
            genome_context,
            _p: Default::default()
        }
    }
}
