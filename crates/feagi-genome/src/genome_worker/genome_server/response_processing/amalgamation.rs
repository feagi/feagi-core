//! The block that waits to be added to the running brain

use crate::basis::brain_region::BrainRegionID;
use crate::data::containers::brain_region::BrainRegionContainerUniversal;
use crate::data::genomes::designer::GenomeDesigner;
use crate::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::genome_worker::genome_server::genome_file::{GenomeFileAnswer, GenomeFileError};
use crate::genome_worker::genome_server::genome_load::{check, BuiltInGenomes, GenomeLoadError, GenomeSource, LoaderInput};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
// Named, as cortical areas have a clone call of their own
use crate::genome_worker::genome_server::requests::categories::region::{
    CreateCloneFeagiRequestMessage, CreateCloneFeagiRequestMessageError, CreateCloneFeagiRequestMessageResponse,
};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

type CloneError = CreateCloneFeagiRequestMessageError;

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

    /// Lets the block of a genome file wait, read and checked as for a load. The brain isn't touched
    pub(crate) fn queue_file<FIQ: FeagiIndexQuantization>(&mut self, source: GenomeSource, built_ins: &BuiltInGenomes) -> GenomeFileAnswer {
        if self.waiting.is_some() {
            return GenomeFileAnswer::Failed(GenomeFileError::AmalgamationPending);
        }
        let block = match check::<FIQ>(LoaderInput::Source(source), built_ins).map(|checked| checked.genome) {
            Ok(GenomeStorageLiteOrFull::Lite(block)) => block,
            Ok(GenomeStorageLiteOrFull::Full(_)) => return GenomeFileAnswer::NotLoaded(GenomeLoadError::IsAGenomePlus),
            Err(error) => return GenomeFileAnswer::NotLoaded(error),
        };
        let title = block.get_root_brain_region().get_metadata().name.clone();
        let amalgamation_id = self.queue(&block, title).amalgamation_id;
        GenomeFileAnswer::Queued { amalgamation_id }
    }

    /// Lets the block wait in the place of any other
    fn queue<FIQ: FeagiIndexQuantization>(&mut self, block: &GenomeStorageLite<FIQ>, title: String) -> AmalgamationPendingSummary {
        let summary = AmalgamationPendingSummary {
            amalgamation_id: BrainRegionID::new_now().to_uuid_string(),
            genome_title: title,
            circuit_size: block.circuit_size(),
        };
        self.record(summary.clone(), "pending");
        self.waiting = Some(summary.clone());
        summary
    }

    fn record(&mut self, summary: AmalgamationPendingSummary, status: &str) {
        let since_epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        self.history.push(AmalgamationHistoryEntry {
            amalgamation_id: summary.amalgamation_id,
            genome_title: summary.genome_title,
            circuit_size: summary.circuit_size,
            status: status.to_string(),
            timestamp_ms: i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX),
        });
    }
}

/// The first of two names a request may give, without blanks at its ends. None if it is empty
fn given<'a>(first: &'a Option<String>, second: &'a Option<String>) -> Option<&'a str> {
    first.as_deref().or(second.as_deref()).map(str::trim).filter(|value| !value.is_empty())
}

/// Cuts a region out of the running brain and lets it wait
pub(crate) fn clone_region<FIQ: FeagiIndexQuantization>(
    designer: &GenomeDesigner<FIQ>,
    amalgamations: &mut Amalgamations,
    body: &CreateCloneFeagiRequestMessage,
) -> Result<CreateCloneFeagiRequestMessageResponse, CloneError> {
    let source = given(&body.source_region_id, &body.region_id).ok_or(CloneError::SourceRegionRequired)?;
    let title = given(&body.region_name, &body.title).ok_or(CloneError::RegionNameRequired)?;
    let source = BrainRegionID::try_from_uuid_str(source).map_err(|_| CloneError::RegionNotFound)?;
    if source == *designer.get_root_brain_region_id() {
        return Err(CloneError::RootRegionNotCloneable);
    }
    if !designer.inner_brain_regions.contains_key(&source) {
        return Err(CloneError::RegionNotFound);
    }
    if amalgamations.waiting().is_some() {
        return Err(CloneError::AmalgamationAlreadyPending);
    }
    let block = designer.to_storage().into_region(&source).map_err(|_| CloneError::RegionNotFound)?;
    let summary = amalgamations.queue(&block, title.to_string());
    Ok(CreateCloneFeagiRequestMessageResponse {
        message: "Region clone queued".to_string(),
        amalgamation_id: summary.amalgamation_id,
        circuit_size: summary.circuit_size,
    })
}
