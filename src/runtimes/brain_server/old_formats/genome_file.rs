//! The genome file calls: the file itself as the reply of a download, a save without a body, and refusals by name

use super::{as_sent, OldCalls, OldFormats};
use feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{
    GenomeFileError, GenomeFilePathMatch, GenomeFileRequestCategory, GenomeFileRequests, GenomeFileResponses,
};
use feagi_interop::transport::rest::server::server_basis::{ReadError, Refusal, RestReply, SentRequest, WriteRefusal};
use serde::Serialize;

/// The type of a genome file
const GENOME_CONTENT_TYPE: &str = "application/vnd.feagi.genome";

impl OldCalls for GenomeFileRequestCategory {
    fn read(call: GenomeFilePathMatch, mut sent: SentRequest<'_>) -> Result<GenomeFileRequests, ReadError<GenomeFileResponses>> {
        // All fields of a save may be left out, and so may its body
        sent.body = sent.body.or(Some(b"{}"));
        as_sent::<Self>(call, sent)
    }

    fn write(response: GenomeFileResponses) -> RestReply<GenomeFileResponses> {
        match response {
            GenomeFileResponses::ReadDownload(Ok(reply)) => RestReply::File { content_type: GENOME_CONTENT_TYPE, bytes: reply.bytes },
            other => RestReply::AsMessage(other),
        }
    }
}

#[derive(Serialize)]
struct FileRefusalBody<'a> {
    error: &'a GenomeFileError,
    message: String,
}

impl WriteRefusal<GenomeFileError> for OldFormats {
    fn write(error: &GenomeFileError) -> Refusal {
        use GenomeFileError as E;
        let status = match error {
            E::EngineGone | E::CannotSave | E::CannotWriteFile => 500,
            E::NoGenome | E::GenomeLoading => 409,
            E::NotImplemented => 501,
            E::FileNameNotAllowed | E::WouldOverwriteAnotherFile | E::NoDataFolder | E::GenomeIdNotSupported => 400,
        };
        match serde_json::to_string(&FileRefusalBody { error, message: error.to_string() }) {
            Ok(body) => Refusal::Json { status, body },
            Err(_) => Refusal::AsMessage { status },
        }
    }
}
