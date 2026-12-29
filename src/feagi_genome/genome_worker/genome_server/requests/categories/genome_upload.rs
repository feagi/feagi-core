//! Loading a brain from an uploaded genome file, and letting one wait to be added to the running brain

use crate::feagi_genome::genome_worker::genome_file_worker::{Loaded, NotLoaded, Sent, Upload, UploadCalls};
use crate::feagi_genome::genome_worker::genome_load::GenomeSource;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{GenomeLoadError, LeftOut};
use core::convert::Infallible;
use crate::basis::feagi_basis_proc_common::define_request_message_category;

define_request_message_category! {
    category_name: "GenomeUpload",
    base_path: "v1/genome",
    category_description: "Loading a brain from an uploaded file",
    create: {
        "AmalgamationByPayload": {
            path: "amalgamation_by_payload",
            description: "Let a genome file wait, to be added to the running brain as a block",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file",
            },
            response: {
                message: String,
                amalgamation_id: String, "ID of the block that waits",
            },
            error: GenomeLoadError,
        },
        "AmalgamationByUpload": {
            path: "amalgamation_by_upload",
            description: "The same. The file is the body",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file",
            },
            response: {
                message: String,
                amalgamation_id: String, "ID of the block that waits",
            },
            error: GenomeLoadError,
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
            error: GenomeLoadError,
        },
        "Upload": {
            path: "upload",
            description: "Load a brain in place of the running one",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file",
                file_name: Option<String>, "What the sender calls the file",
                scope: Option<String>, "Where the brain is loaded, any text such as the ID of an experiment. Agents registered somewhere else are forgotten",
            },
            response: {
                cortical_area_count: u32,
                brain_region_count: u32,
                agents_forgotten: u32, "Agents registered in another scope than the one given",
                left_out: LeftOut, "What the loaded brain lacks because the file doesn't hold it. learned_links: Connections that memory areas learned. replay_patterns: Data needed to play memories back. Both are listed when the file may lack them. run_state: Neuron charges and recent firing, listed only for a connectome file",
            },
            error: GenomeLoadError,
        },
        "UploadFile": {
            path: "upload/file",
            description: "The same. The file is the body",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file",
                file_name: Option<String>, "What the sender calls the file",
                scope: Option<String>, "Where the brain is loaded, any text such as the ID of an experiment. Agents registered somewhere else are forgotten",
            },
            response: {
                cortical_area_count: u32,
                brain_region_count: u32,
                agents_forgotten: u32, "Agents registered in another scope than the one given",
                left_out: LeftOut, "What the loaded brain lacks because the file doesn't hold it. learned_links: Connections that memory areas learned. replay_patterns: Data needed to play memories back. Both are listed when the file may lack them. run_state: Neuron charges and recent firing, listed only for a connectome file",
            },
            error: GenomeLoadError,
        },
    },
}

/// Which built-in brain to add
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BuiltInName {
    #[serde(rename = "barebones")]
    Barebones,
    #[serde(rename = "essential")]
    Essential,
}

impl From<BuiltInName> for GenomeSource {
    fn from(built_in: BuiltInName) -> Self {
        match built_in {
            BuiltInName::Barebones => Self::Barebones,
            BuiltInName::Essential => Self::Essential,
        }
    }
}

/// The message of every call that lets a block wait
pub const AMALGAMATION_QUEUED: &str = "The circuit is waiting to be added";

/// The upload calls, which take a genome file as it is
pub struct GenomeFileUploads;

/// Which of the two calls that load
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

fn load_error(not_loaded: NotLoaded<Infallible>) -> GenomeLoadError {
    match not_loaded {
        NotLoaded::Upload(never) => match never {},
        NotLoaded::Load(error) => error,
    }
}

impl UploadCalls for GenomeFileUploads {
    type Category = GenomeUploadRequestCategory;
    type Call = UploadCall;
    type AddCall = AddCall;
    type Report = ();
    type Refusal = Infallible;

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

    // What is not a genome file is refused by the load
    fn to_genome_file(bytes: Vec<u8>) -> Result<(Vec<u8>, ()), Infallible> {
        Ok((bytes, ()))
    }

    fn reply(call: UploadCall, result: Result<(Loaded, ()), NotLoaded<Infallible>>) -> GenomeUploadResponses {
        let result = result.map(|(loaded, ())| loaded).map_err(load_error);
        match call {
            UploadCall::Upload => GenomeUploadResponses::CreateUpload(result.map(|loaded| CreateUploadFeagiRequestMessageResponse {
                cortical_area_count: loaded.cortical_area_count,
                brain_region_count: loaded.brain_region_count,
                agents_forgotten: loaded.agents_forgotten,
                left_out: loaded.left_out,
            })),
            UploadCall::UploadFile => {
                GenomeUploadResponses::CreateUploadFile(result.map(|loaded| CreateUploadFileFeagiRequestMessageResponse {
                    cortical_area_count: loaded.cortical_area_count,
                    brain_region_count: loaded.brain_region_count,
                    agents_forgotten: loaded.agents_forgotten,
                    left_out: loaded.left_out,
                }))
            }
        }
    }

    fn reply_added(call: AddCall, result: Result<(String, Option<()>), NotLoaded<Infallible>>) -> GenomeUploadResponses {
        let result = result.map(|(amalgamation_id, _)| amalgamation_id).map_err(load_error);
        use GenomeUploadResponses as R;
        let message = AMALGAMATION_QUEUED.to_string();
        match call {
            AddCall::ByPayload => R::CreateAmalgamationByPayload(
                result.map(|amalgamation_id| CreateAmalgamationByPayloadFeagiRequestMessageResponse { message, amalgamation_id }),
            ),
            AddCall::ByUpload => R::CreateAmalgamationByUpload(
                result.map(|amalgamation_id| CreateAmalgamationByUploadFeagiRequestMessageResponse { message, amalgamation_id }),
            ),
            AddCall::ByFilename => R::CreateAmalgamationByFilename(
                result.map(|amalgamation_id| CreateAmalgamationByFilenameFeagiRequestMessageResponse { message, amalgamation_id }),
            ),
        }
    }
}
