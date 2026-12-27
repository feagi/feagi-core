//! Hands a copy of the running genome to whoever makes a file of it. Not a request category, as the answer is the genome's
//! struct itself, which depends on the quantization and only goes between parts of this program

use crate::feagi_genome::data::genomes::designer::GenomeDesigner;
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLite;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// Copies that can wait for the genome manager
const COPY_QUEUE_CAPACITY: usize = 1;

/// Asks for a copy of the genome as it is now. There is nothing to say beyond that
pub struct GenomeCopyQuestion;

impl Recyclable for GenomeCopyQuestion {
    fn new_for_recycler() -> Self {
        Self
    }
}

pub struct GenomeCopy<FIQ: FeagiIndexQuantization> {
    /// The genome, or why there is none to copy
    pub genome: Result<GenomeStorageLite<FIQ>, BrainAccess>,
}

impl<FIQ: FeagiIndexQuantization> Recyclable for GenomeCopy<FIQ> {
    fn new_for_recycler() -> Self {
        Self { genome: Err(BrainAccess::Replacing) }
    }

    /// A brain is large, so none is left lying in a slot
    fn recycle_self(&mut self) {
        self.genome = Err(BrainAccess::Replacing);
    }
}

/// Held by the genome file worker
pub type GenomeCopyRequester<FIQ> = FeagiRequesterAlloc<GenomeCopyQuestion, GenomeCopy<FIQ>>;

/// Held by the genome manager
pub type GenomeCopyResponder<FIQ> = FeagiResponderAlloc<GenomeCopyQuestion, GenomeCopy<FIQ>>;

pub fn create_genome_copy_channels<FIQ: FeagiIndexQuantization>() -> (GenomeCopyRequester<FIQ>, GenomeCopyResponder<FIQ>) {
    FeagiRequestResponseChannelsAllocBackend::create_channels(COPY_QUEUE_CAPACITY)
}

/// Answers a waiting question, if any, without waiting. The copy is made here, between two edits
pub(in crate::feagi_genome) async fn answer_genome_copy<FIQ: FeagiIndexQuantization>(
    responder: &GenomeCopyResponder<FIQ>,
    designer: Result<&GenomeDesigner<FIQ>, BrainAccess>,
) -> bool {
    responder
        .try_process_next(async |_: GenomeCopyQuestion| GenomeCopy { genome: designer.map(GenomeDesigner::to_storage) })
        .await
        .is_ok()
}
