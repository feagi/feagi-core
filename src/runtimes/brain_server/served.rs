//! How the brain server reads and writes REST, and which upload calls it takes: the one place that chooses between the
//! current ones and those of the old interface

#[cfg(feature = "old-formats")]
pub(super) use super::old_formats::{OldFormats as Forms, OldUploads as Uploads};
#[cfg(not(feature = "old-formats"))]
pub(super) use super::rest_forms::CurrentForms as Forms;
#[cfg(not(feature = "old-formats"))]
pub(super) use feagi_genome::genome_worker::genome_server::requests::categories::genome_upload::GenomeFileUploads as Uploads;
