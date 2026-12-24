//! Requests about the genome as a whole

use crate::basis::cortical_unit::{AreaCoding, Frames, Unit};
use crate::genome_worker::genome_server::change_log::{ChangeLog, MAX_ENTRIES};
use crate::genome_worker::genome_server::response_processing::change_apply::apply_change;
use crate::data::containers::brain_region::BrainRegionContainerUniversal;
use crate::data::genomes::designer::GenomeDesigner;
use crate::genome_worker::genome_server::requests::categories::genome::{
    CreateCloneFeagiRequestMessageResponse, ReadNameFeagiRequestMessageResponse,
};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use crate::genome_worker::genome_server::requests::unit_codes;
use crate::genome_worker::genome_server::response_processing::amalgamation::{place_waiting, Amalgamations};
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

pub(crate) async fn genome_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<GenomeRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    amalgamations: &mut Amalgamations<FIQ>,
) -> bool {
    responder
        .try_process_next(async |request: GenomeRequests| match &request {
            GenomeRequests::Nothing => GenomeResponses::Nothing,
            GenomeRequests::ReadChanges(m) => GenomeResponses::ReadChanges(changes_after(changes, m.since, m.limit)),
            GenomeRequests::CreateChangesApply(m) => GenomeResponses::CreateChangesApply(apply_change(graph, changes, m).await),
            GenomeRequests::ReadCorticalTemplate(_) => {
                let templates = unit_codes::sensors()
                    .chain(unit_codes::motors())
                    .map(|unit| (unit_codes::unit_key(unit).to_string(), template(unit)))
                    .collect();
                GenomeResponses::ReadCorticalTemplate(Ok(ReadCorticalTemplateFeagiRequestMessageResponse { templates }))
            }
            GenomeRequests::CreateTransform(_) => GenomeResponses::CreateTransform(Ok(CreateTransformFeagiRequestMessageResponse {
                message: "Genome transformation not yet implemented".to_string(),
            })),
            GenomeRequests::CreateMerge(_) => GenomeResponses::CreateMerge(Ok(CreateMergeFeagiRequestMessageResponse {
                message: "Genome merging not yet implemented".to_string(),
            })),
            GenomeRequests::ReadDiff(_) => GenomeResponses::ReadDiff(Ok(ReadDiffFeagiRequestMessageResponse { differences: Vec::new() })),
            GenomeRequests::CreateExportFormat(_) => GenomeResponses::CreateExportFormat(Ok(CreateExportFormatFeagiRequestMessageResponse {
                message: "Format export not yet implemented".to_string(),
            })),
            GenomeRequests::ReadCircuits(_) => GenomeResponses::ReadCircuits(Ok(ReadCircuitsFeagiRequestMessageResponse { circuits: Vec::new() })),
            GenomeRequests::CreateClone(_) => GenomeResponses::CreateClone(Ok(CreateCloneFeagiRequestMessageResponse {
                message: "Genome cloning not yet implemented".to_string(),
            })),
            GenomeRequests::CreateAppendFile(_) => GenomeResponses::CreateAppendFile(Ok(CreateAppendFileFeagiRequestMessageResponse {
                message: "Not yet implemented".to_string(),
            })),
            GenomeRequests::ReadName(_) => GenomeResponses::ReadName(Ok(ReadNameFeagiRequestMessageResponse {
                name: graph.get_root_brain_region().0.get_metadata().name.clone(),
            })),
            GenomeRequests::ReadAmalgamation(_) => GenomeResponses::ReadAmalgamation(Ok(ReadAmalgamationFeagiRequestMessageResponse {
                pending: amalgamations.waiting().cloned(),
            })),
            GenomeRequests::ReadAmalgamationHistory(_) => {
                GenomeResponses::ReadAmalgamationHistory(Ok(ReadAmalgamationHistoryFeagiRequestMessageResponse {
                    history: amalgamations.history().to_vec(),
                }))
            }
            GenomeRequests::CreateAmalgamationDestination(to) => {
                GenomeResponses::CreateAmalgamationDestination(place_waiting(graph, amalgamations, to).await)
            }
            GenomeRequests::DeleteAmalgamationCancellation(_) => {
                amalgamations.cancel();
                GenomeResponses::DeleteAmalgamationCancellation(Ok(DeleteAmalgamationCancellationFeagiRequestMessageResponse {
                    message: "Amalgamation cancelled".to_string(),
                }))
            }
            _ => GenomeRequestCategory::not_implemented_response(&request),
        })
        .await
        .is_ok()
}

fn changes_after(changes: &ChangeLog, since: u32, limit: Option<u32>) -> Result<ReadChangesFeagiRequestMessageResponse, ReadChangesFeagiRequestMessageError> {
    let limit = limit.unwrap_or(MAX_ENTRIES);
    if !(1..=MAX_ENTRIES).contains(&limit) {
        return Err(ReadChangesFeagiRequestMessageError::InvalidLimit);
    }
    let page = changes.since(since, limit);
    Ok(ReadChangesFeagiRequestMessageResponse {
        changes: page.changes,
        latest_sequence: page.latest_sequence,
        oldest_available_sequence: page.oldest_available_sequence,
        gap: page.gap,
        has_more: page.has_more,
    })
}

/// What a unit is, and every coding each of its areas can have
fn template(unit: Unit) -> CorticalTemplate {
    let definition = unit.definition();
    let (kind, direction) = match unit {
        Unit::Sensor(_) => ("sensory", "Sensory input"),
        Unit::Motor(_) => ("motor", "Motor output"),
    };
    let key = unit_codes::unit_key(unit);
    CorticalTemplate {
        r#type: kind.to_string(),
        friendly_name: definition.name.to_string(),
        // Without the letter that says if it is a sensor or a motor
        cortical_id_prefix: key.get(1..).unwrap_or_default().to_string(),
        number_of_cortical_areas: definition.areas.len() as u32,
        subunits: definition
            .areas
            .iter()
            .enumerate()
            .map(|(number, area)| {
                let subunit = CorticalTemplateSubunit {
                    relative_position: area.position,
                    channel_dimensions_default: area.size_default,
                    channel_dimensions_min: area.size_smallest,
                    channel_dimensions_max: area.size_largest,
                    supported_data_types: unit_codes::codings_of_area(unit, number).into_iter().map(data_type).collect(),
                };
                (number.to_string(), subunit)
            })
            .collect(),
        description: format!("{direction}: {}", definition.name),
    }
}

fn data_type(coding: AreaCoding) -> CorticalTemplateDataType {
    CorticalTemplateDataType {
        variant: unit_codes::variant_text(coding).to_string(),
        // The old core has true / false as absolute, though it has no frames
        frame_change_handling: unit_codes::frames_text(unit_codes::frames_of(coding).unwrap_or(Frames::Absolute)).to_string(),
        percentage_positioning: unit_codes::placement_of(coding).map(|placement| unit_codes::placement_text(placement).to_string()),
        config_value: unit_codes::coding_number(coding),
    }
}
