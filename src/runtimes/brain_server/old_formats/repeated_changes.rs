//! An entry of the change history as programs of the old interface send it back to be repeated. It may be from an older FEAGI, so what
//! it says in the old words is turned into the current ones here, before the genome gets it

use crate::basis::feagi_basis_proc_common::define_request_message_category;
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::feagi_genome::genome_worker::genome_server::change_log::{ChangeSnapshot, GenomeChangeID, GenomeChangeOperation as Operation};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::CorticalAreaInfo;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome::{
    ApplyChangeError, ChangeApplyStatus, CreateChangesApplyFeagiRequestMessage as GenomeChangesApply, GenomeRequestCategory,
};
use crate::feagi_interop::transport::rest::server::server_basis::{ReadError, SentRequest};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::area_edits::{to_repeat, CorticalAreas, OldOwnChanges};
use super::old_rule_names::{take_old_name, take_old_names, take_old_names_of_rename, Rules};
use super::OldCalls;

/// The requester of the genome's calls about the genome as a whole
pub(crate) type Genome = FeagiCategoryRequester<GenomeRequestCategory, FeagiRequestResponseChannelsAllocBackend>;

define_request_message_category! {
    category_name: "RepeatedChange",
    base_path: "v1/genome",
    category_description: "Repeating the changes of another brain as the old interface did",
    create: {
        "ChangesApply": {
            path: "changes/apply",
            description: "Repeat an entry of another brain's change history in this brain, under the same IDs",
            alloc_only: true,
            payload: {
                change_id: GenomeChangeID,
                group_id: GenomeChangeID,
                time: SystemTime,
                operation: SentOperation,
                after: Option<ChangeSnapshot>,
            },
            response: {
                status: ChangeApplyStatus,
                sequence: Option<u32>,
            },
            error: ApplyChangeError,
        },
    },
}

//region The body

/// What was done, with an edit of an area as the old interface may have written it
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)]
pub enum SentOperation {
    AreaUpdate {
        kind: AreaUpdate,
        cortical_id: CorticalIdentifierBase64,
        changes: OldOwnChanges,
    },
    /// Also an edit of an area that can't be read as an old one. The genome refuses what it doesn't know in it
    Other(Operation),
}

/// The `kind` of the edit of an area
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum AreaUpdate {
    #[serde(rename = "update_cortical_area")]
    UpdateCorticalArea,
}

/// An entry of the list, sent back to be repeated. Its other fields, and who made it, are not read
#[derive(Deserialize)]
struct SentChange {
    change_id: String,
    group_id: String,
    timestamp_ms: u64,
    operation: SentOperation,
    after: Option<SentAfter>,
}

/// Only the settings of made areas are read back
#[derive(Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)]
enum SentAfter {
    Area(CorticalAreaInfo),
    Areas(BTreeMap<String, CorticalAreaInfo>),
    Other(IgnoredAny),
}

fn message(change: SentChange) -> Option<CreateChangesApplyFeagiRequestMessage> {
    let after = match change.after {
        Some(SentAfter::Area(area)) => Some(ChangeSnapshot::Area(area)),
        Some(SentAfter::Areas(areas)) => Some(ChangeSnapshot::Areas(areas)),
        Some(SentAfter::Other(_)) | None => None,
    };
    Some(CreateChangesApplyFeagiRequestMessage::new(
        GenomeChangeID::try_from_uuid_str(&change.change_id).ok()?,
        GenomeChangeID::try_from_uuid_str(&change.group_id).ok()?,
        UNIX_EPOCH.checked_add(Duration::from_millis(change.timestamp_ms))?,
        change.operation,
        after,
    ))
}

impl OldCalls for RepeatedChangeRequestCategory {
    fn read(_call: RepeatedChangePathMatch, sent: SentRequest<'_>) -> Result<RepeatedChangeRequests, ReadError<RepeatedChangeResponses>> {
        sent.body_as().and_then(message).map(Into::into).ok_or(ReadError::Unreadable)
    }
}

//endregion

//region Answering

/// Sends a change on to the genome in its words, and gives its answer. None if the genome's worker is gone
pub(super) async fn answer_change(
    genome: &mut Genome,
    areas: &mut CorticalAreas,
    rules: &mut Rules,
    request: RepeatedChangeRequests,
) -> Option<RepeatedChangeResponses> {
    let RepeatedChangeRequests::CreateChangesApply(sent) = request else {
        return Some(RepeatedChangeResponses::Nothing);
    };
    let operation = match sent.operation {
        SentOperation::AreaUpdate { cortical_id, changes, .. } => Operation::UpdateCorticalArea {
            cortical_id,
            changes: to_repeat(areas, cortical_id, changes).await,
        },
        SentOperation::Other(mut operation) => {
            take_old_rule_names(rules, areas, &mut operation).await;
            operation
        }
    };
    let message = GenomeChangesApply::new(sent.change_id, sent.group_id, sent.time, operation, sent.after);
    let reply = genome.request(message).await.ok()?;
    Some(RepeatedChangeResponses::CreateChangesApply(reply.map(|made| CreateChangesApplyFeagiRequestMessageResponse {
        status: made.status,
        sequence: made.sequence,
    })))
}

async fn take_old_rule_names(rules: &mut Rules, areas: &mut CorticalAreas, operation: &mut Operation) {
    match operation {
        Operation::UpdateCorticalMapping {
            src_area_id,
            dst_area_id,
            mapping_data,
            ..
        } => take_old_names(rules, areas, [src_area_id, dst_area_id], mapping_data).await,
        Operation::CreateMorphology { morphology_id, .. }
        | Operation::UpdateMorphology { morphology_id, .. }
        | Operation::DeleteMorphology { morphology_id } => _ = take_old_name(rules, morphology_id).await,
        Operation::RenameMorphology { old_id, new_id } => take_old_names_of_rename(rules, old_id, new_id).await,
        _ => {}
    }
}

//endregion
