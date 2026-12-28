//! How the brain server reads and writes REST, and which upload calls it takes: the one place that chooses between the
//! current ones and those of the old interface

#[cfg(feature = "old-formats")]
pub(super) use super::old_formats::{
    create_old_calls, old_call_configurables, OldCallRequesters, OldCallsWork, OldFormats as Forms, OldUploads as Uploads,
};
#[cfg(not(feature = "old-formats"))]
pub(super) use super::rest_forms::{create_old_calls, old_call_configurables, CurrentForms as Forms, OldCallRequesters, OldCallsWork};
#[cfg(not(feature = "old-formats"))]
pub(super) use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_upload::GenomeFileUploads as Uploads;

/// The calls the API description lists: those of the core, and the old ones that have paths of their own
#[cfg(all(feature = "old-formats", any(test, feature = "rest_open_api")))]
pub(super) type Documented<Core> = (
    Core,
    crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester<
        super::old_formats::AgentPlateRequestCategory,
        crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend,
    >,
);
#[cfg(all(not(feature = "old-formats"), any(test, feature = "rest_open_api")))]
pub(super) type Documented<Core> = Core;
