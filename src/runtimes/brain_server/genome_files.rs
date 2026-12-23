//! The file routes of genomes: the REST side of the genome manager's channel for them

use feagi_genome::genome_worker::genome_server::genome_file::{GenomeFileAnswer, GenomeFileError, GenomeFileRequest, GenomeFileRequester};
use feagi_genome::genome_worker::genome_server::genome_load::{GateState, GenomeGate};
use feagi_interop::transport::rest::server::file_routes::{FileBody, FileRefusal, FileResponse, FileRoute, RestFiles};

/// Longest body of a request that isn't a genome file
const MOST_BODY_BYTES: u32 = 1024 * 1024;
/// The requests the genome manager answers, which the gate looks at
const GENOME_MANAGER_PATHS: [&str; 7] = [
    "/v1/burst_engine",
    "/v1/connectome",
    "/v1/cortical_area",
    "/v1/cortical_mapping",
    "/v1/genome",
    "/v1/modulator",
    "/v1/morphology",
];
const REGION_PATH: &str = "/v1/region";
/// The type of a new genome file
const GENOME_CONTENT_TYPE: &str = "application/vnd.feagi.genome";
const JSON_CONTENT_TYPE: &str = "application/json";

/// What the file routes work with
#[derive(Clone)]
pub(crate) struct GenomeRoutes {
    genome_files: GenomeFileRequester,
    gate: &'static GenomeGate,
}

/// The file routes of the brain server
pub(crate) fn genome_rest_files(genome_files: GenomeFileRequester, gate: &'static GenomeGate) -> RestFiles<GenomeRoutes> {
    let small = FileBody::Taken {
        most: MOST_BODY_BYTES,
        most_by_start: None,
        length_required: false,
    };
    RestFiles {
        context: GenomeRoutes { genome_files, gate },
        routes: vec![
            FileRoute {
                method: "GET",
                path: "/v1/genome/download",
                body: FileBody::Ignored,
                handle: download,
            },
            FileRoute {
                method: "POST",
                path: "/v1/genome/save",
                body: small,
                handle: save,
            },
        ],
        gate: refuse_by_state,
        refused,
    }
}

/// Refuses what the state of the genome doesn't allow
fn refuse_by_state(routes: &GenomeRoutes, method: &str, path: &str) -> Option<FileResponse> {
    let is_of = |root: &str| {
        path.strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']))
    };
    if !GENOME_MANAGER_PATHS.iter().copied().chain([REGION_PATH]).any(is_of) {
        return None;
    }
    match routes.gate.look() {
        GateState::Running => None,
        GateState::Checking if method == "GET" => None,
        GateState::Checking | GateState::Replacing => Some(failure(GenomeFileError::GenomeLoading)),
        GateState::NoBrain => Some(failure(GenomeFileError::NoGenome)),
    }
}

fn download(routes: &GenomeRoutes, _query: &str, _body: Vec<u8>) -> FileResponse {
    match routes.genome_files.ask(GenomeFileRequest::Give) {
        GenomeFileAnswer::File(bytes) => FileResponse {
            status: 200,
            content_type: GENOME_CONTENT_TYPE,
            header: None,
            body: bytes,
        },
        GenomeFileAnswer::Failed(error) => failure(error),
        GenomeFileAnswer::Saved { .. } => failure(GenomeFileError::EngineGone),
    }
}

/// What `save` can be given. All of it may be left out
#[derive(Default, serde::Deserialize)]
struct SaveRequest {
    file_path: Option<String>,
    genome_title: Option<String>,
    genome_id: Option<String>,
}

#[derive(serde::Serialize)]
struct SaveReply {
    message: &'static str,
    file_path: String,
}

fn save(routes: &GenomeRoutes, _query: &str, body: Vec<u8>) -> FileResponse {
    let request = if body.is_empty() {
        Ok(SaveRequest::default())
    } else {
        serde_json::from_slice::<SaveRequest>(&body)
    };
    let Ok(SaveRequest {
        file_path,
        genome_title,
        genome_id,
    }) = request
    else {
        return FileResponse {
            status: 400,
            content_type: "text/plain; charset=utf-8",
            header: None,
            body: b"Request payload could not be parsed\r\n".to_vec(),
        };
    };
    match routes.genome_files.ask(GenomeFileRequest::Save {
        file_path,
        genome_title,
        genome_id,
    }) {
        GenomeFileAnswer::Saved { file_path } => json(
            200,
            &SaveReply {
                message: "Genome saved",
                file_path,
            },
        ),
        GenomeFileAnswer::Failed(error) => failure(error),
        GenomeFileAnswer::File(_) => failure(GenomeFileError::EngineGone),
    }
}

fn json(status: u16, reply: &impl serde::Serialize) -> FileResponse {
    // Only fails for what can't be written as JSON at all
    let body = serde_json::to_vec(reply).unwrap_or_default();
    FileResponse {
        status,
        content_type: JSON_CONTENT_TYPE,
        header: None,
        body,
    }
}

#[derive(serde::Serialize)]
struct ErrorReply<'a> {
    error: &'a str,
    message: &'a str,
}

fn error_reply(status: u16, error: &str, message: &str) -> FileResponse {
    json(status, &ErrorReply { error, message })
}

/// The status, name and sentence of every error
fn failure(error: GenomeFileError) -> FileResponse {
    let (status, name, message) = match error {
        GenomeFileError::EngineGone => (
            500,
            "EngineGone",
            "The engine doesn't answer any more, so there is no brain. Restart FEAGI",
        ),
        GenomeFileError::CannotSave => (
            500,
            "CannotSave",
            "A connection of the brain can't be written to a file. The brain keeps running. Please report this",
        ),
        GenomeFileError::CannotWriteFile => (
            500,
            "CannotWriteFile",
            "The file can't be written. Choose another folder. The brain is unchanged",
        ),
        GenomeFileError::FileNameNotAllowed => (400, "FileNameNotAllowed", "A genome file has to end in .genome. The brain is unchanged"),
        GenomeFileError::WouldOverwriteAnotherFile => (
            400,
            "WouldOverwriteAnotherFile",
            "The path holds something other than a new genome file, which is left as it is. Choose another name",
        ),
        GenomeFileError::NoDataFolder => (
            400,
            "NoDataFolder",
            "FEAGI has no data folder to save to. Name a path. The brain is unchanged",
        ),
        GenomeFileError::GenomeIdNotSupported => (
            400,
            "GenomeIdNotSupported",
            "A genome file holds no genome ID. Save without genome_id. Nothing was written",
        ),
        GenomeFileError::NoGenome => (409, "NoGenome", "There is no brain, as the last load failed. Load a genome"),
        GenomeFileError::GenomeLoading => (409, "GenomeLoading", "A genome is being loaded. Try again when it is done"),
    };
    error_reply(status, name, message)
}

fn refused(_routes: &GenomeRoutes, refusal: FileRefusal) -> FileResponse {
    match refusal {
        FileRefusal::LengthRequired => error_reply(
            411,
            "LengthRequired",
            "The length of the file has to be stated. Send Content-Length. The brain is unchanged",
        ),
        FileRefusal::TooLarge { limit } => error_reply(
            413,
            "FileTooLarge",
            &format!(
                "The file is larger than the limit of {} MB. The brain is unchanged",
                limit / (1024 * 1024)
            ),
        ),
        FileRefusal::FormNotSupported => error_reply(
            415,
            "FormNotSupported",
            "A form is not supported. Send the file itself as the body. The brain is unchanged",
        ),
    }
}
