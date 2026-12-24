//! The block that waits to be added to the running brain

use crate::basis::brain_region::BrainRegionID;
use crate::data::genomes::designer::GenomeDesigner;
use crate::genome_worker::genome_server::requests::categories::genome::{AmalgamationHistoryEntry, AmalgamationPendingSummary};
// Named, as cortical areas have a clone call of their own
use crate::genome_worker::genome_server::requests::categories::region::{
    CreateCloneFeagiRequestMessage, CreateCloneFeagiRequestMessageError, CreateCloneFeagiRequestMessageResponse,
};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

type CloneError = CreateCloneFeagiRequestMessageError;

/// The history keeps the newest entries, as each holds the sizes of all ports of its block
const MAX_HISTORY_ENTRIES: usize = 100;

/// At most one waiting block, and what happened to the blocks since FEAGI started
pub(crate) struct Amalgamations {
    waiting: Option<AmalgamationPendingSummary>,
    history: Vec<AmalgamationHistoryEntry>,
}

impl Amalgamations {
    pub(crate) fn new() -> Self {
        Self {
            waiting: None,
            history: Vec::new(),
        }
    }

    pub(crate) fn waiting(&self) -> Option<&AmalgamationPendingSummary> {
        self.waiting.as_ref()
    }

    pub(crate) fn history(&self) -> &[AmalgamationHistoryEntry] {
        &self.history
    }

    /// Empties the waiting block without an entry in the history
    pub(crate) fn drop_waiting(&mut self) {
        self.waiting = None;
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(waiting) = self.waiting.take() {
            self.record(waiting, "cancelled");
        }
    }

    /// Lets the block wait in the place of any other
    pub(crate) fn queue(&mut self, summary: AmalgamationPendingSummary) {
        self.record(summary.clone(), "pending");
        self.waiting = Some(summary);
    }

    fn record(&mut self, summary: AmalgamationPendingSummary, status: &str) {
        let since_epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        if self.history.len() == MAX_HISTORY_ENTRIES {
            self.history.remove(0);
        }
        self.history.push(AmalgamationHistoryEntry {
            amalgamation_id: summary.amalgamation_id,
            genome_title: summary.genome_title,
            port_sizes: summary.port_sizes,
            status: status.to_string(),
            timestamp_ms: i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX),
        });
    }
}

/// Cuts a region out of the running brain and lets it wait
pub(crate) fn clone_region<FIQ: FeagiIndexQuantization>(
    designer: &GenomeDesigner<FIQ>,
    amalgamations: &mut Amalgamations,
    request: &CreateCloneFeagiRequestMessage,
) -> Result<CreateCloneFeagiRequestMessageResponse, CloneError> {
    let source = BrainRegionID::try_from_uuid_str(&request.source_region_id).map_err(|_| CloneError::RegionNotFound)?;
    if source == *designer.get_root_brain_region_id() {
        return Err(CloneError::RootRegionNotCloneable);
    }
    if amalgamations.waiting().is_some() {
        return Err(CloneError::AmalgamationAlreadyPending);
    }
    let block = designer.to_storage().into_region(&source).map_err(|_| CloneError::RegionNotFound)?;
    let summary = AmalgamationPendingSummary {
        amalgamation_id: BrainRegionID::new_now().to_uuid_string(),
        genome_title: request.region_name.trim().to_string(),
        port_sizes: block.port_sizes(),
    };
    let reply = CreateCloneFeagiRequestMessageResponse {
        message: "Region clone queued".to_string(),
        amalgamation_id: summary.amalgamation_id.clone(),
        port_sizes: summary.port_sizes.clone(),
    };
    amalgamations.queue(summary);
    Ok(reply)
}
