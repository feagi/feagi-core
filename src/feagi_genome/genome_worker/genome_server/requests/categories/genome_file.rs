//! The genome as a file: what a file needs beside the messages of the genome category. A genome file is binary, while the
//! `Download` of that category is declared to carry the genome as a JSON value

use crate::basis::feagi_basis_proc_common::define_request_message_category;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError;

/// Why a file request wasn't carried out. In all cases but `EngineGone` and `EngineDamaged` the brain is as it was
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum GenomeFileError {
    #[error("FEAGI can't reach the brain any more. Make sure the body has stopped, then restart FEAGI")]
    EngineGone,
    #[error("There is no brain. Load a brain")]
    NoGenome,
    #[error("A brain is being loaded. Try again when it is done")]
    GenomeLoading,
    #[error("A connection of the brain can't be written to a file. The brain keeps running. Please report this")]
    CannotSave,
    #[error("The file can't be written. Choose another folder. The brain is unchanged")]
    CannotWriteFile,
    #[error("The file name must end in .genome. Nothing was saved")]
    FileNameNotAllowed,
    #[error("This name is already used by another file, which was not changed. Choose another name")]
    WouldOverwriteAnotherFile,
    #[error("This name holds a saved brain with what it learned, which was not changed. Saving over it would lose that learning. Choose another name, or choose to overwrite it")]
    WouldOverwriteLearnedBrain,
    #[error("FEAGI doesn't know where to save. Choose a folder. The brain is unchanged")]
    NoDataFolder,
    #[error("Choose a circuit to download. The brain is unchanged")]
    RegionIdMissing,
    #[error("This circuit doesn't exist. Choose another one. The brain is unchanged")]
    UnknownRegion,
    #[error("The brain can't be copied, so no file was made. The brain keeps running. Please report this")]
    CannotReadBrain,
    /// The words of the same case of the modulator calls
    #[error("An earlier change failed and damaged the running brain. It no longer runs, can't be changed, and doesn't control the body. Load the brain again")]
    EngineDamaged,
    #[error("This isn't available yet")]
    NotImplemented,
}

impl FeagiMessageError for GenomeFileError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// What the brain holds that is not in the file
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LeftOut {
    /// Connections that memory areas learned
    pub learned_links: bool,
    /// Data needed to play memories back
    pub replay_patterns: bool,
    /// Neuron charges and recent firing. Listed only for a connectome file
    pub run_state: bool,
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

/// What is wrong with what a brain file says about its agents
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum OwnerDamage {
    #[error("it gives an agent a cortical area that it doesn't contain")]
    AreaMissing(CorticalIdentifierBase64),
    #[error("it gives one cortical area to several agents")]
    AreaShared(CorticalIdentifierBase64),
    #[error("it lists the same agent or unit twice")]
    ListedTwice,
    #[error("it gives an agent a unit without a cortical area")]
    UnitWithoutAreas,
    #[error("what it says about an agent's cortical area doesn't match that area")]
    AreaDiffers(CorticalIdentifierBase64),
}

/// Why a genome was not loaded
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum GenomeLoadError {
    #[error("This is not a brain file. Choose another file. The brain is unchanged")]
    NotAGenome,
    #[error("The file is damaged. The brain is unchanged. Download or copy it again. If you converted it from an older file, convert that file again")]
    FileDamaged,
    #[error("This brain file is damaged: {0}. Choose another file")]
    AgentsDamaged(OwnerDamage),
    #[error(
        "{}",
        if .found > .expected {
            "This file was made with a newer version of FEAGI. The brain is unchanged. Update FEAGI"
        } else {
            "This file was made with an older version of FEAGI. The brain is unchanged. If you converted it from an older file, convert that file again"
        }
    )]
    UnsupportedVersion { found: u16, expected: u16 },
    #[error("This file was made for a FEAGI with a different brain size limit. Convert the original again. The brain is unchanged")]
    WrongIndexSize { found: u8, expected: u8 },
    #[error("There is no brain. Load a brain")]
    NoGenome,
    #[error("A brain is being loaded. Try again when it is done")]
    GenomeLoading,
    #[error("Another circuit is already waiting to be added. Add it or cancel it first. The brain is unchanged")]
    AmalgamationAlreadyPending,
    #[error("This file holds a whole brain, so it can't be added as a circuit. Load it as a brain, or choose a file that holds a circuit. The running brain is unchanged")]
    IsAGenomePlus,
    #[error("This file holds a whole brain, so it can't be added as a circuit. Load it as a brain, or choose a file that holds a circuit. The running brain is unchanged")]
    IsAConnectome,
    #[error("The file has no cortical areas. Choose another file. The brain is unchanged")]
    GenomeWithoutCorticalAreas,
    #[error("The file is larger than the limit of 64 MB. The brain is unchanged")]
    FileTooLarge,
    #[error("This FEAGI has no such built-in brain. Upload a file instead. The brain is unchanged")]
    BuiltInGenomeMissing,
    #[error("The brain is too big: it needs more than the {limit_mb} MB of memory it may use. No brain is running now. Load a smaller brain")]
    BrainTooLarge { limit_mb: u64 },
    #[error("The brain could not be built. There is no brain now. Load another brain. The log has the reason")]
    BuildFailed { part: GenomePart },
    #[error("FEAGI can't reach the brain any more. Make sure the body has stopped, then restart FEAGI")]
    EngineGone,
    #[error("This isn't available yet")]
    NotImplemented,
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
        "DownloadShared": {
            path: "download_shared",
            description: "Download the running brain to share it: without any agent and without a scope, with every connection",
            alloc_only: true,
            response: {
                bytes: Vec<u8>, "The genome file",
            },
            error: GenomeFileError,
        },
        "DownloadRegion": {
            path: "download_region",
            description: "Download one region of the running brain as a genome file",
            alloc_only: true,
            payload: {
                region_id: Option<String>, "The ID of the region",
            },
            response: {
                bytes: Vec<u8>, "The genome file",
            },
            error: GenomeFileError,
        },
        "DownloadGenomePlus": {
            path: "download_genome_plus",
            description: "Download the running brain and what it has learned as a Genome+ file",
            alloc_only: true,
            response: {
                bytes: Vec<u8>,
                left_out: LeftOut, "What the brain holds that is not in the file. learned_links: Connections that memory areas learned. replay_patterns: Data needed to play memories back. run_state: Neuron charges and recent firing. Listed only for a connectome file",
            },
            error: GenomeFileError,
        },
        "DownloadConnectome": {
            path: "download_connectome",
            description: "Download the running brain as a connectome file",
            alloc_only: true,
            response: {
                bytes: Vec<u8>,
                left_out: LeftOut, "What the brain holds that is not in the file. learned_links: Connections that memory areas learned. replay_patterns: Data needed to play memories back. run_state: Neuron charges and recent firing. Listed only for a connectome file",
            },
            error: GenomeFileError,
        },
        "FileName": {
            path: "file_name",
            description: "Get the name of the genome file of the last save or upload",
            alloc_only: true,
            response: {
                genome_file_name: Option<String>, "None without a brain, and before a save or an upload that named one",
            },
            error: GenomeFileError,
        },
    },
    create: {
        "UploadBarebones": {
            path: "upload/barebones",
            description: "Load the smallest built-in brain",
            alloc_only: true,
            response: {
                cortical_area_count: u32,
                brain_region_count: u32,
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
            },
            error: GenomeLoadError,
        },
        "Reset": {
            path: "reset",
            description: "Reset the genome to its default state, clearing all cortical areas and brain regions",
            alloc_only: true,
            response: {
                message: String,
            },
            error: {
                TransitionInProgress: "A brain is being loaded. Try again when it is done",
                EngineGone: "FEAGI can't reach the brain any more. Make sure the body has stopped, then restart FEAGI",
            },
        },
        "Save": {
            path: "save",
            description: "Save the running genome to a genome file on FEAGI's computer",
            alloc_only: true,
            payload: {
                genome_title: Option<String>, "Title of the saved copy",
                file_path: Option<String>, "Defaults to <data folder>/cache/.genome/saved_genome_<milliseconds>.genome",
                overwrite: Option<bool>, "true: save over a file that holds what a brain learned. If left out, such a save is answered with a warning and the file stays",
            },
            response: {
                message: String,
                file_path: String, "Where the genome was written",
            },
            error: GenomeFileError,
        },
    },
}

#[cfg(test)]
mod tests {
    use super::GenomeLoadError;

    #[test]
    fn a_newer_and_an_older_file_are_told_apart() {
        let message = |found| GenomeLoadError::UnsupportedVersion { found, expected: 2 }.to_string();
        assert_eq!(message(3), "This file was made with a newer version of FEAGI. The brain is unchanged. Update FEAGI");
        assert_eq!(
            message(1),
            "This file was made with an older version of FEAGI. The brain is unchanged. If you converted it from an older file, convert that file again"
        );
    }
}

#[cfg(test)]
mod damaged_owner_texts {
    use super::*;

    #[test]
    fn every_cause_is_told_as_a_damaged_brain_file() {
        let id = CorticalIdentifierBase64::try_from("AgBpqQ_03ko=").expect("an area ID");
        let causes = [
            (OwnerDamage::AreaMissing(id), "it gives an agent a cortical area that it doesn't contain"),
            (OwnerDamage::AreaShared(id), "it gives one cortical area to several agents"),
            (OwnerDamage::ListedTwice, "it lists the same agent or unit twice"),
            (OwnerDamage::UnitWithoutAreas, "it gives an agent a unit without a cortical area"),
            (OwnerDamage::AreaDiffers(id), "what it says about an agent's cortical area doesn't match that area"),
        ];
        for (cause, text) in causes {
            let told = GenomeLoadError::AgentsDamaged(cause).to_string();
            assert_eq!(told, format!("This brain file is damaged: {text}. Choose another file"));
        }
    }
}
