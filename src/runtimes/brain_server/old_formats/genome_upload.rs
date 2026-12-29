//! The calls that upload a brain. The old interface took a genome of the old FEAGI there too, so their category is here,
//! with what only such a genome needs: the numbers of its conversion, and why it failed

use crate::runtimes::brain_server::rest_refusals::{BrainRefusals, FILES_BUSY};
use crate::basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use crate::feagi_interop::transport::rest::server::server_basis::RestRefusals;
use super::form::{file_of_form, is_form};
use super::genome_file::file_refusal;
use super::old_genomes::convert;
use super::{OldCalls, OldFormats};
use crate::basis::feagi_basis_proc_common::define_request_message_category;
use crate::basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;
use crate::feagi_genome::data::genomes::file::GENOME_FILE_MARKER;
use crate::feagi_genome::genome_worker::genome_file_worker::{Loaded, NotLoaded, Sent, Upload, UploadCalls};
use crate::feagi_genome::genome_worker::genome_load::{GenomeSource, MAX_GENOME_FILE_BYTES};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_upload::{BuiltInName, AMALGAMATION_QUEUED};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{GenomeLoadError, LeftOut};
use crate::feagi_interop::transport::rest::server::server_basis::{ReadError, Refusal, RestReply, SentRequest, WriteRefusal};
use serde::Serialize;

const TOO_LARGE: &str = r#"{"error":"FileTooLarge","message":"The file is larger than the limit of 64 MB. The brain is unchanged"}"#;
/// Longest genome of the old FEAGI
// Bytes of a file, not a quantity of the brain: fixed
const MAX_OLD_GENOME_BYTES: usize = 64 * 1024 * 1024;
/// Longest that a web form adds around its one file: two boundaries and the headers of the part
// Bytes of a web form, not a quantity of the brain: fixed
const MAX_FORM_ENVELOPE_BYTES: usize = 4 * 1024;

/// The file of a call that takes a web form. Its length is checked here, as the body limit leaves room for the form
fn sent_file<'a>(content_type: Option<&str>, body: &'a [u8]) -> Result<&'a [u8], UploadError> {
    let file = match content_type {
        Some(value) if is_form(content_type) => file_of_form(value, body)?,
        _ => body,
    };
    if file.len() > MAX_GENOME_FILE_BYTES {
        return Err(UploadError::Load(GenomeLoadError::FileTooLarge));
    }
    Ok(file)
}

/// What was converted of a genome of the old FEAGI and what was left out, in numbers
// Counts of what an old genome file holds, which no index level of this brain bounds: fixed, in the types of the
// converter's report
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConversionSummary {
    pub areas_converted: u32,
    pub areas_total: u32,
    pub connections_converted: u32,
    pub connections_total: u32,
    /// Each reason something was left out for, with how often
    pub left_out: std::collections::BTreeMap<String, u64>,
    /// The old FEAGI would have replaced the rules of the file with its own
    pub core_rules_replaced: bool,
}

/// The step of the converter that gave up
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum ConversionStep {
    #[error("upgrade")]
    Upgrade,
    #[error("build")]
    Build,
    #[error("write")]
    Write,
}

/// Why an upload was not loaded
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum UploadError {
    #[error(transparent)]
    Load(GenomeLoadError),
    #[error("This file is from the old FEAGI and could not be converted. Open it in the old FEAGI and save it again. The brain is unchanged")]
    OldGenomeInvalid { step: ConversionStep },
    #[error("This FEAGI can't load files from the old FEAGI. The brain is unchanged")]
    OldGenomesNotSupported,
    #[error("An upload must hold one brain file and nothing else. The brain is unchanged")]
    FormNotSupported,
    #[error("The upload was damaged or cut off. Send the file again. The brain is unchanged")]
    FormBroken,
}

impl FeagiMessageError for UploadError {
    const NOT_IMPLEMENTED: Self = Self::Load(GenomeLoadError::NotImplemented);
}

define_request_message_category! {
    category_name: "GenomeUpload",
    base_path: "v1/genome",
    category_description: "Loading a brain from an uploaded file",
    create: {
        "AmalgamationByPayload": {
            path: "amalgamation_by_payload",
            description: "Let a genome wait, to be added to the running brain as a block",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file, or a genome of the old FEAGI",
            },
            response: {
                message: String,
                amalgamation_id: String, "ID of the block that waits",
                conversion: Option<ConversionSummary>, "What was converted of a genome of the old FEAGI",
            },
            error: UploadError,
        },
        "AmalgamationByUpload": {
            path: "amalgamation_by_upload",
            description: "The same. The file is the body, or the only field of a form, named `file`",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file, or a genome of the old FEAGI",
            },
            response: {
                message: String,
                amalgamation_id: String, "ID of the block that waits",
                conversion: Option<ConversionSummary>, "What was converted of a genome of the old FEAGI",
            },
            error: UploadError,
        },
        "AmalgamationByFilename": {
            path: "amalgamation_by_filename",
            description: "Let a built-in brain wait, to be added to the running brain as a block",
            alloc_only: true,
            payload: {
                built_in: BuiltInName, "barebones or essential",
            },
            response: {
                message: String,
                amalgamation_id: String, "ID of the block that waits",
            },
            error: UploadError,
        },
        "Upload": {
            path: "upload",
            description: "Load a brain in place of the running one",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file, or a genome of the old FEAGI",
                file_name: Option<String>, "What the sender calls the file",
                scope: Option<String>, "Where the brain is loaded. Agents registered somewhere else are forgotten",
            },
            response: {
                cortical_area_count: u32,
                brain_region_count: u32,
                agents_forgotten: u32, "Agents registered in another scope than the one given",
                left_out: LeftOut, "What the loaded brain lacks because the file doesn't hold it. learned_links: Connections that memory areas learned. replay_patterns: Data needed to play memories back. Both are listed when the file may lack them. run_state: Neuron charges and recent firing, listed only for a connectome file",
                conversion: Option<ConversionSummary>, "What was converted of a genome of the old FEAGI",
            },
            error: UploadError,
        },
        "UploadFile": {
            path: "upload/file",
            description: "Load a brain in place of the running one. The file is the body, or the only field of a form, named `file`",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file, or a genome of the old FEAGI",
                file_name: Option<String>, "What the sender calls the file",
                scope: Option<String>, "Where the brain is loaded. Agents registered somewhere else are forgotten",
            },
            response: {
                cortical_area_count: u32,
                brain_region_count: u32,
                agents_forgotten: u32, "Agents registered in another scope than the one given",
                left_out: LeftOut, "What the loaded brain lacks because the file doesn't hold it. learned_links: Connections that memory areas learned. replay_patterns: Data needed to play memories back. Both are listed when the file may lack them. run_state: Neuron charges and recent firing, listed only for a connectome file",
                conversion: Option<ConversionSummary>, "What was converted of a genome of the old FEAGI",
            },
            error: UploadError,
        },
    },
}

/// The upload calls as the old interface had them
pub struct OldUploads;

/// Which of the two calls
pub enum UploadCall {
    Upload,
    UploadFile,
}

/// Which of the calls that add a block
pub enum AddCall {
    ByPayload,
    ByUpload,
    ByFilename,
}

impl UploadCalls for OldUploads {
    type Category = GenomeUploadRequestCategory;
    type Call = UploadCall;
    type AddCall = AddCall;
    /// Only a genome of the old FEAGI has one
    type Report = Option<ConversionSummary>;
    type Refusal = UploadError;

    fn take(request: GenomeUploadRequests) -> Option<Sent<UploadCall, AddCall>> {
        use GenomeUploadRequests as R;
        Some(match request {
            R::CreateUpload(sent) => Sent::Load(UploadCall::Upload, Upload { bytes: sent.genome, file_name: sent.file_name, scope: sent.scope }),
            R::CreateUploadFile(sent) => Sent::Load(UploadCall::UploadFile, Upload { bytes: sent.genome, file_name: sent.file_name, scope: sent.scope }),
            R::CreateAmalgamationByPayload(sent) => Sent::Add(AddCall::ByPayload, GenomeSource::Upload(sent.genome)),
            R::CreateAmalgamationByUpload(sent) => Sent::Add(AddCall::ByUpload, GenomeSource::Upload(sent.genome)),
            R::CreateAmalgamationByFilename(sent) => Sent::Add(AddCall::ByFilename, sent.built_in.into()),
            R::Nothing => return None,
        })
    }

    fn to_genome_file(bytes: Vec<u8>) -> Result<(Vec<u8>, Option<ConversionSummary>), UploadError> {
        if bytes.starts_with(&GENOME_FILE_MARKER) {
            return Ok((bytes, None));
        }
        convert(&bytes).map(|(file, summary)| (file, Some(summary)))
    }

    fn reply(call: UploadCall, result: Result<(Loaded, Option<ConversionSummary>), NotLoaded<UploadError>>) -> GenomeUploadResponses {
        let result = result.map_err(|not_loaded| match not_loaded {
            NotLoaded::Upload(error) => error,
            NotLoaded::Load(error) => UploadError::Load(error),
        });
        match call {
            UploadCall::Upload => GenomeUploadResponses::CreateUpload(result.map(|(loaded, conversion)| CreateUploadFeagiRequestMessageResponse {
                cortical_area_count: loaded.cortical_area_count,
                brain_region_count: loaded.brain_region_count,
                agents_forgotten: loaded.agents_forgotten,
                left_out: loaded.left_out,
                conversion,
            })),
            UploadCall::UploadFile => {
                GenomeUploadResponses::CreateUploadFile(result.map(|(loaded, conversion)| CreateUploadFileFeagiRequestMessageResponse {
                    cortical_area_count: loaded.cortical_area_count,
                    brain_region_count: loaded.brain_region_count,
                    agents_forgotten: loaded.agents_forgotten,
                    left_out: loaded.left_out,
                    conversion,
                }))
            }
        }
    }

    fn reply_added(call: AddCall, result: Result<(String, Option<Option<ConversionSummary>>), NotLoaded<UploadError>>) -> GenomeUploadResponses {
        let result = result.map_err(|not_loaded| match not_loaded {
            NotLoaded::Upload(error) => error,
            NotLoaded::Load(error) => UploadError::Load(error),
        });
        use GenomeUploadResponses as R;
        let message = AMALGAMATION_QUEUED.to_string();
        match call {
            AddCall::ByPayload => R::CreateAmalgamationByPayload(result.map(|(amalgamation_id, report)| {
                CreateAmalgamationByPayloadFeagiRequestMessageResponse { message, amalgamation_id, conversion: report.flatten() }
            })),
            AddCall::ByUpload => R::CreateAmalgamationByUpload(result.map(|(amalgamation_id, report)| {
                CreateAmalgamationByUploadFeagiRequestMessageResponse { message, amalgamation_id, conversion: report.flatten() }
            })),
            AddCall::ByFilename => R::CreateAmalgamationByFilename(
                result.map(|(amalgamation_id, _)| CreateAmalgamationByFilenameFeagiRequestMessageResponse { message, amalgamation_id }),
            ),
        }
    }
}

impl OldCalls for GenomeUploadRequestCategory {
    fn read(call: GenomeUploadPathMatch, sent: SentRequest<'_>) -> Result<GenomeUploadRequests, ReadError<GenomeUploadResponses>> {
        // The body of an upload is the file itself, and for `upload/file` also a web form, as the old FEAGI takes
        // it from Studio and the Brain Visualizer
        let body = sent.body.unwrap_or_default();
        let query = || sent.query_as::<UploadQuery>().unwrap_or_default();
        match call {
            GenomeUploadPathMatch::CreateAmalgamationByPayload(_) => {
                Ok(CreateAmalgamationByPayloadFeagiRequestMessage::new(body.to_vec()).into())
            }
            GenomeUploadPathMatch::CreateAmalgamationByUpload(_) => {
                let file = sent_file(sent.content_type, body)
                    .map_err(|error| ReadError::Refused(GenomeUploadResponses::CreateAmalgamationByUpload(Err(error))))?;
                Ok(CreateAmalgamationByUploadFeagiRequestMessage::new(file.to_vec()).into())
            }
            GenomeUploadPathMatch::CreateAmalgamationByFilename(_) => {
                let named = sent.body_as::<NamedBrain>().ok_or(ReadError::Unreadable)?;
                let built_in = match named.file_name.or(named.filename).or(named.genome_file_name).as_deref() {
                    Some("barebones") => BuiltInName::Barebones,
                    Some("essential") => BuiltInName::Essential,
                    _ => {
                        let error = UploadError::Load(GenomeLoadError::BuiltInGenomeMissing);
                        return Err(ReadError::Refused(GenomeUploadResponses::CreateAmalgamationByFilename(Err(error))));
                    }
                };
                Ok(CreateAmalgamationByFilenameFeagiRequestMessage::new(built_in).into())
            }
            GenomeUploadPathMatch::CreateUpload(_) if is_form(sent.content_type) => {
                Err(ReadError::Refused(GenomeUploadResponses::CreateUpload(Err(UploadError::FormNotSupported))))
            }
            GenomeUploadPathMatch::CreateUpload(_) => {
                let UploadQuery { file_name, scope } = query();
                Ok(CreateUploadFeagiRequestMessage::new(body.to_vec(), file_name, scope).into())
            }
            GenomeUploadPathMatch::CreateUploadFile(_) => {
                let file = sent_file(sent.content_type, body)
                    .map_err(|error| ReadError::Refused(GenomeUploadResponses::CreateUploadFile(Err(error))))?;
                let UploadQuery { file_name, scope } = query();
                Ok(CreateUploadFileFeagiRequestMessage::new(file.to_vec(), file_name, scope).into())
            }
        }
    }

    fn write(response: GenomeUploadResponses) -> RestReply<GenomeUploadResponses> {
        use GenomeUploadResponses as R;
        let body = match &response {
            R::CreateUpload(Ok(reply)) => serde_json::to_string(&Uploaded::new(
                reply.cortical_area_count,
                reply.brain_region_count,
                &reply.conversion,
                reply.agents_forgotten,
                reply.left_out,
            )),
            R::CreateUploadFile(Ok(reply)) => serde_json::to_string(&Uploaded::new(
                reply.cortical_area_count,
                reply.brain_region_count,
                &reply.conversion,
                reply.agents_forgotten,
                reply.left_out,
            )),
            _ => return RestReply::AsMessage(response),
        };
        match body {
            Ok(body) => RestReply::Body(body),
            Err(_) => RestReply::AsMessage(response),
        }
    }

    fn body_limit(call: &GenomeUploadPathMatch) -> Option<(usize, &'static str)> {
        match call {
            GenomeUploadPathMatch::CreateAmalgamationByFilename(_) => None,
            // Room for the form around the file, which is checked once it is out of the form
            GenomeUploadPathMatch::CreateAmalgamationByUpload(_) | GenomeUploadPathMatch::CreateUploadFile(_) => {
                Some((MAX_OLD_GENOME_BYTES + MAX_FORM_ENVELOPE_BYTES, TOO_LARGE))
            }
            // The limit of a genome of the old FEAGI. That of a genome file is checked once it is known which it is
            _ => Some((MAX_OLD_GENOME_BYTES, TOO_LARGE)),
        }
    }
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

fn nothing_left_out(left_out: &LeftOut) -> bool {
    *left_out == LeftOut::default()
}

/// The names the old FEAGI takes for which built-in brain to add
#[derive(serde::Deserialize)]
struct NamedBrain {
    file_name: Option<String>,
    filename: Option<String>,
    genome_file_name: Option<String>,
}

/// What the query of an upload may say
#[derive(Default, serde::Deserialize)]
struct UploadQuery {
    file_name: Option<String>,
    scope: Option<String>,
}

#[derive(Serialize)]
struct Uploaded<'a> {
    success: bool,
    message: &'static str,
    cortical_area_count: u32,
    brain_region_count: u32,
    /// Empty for a new genome file
    conversion: &'a Option<ConversionSummary>,
    /// Agents dropped for another scope. The old interface had no such field
    #[serde(skip_serializing_if = "is_zero")]
    agents_forgotten: u32,
    /// Only for a file with what a brain learned. The old interface had no such field
    #[serde(skip_serializing_if = "nothing_left_out")]
    left_out: LeftOut,
}

impl<'a> Uploaded<'a> {
    fn new(cortical_area_count: u32, brain_region_count: u32, conversion: &'a Option<ConversionSummary>, agents_forgotten: u32, left_out: LeftOut) -> Self {
        Self { success: true, message: "Genome loaded", cortical_area_count, brain_region_count, conversion, agents_forgotten, left_out }
    }
}

impl WriteRefusal<UploadError> for OldFormats {
    fn write(error: &UploadError) -> Refusal {
        match error {
            UploadError::Load(load) => <OldFormats as WriteRefusal<GenomeLoadError>>::write(load),
            UploadError::OldGenomeInvalid { .. } => file_refusal(400, "OldGenomeInvalid", error.to_string()),
            UploadError::OldGenomesNotSupported => file_refusal(400, "OldGenomesNotSupported", error.to_string()),
            UploadError::FormNotSupported => file_refusal(415, "FormNotSupported", error.to_string()),
            UploadError::FormBroken => file_refusal(400, "FormBroken", error.to_string()),
        }
    }
}

// An upload that loads brings a brain, so it passes in every state
impl RestRefusals<GenomeUploadRequestCategory> for BrainRefusals {
    // A block is added to a running brain
    fn refuse(&self, method: FeagiMessageEnum, request: &GenomeUploadRequests) -> Option<(u16, &'static str)> {
        match request {
            GenomeUploadRequests::CreateAmalgamationByPayload(_)
            | GenomeUploadRequests::CreateAmalgamationByUpload(_)
            | GenomeUploadRequests::CreateAmalgamationByFilename(_) => self.without_brain(method),
            GenomeUploadRequests::CreateUpload(_) | GenomeUploadRequests::CreateUploadFile(_) | GenomeUploadRequests::Nothing => None,
        }
    }

    // A file can take as long as the disk does
    fn when_crowded(&self) -> Option<(u16, &'static str)> {
        Some((503, FILES_BUSY))
    }
}
