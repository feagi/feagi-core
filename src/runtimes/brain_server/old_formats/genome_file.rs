//! The file calls: the file itself as the reply of a download, a save without a body, and refusals by name

use super::{as_sent, OldCalls, OldFormats};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{
    LeftOut,
    CreateUploadBarebonesFeagiRequestMessage, CreateUploadEssentialFeagiRequestMessage, GenomeFileError, GenomeFilePathMatch,
    GenomeFileRequestCategory, GenomeFileRequests, GenomeFileResponses, GenomeLoadError,
};
use crate::feagi_interop::transport::rest::server::server_basis::{ReadError, Refusal, RestReply, SentRequest, WriteRefusal};
use serde::Serialize;

/// What a downloaded region is to be called, as the old FEAGI did
const REGION_FILE_NAME: &str = "feagi_region.genome";
/// The type of a genome file
const GENOME_CONTENT_TYPE: &str = "application/vnd.feagi.genome";
const GENOME_PLUS_CONTENT_TYPE: &str = "application/vnd.feagi.genomeplus";
const CONNECTOME_CONTENT_TYPE: &str = "application/vnd.feagi.connectome";
/// The header of a downloaded file that names what the brain holds and the file does not
const LEFT_OUT_HEADER: &str = "FEAGI-Left-Out";
const GENOME_ID_REFUSED: &str =
    r#"{"error":"GenomeIdNotSupported","message":"This way of saving isn't supported. Nothing was saved"}"#;

/// What the old interface sent with a save that a genome file has no place for
#[derive(serde::Deserialize)]
struct SaveAsSent {
    /// Of any type: what matters is that one was named
    genome_id: Option<serde::de::IgnoredAny>,
}

impl OldCalls for GenomeFileRequestCategory {
    fn read(call: GenomeFilePathMatch, mut sent: SentRequest<'_>) -> Result<GenomeFileRequests, ReadError<GenomeFileResponses>> {
        match call {
            GenomeFilePathMatch::CreateUploadBarebones(_) => Ok(CreateUploadBarebonesFeagiRequestMessage {}.into()),
            GenomeFilePathMatch::CreateUploadEssential(_) => Ok(CreateUploadEssentialFeagiRequestMessage {}.into()),
            call => {
                // All fields of a save may be left out, and so may its body
                sent.body = sent.body.or(Some(b"{}"));
                // The old interface saved under a genome ID. A genome file holds none
                if matches!(call, GenomeFilePathMatch::CreateSave(_)) && sent.body_as::<SaveAsSent>().is_some_and(|save| save.genome_id.is_some()) {
                    return Err(ReadError::Answered(400, GENOME_ID_REFUSED));
                }
                as_sent::<Self>(call, sent)
            }
        }
    }

    fn write(response: GenomeFileResponses) -> RestReply<GenomeFileResponses> {
        use GenomeFileResponses as R;
        let body = match &response {
            // The old interface answered an empty name where there is none
            R::ReadFileName(Ok(reply)) => {
                serde_json::to_string(&FileName { genome_file_name: reply.genome_file_name.as_deref().unwrap_or_default() })
            }
            R::CreateUploadBarebones(Ok(reply)) => {
                serde_json::to_string(&BuiltIn::new("barebones", reply.cortical_area_count, reply.brain_region_count))
            }
            R::CreateUploadEssential(Ok(reply)) => {
                serde_json::to_string(&BuiltIn::new("essential", reply.cortical_area_count, reply.brain_region_count))
            }
            _ => {
                return match response {
                    R::ReadDownload(Ok(reply)) => file(GENOME_CONTENT_TYPE, None, None, reply.bytes),
                    R::ReadDownloadShared(Ok(reply)) => file(GENOME_CONTENT_TYPE, None, None, reply.bytes),
                    R::ReadDownloadRegion(Ok(reply)) => file(GENOME_CONTENT_TYPE, Some(REGION_FILE_NAME), None, reply.bytes),
                    R::ReadDownloadGenomePlus(Ok(reply)) => file(GENOME_PLUS_CONTENT_TYPE, None, left_out_header(reply.left_out), reply.bytes),
                    R::ReadDownloadConnectome(Ok(reply)) => file(CONNECTOME_CONTENT_TYPE, None, left_out_header(reply.left_out), reply.bytes),
                    other => RestReply::AsMessage(other),
                }
            }
        };
        match body {
            Ok(body) => RestReply::Body(body),
            Err(_) => RestReply::AsMessage(response),
        }
    }
}

fn file<Response>(
    content_type: &'static str,
    file_name: Option<&'static str>,
    header: Option<(&'static str, String)>,
    bytes: Vec<u8>,
) -> RestReply<Response> {
    RestReply::File { content_type, file_name, header, bytes }
}

/// None if nothing is left out
fn left_out_header(left_out: LeftOut) -> Option<(&'static str, String)> {
    let LeftOut { learned_links, replay_patterns, run_state } = left_out;
    let flags = [(learned_links, "learned_links"), (replay_patterns, "replay_patterns"), (run_state, "run_state")];
    let names: Vec<&str> = flags.into_iter().filter_map(|(is_left_out, name)| is_left_out.then_some(name)).collect();
    (!names.is_empty()).then(|| (LEFT_OUT_HEADER, names.join(", ")))
}

#[derive(Serialize)]
struct FileName<'a> {
    genome_file_name: &'a str,
}

#[derive(Serialize)]
struct BuiltIn {
    success: bool,
    message: &'static str,
    cortical_area_count: u32,
    brain_region_count: u32,
    genome_id: &'static str,
    genome_title: &'static str,
}

impl BuiltIn {
    fn new(name: &'static str, cortical_area_count: u32, brain_region_count: u32) -> Self {
        Self { success: true, message: "Genome loaded", cortical_area_count, brain_region_count, genome_id: name, genome_title: name }
    }
}

/// The body of a refused file call: the name of the error and what to tell the user
#[derive(Serialize)]
struct FileRefusalBody<Name: Serialize> {
    error: Name,
    message: String,
}

pub(super) fn file_refusal(status: u16, error: impl Serialize, message: String) -> Refusal {
    match serde_json::to_string(&FileRefusalBody { error, message }) {
        Ok(body) => Refusal::Json { status, body },
        Err(_) => Refusal::AsMessage { status },
    }
}

impl WriteRefusal<GenomeLoadError> for OldFormats {
    fn write(error: &GenomeLoadError) -> Refusal {
        use GenomeLoadError as E;
        let (status, name) = match error {
            E::NoGenome => (409, "NoGenome"),
            E::GenomeLoading => (409, "GenomeLoading"),
            E::AmalgamationAlreadyPending => (400, "AmalgamationAlreadyPending"),
            E::NotAGenome => (400, "NotAGenome"),
            E::FileDamaged | E::AgentsDamaged(_) => (400, "FileDamaged"),
            E::UnsupportedVersion { .. } => (400, "UnsupportedVersion"),
            E::WrongIndexSize { .. } => (400, "WrongIndexSize"),
            E::IsAGenomePlus => (400, "IsAGenomePlus"),
            E::IsAConnectome => (400, "IsAConnectome"),
            E::GenomeWithoutCorticalAreas => (400, "GenomeWithoutCorticalAreas"),
            E::FileTooLarge => (413, "FileTooLarge"),
            E::BuiltInGenomeMissing => (400, "BuiltInGenomeMissing"),
            E::BrainTooLarge { .. } => (400, "BrainTooLarge"),
            E::BuildFailed { .. } => (500, "BuildFailed"),
            E::EngineGone => (500, "EngineGone"),
            E::NotImplemented => (501, "NotImplemented"),
        };
        file_refusal(status, name, error.to_string())
    }
}


impl WriteRefusal<GenomeFileError> for OldFormats {
    fn write(error: &GenomeFileError) -> Refusal {
        use GenomeFileError as E;
        let status = match error {
            E::EngineGone | E::EngineDamaged | E::CannotSave | E::CannotWriteFile | E::CannotReadBrain => 500,
            E::NoGenome | E::GenomeLoading => 409,
            E::NotImplemented => 501,
            E::RegionIdMissing | E::UnknownRegion | E::FileNameNotAllowed | E::WouldOverwriteAnotherFile | E::WouldOverwriteLearnedBrain | E::NoDataFolder => 400,
        };
        file_refusal(status, error, error.to_string())
    }
}
