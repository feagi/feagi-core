//! The genome as a file: what a file needs beside the messages of the genome category. A genome file is binary, while the
//! `Download` of that category is declared to carry the genome as a JSON value

use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;

/// Why a file request wasn't carried out. In all cases but `EngineGone` the brain is as it was
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum GenomeFileError {
    #[error("The engine doesn't answer any more, so there is no brain. Restart FEAGI")]
    EngineGone,
    #[error("There is no brain, as the last load failed. Load a brain")]
    NoGenome,
    #[error("A brain is being loaded. Try again when it is done")]
    GenomeLoading,
    #[error("A connection of the brain can't be written to a file. The brain keeps running. Please report this")]
    CannotSave,
    #[error("The file can't be written. Choose another folder. The brain is unchanged")]
    CannotWriteFile,
    #[error("A genome file has to end in .genome. The brain is unchanged")]
    FileNameNotAllowed,
    #[error("The path holds something other than a new genome file, which is left as it is. Choose another name")]
    WouldOverwriteAnotherFile,
    #[error("FEAGI has no data folder to save to. Name a path. The brain is unchanged")]
    NoDataFolder,
    #[error("A genome file holds no genome ID. Save without genome_id. Nothing was written")]
    GenomeIdNotSupported,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl FeagiMessageError for GenomeFileError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

define_request_message_category! {
    category_name: "GenomeFile",
    base_path: "v1/genome",
    category_description: "Saving and downloading the running genome as a genome file",
    read: {
        "Download": {
            path: "download",
            description: "Download the running genome as a genome file",
            alloc_only: true,
            response: {
                bytes: Vec<u8>, "The genome file",
            },
            error: GenomeFileError,
        },
        "FileName": {
            path: "file_name",
            description: "Get the name of the genome file of the last save, empty before one",
            alloc_only: true,
            response: {
                genome_file_name: String,
            },
            error: GenomeFileError,
        },
    },
    create: {
        "Save": {
            path: "save",
            description: "Save the running genome to a genome file on FEAGI's computer",
            alloc_only: true,
            payload: {
                genome_id: Option<String>, "Not supported by genome files",
                genome_title: Option<String>, "Title of the saved copy",
                file_path: Option<String>, "Defaults to <data folder>/cache/.genome/saved_genome_<milliseconds>.genome",
            },
            response: {
                message: String,
                file_path: String, "Where the genome was written",
            },
            error: GenomeFileError,
        },
    },
}
