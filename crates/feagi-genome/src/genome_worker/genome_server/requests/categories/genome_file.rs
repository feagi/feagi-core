//! The genome as a file: what a file needs beside the messages of the genome category. A genome file is binary, while the
//! `Download` of that category is declared to carry the genome as a JSON value

use crate::genome_worker::genome_load::ConversionSummary;
use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;

/// Why a file request wasn't carried out. In all cases but `EngineGone` the brain is as it was
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum GenomeFileError {
    #[error("The neural engine doesn't answer any more, so there is no brain. Restart FEAGI")]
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

/// The part of a genome that the engine could not build
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum GenomePart {
    #[error("brain region")]
    BrainRegion,
    #[error("cortical area")]
    CorticalArea,
    #[error("connection")]
    Connection,
    #[error("memory input")]
    MemoryInput,
    #[error("learned connection")]
    LearnedConnection,
    #[error("modulators")]
    Modulators,
    #[error("start")]
    Start,
    #[error("brain")]
    Brain,
}

/// Why a genome was not loaded
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum GenomeLoadError {
    #[error("This is not a brain file. Choose another file. The brain is unchanged")]
    NotAGenome,
    #[error("The file is damaged. Download or copy it again, or convert the original again. The brain is unchanged")]
    FileDamaged,
    #[error("The file has layout {found} and this FEAGI reads {expected}. Update FEAGI, or convert the original again. The brain is unchanged")]
    UnsupportedVersion { found: u16, expected: u16 },
    #[error("The file was made for index size {found} and this FEAGI uses {expected}. Convert the original again. The brain is unchanged")]
    WrongIndexSize { found: u8, expected: u8 },
    #[error("This is a Genome+ file, which can't be loaded yet. The brain is unchanged")]
    IsAGenomePlus,
    #[error("The file has no cortical areas. Choose another file. The brain is unchanged")]
    GenomeWithoutCorticalAreas,
    #[error("The file is larger than the limit of 16 MB. The brain is unchanged")]
    FileTooLarge,
    #[error("This FEAGI has no such built-in brain. Upload a file instead. The brain is unchanged")]
    BuiltInGenomeMissing,
    #[error("The old genome could not be converted, at the step `{step}`. Open it in the old FEAGI and save it again. The brain is unchanged")]
    OldGenomeInvalid { step: ConversionStep },
    #[error("This FEAGI was built without the converter of old genomes. The brain is unchanged")]
    OldGenomesNotSupported,
    #[error("The brain is too big: it needs more than the {limit_mb} MB of memory it may use. No brain is running now. Load a smaller brain")]
    BrainTooLarge { limit_mb: u64 },
    #[error("The brain could not be built, at the step `{part}`. There is no brain now. Load another brain. The log has the reason")]
    BuildFailed { part: GenomePart },
    #[error("The neural engine doesn't answer any more, so there is no brain. Restart FEAGI")]
    EngineGone,
    #[error("This function is not implemented!")]
    NotImplemented,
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

impl FeagiMessageError for GenomeLoadError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

define_request_message_category! {
    category_name: "GenomeFile",
    base_path: "v1/genome",
    category_description: "Loading, saving and downloading brains as files",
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
        "Upload": {
            path: "upload",
            description: "Load a brain in place of the running one",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file, or a genome of the old FEAGI",
                file_name: Option<String>, "What the sender calls the file",
            },
            response: {
                cortical_area_count: u32,
                brain_region_count: u32,
                conversion: Option<ConversionSummary>, "What was converted of a genome of the old FEAGI",
            },
            error: GenomeLoadError,
        },
        "UploadFile": {
            path: "upload/file",
            description: "Load a brain in place of the running one",
            alloc_only: true,
            payload: {
                genome: Vec<u8>, "A genome file, or a genome of the old FEAGI",
                file_name: Option<String>, "What the sender calls the file",
            },
            response: {
                cortical_area_count: u32,
                brain_region_count: u32,
                conversion: Option<ConversionSummary>, "What was converted of a genome of the old FEAGI",
            },
            error: GenomeLoadError,
        },
        "UploadBarebones": {
            path: "upload/barebones",
            description: "Load the smallest built-in brain",
            alloc_only: true,
            response: {
                cortical_area_count: u32,
                brain_region_count: u32,
                conversion: Option<ConversionSummary>, "What was converted of a genome of the old FEAGI",
            },
            error: GenomeLoadError,
        },
        "UploadEssential": {
            path: "upload/essential",
            description: "Load the essential built-in brain",
            alloc_only: true,
            response: {
                cortical_area_count: u32,
                brain_region_count: u32,
                conversion: Option<ConversionSummary>, "What was converted of a genome of the old FEAGI",
            },
            error: GenomeLoadError,
        },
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
