//! Adding a block in two steps: it is cut out or sent and waits, then it is placed or cancelled

use super::region::region_entries;
use crate::basis::brain_region::BrainRegionID;
use crate::basis::error_words::{error_words, ErrorWords};
use crate::data::containers::brain_region::BrainRegionContainerUniversal;
use crate::data::containers::GenomeObjectCoordinate3D;
use crate::data::genomes::addition::{AdditionReport, AdditionRequest};
use crate::data::genomes::designer::{AddBlockError, GenomeDesigner};
use crate::data::genomes::storage::GenomeStorageLite;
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

/// The history keeps the newest entries, as each holds the sizes of all ports of its block
const MAX_HISTORY_ENTRIES: usize = 100;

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

    /// Lets the block wait in the place of any other. `region` is the one the amalgamation ID names
    pub(crate) fn queue(&mut self, summary: AmalgamationPendingSummary, region: BrainRegionID, block: GenomeStorageLite<FIQ>, from_this_brain: bool) {
        self.record(summary.clone(), "pending");
        self.waiting = Some(WaitingBlock {
            summary,
            region,
            block,
            from_this_brain,
        });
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
    amalgamations: &mut Amalgamations<FIQ>,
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
    let region = BrainRegionID::new_now();
    let summary = AmalgamationPendingSummary {
        amalgamation_id: region.to_uuid_string(),
        genome_title: request.region_name.trim().to_string(),
        port_sizes: block.port_sizes(),
    };
    let reply = CreateCloneFeagiRequestMessageResponse {
        message: "Region clone queued".to_string(),
        amalgamation_id: summary.amalgamation_id.clone(),
        port_sizes: summary.port_sizes.clone(),
    };
    amalgamations.queue(summary, region, block, true);
    Ok(reply)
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
    // The areas come out of a map, in no fixed order
    let mut skipped_existing_areas: Vec<String> = report.used_areas.iter().map(|id| id.to_base_64().to_string()).collect();
    skipped_existing_areas.sort_unstable();
    CreateAmalgamationDestinationFeagiRequestMessageResponse {
        message: "Amalgamation confirmed".to_string(),
        post_merge_brain_region_count: brain_regions.len() as u64,
        post_merge_cortical_area_total: designer.get_cortical_areas().len() as u64,
        brain_regions,
        skipped_existing_areas,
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
    }
}
