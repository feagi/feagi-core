//! The other forms of a body that the old interface took. A body not in the old form is read as the message says

use super::{area_words, as_sent, replies, OldCalls};
use feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CorticalAreaIdList, CorticalAreaPathMatch, CorticalAreaRequestCategory, CorticalAreaRequests, CorticalAreaResponses,
    CreateMultiCorticalAreaPropertiesFeagiRequestMessage, DeleteMultiCorticalAreaFeagiRequestMessage,
};
use feagi_genome::genome_worker::genome_server::requests::categories::neuroplasticity::{
    EditQueueDepthFeagiRequestMessage, NeuroplasticityPathMatch, NeuroplasticityRequestCategory, NeuroplasticityRequests, NeuroplasticityResponses,
};
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::{
    EditRenameFeagiRequestMessage, MorphologyPathMatch, MorphologyRequestCategory, MorphologyRequests, MorphologyResponses,
};
use feagi_interop::transport::rest::server::server_basis::{ReadError, RestReply, SentRequest};
use serde::{Deserialize, Deserializer};

impl OldCalls for CorticalAreaRequestCategory {
    fn read(call: CorticalAreaPathMatch, sent: SentRequest<'_>) -> Result<CorticalAreaRequests, ReadError<CorticalAreaResponses>> {
        // A bare list of IDs
        match (&call, sent.body_as::<Vec<CorticalIdentifierBase64>>()) {
            (CorticalAreaPathMatch::DeleteMultiCorticalArea(_), Some(cortical_ids)) => {
                Ok(DeleteMultiCorticalAreaFeagiRequestMessage::new(cortical_ids).into())
            }
            (CorticalAreaPathMatch::CreateMultiCorticalAreaProperties(_), Some(cortical_id_list)) => {
                Ok(CreateMultiCorticalAreaPropertiesFeagiRequestMessage::new(CorticalAreaIdList { cortical_id_list }).into())
            }
            _ => as_sent::<Self>(call, sent).map(area_words::in_request),
        }
    }

    fn write(response: CorticalAreaResponses) -> RestReply<CorticalAreaResponses> {
        replies::cortical_area(response)
    }
}

impl OldCalls for NeuroplasticityRequestCategory {
    fn read(call: NeuroplasticityPathMatch, sent: SentRequest<'_>) -> Result<NeuroplasticityRequests, ReadError<NeuroplasticityResponses>> {
        // A bare number
        match (&call, sent.body_as::<i32>()) {
            (NeuroplasticityPathMatch::EditQueueDepth(_), Some(depth)) => Ok(EditQueueDepthFeagiRequestMessage::new(depth).into()),
            _ => as_sent::<Self>(call, sent),
        }
    }

    fn write(response: NeuroplasticityResponses) -> RestReply<NeuroplasticityResponses> {
        replies::neuroplasticity(response)
    }
}

/// A rename, each name under its old field or the message's, which goes first
#[derive(Deserialize)]
struct OldRename {
    #[serde(default, deserialize_with = "given")]
    old_morphology_id: Option<String>,
    #[serde(default, deserialize_with = "given")]
    old_morphology_name: Option<String>,
    #[serde(default, deserialize_with = "given")]
    new_morphology_id: Option<String>,
    #[serde(default, deserialize_with = "given")]
    new_morphology_name: Option<String>,
}

/// A name that is there has to be a text, not null
fn given<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

impl OldCalls for MorphologyRequestCategory {
    fn read(call: MorphologyPathMatch, sent: SentRequest<'_>) -> Result<MorphologyRequests, ReadError<MorphologyResponses>> {
        if matches!(call, MorphologyPathMatch::EditRename(_)) {
            if let Some(names) = sent.body_as::<OldRename>() {
                let old = names.old_morphology_id.or(names.old_morphology_name);
                let new = names.new_morphology_id.or(names.new_morphology_name);
                if let (Some(old), Some(new)) = (old, new) {
                    return Ok(EditRenameFeagiRequestMessage::new(old, new).into());
                }
            }
        }
        as_sent::<Self>(call, sent)
    }

    fn write(response: MorphologyResponses) -> RestReply<MorphologyResponses> {
        replies::morphology(response)
    }
}
