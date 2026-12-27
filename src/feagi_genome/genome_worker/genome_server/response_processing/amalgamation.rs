//! Adding a block in two steps: it is cut out or sent and waits, then it is placed or cancelled

use super::region::region_entries;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::error_words::{error_words, ErrorWords};
use crate::feagi_genome::data::containers::brain_region::BrainRegionContainerUniversal;
use crate::feagi_genome::data::containers::GenomeObjectCoordinate3D;
use crate::feagi_genome::data::genomes::addition::{AdditionError, AdditionReport, AdditionRequest};
use crate::feagi_genome::data::genomes::designer::{AddBlockError, GenomeConnectomeEditError, GenomeDesigner};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLite;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
// Named, as cortical areas have a clone call of their own
use crate::feagi_genome::genome_worker::genome_server::requests::categories::region::{
    CreateCloneFeagiRequestMessage, CreateCloneFeagiRequestMessageError, CreateCloneFeagiRequestMessageResponse,
};
use crate::basis::feagi_warn;
use crate::basis::observability::component;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

type PlaceError = CreateAmalgamationDestinationFeagiRequestMessageError;
type CloneError = CreateCloneFeagiRequestMessageError;

const OTHER_WAITS: &str = "Another circuit is waiting now, not the one you chose. The brain is unchanged. Add or cancel that one, then choose yours again";
const NO_PARENT: &str = "The circuit you want to add this to doesn't exist. Add this circuit again and choose another place. The brain is unchanged";
const ALREADY_THERE: &str = "This circuit is already in the brain. The brain is unchanged";
const OUT_OF_RANGE: &str = "The circuit doesn't fit at this position. Add it again at another position. The brain is unchanged";
const TOO_LARGE: &str = "The brain would be too large with this circuit. The brain is unchanged";
const REWARD: &str = "With this circuit the brain could learn to reward itself, so it can't be added. The brain is unchanged";
const UNFIT: &str = "This circuit can't be added to this brain. The brain is unchanged. The FEAGI log has the reason";
const TAKEN_OUT: &str = "The circuit could not be added. The brain is unchanged. The log has the reason";
const PARTLY: &str = "The circuit was only partly added, and the brain may be paused. Load the brain again. The FEAGI log has the reason";
const NOT_STARTED: &str = "The circuit was added, but the brain is not running and doesn't control the body. Save the brain, then restart FEAGI. The FEAGI log has the reason";

/// The history keeps the newest entries, as each holds the sizes of all ports of its block
const MAX_HISTORY_ENTRIES: usize = 100;

/// A block that waits to be placed
pub(in crate::feagi_genome) struct WaitingBlock<FIQ: FeagiIndexQuantization> {
    summary: AmalgamationPendingSummary,
    /// The region it becomes, whose ID is that of the amalgamation
    region: BrainRegionID,
    block: GenomeStorageLite<FIQ>,
    /// Cut from the running brain, so it uses the brain's modulators
    from_this_brain: bool,
}

/// At most one waiting block, and what happened to the blocks since FEAGI started
pub(in crate::feagi_genome) struct Amalgamations<FIQ: FeagiIndexQuantization> {
    waiting: Option<WaitingBlock<FIQ>>,
    history: Vec<AmalgamationHistoryEntry>,
}

impl<FIQ: FeagiIndexQuantization> Amalgamations<FIQ> {
    pub(in crate::feagi_genome) fn new() -> Self {
        Self {
            waiting: None,
            history: Vec::new(),
        }
    }

    pub(in crate::feagi_genome) fn waiting(&self) -> Option<&AmalgamationPendingSummary> {
        self.waiting.as_ref().map(|waiting| &waiting.summary)
    }

    pub(in crate::feagi_genome) fn history(&self) -> &[AmalgamationHistoryEntry] {
        &self.history
    }

    /// Empties the waiting block without an entry in the history
    pub(in crate::feagi_genome) fn drop_waiting(&mut self) {
        self.waiting = None;
    }

    pub(in crate::feagi_genome) fn cancel(&mut self) {
        if let Some(waiting) = self.waiting.take() {
            self.record(waiting.summary, "cancelled");
        }
    }

    /// Lets the block wait in the place of any other. `region` is the one the amalgamation ID names
    pub(in crate::feagi_genome) fn queue(&mut self, summary: AmalgamationPendingSummary, region: BrainRegionID, block: GenomeStorageLite<FIQ>, from_this_brain: bool) {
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
pub(in crate::feagi_genome) fn clone_region<FIQ: FeagiIndexQuantization>(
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
pub(in crate::feagi_genome) async fn place_waiting<FIQ: FeagiIndexQuantization>(
    designer: &mut GenomeDesigner<FIQ>,
    amalgamations: &mut Amalgamations<FIQ>,
    to: &CreateAmalgamationDestinationFeagiRequestMessage,
) -> Result<CreateAmalgamationDestinationFeagiRequestMessageResponse, PlaceError> {
    let expected = &amalgamations.waiting().ok_or(PlaceError::NoAmalgamationPending)?.amalgamation_id;
    if *expected != to.amalgamation_id {
        feagi_warn!(component::GENOME, "The waiting block is {expected}, and {} was asked for", to.amalgamation_id);
        return Err(PlaceError::AmalgamationIdMismatch(words(OTHER_WAITS)));
    }
    let waiting = amalgamations.waiting.take().ok_or(PlaceError::NoAmalgamationPending)?;
    let summary = waiting.summary.clone();
    let placed = add(designer, waiting, to).await;
    amalgamations.record(summary, if placed.is_ok() { "confirmed" } else { "cancelled" });
    Ok(reply(designer, placed?))
}

async fn add<FIQ: FeagiIndexQuantization>(
    designer: &mut GenomeDesigner<FIQ>,
    waiting: WaitingBlock<FIQ>,
    to: &CreateAmalgamationDestinationFeagiRequestMessage,
) -> Result<AdditionReport, PlaceError> {
    let parent_region = BrainRegionID::try_from_uuid_str(&to.brain_region_id).map_err(|_| {
        feagi_warn!(component::GENOME, "The block was not added: {} is no brain region ID", to.brain_region_id);
        PlaceError::Refused(words(NO_PARENT))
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
        feagi_warn!(component::GENOME, "The block was not added as asked. {error}");
        let has_failed = matches!(error, AddBlockError::Partly { .. } | AddBlockError::Undone(_) | AddBlockError::NotResumed(_))
            || designer.is_engine_damaged();
        let kind = if has_failed { PlaceError::Failed } else { PlaceError::Refused };
        kind(refusal_words(&error))
    })
}

/// What a user is told. What was refused, with its IDs, is in the log
fn refusal_words<FIQ: FeagiIndexQuantization>(error: &AddBlockError<FIQ>) -> ErrorWords {
    words(match error {
        AddBlockError::Block(AdditionError::UnknownParent(_)) => NO_PARENT,
        AddBlockError::Block(AdditionError::RegionIdTaken(_)) => ALREADY_THERE,
        AddBlockError::Block(AdditionError::PositionOutOfRange(_)) => OUT_OF_RANGE,
        AddBlockError::Block(AdditionError::TooManyAreas | AdditionError::TooManyNeurons) => TOO_LARGE,
        AddBlockError::LearningIntoRewardDriver(_) => REWARD,
        AddBlockError::Undone(_) => TAKEN_OUT,
        AddBlockError::Partly { .. } => PARTLY,
        // Found before anything changed: a damaged engine, or more modulators or lists than the engine holds
        AddBlockError::Connectome(GenomeConnectomeEditError::EngineDamaged) => TAKEN_OUT,
        AddBlockError::Block(_) | AddBlockError::Driver(_) | AddBlockError::Connectome(_) => UNFIT,
        AddBlockError::NotResumed(_) => NOT_STARTED,
    })
}

fn words(text: &str) -> ErrorWords {
    error_words(format_args!("{text}"))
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
            description: region.description,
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
        guest_cortical_area_count: report.areas_of_block as u64,
        guest_custom_memory_id_remap_count: report.new_area_ids.len() as u64,
        imported_cortical_mappings: report.connections_added as u64,
        skipped_cortical_mappings: report.connections_left_out as u64,
        imported_morphology_count: report.rules_added as u64,
        skipped_morphology_existing_count: report.rules_already_there as u64,
        created_sub_region_count: report.sub_regions,
        modulator_notices: report.notices,
        imported_modulator_count: report.modulators_added,
    }
}
