//! The file routes of genomes: the REST side of the genome manager's channel for them

use crate::runtimes::brain_server::genome_old::{convert, ConversionError, ConversionReport, ConversionSummary};
use feagi_genome::basis::brain_region::BrainRegionID;
use feagi_genome::data::genomes::file::GENOME_FILE_MARKER;
use feagi_genome::genome_worker::genome_server::genome_file::{GenomeFileAnswer, GenomeFileError, GenomeFileRequest, GenomeFileRequester};
use feagi_genome::genome_worker::genome_server::genome_load::{
    GateState, GenomeGate, GenomeLoadError, GenomeLoaded, GenomeSource, MOST_GENOME_FILE_BYTES,
};
use feagi_interop::transport::rest::server::file_routes::{query_value, FileBody, FileRefusal, FileResponse, FileRoute, RestFiles};

/// Longest body of a request that isn't a genome file
const MOST_BODY_BYTES: u32 = 1024 * 1024;
/// Longest genome of the old FEAGI
const MOST_OLD_GENOME_BYTES: u32 = 64 * 1024 * 1024;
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
const UPLOAD_PATH: &str = "/v1/genome/upload";
/// The type of a new genome file
const GENOME_CONTENT_TYPE: &str = "application/vnd.feagi.genome";
const JSON_CONTENT_TYPE: &str = "application/json";
/// What a downloaded region is to be called
const REGION_FILE_HEADER: (&str, &str) = ("Content-Disposition", "attachment; filename=\"feagi_region.genome\"");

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
        takes_form: false,
    };
    let genome = FileBody::Taken {
        most: MOST_OLD_GENOME_BYTES,
        most_by_start: Some((&GENOME_FILE_MARKER, MOST_GENOME_FILE_BYTES)),
        length_required: true,
        takes_form: false,
    };
    // As the old FEAGI takes it, from Studio and the Brain Visualizer
    let genome_or_form = FileBody::Taken {
        most: MOST_OLD_GENOME_BYTES,
        most_by_start: Some((&GENOME_FILE_MARKER, MOST_GENOME_FILE_BYTES)),
        length_required: true,
        takes_form: true,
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
                method: "GET",
                path: "/v1/genome/download_region",
                body: FileBody::Ignored,
                handle: download_region,
            },
            FileRoute {
                method: "POST",
                path: "/v1/genome/save",
                body: small,
                handle: save,
            },
            FileRoute {
                method: "POST",
                path: "/v1/genome/upload",
                body: genome,
                handle: upload,
            },
            FileRoute {
                method: "POST",
                path: "/v1/genome/upload/file",
                body: genome_or_form,
                handle: upload,
            },
            FileRoute {
                method: "POST",
                path: "/v1/genome/upload/barebones",
                body: FileBody::Ignored,
                handle: barebones,
            },
            FileRoute {
                method: "POST",
                path: "/v1/genome/upload/essential",
                body: FileBody::Ignored,
                handle: essential,
            },
            FileRoute {
                method: "POST",
                path: "/v1/genome/amalgamation_by_payload",
                body: genome,
                handle: queue_body,
            },
            FileRoute {
                method: "POST",
                path: "/v1/genome/amalgamation_by_upload",
                body: genome_or_form,
                handle: queue_body,
            },
            FileRoute {
                method: "POST",
                path: "/v1/genome/amalgamation_by_filename",
                body: small,
                handle: queue_named,
            },
        ],
        gate: refuse_by_state,
        refused,
    }
}

/// Refuses what the state of the genome doesn't allow. Uploads always pass, as the genome manager answers them in every state
fn refuse_by_state(routes: &GenomeRoutes, method: &str, path: &str) -> Option<FileResponse> {
    let is_of = |root: &str| {
        path.strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']))
    };
    if is_of(UPLOAD_PATH) || !GENOME_MANAGER_PATHS.iter().copied().chain([REGION_PATH]).any(is_of) {
        return None;
    }
    match routes.gate.look() {
        GateState::Running => None,
        GateState::Checking if method == "GET" => None,
        GateState::Checking | GateState::Replacing => Some(failure(GenomeFileError::GenomeLoading)),
        GateState::NoBrain => Some(failure(GenomeFileError::NoGenome)),
    }
}

fn upload(routes: &GenomeRoutes, query: &str, body: Vec<u8>) -> FileResponse {
    let ReadBody { file, conversion, report } = match read_body(body) {
        Ok(read) => read,
        Err(refusal) => return refusal,
    };
    let loaded = match load(routes, GenomeSource::Bytes(file), query) {
        Ok(loaded) => loaded,
        Err(refusal) => return refusal,
    };
    json(
        200,
        &UploadReply {
            success: true,
            message: "Genome loaded",
            cortical_area_count: loaded.cortical_areas,
            brain_region_count: loaded.brain_regions,
            conversion,
            report: report.filter(|_| query_value(query, "report").is_some_and(|report| report == "full")),
        },
    )
}

/// A sent genome as the bytes of a genome file, with what its conversion gave if it was an old one
struct ReadBody {
    file: Vec<u8>,
    conversion: Option<ConversionSummary>,
    report: Option<ConversionReport>,
}

fn read_body(body: Vec<u8>) -> Result<ReadBody, FileResponse> {
    if body.starts_with(&GENOME_FILE_MARKER) {
        return Ok(ReadBody {
            file: body,
            conversion: None,
            report: None,
        });
    }
    let converted = convert(&body).map_err(conversion_failure)?;
    Ok(ReadBody {
        file: converted.file,
        conversion: Some(converted.summary),
        report: Some(converted.report),
    })
}

/// Queues the block that is the body
fn queue_body(routes: &GenomeRoutes, _query: &str, body: Vec<u8>) -> FileResponse {
    match read_body(body) {
        Ok(read) => queue(routes, GenomeSource::Bytes(read.file)),
        Err(refusal) => refusal,
    }
}

/// The first of these that is given names the genome
#[derive(serde::Deserialize)]
struct NamedRequest {
    file_name: Option<String>,
    filename: Option<String>,
    genome_file_name: Option<String>,
}

/// Queues a genome that is part of the program
fn queue_named(routes: &GenomeRoutes, _query: &str, body: Vec<u8>) -> FileResponse {
    let Ok(request) = serde_json::from_slice::<NamedRequest>(&body) else {
        return unreadable();
    };
    let Some(name) = request.file_name.or(request.filename).or(request.genome_file_name) else {
        return error_reply(400, "FileNameRequired", "file_name required");
    };
    match name.as_str() {
        "barebones" => queue(routes, GenomeSource::Barebones),
        "essential" => queue(routes, GenomeSource::Essential),
        other => error_reply(
            400,
            "UnsupportedFileName",
            &format!("Unsupported file_name '{other}'. Use /v1/genome/amalgamation_by_payload for arbitrary genomes."),
        ),
    }
}

#[derive(serde::Serialize)]
struct QueuedReply {
    message: &'static str,
    amalgamation_id: String,
}

fn queue(routes: &GenomeRoutes, source: GenomeSource) -> FileResponse {
    match routes.genome_files.ask(GenomeFileRequest::Queue { source }) {
        GenomeFileAnswer::Queued { amalgamation_id } => json(
            200,
            &QueuedReply {
                message: "Amalgamation queued",
                amalgamation_id,
            },
        ),
        GenomeFileAnswer::NotLoaded(error) => load_failure(error),
        GenomeFileAnswer::Failed(error) => failure(error),
        GenomeFileAnswer::File(_) | GenomeFileAnswer::Saved { .. } | GenomeFileAnswer::Loaded(_) => failure(GenomeFileError::EngineGone),
    }
}

fn barebones(routes: &GenomeRoutes, query: &str, _body: Vec<u8>) -> FileResponse {
    load_built_in(routes, query, GenomeSource::Barebones, "barebones")
}

fn essential(routes: &GenomeRoutes, query: &str, _body: Vec<u8>) -> FileResponse {
    load_built_in(routes, query, GenomeSource::Essential, "essential")
}

fn load_built_in(routes: &GenomeRoutes, query: &str, source: GenomeSource, name: &'static str) -> FileResponse {
    match load(routes, source, query) {
        Ok(loaded) => json(
            200,
            &BuiltInReply {
                success: true,
                message: "Genome loaded",
                cortical_area_count: loaded.cortical_areas,
                brain_region_count: loaded.brain_regions,
                genome_id: name,
                genome_title: name,
            },
        ),
        Err(refusal) => refusal,
    }
}

fn load(routes: &GenomeRoutes, source: GenomeSource, query: &str) -> Result<GenomeLoaded, FileResponse> {
    let file_name = query_value(query, "file_name");
    match routes.genome_files.ask(GenomeFileRequest::Load { source, file_name }) {
        GenomeFileAnswer::Loaded(loaded) => Ok(loaded),
        GenomeFileAnswer::NotLoaded(error) => Err(load_failure(error)),
        GenomeFileAnswer::Failed(error) => Err(failure(error)),
        GenomeFileAnswer::File(_) | GenomeFileAnswer::Saved { .. } | GenomeFileAnswer::Queued { .. } => Err(failure(GenomeFileError::EngineGone)),
    }
}

#[derive(serde::Serialize)]
struct UploadReply {
    success: bool,
    message: &'static str,
    cortical_area_count: u32,
    brain_region_count: u32,
    /// Empty for a new genome file
    conversion: Option<ConversionSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<ConversionReport>,
}

#[derive(serde::Serialize)]
struct BuiltInReply {
    success: bool,
    message: &'static str,
    cortical_area_count: u32,
    brain_region_count: u32,
    genome_id: &'static str,
    genome_title: &'static str,
}

fn download(routes: &GenomeRoutes, _query: &str, _body: Vec<u8>) -> FileResponse {
    genome_file(routes, GenomeFileRequest::Give, None)
}

fn download_region(routes: &GenomeRoutes, query: &str, _body: Vec<u8>) -> FileResponse {
    let Some(region) = query_value(query, "region_id").filter(|region| !region.is_empty()) else {
        return failure(GenomeFileError::RegionIdMissing);
    };
    let Ok(region) = BrainRegionID::try_from_uuid_str(&region) else {
        return failure(GenomeFileError::UnknownRegion);
    };
    let (name, value) = REGION_FILE_HEADER;
    genome_file(routes, GenomeFileRequest::GiveRegion { region }, Some((name, value.to_string())))
}

/// Asks for a genome file and answers with it
fn genome_file(routes: &GenomeRoutes, request: GenomeFileRequest, header: Option<(&'static str, String)>) -> FileResponse {
    match routes.genome_files.ask(request) {
        GenomeFileAnswer::File(bytes) => FileResponse {
            status: 200,
            content_type: GENOME_CONTENT_TYPE,
            header,
            body: bytes,
        },
        GenomeFileAnswer::Failed(error) => failure(error),
        GenomeFileAnswer::Saved { .. } | GenomeFileAnswer::Queued { .. } | GenomeFileAnswer::Loaded(_) | GenomeFileAnswer::NotLoaded(_) => {
            failure(GenomeFileError::EngineGone)
        }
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
        return unreadable();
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
        GenomeFileAnswer::File(_) | GenomeFileAnswer::Queued { .. } | GenomeFileAnswer::Loaded(_) | GenomeFileAnswer::NotLoaded(_) => {
            failure(GenomeFileError::EngineGone)
        }
    }
}

/// A JSON body that can't be read
fn unreadable() -> FileResponse {
    FileResponse {
        status: 400,
        content_type: "text/plain; charset=utf-8",
        header: None,
        body: b"Request payload could not be parsed\r\n".to_vec(),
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
        GenomeFileError::NoGenome => (409, "NoGenome", "There is no brain, as the last load failed. Load a genome"),
        GenomeFileError::GenomeLoading => (409, "GenomeLoading", "A genome is being loaded. Try again when it is done"),
        GenomeFileError::GenomeIdNotSupported => (
            400,
            "GenomeIdNotSupported",
            "A genome file holds no genome ID. Save without genome_id. Nothing was written",
        ),
        GenomeFileError::RegionIdMissing => (400, "RegionIdMissing", "Name the region with region_id. The brain is unchanged"),
        GenomeFileError::UnknownRegion => (
            400,
            "UnknownRegion",
            "The brain has no region with this region_id. The brain is unchanged",
        ),
        GenomeFileError::AmalgamationPending => (
            400,
            "AmalgamationAlreadyPending",
            "Amalgamation already pending; cancel it first via /v1/genome/amalgamation_cancellation",
        ),
    };
    error_reply(status, name, message)
}

fn conversion_failure(error: ConversionError) -> FileResponse {
    match error {
        ConversionError::NotAGenome => load_failure(GenomeLoadError::NotAGenome),
        ConversionError::Invalid { step } => error_reply(
            400,
            "OldGenomeInvalid",
            &format!(
                "The old genome could not be converted, at the step `{step}`. Open it in the old FEAGI and save it again. The brain is unchanged"
            ),
        ),
        #[cfg(not(feature = "legacy-genomes"))]
        ConversionError::NotSupported => error_reply(
            400,
            "OldGenomesNotSupported",
            "This FEAGI was built without the converter of old genomes. The brain is unchanged",
        ),
    }
}

/// The status, name and sentence of every reason a genome was not loaded
fn load_failure(error: GenomeLoadError) -> FileResponse {
    const UNCHANGED: &str = "The brain is unchanged";
    let unchanged = |status: u16, name: &str, sentence: &str| error_reply(status, name, &format!("{sentence}. {UNCHANGED}"));
    match error {
        GenomeLoadError::TransitionInProgress => unchanged(409, "TransitionInProgress", "Another load is running. Wait for it"),
        GenomeLoadError::NotAGenome => unchanged(400, "NotAGenome", "This is not a genome file. Choose another file"),
        GenomeLoadError::FileDamaged => unchanged(400, "FileDamaged", "The file is damaged. Download or copy it again, or convert the original again"),
        GenomeLoadError::UnsupportedVersion { found, expected } => unchanged(
            400,
            "UnsupportedVersion",
            &format!("The file has layout {found} and this FEAGI reads {expected}. Update FEAGI, or convert the original again"),
        ),
        GenomeLoadError::WrongIndexSize { found, expected } => unchanged(
            400,
            "WrongIndexSize",
            &format!("The file was made for index size {found} and this FEAGI uses {expected}. Convert the original again"),
        ),
        GenomeLoadError::IsAGenomePlus => unchanged(400, "IsAGenomePlus", "This is a Genome+ file, which can't be loaded yet"),
        GenomeLoadError::GenomeWithoutCorticalAreas => unchanged(400, "GenomeWithoutCorticalAreas", "The genome has no cortical areas. Choose another file"),
        GenomeLoadError::FileTooLarge => unchanged(
            413,
            "FileTooLarge",
            &format!("The genome is larger than the limit of {} MB", MOST_GENOME_FILE_BYTES / (1024 * 1024)),
        ),
        GenomeLoadError::BuiltInGenomeMissing => {
            unchanged(400, "BuiltInGenomeMissing", "The program that runs FEAGI gave no such genome. Upload a file instead")
        }
        GenomeLoadError::BrainTooLarge { limit_mb } => error_reply(
            400,
            "BrainTooLarge",
            &format!("The genome is too big: it needs more than the {limit_mb} MB of memory the brain may use. No brain is running now. Load a smaller genome"),
        ),
        GenomeLoadError::BuildFailed { part } => error_reply(
            500,
            "BuildFailed",
            &format!("The {part} of the genome could not be built, and there is no brain now. Load another genome. The log has the reason"),
        ),
        GenomeLoadError::EngineGone => error_reply(500, "EngineGone", "The engine doesn't answer any more, so there is no brain. Restart FEAGI"),
    }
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
            "A form is taken only with the file in the field `file`, and no other field. Or send the file itself as the body. The brain is unchanged",
        ),
        FileRefusal::FormBroken => error_reply(
            400,
            "FormBroken",
            "The form is broken or cut off. Send the file again. The brain is unchanged",
        ),
    }
}
