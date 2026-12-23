//! Adding a block in two steps: it is cut out and waits, then it is placed or cancelled

use super::region::region_entries;
use crate::basis::brain_region::BrainRegionID;
use crate::basis::error_words::{error_words, ErrorWords};
use crate::data::containers::brain_region::BrainRegionContainerUniversal;
use crate::data::containers::GenomeObjectCoordinate3D;
use crate::data::genomes::addition::{AdditionReport, AdditionRequest};
use crate::data::genomes::designer::{AddBlockError, GenomeDesigner};
use crate::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::genome_worker::genome_server::genome_file::{GenomeFileAnswer, GenomeFileError};
use crate::genome_worker::genome_server::genome_load::{check, BuiltInGenomes, GenomeLoadError, GenomeSource, LoaderInput};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
// Named, as cortical areas have a clone call of their own
use crate::genome_worker::genome_server::requests::categories::region::{
    CreateCloneFeagiRequestMessage, CreateCloneFeagiRequestMessageError, CreateCloneFeagiRequestMessageResponse,
};
use feagi_basis::feagi_warn;
use feagi_basis::observability::component;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

type PlaceError = CreateAmalgamationDestinationFeagiRequestMessageError;
type CloneError = CreateCloneFeagiRequestMessageError;

/// A block that waits to be placed
pub(crate) struct WaitingBlock<FIQ: FeagiIndexQuantization> {
    summary: AmalgamationPendingSummary,
    /// The region it becomes, whose ID is that of the amalgamation
    region: BrainRegionID,
    block: GenomeStorageLite<FIQ>,
    /// Cut from the running brain, so it uses the brain's modulators
    from_this_brain: bool,
}

/// At most one waiting block, and what happened to the blocks since FEAGI started
pub(crate) struct Amalgamations<FIQ: FeagiIndexQuantization> {
    waiting: Option<WaitingBlock<FIQ>>,
    history: Vec<AmalgamationHistoryEntry>,
}

impl<FIQ: FeagiIndexQuantization> Amalgamations<FIQ> {
    pub(crate) fn new() -> Self {
        Self {
            waiting: None,
            history: Vec::new(),
        }
    }

    pub(crate) fn waiting(&self) -> Option<&AmalgamationPendingSummary> {
        self.waiting.as_ref().map(|waiting| &waiting.summary)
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
            self.record(waiting.summary, "cancelled");
        }
    }

    /// Lets the block of a genome file wait, read and checked as for a load. The brain isn't touched
    pub(crate) fn queue_file(&mut self, source: GenomeSource, built_ins: &BuiltInGenomes) -> GenomeFileAnswer {
        if self.waiting.is_some() {
            return GenomeFileAnswer::Failed(GenomeFileError::AmalgamationPending);
        }
        let block = match check(LoaderInput::Source(source), built_ins).map(|checked| checked.genome) {
            Ok(GenomeStorageLiteOrFull::Lite(block)) => block,
            Ok(GenomeStorageLiteOrFull::Full(_)) => return GenomeFileAnswer::NotLoaded(GenomeLoadError::IsAGenomePlus),
            Err(error) => return GenomeFileAnswer::NotLoaded(error),
        };
        let title = block.get_root_brain_region().get_metadata().name.clone();
        let amalgamation_id = self.queue(block, title, false).amalgamation_id;
        GenomeFileAnswer::Queued { amalgamation_id }
    }

    /// Lets the block wait in the place of any other
    fn queue(&mut self, block: GenomeStorageLite<FIQ>, title: String, from_this_brain: bool) -> AmalgamationPendingSummary {
        let region = BrainRegionID::new_now();
        let summary = AmalgamationPendingSummary {
            amalgamation_id: region.to_uuid_string(),
            genome_title: title,
            circuit_size: block.circuit_size(),
        };
        self.record(summary.clone(), "pending");
        self.waiting = Some(WaitingBlock {
            summary: summary.clone(),
            region,
            block,
            from_this_brain,
        });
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
    amalgamations: &mut Amalgamations<FIQ>,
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
    let summary = amalgamations.queue(block, title.to_string(), true);
    Ok(CreateCloneFeagiRequestMessageResponse {
        message: "Region clone queued".to_string(),
        amalgamation_id: summary.amalgamation_id,
        circuit_size: summary.circuit_size,
    })
}

/// Places the waiting block. Once the ID matches, the block stops waiting, whether it could be placed or not
pub(crate) async fn place_waiting<FIQ: FeagiIndexQuantization>(
    designer: &mut GenomeDesigner<FIQ>,
    amalgamations: &mut Amalgamations<FIQ>,
    to: &CreateAmalgamationDestinationFeagiRequestMessage,
) -> Result<CreateAmalgamationDestinationFeagiRequestMessageResponse, PlaceError> {
    let expected = &amalgamations.waiting().ok_or(PlaceError::NoAmalgamationPending)?.amalgamation_id;
    if *expected != to.amalgamation_id {
        return Err(PlaceError::AmalgamationIdMismatch(error_words(format_args!(
            "Pending amalgamation_id mismatch: expected {expected}, got {}",
            to.amalgamation_id
        ))));
    }
    let waiting = amalgamations.waiting.take().ok_or(PlaceError::NoAmalgamationPending)?;
    let summary = waiting.summary.clone();
    let placed = add(designer, waiting, to).await;
    amalgamations.record(summary, if placed.is_ok() { "confirmed" } else { "cancelled" });
    Ok(reply(
        designer,
        placed.map_err(|(has_failed, words)| {
            if has_failed {
                PlaceError::Failed(words)
            } else {
                PlaceError::Refused(words)
            }
        })?,
    ))
}

/// An error says whether the block failed after it was confirmed, rather than being refused before anything was done
async fn add<FIQ: FeagiIndexQuantization>(
    designer: &mut GenomeDesigner<FIQ>,
    waiting: WaitingBlock<FIQ>,
    to: &CreateAmalgamationDestinationFeagiRequestMessage,
) -> Result<AdditionReport, (bool, ErrorWords)> {
    let parent_region = BrainRegionID::try_from_uuid_str(&to.brain_region_id).map_err(|_| {
        (
            false,
            error_words(format_args!("Brain region {} is not in this genome", to.brain_region_id)),
        )
    })?;
    let request = AdditionRequest {
        title: waiting.summary.genome_title,
        origin: GenomeObjectCoordinate3D::new_from_array([to.circuit_origin_x, to.circuit_origin_y, to.circuit_origin_z].map(i64::from)),
        parent_region,
        new_region: waiting.region,
        from_this_brain: waiting.from_this_brain,
    };
    let added = designer.add_block(waiting.block, &request).await;
    added.map_err(|error| {
        let has_failed = matches!(error, AddBlockError::Partly { .. } | AddBlockError::Undone(_)) || designer.is_engine_damaged();
        (has_failed, error_words(error))
    })
}

/// What was added, and every region as it is now
fn reply<FIQ: FeagiIndexQuantization>(
    designer: &GenomeDesigner<FIQ>,
    report: AdditionReport,
) -> CreateAmalgamationDestinationFeagiRequestMessageResponse {
    if !report.dropped_ports.is_empty() {
        feagi_warn!(
            component::GENOME,
            "Areas that are on a port list but were not added are no ports: {}",
            report.dropped_ports.join(", ")
        );
    }
    let brain_regions: Vec<_> = region_entries(designer)
        .into_iter()
        .map(|(region_id, region)| AmalgamationBrainRegion {
            region_id,
            title: region.title,
            description: String::new(),
            parent_region_id: region.parent_region_id,
            coordinate_2d: region.coordinate_2d.to_vec(),
            coordinate_3d: region.coordinate_3d.to_vec(),
            areas: region.areas.iter().map(|id| id.to_string()).collect(),
            regions: region.regions,
            inputs: region.inputs,
            outputs: region.outputs,
            designated_inputs: region.designated_inputs,
            designated_outputs: region.designated_outputs,
            port_encoding: region.port_encoding,
        })
        .collect();
    CreateAmalgamationDestinationFeagiRequestMessageResponse {
        message: "Amalgamation confirmed".to_string(),
        post_merge_brain_region_count: brain_regions.len() as u64,
        post_merge_cortical_area_total: designer.get_cortical_areas().len() as u64,
        brain_regions,
        skipped_existing_areas: report.used_areas.iter().map(|id| id.to_base_64().to_string()).collect(),
        imported_new_area_count: report.added_areas.len() as u64,
        guest_cortical_area_count: report.areas_of_block,
        guest_custom_memory_id_remap_count: report.new_area_ids.len() as u64,
        imported_cortical_mappings: report.connections_added,
        skipped_cortical_mappings: report.connections_left_out,
        imported_morphology_count: report.rules_added,
        skipped_morphology_existing_count: report.rules_already_there,
        created_sub_region_count: report.sub_regions,
        modulator_notices: report.notices,
        imported_modulator_count: report.modulators_added,
        imported_classifier_count: 0,
    }
}
