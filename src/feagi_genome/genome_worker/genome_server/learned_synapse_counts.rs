//! The learned synapse counts, asked for without waiting, so that a health check never waits for a burst

use crate::feagi_genome::data::genomes::designer::{GenomeDesigner, LearnedSynapseCountsWalk};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use crate::feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};

/// Asks the engine for the counts only after somebody asked for them here
pub(in crate::feagi_genome) struct LearnedSynapseCountsAsker<FIQ: FeagiIndexQuantization> {
    /// Its own, used for nothing else, as `make_request` would wait for a reply
    requester: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    /// The counts under way
    walk: LearnedSynapseCountsWalk<FIQ>,
    is_wanted: bool,
    is_open: bool,
}

impl<FIQ: FeagiIndexQuantization> LearnedSynapseCountsAsker<FIQ> {
    pub(in crate::feagi_genome) fn new(requester: ConnectomeRequester<FIQ, SingleEngineIndexing>) -> Self {
        Self { requester, walk: LearnedSynapseCountsWalk::default(), is_wanted: false, is_open: false }
    }

    pub(in crate::feagi_genome) fn ask(&mut self) {
        self.is_wanted = true;
    }

    /// Call once at each pass of the genome manager. Never waits. The counts of all ranges go to the genome together
    pub(in crate::feagi_genome) fn look(&mut self, genome: &mut GenomeDesigner<FIQ>) {
        match self.requester.try_take_reply() {
            Ok(None) => {}
            Ok(Some(NeuralProcessingUnitResultant::ConnectomeEdit(_, Ok(ConnectomeEditResultantEnum::QueryLearnedSynapseCounts(reply))))) => {
                self.is_open = false;
                if !self.walk.take(&reply.0) {
                    genome.keep_learned_synapse_counts(core::mem::take(&mut self.walk));
                    self.is_wanted = false;
                }
            }
            Ok(Some(_)) | Err(_) => {
                (self.is_open, self.is_wanted) = (false, false);
                self.walk = LearnedSynapseCountsWalk::default();
                genome.learned_synapse_counts_not_read();
            }
        }
        if self.is_wanted && !self.is_open {
            let request = NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, self.walk.query().into());
            // A full queue is tried again at the next pass
            self.is_open = self.requester.try_start_request(request).is_ok();
        }
    }
}
