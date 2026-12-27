use crate::basis::feagi_basis_proc_common::define_request_category_group;
use super::categories::prelude::*;
use super::categories::genome::FeagiGenomeRequestCategory;
use super::categories::neuroplasticity::NeuroplasticityRequestCategory;



// The requester and responder of every request category the genome manager serves. The
// responders are held by the genome manager worker itself, the requesters can be cloned and
// handed to whatever needs to make requests of those categories
define_request_category_group! {
    group_name: GenomeManager,
    categories: {
        agent: AgentRequestCategory,
        burst_engine: BurstEngineRequestCategory,
        connectome: ConnectomeRequestCategory,
        cortical_area: CorticalAreaRequestCategory,
        cortical_mapping: CorticalMappingRequestCategory,
        genome: GenomeRequestCategory,
        modulator: ModulatorRequestCategory,
        morphology: MorphologyRequestCategory,
        region: RegionRequestCategory,
        feagi_genome: FeagiGenomeRequestCategory,
        neuroplasticity: NeuroplasticityRequestCategory,
    }
}
