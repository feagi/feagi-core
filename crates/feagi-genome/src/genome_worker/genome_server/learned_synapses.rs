//! The learned synapse counts, asked for without waiting, so that a health check never waits for a burst

use crate::data::genomes::designer::GenomeDesigner;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditQueryLearnedSynapses, ConnectomeEditResultantEnum, LearnedSynapses};
use feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};

/// Asks the engine for the counts only after somebody asked for them here
pub(crate) struct LearnedSynapsesAsker<FIQ: FeagiIndexQuantization> {
    /// Its own, used for nothing else, as `make_request` would wait for a reply
    requester: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    /// The pages of the answer under way
    pages: Vec<LearnedSynapses<FIQ>>,
    is_wanted: bool,
    is_open: bool,
}

impl<FIQ: FeagiIndexQuantization> LearnedSynapsesAsker<FIQ> {
    pub(crate) fn new(requester: ConnectomeRequester<FIQ, SingleEngineIndexing>) -> Self {
        Self { requester, pages: Vec::new(), is_wanted: false, is_open: false }
    }

    pub(crate) fn ask(&mut self) {
        self.is_wanted = true;
    }

    /// Call once at each pass of the genome manager. Never waits. A whole answer goes to the genome
    pub(crate) fn look(&mut self, genome: &mut GenomeDesigner<FIQ>) {
        match self.requester.try_take_reply() {
            Ok(None) => {}
            Ok(Some(NeuralProcessingUnitResultant::ConnectomeEdit(_, Ok(ConnectomeEditResultantEnum::QueryLearnedSynapses(page))))) => {
                self.is_open = false;
                self.pages.extend_from_slice(&page.0);
                if !page.0.is_full() {
                    genome.keep_learned_synapses(&self.pages);
                    self.pages.clear();
                    self.is_wanted = false;
                }
            }
            Ok(Some(_)) | Err(_) => {
                (self.is_open, self.is_wanted) = (false, false);
                self.pages.clear();
                genome.learned_synapses_not_read();
            }
        }
        if self.is_wanted && !self.is_open {
            let query = ConnectomeEditQueryLearnedSynapses { skip: self.pages.len() as u32 };
            let request = NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, query.into());
            // A full queue is tried again at the next pass
            self.is_open = self.requester.try_start_request(request).is_ok();
        }
    }
}
