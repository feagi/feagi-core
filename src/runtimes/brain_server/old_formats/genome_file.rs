//! The genome file calls: the file itself as the reply of a download, a save without a body, and refusals by name

use super::{as_sent, OldCalls, OldFormats};
use feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{
    CreateUploadBarebonesFeagiRequestMessage, CreateUploadEssentialFeagiRequestMessage, CreateUploadFeagiRequestMessage,
    CreateUploadFileFeagiRequestMessage, GenomeFileError, GenomeFilePathMatch, GenomeFileRequestCategory, GenomeFileRequests,
    GenomeFileResponses, GenomeLoadError,
};
use feagi_genome::genome_worker::genome_load::ConversionSummary;
use feagi_interop::transport::rest::server::server_basis::{ReadError, Refusal, RestReply, SentRequest, WriteRefusal};
use serde::Serialize;

const TOO_LARGE: &str = r#"{"error":"FileTooLarge","message":"The file is larger than the limit of 64 MB. The brain is unchanged"}"#;
/// Longest genome of the old FEAGI
// Bytes of a file, not a quantity of the brain: fixed
const MAX_OLD_GENOME_BYTES: usize = 64 * 1024 * 1024;
/// The type of a genome file
const GENOME_CONTENT_TYPE: &str = "application/vnd.feagi.genome";
const GENOME_ID_REFUSED: &str =
    r#"{"error":"GenomeIdNotSupported","message":"A genome file holds no genome ID. Save without genome_id. Nothing was written"}"#;

/// What the old interface sent with a save that a genome file has no place for
#[derive(serde::Deserialize)]
struct SaveAsSent {
    /// Of any type: what matters is that one was named
    genome_id: Option<serde::de::IgnoredAny>,
}

impl OldCalls for GenomeFileRequestCategory {
    fn read(call: GenomeFilePathMatch, mut sent: SentRequest<'_>) -> Result<GenomeFileRequests, ReadError<GenomeFileResponses>> {
        // The body of an upload is the file itself
        let upload = || {
            let query = sent.query_as::<UploadQuery>().unwrap_or_default();
            let genome = sent.body.map(<[u8]>::to_vec).unwrap_or_default();
            (genome, query.file_name)
        };
        match call {
            GenomeFilePathMatch::CreateUpload(_) => {
                let (genome, file_name) = upload();
                Ok(CreateUploadFeagiRequestMessage::new(genome, file_name).into())
            }
            GenomeFilePathMatch::CreateUploadFile(_) => {
                let (genome, file_name) = upload();
                Ok(CreateUploadFileFeagiRequestMessage::new(genome, file_name).into())
            }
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
            R::CreateUpload(Ok(reply)) => serde_json::to_string(&Uploaded::new(
                reply.cortical_area_count,
                reply.brain_region_count,
                &reply.conversion,
            )),
            R::CreateUploadFile(Ok(reply)) => serde_json::to_string(&Uploaded::new(
                reply.cortical_area_count,
                reply.brain_region_count,
                &reply.conversion,
            )),
            R::CreateUploadBarebones(Ok(reply)) => {
                serde_json::to_string(&BuiltIn::new("barebones", reply.cortical_area_count, reply.brain_region_count))
            }
            R::CreateUploadEssential(Ok(reply)) => {
                serde_json::to_string(&BuiltIn::new("essential", reply.cortical_area_count, reply.brain_region_count))
            }
            _ => {
                return match response {
                    R::ReadDownload(Ok(reply)) => RestReply::File { content_type: GENOME_CONTENT_TYPE, bytes: reply.bytes },
                    other => RestReply::AsMessage(other),
                }
            }
        };
        match body {
            Ok(body) => RestReply::Body(body),
            Err(_) => RestReply::AsMessage(response),
        }
    }

    fn body_limit(call: &GenomeFilePathMatch) -> Option<(usize, &'static str)> {
        match call {
            // A genome of the old FEAGI may be longer than a genome file, which is checked once it is known which it is
            GenomeFilePathMatch::CreateUpload(_) | GenomeFilePathMatch::CreateUploadFile(_) => Some((MAX_OLD_GENOME_BYTES, TOO_LARGE)),
            _ => None,
        }
    }
}

/// What the query of an upload may say
#[derive(Default, serde::Deserialize)]
struct UploadQuery {
    file_name: Option<String>,
}

#[derive(Serialize)]
struct Uploaded<'a> {
    success: bool,
    message: &'static str,
    cortical_area_count: u32,
    brain_region_count: u32,
    /// Empty for a new genome file
    conversion: &'a Option<ConversionSummary>,
}

impl<'a> Uploaded<'a> {
    fn new(cortical_area_count: u32, brain_region_count: u32, conversion: &'a Option<ConversionSummary>) -> Self {
        Self { success: true, message: "Genome loaded", cortical_area_count, brain_region_count, conversion }
    }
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

fn file_refusal(status: u16, error: impl Serialize, message: String) -> Refusal {
    match serde_json::to_string(&FileRefusalBody { error, message }) {
        Ok(body) => Refusal::Json { status, body },
        Err(_) => Refusal::AsMessage { status },
    }
}

impl WriteRefusal<GenomeLoadError> for OldFormats {
    fn write(error: &GenomeLoadError) -> Refusal {
        use GenomeLoadError as E;
        let (status, name) = match error {
            E::NotAGenome => (400, "NotAGenome"),
            E::FileDamaged => (400, "FileDamaged"),
            E::UnsupportedVersion { .. } => (400, "UnsupportedVersion"),
            E::WrongIndexSize { .. } => (400, "WrongIndexSize"),
            E::IsAGenomePlus => (400, "IsAGenomePlus"),
            E::GenomeWithoutCorticalAreas => (400, "GenomeWithoutCorticalAreas"),
            E::FileTooLarge => (413, "FileTooLarge"),
            E::BuiltInGenomeMissing => (400, "BuiltInGenomeMissing"),
            E::OldGenomeInvalid { .. } => (400, "OldGenomeInvalid"),
            E::OldGenomesNotSupported => (400, "OldGenomesNotSupported"),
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
            E::EngineGone | E::CannotSave | E::CannotWriteFile => 500,
            E::NoGenome | E::GenomeLoading => 409,
            E::NotImplemented => 501,
            E::FileNameNotAllowed | E::WouldOverwriteAnotherFile | E::NoDataFolder => 400,
        };
        file_refusal(status, error, error.to_string())
    }
}
