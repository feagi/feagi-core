//! The status and body of every refusal the REST server can give, for every variant of every error type of the brain server's
//! messages, compared byte for byte with `refusals_over_rest/recorded.txt`. The errors are made here and answered by a
//! responder, so no brain runs

// Building the list is one call per variant
#![allow(clippy::vec_init_then_push)]

use super::ports;

use ports::free_address;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};

use crate::runtimes::brain_server::old_formats::{
    EditIoPlateScopeFeagiRequestMessageError, EditIoPlatesMoveFeagiRequestMessageError, OldCalls, OldFormats, UnlockPlateError,
};
use crate::runtimes::brain_server::peripheral_worker::create_agent_question_channels;
use crate::basis::feagi_basis_proc_common::define_request_message_category;
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryRequester, FeagiRequestCategory};
use crate::basis::feagi_message::request::feagi_request_response_payloads::FeagiUnexpectedError;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::feagi_genome::basis::cortical_mapping::MappingEnd;
use crate::feagi_genome::basis::error_words::{error_words, ErrorWords};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{MemoryAreaToForget, ModulatorUserInfo};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::region::{RequiredRegionField, UnsupportedRegionField};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::{
    burst_engine, connectome, cortical_area, genome, genome_file, prelude, region, stub_errors,
};
use crate::feagi_genome::genome_worker::genome_server::requests::pattern_text::{PatternAxis, PatternTextElementError, PatternTextError};
use crate::feagi_interop::transport::rest::server::server_basis::RestServerWorkerBuilder;
use crate::feagi_interop::transport::rest::server::server_std::StdRestServerBuilder;
use crate::feagi_io_units::coding::Frames;
use crate::feagi_io_units::request::{Axis, RequestError};

define_request_message_category! {
    category_name: "Refusals",
    base_path: "refusals",
    category_description: "One call per type of error",
    configurables: {},
    read: {
        "T00": { path: "t00", description: "Refused", response: { ok: bool, }, error: prelude::CreateManualStimulationFeagiRequestMessageError, },
        "T01": { path: "t01", description: "Refused", response: { ok: bool, }, error: burst_engine::BurstNotRespondingError, },
        "T02": { path: "t02", description: "Refused", response: { ok: bool, }, error: burst_engine::CreateSimulationTimestepFeagiRequestMessageError, },
        "T03": { path: "t03", description: "Refused", response: { ok: bool, }, error: burst_engine::EditConfigFeagiRequestMessageError, },
        "T04": { path: "t04", description: "Refused", response: { ok: bool, }, error: connectome::ReadMemoryNeuronFeagiRequestMessageError, },
        "T05": { path: "t05", description: "Refused", response: { ok: bool, }, error: connectome::ReadLearningFrozenFeagiRequestMessageError, },
        "T06": { path: "t06", description: "Refused", response: { ok: bool, }, error: connectome::CreateUploadFeagiRequestMessageError, },
        "T07": { path: "t07", description: "Refused", response: { ok: bool, }, error: cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError, },
        "T08": { path: "t08", description: "Refused", response: { ok: bool, }, error: cortical_area::CreateCloneFeagiRequestMessageError, },
        "T09": { path: "t09", description: "Refused", response: { ok: bool, }, error: cortical_area::EditCorticalAreaFeagiRequestMessageError, },
        "T10": { path: "t10", description: "Refused", response: { ok: bool, }, error: cortical_area::CreateCorticalAreaFeagiRequestMessageError, },
        "T11": { path: "t11", description: "Refused", response: { ok: bool, }, error: cortical_area::DeleteCorticalAreaFeagiRequestMessageError, },
        "T12": { path: "t12", description: "Refused", response: { ok: bool, }, error: cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError, },
        "T13": { path: "t13", description: "Refused", response: { ok: bool, }, error: cortical_area::CreateMoveGroupsFeagiRequestMessageError, },
        "T14": { path: "t14", description: "Refused", response: { ok: bool, }, error: cortical_area::EditResetWeightsFeagiRequestMessageError, },
        "T15": { path: "t15", description: "Refused", response: { ok: bool, }, error: cortical_area::ReadParameterSchemaFeagiRequestMessageError, },
        "T16": { path: "t16", description: "Refused", response: { ok: bool, }, error: cortical_area::ReadVoxelNeuronsFeagiRequestMessageError, },
        "T17": { path: "t17", description: "Refused", response: { ok: bool, }, error: cortical_area::ReadMemoryFeagiRequestMessageError, },
        "T19": { path: "t19", description: "Refused", response: { ok: bool, }, error: cortical_area::ReadAreaMemoryUsageFeagiRequestMessageError, },
        "T20": { path: "t20", description: "Refused", response: { ok: bool, }, error: cortical_area::CreateCorticalAreaPropertiesFeagiRequestMessageError, },
        "T21": { path: "t21", description: "Refused", response: { ok: bool, }, error: cortical_area::CreateVoxelNeuronsFeagiRequestMessageError, },
        "T22": { path: "t22", description: "Refused", response: { ok: bool, }, error: cortical_area::EditResetFeagiRequestMessageError, },
        "T23": { path: "t23", description: "Refused", response: { ok: bool, }, error: cortical_area::EditLearningFrozenFeagiRequestMessageError, },
        "T24": { path: "t24", description: "Refused", response: { ok: bool, }, error: prelude::EditResetMappingWeightsFeagiRequestMessageError, },
        "T25": { path: "t25", description: "Refused", response: { ok: bool, }, error: prelude::EditMappingPropertiesFeagiRequestMessageError, },
        "T26": { path: "t26", description: "Refused", response: { ok: bool, }, error: prelude::ReadMappingFeagiRequestMessageError, },
        "T27": { path: "t27", description: "Refused", response: { ok: bool, }, error: prelude::ReadPlasticityFrozenFeagiRequestMessageError, },
        "T28": { path: "t28", description: "Refused", response: { ok: bool, }, error: prelude::CreateMappingPropertiesFeagiRequestMessageError, },
        "T29": { path: "t29", description: "Refused", response: { ok: bool, }, error: prelude::CreateAfferentsFeagiRequestMessageError, },
        "T30": { path: "t30", description: "Refused", response: { ok: bool, }, error: prelude::CreateEfferentsFeagiRequestMessageError, },
        "T31": { path: "t31", description: "Refused", response: { ok: bool, }, error: prelude::EditPlasticityFrozenFeagiRequestMessageError, },
        "T32": { path: "t32", description: "Refused", response: { ok: bool, }, error: prelude::DeleteMappingFeagiRequestMessageError, },
        "T33": { path: "t33", description: "Refused", response: { ok: bool, }, error: genome::CreateAmalgamationDestinationFeagiRequestMessageError, },
        "T34": { path: "t34", description: "Refused", response: { ok: bool, }, error: genome_file::CreateResetFeagiRequestMessageError, },
        "T36": { path: "t36", description: "Refused", response: { ok: bool, }, error: prelude::WriteModulatorError, },
        "T37": { path: "t37", description: "Refused", response: { ok: bool, }, error: prelude::DeleteModulatorError, },
        "T38": { path: "t38", description: "Refused", response: { ok: bool, }, error: prelude::ReadModulatorFeagiRequestMessageError, },
        "T39": { path: "t39", description: "Refused", response: { ok: bool, }, error: prelude::ReadModulatorUsageFeagiRequestMessageError, },
        "T40": { path: "t40", description: "Refused", response: { ok: bool, }, error: prelude::EditModulatorRenameFeagiRequestMessageError, },
        "T41": { path: "t41", description: "Refused", response: { ok: bool, }, error: prelude::CreateMorphologyFeagiRequestMessageError, },
        "T42": { path: "t42", description: "Refused", response: { ok: bool, }, error: prelude::EditMorphologyFeagiRequestMessageError, },
        "T43": { path: "t43", description: "Refused", response: { ok: bool, }, error: prelude::ReadInfoFeagiRequestMessageError, },
        "T44": { path: "t44", description: "Refused", response: { ok: bool, }, error: prelude::CreateMorphologyPropertiesFeagiRequestMessageError, },
        "T45": { path: "t45", description: "Refused", response: { ok: bool, }, error: prelude::EditRenameFeagiRequestMessageError, },
        "T46": { path: "t46", description: "Refused", response: { ok: bool, }, error: prelude::DeleteMorphologyFeagiRequestMessageError, },
        "T47": { path: "t47", description: "Refused", response: { ok: bool, }, error: region::EditRegionError, },
        "T48": { path: "t48", description: "Refused", response: { ok: bool, }, error: region::ReadRegionFeagiRequestMessageError, },
        "T49": { path: "t49", description: "Refused", response: { ok: bool, }, error: region::CreateCloneFeagiRequestMessageError, },
        "T50": { path: "t50", description: "Refused", response: { ok: bool, }, error: stub_errors::LegacyStubError, },
        "T51": { path: "t51", description: "Refused", response: { ok: bool, }, error: FeagiUnexpectedError, },
        "T52": { path: "t52", description: "Refused", response: { ok: bool, }, error: genome::ApplyChangeError, },
        "T53": { path: "t53", description: "Refused", response: { ok: bool, }, error: connectome::ForgetAgentError, },
        "T54": { path: "t54", description: "Refused", response: { ok: bool, }, error: connectome::EditAgentAreasScopeFeagiRequestMessageError, },
        "T55": { path: "t55", description: "Refused", response: { ok: bool, }, error: UnlockPlateError, },
        "T56": { path: "t56", description: "Refused", response: { ok: bool, }, error: EditIoPlatesMoveFeagiRequestMessageError, },
        "T57": { path: "t57", description: "Refused", response: { ok: bool, }, error: EditIoPlateScopeFeagiRequestMessageError, },
    },
}

impl OldCalls for RefusalsRequestCategory {}

type Channels = FeagiRequestResponseChannelsAllocBackend;
type Group = FeagiCategoryRequester<RefusalsRequestCategory, Channels>;

fn id() -> CorticalIdentifierBase64 {
    CorticalIdentifierBase64::try_from_str("X19fcG93ZXI=").expect("the ID of the power area")
}

fn other_id() -> CorticalIdentifierBase64 {
    CorticalIdentifierBase64::try_from_str("X19fZGVhdGg=").expect("the ID of the death area")
}

/// Words with every kind of character a body may have to escape
fn words() -> ErrorWords {
    error_words("a/b \"c\" d\\e\n\t\r\u{8}\u{c}\u{1}\u{7f} é … <&>")
}

fn names() -> heapless::String<96> {
    heapless::String::try_from("a/b, \"c\"").expect("it fits")
}

fn forgotten() -> heapless::Vec<MemoryAreaToForget, 16> {
    let mut areas = heapless::Vec::new();
    areas
        .push(MemoryAreaToForget {
            cortical_id: id(),
            memories: 5,
            twin: Some(other_id()),
            learned_directly: true,
        })
        .expect("it fits");
    areas
        .push(MemoryAreaToForget {
            cortical_id: other_id(),
            memories: 0,
            twin: None,
            learned_directly: false,
        })
        .expect("it fits");
    areas
}

/// The path of a call, the name of the variant, and the response that holds it
type Refused = (&'static str, &'static str, RefusalsResponses);

#[rustfmt::skip] // one line per variant
fn every_refusal() -> Vec<Refused> {
    let mut refusals = Vec::new();
    let mut add = |path, name, response| refusals.push((path, name, response));
    add("t00", "prelude::CreateManualStimulationFeagiRequestMessageError::InvalidMode", RefusalsResponses::ReadT00(Err(prelude::CreateManualStimulationFeagiRequestMessageError::InvalidMode)));
    add("t00", "prelude::CreateManualStimulationFeagiRequestMessageError::InvalidPotential", RefusalsResponses::ReadT00(Err(prelude::CreateManualStimulationFeagiRequestMessageError::InvalidPotential)));
    add("t00", "prelude::CreateManualStimulationFeagiRequestMessageError::NotHandedOver", RefusalsResponses::ReadT00(Err(prelude::CreateManualStimulationFeagiRequestMessageError::NotHandedOver)));
    add("t00", "prelude::CreateManualStimulationFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT00(Err(prelude::CreateManualStimulationFeagiRequestMessageError::NotImplemented)));
    add("t01", "burst_engine::BurstNotRespondingError::ConnectomeNotResponding", RefusalsResponses::ReadT01(Err(burst_engine::BurstNotRespondingError::ConnectomeNotResponding)));
    add("t01", "burst_engine::BurstNotRespondingError::NotImplemented", RefusalsResponses::ReadT01(Err(burst_engine::BurstNotRespondingError::NotImplemented)));
    add("t02", "burst_engine::CreateSimulationTimestepFeagiRequestMessageError::InvalidTimestep", RefusalsResponses::ReadT02(Err(burst_engine::CreateSimulationTimestepFeagiRequestMessageError::InvalidTimestep)));
    add("t02", "burst_engine::CreateSimulationTimestepFeagiRequestMessageError::ConnectomeNotResponding", RefusalsResponses::ReadT02(Err(burst_engine::CreateSimulationTimestepFeagiRequestMessageError::ConnectomeNotResponding)));
    add("t02", "burst_engine::CreateSimulationTimestepFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT02(Err(burst_engine::CreateSimulationTimestepFeagiRequestMessageError::NotImplemented)));
    add("t03", "burst_engine::EditConfigFeagiRequestMessageError::InvalidFrequency", RefusalsResponses::ReadT03(Err(burst_engine::EditConfigFeagiRequestMessageError::InvalidFrequency)));
    add("t03", "burst_engine::EditConfigFeagiRequestMessageError::ConnectomeNotResponding", RefusalsResponses::ReadT03(Err(burst_engine::EditConfigFeagiRequestMessageError::ConnectomeNotResponding)));
    add("t03", "burst_engine::EditConfigFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT03(Err(burst_engine::EditConfigFeagiRequestMessageError::NotImplemented)));
    add("t04", "connectome::ReadMemoryNeuronFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT04(Err(connectome::ReadMemoryNeuronFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t04", "connectome::ReadMemoryNeuronFeagiRequestMessageError::NotAMemoryArea", RefusalsResponses::ReadT04(Err(connectome::ReadMemoryNeuronFeagiRequestMessageError::NotAMemoryArea)));
    add("t04", "connectome::ReadMemoryNeuronFeagiRequestMessageError::MemoryForgotten", RefusalsResponses::ReadT04(Err(connectome::ReadMemoryNeuronFeagiRequestMessageError::MemoryForgotten)));
    add("t04", "connectome::ReadMemoryNeuronFeagiRequestMessageError::MemoryNeverFormed", RefusalsResponses::ReadT04(Err(connectome::ReadMemoryNeuronFeagiRequestMessageError::MemoryNeverFormed)));
    add("t04", "connectome::ReadMemoryNeuronFeagiRequestMessageError::IntrospectionUnavailable", RefusalsResponses::ReadT04(Err(connectome::ReadMemoryNeuronFeagiRequestMessageError::IntrospectionUnavailable)));
    add("t04", "connectome::ReadMemoryNeuronFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT04(Err(connectome::ReadMemoryNeuronFeagiRequestMessageError::NotImplemented)));
    add("t05", "connectome::ReadLearningFrozenFeagiRequestMessageError::IntrospectionUnavailable", RefusalsResponses::ReadT05(Err(connectome::ReadLearningFrozenFeagiRequestMessageError::IntrospectionUnavailable)));
    add("t05", "connectome::ReadLearningFrozenFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT05(Err(connectome::ReadLearningFrozenFeagiRequestMessageError::NotImplemented)));
    add("t06", "connectome::CreateUploadFeagiRequestMessageError::InvalidSnapshot", RefusalsResponses::ReadT06(Err(connectome::CreateUploadFeagiRequestMessageError::InvalidSnapshot)));
    add("t06", "connectome::CreateUploadFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT06(Err(connectome::CreateUploadFeagiRequestMessageError::NotImplemented)));
    add("t07", "cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT07(Err(cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::NotImplemented)));
    add("t07", "cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::InvalidInput", RefusalsResponses::ReadT07(Err(cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::InvalidInput)));
    add("t07", "cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::RegionNotFound", RefusalsResponses::ReadT07(Err(cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::RegionNotFound)));
    add("t07", "cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::RegionNotAllowed", RefusalsResponses::ReadT07(Err(cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::RegionNotAllowed)));
    add("t07", "cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT07(Err(cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::EngineDamaged)));
    add("t07", "cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::CreationFailed", RefusalsResponses::ReadT07(Err(cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::CreationFailed)));
    add("t07", "cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::BrainTooLarge", RefusalsResponses::ReadT07(Err(cortical_area::CreateCustomCorticalAreaFeagiRequestMessageError::BrainTooLarge { needs_mb: 18446744073709551615, limit_mb: 2 })));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::NotImplemented)));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::NotCustomArea", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::NotCustomArea)));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::RegionMismatch", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::RegionMismatch)));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::MemoryInputNotCloneable", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::MemoryInputNotCloneable)));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::MappingsRefused", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::MappingsRefused)));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::EngineDamaged)));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::CreationFailed", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::CreationFailed)));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::BrainTooLarge", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::BrainTooLarge { needs_mb: 18446744073709551615, limit_mb: 2 })));
    add("t08", "cortical_area::CreateCloneFeagiRequestMessageError::BoardRule", RefusalsResponses::ReadT08(Err(cortical_area::CreateCloneFeagiRequestMessageError::BoardRule(words()))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::NotImplemented)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::InvalidInput", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::InvalidInput)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::SizesDisagree", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::SizesDisagree)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnsupportedNeuronModel", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnsupportedNeuronModel)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeTakenBack", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeTakenBack)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::CoreAreaNotResizable", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::CoreAreaNotResizable)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeAreaFeedsMemory", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeAreaFeedsMemory)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitAreaNotResizable", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitAreaNotResizable)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaHasNoChannels", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaHasNoChannels)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::InvalidDeviceCount", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::InvalidDeviceCount)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::ChannelsUnknown", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::ChannelsUnknown)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaUsedByAgent", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaUsedByAgent)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaOwned", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaOwned)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaOwnedGroup", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaOwnedGroup)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::DensityNotSupported", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::DensityNotSupported)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::TooManySynapses", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::TooManySynapses)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::EngineDamaged)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnknownModulator", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnknownModulator)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::InvalidModulators", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::InvalidModulators)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::NotOfAUnit", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::NotOfAUnit)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::ListedTwice", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::ListedTwice)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::GroupTaken", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::GroupTaken)));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::FieldsNotSupported", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::FieldsNotSupported(names()))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::TemporalDepthForgetsMemories", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::TemporalDepthForgetsMemories { memory_areas: forgotten(), not_listed: 3 })));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::TemporalDepthForgetsMemories", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::TemporalDepthForgetsMemories { memory_areas: heapless::Vec::new(), not_listed: 0 })));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::NoRoomForMemoryCap", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::NoRoomForMemoryCap { most: 4 })));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeForgetsMemories", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeForgetsMemories { memory_areas: forgotten(), not_listed: 3 })));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeForgetsMemories", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeForgetsMemories { memory_areas: heapless::Vec::new(), not_listed: 0 })));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeTooManyAreas", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeTooManyAreas { most: 16 })));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::ChannelsDontDivideWidth", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::ChannelsDontDivideWidth { width: 7, channels: 2 })));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::NoSuchArea { area: 1, areas_of_unit: 2 }))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::FramesNotAllowed { frames: Frames::Incremental }))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::SizeBelowLimit { area: 1, axis: Axis::Y, size: 2, smallest: 3 }))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::SizeAboveLimit { area: 1, axis: Axis::Z, size: 9, largest: 3 }))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::NoVariantWidth { area: 1, frames: Frames::Absolute, width: 7 }))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::TooManyVoxels { area: 1, channels: 2, size: [3, 4, 5] }))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::TooNarrow { area: 1, width: 2, needed: 3 }))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::HoldLastFrameOnMotor))));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::BrainTooLarge", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::BrainTooLarge { needs_mb: 18446744073709551615, limit_mb: 2 })));
    add("t09", "cortical_area::EditCorticalAreaFeagiRequestMessageError::OutOfRange", RefusalsResponses::ReadT09(Err(cortical_area::EditCorticalAreaFeagiRequestMessageError::OutOfRange(names()))));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::NotImplemented)));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::InvalidCorticalType", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::InvalidCorticalType)));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnknownUnit", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnknownUnit)));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::InvalidDeviceCount", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::InvalidDeviceCount)));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::DensityNotSupported", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::DensityNotSupported)));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::DataTypeConfigsDontMatch", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::DataTypeConfigsDontMatch)));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::EngineDamaged)));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::CreationFailed", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::CreationFailed)));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::NoSuchSubunit", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::NoSuchSubunit { subunit: 3 })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::MissingDataTypeConfig", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::MissingDataTypeConfig { subunit: 3 })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::DataTypeConfigNotSupported", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::DataTypeConfigNotSupported { subunit: 3, config: 513 })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::NoSuchArea { area: 1, areas_of_unit: 2 }))));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::FramesNotAllowed { frames: Frames::Incremental }))));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::SizeBelowLimit { area: 1, axis: Axis::Y, size: 2, smallest: 3 }))));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::SizeAboveLimit { area: 1, axis: Axis::Z, size: 9, largest: 3 }))));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::NoVariantWidth { area: 1, frames: Frames::Absolute, width: 7 }))));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::TooManyVoxels { area: 1, channels: 2, size: [3, 4, 5] }))));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::TooNarrow { area: 1, width: 2, needed: 3 }))));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::HoldLastFrameOnMotor))));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::SubunitTooLarge", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::SubunitTooLarge { subunit: 3 })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused { cortical_id: id(), reason: cortical_area::EditCorticalAreaFeagiRequestMessageError::ChannelsDontDivideWidth { width: 7, channels: 2 } })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused { cortical_id: id(), reason: cortical_area::EditCorticalAreaFeagiRequestMessageError::EngineDamaged })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused { cortical_id: id(), reason: cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaUsedByAgent })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused { cortical_id: id(), reason: cortical_area::EditCorticalAreaFeagiRequestMessageError::AreaOwned })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused { cortical_id: id(), reason: cortical_area::EditCorticalAreaFeagiRequestMessageError::FieldsNotSupported(names()) })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused { cortical_id: id(), reason: cortical_area::EditCorticalAreaFeagiRequestMessageError::ResizeForgetsMemories { memory_areas: forgotten(), not_listed: 3 } })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused { cortical_id: id(), reason: cortical_area::EditCorticalAreaFeagiRequestMessageError::UnitRefused(RequestError::TooManyVoxels { area: 1, channels: 2, size: [3, 4, 5] }) })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::ResizeRefused { cortical_id: id(), reason: cortical_area::EditCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed })));
    add("t10", "cortical_area::CreateCorticalAreaFeagiRequestMessageError::BrainTooLarge", RefusalsResponses::ReadT10(Err(cortical_area::CreateCorticalAreaFeagiRequestMessageError::BrainTooLarge { needs_mb: 18446744073709551615, limit_mb: 2 })));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::CoreAreaNotDeletable", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::CoreAreaNotDeletable)));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::TwinBelongsToMemory", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::TwinBelongsToMemory)));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator)));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::AreaUsedByAgent", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::AreaUsedByAgent)));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::AreaOwned", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::AreaOwned)));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::EngineRefusedRemoval", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::EngineRefusedRemoval)));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::EngineDamaged)));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed)));
    add("t11", "cortical_area::DeleteCorticalAreaFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT11(Err(cortical_area::DeleteCorticalAreaFeagiRequestMessageError::NotImplemented)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::InvalidInput", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::InvalidInput)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::CoreAreaNotDeletable", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::CoreAreaNotDeletable)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::TwinBelongsToMemory", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::TwinBelongsToMemory)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::AreaBelongsToModulator)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::AreaUsedByAgent", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::AreaUsedByAgent)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::AreaOwned", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::AreaOwned)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::EngineRefusedRemoval", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::EngineRefusedRemoval)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::EngineDamaged)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::ConnectomeEditFailed)));
    add("t12", "cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT12(Err(cortical_area::DeleteMultiCorticalAreaFeagiRequestMessageError::NotImplemented)));
    add("t13", "cortical_area::CreateMoveGroupsFeagiRequestMessageError::InvalidInput", RefusalsResponses::ReadT13(Err(cortical_area::CreateMoveGroupsFeagiRequestMessageError::InvalidInput)));
    add("t13", "cortical_area::CreateMoveGroupsFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT13(Err(cortical_area::CreateMoveGroupsFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t13", "cortical_area::CreateMoveGroupsFeagiRequestMessageError::NotOfAUnit", RefusalsResponses::ReadT13(Err(cortical_area::CreateMoveGroupsFeagiRequestMessageError::NotOfAUnit)));
    add("t13", "cortical_area::CreateMoveGroupsFeagiRequestMessageError::ListedTwice", RefusalsResponses::ReadT13(Err(cortical_area::CreateMoveGroupsFeagiRequestMessageError::ListedTwice)));
    add("t13", "cortical_area::CreateMoveGroupsFeagiRequestMessageError::GroupTaken", RefusalsResponses::ReadT13(Err(cortical_area::CreateMoveGroupsFeagiRequestMessageError::GroupTaken)));
    add("t13", "cortical_area::CreateMoveGroupsFeagiRequestMessageError::AreaUsedByAgent", RefusalsResponses::ReadT13(Err(cortical_area::CreateMoveGroupsFeagiRequestMessageError::AreaUsedByAgent)));
    add("t13", "cortical_area::CreateMoveGroupsFeagiRequestMessageError::AreaOwned", RefusalsResponses::ReadT13(Err(cortical_area::CreateMoveGroupsFeagiRequestMessageError::AreaOwned)));
    add("t13", "cortical_area::CreateMoveGroupsFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT13(Err(cortical_area::CreateMoveGroupsFeagiRequestMessageError::NotImplemented)));
    add("t14", "cortical_area::EditResetWeightsFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT14(Err(cortical_area::EditResetWeightsFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t14", "cortical_area::EditResetWeightsFeagiRequestMessageError::EmptyAreaList", RefusalsResponses::ReadT14(Err(cortical_area::EditResetWeightsFeagiRequestMessageError::EmptyAreaList)));
    add("t14", "cortical_area::EditResetWeightsFeagiRequestMessageError::ConnectomeEditFailed", RefusalsResponses::ReadT14(Err(cortical_area::EditResetWeightsFeagiRequestMessageError::ConnectomeEditFailed)));
    add("t14", "cortical_area::EditResetWeightsFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT14(Err(cortical_area::EditResetWeightsFeagiRequestMessageError::EngineDamaged)));
    add("t14", "cortical_area::EditResetWeightsFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT14(Err(cortical_area::EditResetWeightsFeagiRequestMessageError::NotImplemented)));
    add("t15", "cortical_area::ReadParameterSchemaFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT15(Err(cortical_area::ReadParameterSchemaFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t15", "cortical_area::ReadParameterSchemaFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT15(Err(cortical_area::ReadParameterSchemaFeagiRequestMessageError::NotImplemented)));
    add("t16", "cortical_area::ReadVoxelNeuronsFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT16(Err(cortical_area::ReadVoxelNeuronsFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t16", "cortical_area::ReadVoxelNeuronsFeagiRequestMessageError::IntrospectionUnavailable", RefusalsResponses::ReadT16(Err(cortical_area::ReadVoxelNeuronsFeagiRequestMessageError::IntrospectionUnavailable)));
    add("t16", "cortical_area::ReadVoxelNeuronsFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT16(Err(cortical_area::ReadVoxelNeuronsFeagiRequestMessageError::NotImplemented)));
    add("t17", "cortical_area::ReadMemoryFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT17(Err(cortical_area::ReadMemoryFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t17", "cortical_area::ReadMemoryFeagiRequestMessageError::NotAMemoryArea", RefusalsResponses::ReadT17(Err(cortical_area::ReadMemoryFeagiRequestMessageError::NotAMemoryArea)));
    add("t17", "cortical_area::ReadMemoryFeagiRequestMessageError::InvalidCorticalId", RefusalsResponses::ReadT17(Err(cortical_area::ReadMemoryFeagiRequestMessageError::InvalidCorticalId)));
    add("t17", "cortical_area::ReadMemoryFeagiRequestMessageError::IntrospectionUnavailable", RefusalsResponses::ReadT17(Err(cortical_area::ReadMemoryFeagiRequestMessageError::IntrospectionUnavailable)));
    add("t17", "cortical_area::ReadMemoryFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT17(Err(cortical_area::ReadMemoryFeagiRequestMessageError::NotImplemented)));
    add("t19", "cortical_area::ReadAreaMemoryUsageFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT19(Err(cortical_area::ReadAreaMemoryUsageFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t19", "cortical_area::ReadAreaMemoryUsageFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT19(Err(cortical_area::ReadAreaMemoryUsageFeagiRequestMessageError::NotImplemented)));
    add("t20", "cortical_area::CreateCorticalAreaPropertiesFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT20(Err(cortical_area::CreateCorticalAreaPropertiesFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t20", "cortical_area::CreateCorticalAreaPropertiesFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT20(Err(cortical_area::CreateCorticalAreaPropertiesFeagiRequestMessageError::NotImplemented)));
    add("t21", "cortical_area::CreateVoxelNeuronsFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT21(Err(cortical_area::CreateVoxelNeuronsFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t21", "cortical_area::CreateVoxelNeuronsFeagiRequestMessageError::IntrospectionUnavailable", RefusalsResponses::ReadT21(Err(cortical_area::CreateVoxelNeuronsFeagiRequestMessageError::IntrospectionUnavailable)));
    add("t21", "cortical_area::CreateVoxelNeuronsFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT21(Err(cortical_area::CreateVoxelNeuronsFeagiRequestMessageError::NotImplemented)));
    add("t22", "cortical_area::EditResetFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT22(Err(cortical_area::EditResetFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t22", "cortical_area::EditResetFeagiRequestMessageError::EmptyAreaList", RefusalsResponses::ReadT22(Err(cortical_area::EditResetFeagiRequestMessageError::EmptyAreaList)));
    add("t22", "cortical_area::EditResetFeagiRequestMessageError::ConnectomeEditFailed", RefusalsResponses::ReadT22(Err(cortical_area::EditResetFeagiRequestMessageError::ConnectomeEditFailed)));
    add("t22", "cortical_area::EditResetFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT22(Err(cortical_area::EditResetFeagiRequestMessageError::EngineDamaged)));
    add("t22", "cortical_area::EditResetFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT22(Err(cortical_area::EditResetFeagiRequestMessageError::NotImplemented)));
    add("t23", "cortical_area::EditLearningFrozenFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT23(Err(cortical_area::EditLearningFrozenFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t23", "cortical_area::EditLearningFrozenFeagiRequestMessageError::NotAMemoryArea", RefusalsResponses::ReadT23(Err(cortical_area::EditLearningFrozenFeagiRequestMessageError::NotAMemoryArea)));
    add("t23", "cortical_area::EditLearningFrozenFeagiRequestMessageError::ConnectomeEditFailed", RefusalsResponses::ReadT23(Err(cortical_area::EditLearningFrozenFeagiRequestMessageError::ConnectomeEditFailed)));
    add("t23", "cortical_area::EditLearningFrozenFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT23(Err(cortical_area::EditLearningFrozenFeagiRequestMessageError::EngineDamaged)));
    add("t23", "cortical_area::EditLearningFrozenFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT23(Err(cortical_area::EditLearningFrozenFeagiRequestMessageError::NotImplemented)));
    add("t24", "prelude::EditResetMappingWeightsFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT24(Err(prelude::EditResetMappingWeightsFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t24", "prelude::EditResetMappingWeightsFeagiRequestMessageError::MappingNotFound", RefusalsResponses::ReadT24(Err(prelude::EditResetMappingWeightsFeagiRequestMessageError::MappingNotFound)));
    add("t24", "prelude::EditResetMappingWeightsFeagiRequestMessageError::MemoryInputHasNoWeights", RefusalsResponses::ReadT24(Err(prelude::EditResetMappingWeightsFeagiRequestMessageError::MemoryInputHasNoWeights)));
    add("t24", "prelude::EditResetMappingWeightsFeagiRequestMessageError::ConnectomeEditFailed", RefusalsResponses::ReadT24(Err(prelude::EditResetMappingWeightsFeagiRequestMessageError::ConnectomeEditFailed)));
    add("t24", "prelude::EditResetMappingWeightsFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT24(Err(prelude::EditResetMappingWeightsFeagiRequestMessageError::EngineDamaged)));
    add("t24", "prelude::EditResetMappingWeightsFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT24(Err(prelude::EditResetMappingWeightsFeagiRequestMessageError::NotImplemented)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidMapping", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidMapping)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::MemoryInputTakesNoSettings", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::MemoryInputTakesNoSettings)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::OneLearnedConnection", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::OneLearnedConnection)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::LearnedConnectionMustLearn", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::LearnedConnectionMustLearn)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::MemoryConnectionsOneAtATime", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::MemoryConnectionsOneAtATime)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::MappingConflict", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::MappingConflict)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedSynapticDelay", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedSynapticDelay)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedMorphologyScalar", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedMorphologyScalar)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::UnknownModulator", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::UnknownModulator)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidModulators", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidModulators)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::LearningIntoRewardDriver", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::LearningIntoRewardDriver)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedPlasticity", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedPlasticity)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedRewardGatedPlasticity", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedRewardGatedPlasticity)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedRewardSource", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::UnsupportedRewardSource)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::MissingPlasticityConstant", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::MissingPlasticityConstant)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::MissingLtpMultiplier", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::MissingLtpMultiplier)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::MissingLtdMultiplier", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::MissingLtdMultiplier)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::MissingPlasticityWindow", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::MissingPlasticityWindow)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidPlasticityConstant", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidPlasticityConstant)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidLtpLtdMultiplier", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidLtpLtdMultiplier)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidPlasticityWindow", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidPlasticityWindow)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidPlasticityEta", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidPlasticityEta)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidMaxWeight", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidMaxWeight)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidEligibilityDecay", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidEligibilityDecay)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidOneSidedFiring", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::InvalidOneSidedFiring)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::NotImplemented)));
    add("t25", "prelude::EditMappingPropertiesFeagiRequestMessageError::BoardRule", RefusalsResponses::ReadT25(Err(prelude::EditMappingPropertiesFeagiRequestMessageError::BoardRule(words()))));
    add("t26", "prelude::ReadMappingFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT26(Err(prelude::ReadMappingFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t26", "prelude::ReadMappingFeagiRequestMessageError::InvalidStoredRule", RefusalsResponses::ReadT26(Err(prelude::ReadMappingFeagiRequestMessageError::InvalidStoredRule)));
    add("t26", "prelude::ReadMappingFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT26(Err(prelude::ReadMappingFeagiRequestMessageError::NotImplemented)));
    add("t27", "prelude::ReadPlasticityFrozenFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT27(Err(prelude::ReadPlasticityFrozenFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t27", "prelude::ReadPlasticityFrozenFeagiRequestMessageError::IntrospectionUnavailable", RefusalsResponses::ReadT27(Err(prelude::ReadPlasticityFrozenFeagiRequestMessageError::IntrospectionUnavailable)));
    add("t27", "prelude::ReadPlasticityFrozenFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT27(Err(prelude::ReadPlasticityFrozenFeagiRequestMessageError::NotImplemented)));
    add("t28", "prelude::CreateMappingPropertiesFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT28(Err(prelude::CreateMappingPropertiesFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t28", "prelude::CreateMappingPropertiesFeagiRequestMessageError::InvalidStoredRule", RefusalsResponses::ReadT28(Err(prelude::CreateMappingPropertiesFeagiRequestMessageError::InvalidStoredRule)));
    add("t28", "prelude::CreateMappingPropertiesFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT28(Err(prelude::CreateMappingPropertiesFeagiRequestMessageError::NotImplemented)));
    add("t29", "prelude::CreateAfferentsFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT29(Err(prelude::CreateAfferentsFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t29", "prelude::CreateAfferentsFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT29(Err(prelude::CreateAfferentsFeagiRequestMessageError::NotImplemented)));
    add("t30", "prelude::CreateEfferentsFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT30(Err(prelude::CreateEfferentsFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t30", "prelude::CreateEfferentsFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT30(Err(prelude::CreateEfferentsFeagiRequestMessageError::NotImplemented)));
    add("t31", "prelude::EditPlasticityFrozenFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT31(Err(prelude::EditPlasticityFrozenFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t31", "prelude::EditPlasticityFrozenFeagiRequestMessageError::MappingNotFound", RefusalsResponses::ReadT31(Err(prelude::EditPlasticityFrozenFeagiRequestMessageError::MappingNotFound)));
    add("t31", "prelude::EditPlasticityFrozenFeagiRequestMessageError::MappingDoesNotLearn", RefusalsResponses::ReadT31(Err(prelude::EditPlasticityFrozenFeagiRequestMessageError::MappingDoesNotLearn)));
    add("t31", "prelude::EditPlasticityFrozenFeagiRequestMessageError::ConnectomeEditFailed", RefusalsResponses::ReadT31(Err(prelude::EditPlasticityFrozenFeagiRequestMessageError::ConnectomeEditFailed)));
    add("t31", "prelude::EditPlasticityFrozenFeagiRequestMessageError::EngineDamaged", RefusalsResponses::ReadT31(Err(prelude::EditPlasticityFrozenFeagiRequestMessageError::EngineDamaged)));
    add("t31", "prelude::EditPlasticityFrozenFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT31(Err(prelude::EditPlasticityFrozenFeagiRequestMessageError::NotImplemented)));
    add("t32", "prelude::DeleteMappingFeagiRequestMessageError::CorticalAreaNotFound", RefusalsResponses::ReadT32(Err(prelude::DeleteMappingFeagiRequestMessageError::CorticalAreaNotFound)));
    add("t32", "prelude::DeleteMappingFeagiRequestMessageError::MappingConflict", RefusalsResponses::ReadT32(Err(prelude::DeleteMappingFeagiRequestMessageError::MappingConflict)));
    add("t32", "prelude::DeleteMappingFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT32(Err(prelude::DeleteMappingFeagiRequestMessageError::NotImplemented)));
    add("t33", "genome::CreateAmalgamationDestinationFeagiRequestMessageError::NoAmalgamationPending", RefusalsResponses::ReadT33(Err(genome::CreateAmalgamationDestinationFeagiRequestMessageError::NoAmalgamationPending)));
    add("t33", "genome::CreateAmalgamationDestinationFeagiRequestMessageError::AmalgamationIdMismatch", RefusalsResponses::ReadT33(Err(genome::CreateAmalgamationDestinationFeagiRequestMessageError::AmalgamationIdMismatch(error_words("Pending amalgamation_id mismatch: expected a, got b")))));
    add("t33", "genome::CreateAmalgamationDestinationFeagiRequestMessageError::Refused", RefusalsResponses::ReadT33(Err(genome::CreateAmalgamationDestinationFeagiRequestMessageError::Refused(error_words("words")))));
    add("t33", "genome::CreateAmalgamationDestinationFeagiRequestMessageError::Failed", RefusalsResponses::ReadT33(Err(genome::CreateAmalgamationDestinationFeagiRequestMessageError::Failed(error_words("words")))));
    add("t33", "genome::CreateAmalgamationDestinationFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT33(Err(genome::CreateAmalgamationDestinationFeagiRequestMessageError::NotImplemented)));
    add("t34", "genome_file::CreateResetFeagiRequestMessageError::TransitionInProgress", RefusalsResponses::ReadT34(Err(genome_file::CreateResetFeagiRequestMessageError::TransitionInProgress)));
    add("t34", "genome_file::CreateResetFeagiRequestMessageError::EngineGone", RefusalsResponses::ReadT34(Err(genome_file::CreateResetFeagiRequestMessageError::EngineGone)));
    add("t34", "genome_file::CreateResetFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT34(Err(genome_file::CreateResetFeagiRequestMessageError::NotImplemented)));
    add("t36", "prelude::WriteModulatorError::ModulatorNotFound", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::ModulatorNotFound)));
    add("t36", "prelude::WriteModulatorError::BlankName", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::BlankName)));
    add("t36", "prelude::WriteModulatorError::ModulatorNameTaken", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::ModulatorNameTaken)));
    add("t36", "prelude::WriteModulatorError::UnknownModulatorType", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::UnknownModulatorType)));
    add("t36", "prelude::WriteModulatorError::UnsupportedModulatorType", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::UnsupportedModulatorType)));
    add("t36", "prelude::WriteModulatorError::UnsupportedRecencyWindow", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::UnsupportedRecencyWindow)));
    add("t36", "prelude::WriteModulatorError::InvalidMagnitude", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::InvalidMagnitude)));
    add("t36", "prelude::WriteModulatorError::InvalidEffectDuration", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::InvalidEffectDuration)));
    add("t36", "prelude::WriteModulatorError::InvalidFullScale", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::InvalidFullScale)));
    add("t36", "prelude::WriteModulatorError::DriverNotFound", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::DriverNotFound)));
    add("t36", "prelude::WriteModulatorError::DriverTaken", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::DriverTaken)));
    add("t36", "prelude::WriteModulatorError::DriverCannotChange", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::DriverCannotChange)));
    add("t36", "prelude::WriteModulatorError::LearningIntoRewardDriver", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::LearningIntoRewardDriver)));
    add("t36", "prelude::WriteModulatorError::TooManyModulators", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::TooManyModulators)));
    add("t36", "prelude::WriteModulatorError::EngineDamaged", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::EngineDamaged)));
    add("t36", "prelude::WriteModulatorError::ConnectomeEditFailed", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::ConnectomeEditFailed)));
    add("t36", "prelude::WriteModulatorError::NotImplemented", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::NotImplemented)));
    add("t36", "prelude::WriteModulatorError::TypeInUse", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::TypeInUse { users: 2, first_user: ModulatorUserInfo::Area { cortical_area: id() } })));
    add("t36", "prelude::WriteModulatorError::TypeInUse", RefusalsResponses::ReadT36(Err(prelude::WriteModulatorError::TypeInUse { users: 2, first_user: ModulatorUserInfo::Connection { src_cortical_area: id(), dst_cortical_area: other_id() } })));
    add("t37", "prelude::DeleteModulatorError::ModulatorNotFound", RefusalsResponses::ReadT37(Err(prelude::DeleteModulatorError::ModulatorNotFound)));
    add("t37", "prelude::DeleteModulatorError::AreaUsedByAgent", RefusalsResponses::ReadT37(Err(prelude::DeleteModulatorError::AreaUsedByAgent)));
    add("t37", "prelude::DeleteModulatorError::EngineDamaged", RefusalsResponses::ReadT37(Err(prelude::DeleteModulatorError::EngineDamaged)));
    add("t37", "prelude::DeleteModulatorError::ConnectomeEditFailed", RefusalsResponses::ReadT37(Err(prelude::DeleteModulatorError::ConnectomeEditFailed)));
    add("t37", "prelude::DeleteModulatorError::NotImplemented", RefusalsResponses::ReadT37(Err(prelude::DeleteModulatorError::NotImplemented)));
    add("t37", "prelude::DeleteModulatorError::ModulatorInUse", RefusalsResponses::ReadT37(Err(prelude::DeleteModulatorError::ModulatorInUse { users: 2, first_user: ModulatorUserInfo::Area { cortical_area: id() } })));
    add("t37", "prelude::DeleteModulatorError::ModulatorInUse", RefusalsResponses::ReadT37(Err(prelude::DeleteModulatorError::ModulatorInUse { users: 2, first_user: ModulatorUserInfo::Connection { src_cortical_area: id(), dst_cortical_area: other_id() } })));
    add("t38", "prelude::ReadModulatorFeagiRequestMessageError::ModulatorNotFound", RefusalsResponses::ReadT38(Err(prelude::ReadModulatorFeagiRequestMessageError::ModulatorNotFound)));
    add("t38", "prelude::ReadModulatorFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT38(Err(prelude::ReadModulatorFeagiRequestMessageError::NotImplemented)));
    add("t39", "prelude::ReadModulatorUsageFeagiRequestMessageError::ModulatorNotFound", RefusalsResponses::ReadT39(Err(prelude::ReadModulatorUsageFeagiRequestMessageError::ModulatorNotFound)));
    add("t39", "prelude::ReadModulatorUsageFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT39(Err(prelude::ReadModulatorUsageFeagiRequestMessageError::NotImplemented)));
    add("t40", "prelude::EditModulatorRenameFeagiRequestMessageError::ModulatorNotFound", RefusalsResponses::ReadT40(Err(prelude::EditModulatorRenameFeagiRequestMessageError::ModulatorNotFound)));
    add("t40", "prelude::EditModulatorRenameFeagiRequestMessageError::ModulatorNameTaken", RefusalsResponses::ReadT40(Err(prelude::EditModulatorRenameFeagiRequestMessageError::ModulatorNameTaken)));
    add("t40", "prelude::EditModulatorRenameFeagiRequestMessageError::BlankName", RefusalsResponses::ReadT40(Err(prelude::EditModulatorRenameFeagiRequestMessageError::BlankName)));
    add("t40", "prelude::EditModulatorRenameFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT40(Err(prelude::EditModulatorRenameFeagiRequestMessageError::NotImplemented)));
    add("t41", "prelude::CreateMorphologyFeagiRequestMessageError::UnknownMorphologyType", RefusalsResponses::ReadT41(Err(prelude::CreateMorphologyFeagiRequestMessageError::UnknownMorphologyType)));
    add("t41", "prelude::CreateMorphologyFeagiRequestMessageError::InvalidParameters", RefusalsResponses::ReadT41(Err(prelude::CreateMorphologyFeagiRequestMessageError::InvalidParameters)));
    add("t41", "prelude::CreateMorphologyFeagiRequestMessageError::PatternsWrongShape", RefusalsResponses::ReadT41(Err(prelude::CreateMorphologyFeagiRequestMessageError::PatternsWrongShape)));
    add("t41", "prelude::CreateMorphologyFeagiRequestMessageError::MorphologyNameTaken", RefusalsResponses::ReadT41(Err(prelude::CreateMorphologyFeagiRequestMessageError::MorphologyNameTaken)));
    add("t41", "prelude::CreateMorphologyFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT41(Err(prelude::CreateMorphologyFeagiRequestMessageError::NotImplemented)));
    add("t41", "prelude::CreateMorphologyFeagiRequestMessageError::UnreadablePattern", RefusalsResponses::ReadT41(Err(prelude::CreateMorphologyFeagiRequestMessageError::UnreadablePattern(PatternTextError { pair: 1, side: MappingEnd::Source, axis: PatternAxis::X, reason: PatternTextElementError::Unreadable }))));
    add("t41", "prelude::CreateMorphologyFeagiRequestMessageError::UnreadablePattern", RefusalsResponses::ReadT41(Err(prelude::CreateMorphologyFeagiRequestMessageError::UnreadablePattern(PatternTextError { pair: 2, side: MappingEnd::Destination, axis: PatternAxis::Y, reason: PatternTextElementError::Negative }))));
    add("t41", "prelude::CreateMorphologyFeagiRequestMessageError::UnreadablePattern", RefusalsResponses::ReadT41(Err(prelude::CreateMorphologyFeagiRequestMessageError::UnreadablePattern(PatternTextError { pair: 3, side: MappingEnd::Source, axis: PatternAxis::Z, reason: PatternTextElementError::TooLarge }))));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::MorphologyNotFound", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::MorphologyNotFound)));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::MorphologyBuiltIn", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::MorphologyBuiltIn)));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::UnknownMorphologyType", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::UnknownMorphologyType)));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::InvalidParameters", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::InvalidParameters)));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::PatternsWrongShape", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::PatternsWrongShape)));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::DoesNotFitMapping", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::DoesNotFitMapping)));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::MappingConflict", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::MappingConflict)));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::NotImplemented)));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::UnreadablePattern", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::UnreadablePattern(PatternTextError { pair: 1, side: MappingEnd::Source, axis: PatternAxis::X, reason: PatternTextElementError::Unreadable }))));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::UnreadablePattern", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::UnreadablePattern(PatternTextError { pair: 2, side: MappingEnd::Destination, axis: PatternAxis::Y, reason: PatternTextElementError::Negative }))));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::UnreadablePattern", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::UnreadablePattern(PatternTextError { pair: 3, side: MappingEnd::Source, axis: PatternAxis::Z, reason: PatternTextElementError::TooLarge }))));
    add("t42", "prelude::EditMorphologyFeagiRequestMessageError::BoardRule", RefusalsResponses::ReadT42(Err(prelude::EditMorphologyFeagiRequestMessageError::BoardRule(words()))));
    add("t43", "prelude::ReadInfoFeagiRequestMessageError::MorphologyNotFound", RefusalsResponses::ReadT43(Err(prelude::ReadInfoFeagiRequestMessageError::MorphologyNotFound)));
    add("t43", "prelude::ReadInfoFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT43(Err(prelude::ReadInfoFeagiRequestMessageError::NotImplemented)));
    add("t44", "prelude::CreateMorphologyPropertiesFeagiRequestMessageError::MorphologyNotFound", RefusalsResponses::ReadT44(Err(prelude::CreateMorphologyPropertiesFeagiRequestMessageError::MorphologyNotFound)));
    add("t44", "prelude::CreateMorphologyPropertiesFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT44(Err(prelude::CreateMorphologyPropertiesFeagiRequestMessageError::NotImplemented)));
    add("t45", "prelude::EditRenameFeagiRequestMessageError::MorphologyNotFound", RefusalsResponses::ReadT45(Err(prelude::EditRenameFeagiRequestMessageError::MorphologyNotFound)));
    add("t45", "prelude::EditRenameFeagiRequestMessageError::MorphologyBuiltIn", RefusalsResponses::ReadT45(Err(prelude::EditRenameFeagiRequestMessageError::MorphologyBuiltIn)));
    add("t45", "prelude::EditRenameFeagiRequestMessageError::MorphologyIdTaken", RefusalsResponses::ReadT45(Err(prelude::EditRenameFeagiRequestMessageError::MorphologyIdTaken)));
    add("t45", "prelude::EditRenameFeagiRequestMessageError::BlankName", RefusalsResponses::ReadT45(Err(prelude::EditRenameFeagiRequestMessageError::BlankName)));
    add("t45", "prelude::EditRenameFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT45(Err(prelude::EditRenameFeagiRequestMessageError::NotImplemented)));
    add("t46", "prelude::DeleteMorphologyFeagiRequestMessageError::MorphologyNotFound", RefusalsResponses::ReadT46(Err(prelude::DeleteMorphologyFeagiRequestMessageError::MorphologyNotFound)));
    add("t46", "prelude::DeleteMorphologyFeagiRequestMessageError::MorphologyBuiltIn", RefusalsResponses::ReadT46(Err(prelude::DeleteMorphologyFeagiRequestMessageError::MorphologyBuiltIn)));
    add("t46", "prelude::DeleteMorphologyFeagiRequestMessageError::MorphologyInUse", RefusalsResponses::ReadT46(Err(prelude::DeleteMorphologyFeagiRequestMessageError::MorphologyInUse)));
    add("t46", "prelude::DeleteMorphologyFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT46(Err(prelude::DeleteMorphologyFeagiRequestMessageError::NotImplemented)));
    add("t47", "region::EditRegionError::NotImplemented", RefusalsResponses::ReadT47(Err(region::EditRegionError::NotImplemented)));
    add("t47", "region::EditRegionError::BlankTitle", RefusalsResponses::ReadT47(Err(region::EditRegionError::BlankTitle)));
    add("t47", "region::EditRegionError::InvalidRegionId", RefusalsResponses::ReadT47(Err(region::EditRegionError::InvalidRegionId)));
    add("t47", "region::EditRegionError::RegionIdTaken", RefusalsResponses::ReadT47(Err(region::EditRegionError::RegionIdTaken)));
    add("t47", "region::EditRegionError::RegionNotFound", RefusalsResponses::ReadT47(Err(region::EditRegionError::RegionNotFound)));
    add("t47", "region::EditRegionError::NoRegionToDelete", RefusalsResponses::ReadT47(Err(region::EditRegionError::NoRegionToDelete)));
    add("t47", "region::EditRegionError::ParentRegionNotFound", RefusalsResponses::ReadT47(Err(region::EditRegionError::ParentRegionNotFound)));
    add("t47", "region::EditRegionError::RootRegion", RefusalsResponses::ReadT47(Err(region::EditRegionError::RootRegion)));
    add("t47", "region::EditRegionError::CorticalAreaNotFound", RefusalsResponses::ReadT47(Err(region::EditRegionError::CorticalAreaNotFound)));
    add("t47", "region::EditRegionError::MemberNotFound", RefusalsResponses::ReadT47(Err(region::EditRegionError::MemberNotFound)));
    add("t47", "region::EditRegionError::RegionInsideItself", RefusalsResponses::ReadT47(Err(region::EditRegionError::RegionInsideItself)));
    add("t47", "region::EditRegionError::EmptyRequest", RefusalsResponses::ReadT47(Err(region::EditRegionError::EmptyRequest)));
    add("t47", "region::EditRegionError::NothingToChange", RefusalsResponses::ReadT47(Err(region::EditRegionError::NothingToChange)));
    add("t47", "region::EditRegionError::TwinBelongsToMemory", RefusalsResponses::ReadT47(Err(region::EditRegionError::TwinBelongsToMemory)));
    add("t47", "region::EditRegionError::AreaUsedByAgent", RefusalsResponses::ReadT47(Err(region::EditRegionError::AreaUsedByAgent)));
    add("t47", "region::EditRegionError::AreaOwned", RefusalsResponses::ReadT47(Err(region::EditRegionError::AreaOwned)));
    add("t47", "region::EditRegionError::EngineRefusedRemoval", RefusalsResponses::ReadT47(Err(region::EditRegionError::EngineRefusedRemoval)));
    add("t47", "region::EditRegionError::EngineDamaged", RefusalsResponses::ReadT47(Err(region::EditRegionError::EngineDamaged)));
    add("t47", "region::EditRegionError::ConnectomeEditFailed", RefusalsResponses::ReadT47(Err(region::EditRegionError::ConnectomeEditFailed)));
    add("t47", "region::EditRegionError::AreaNotAllowedInRoot", RefusalsResponses::ReadT47(Err(region::EditRegionError::AreaNotAllowedInRoot(id()))));
    add("t47", "region::EditRegionError::AreaOnlyAllowedInRoot", RefusalsResponses::ReadT47(Err(region::EditRegionError::AreaOnlyAllowedInRoot(id()))));
    add("t47", "region::EditRegionError::BoardRule", RefusalsResponses::ReadT47(Err(region::EditRegionError::BoardRule(words()))));
    add("t47", "region::EditRegionError::InvalidPorts", RefusalsResponses::ReadT47(Err(region::EditRegionError::InvalidPorts(words()))));
    add("t47", "region::EditRegionError::PortRefused", RefusalsResponses::ReadT47(Err(region::EditRegionError::PortRefused(words()))));
    add("t47", "region::EditRegionError::FieldRequired", RefusalsResponses::ReadT47(Err(region::EditRegionError::FieldRequired(RequiredRegionField::CorticalAreaId))));
    add("t47", "region::EditRegionError::FieldNotSupported", RefusalsResponses::ReadT47(Err(region::EditRegionError::FieldNotSupported(UnsupportedRegionField::Other))));
    add("t47", "region::EditRegionError::ModulatorUsedOutside", RefusalsResponses::ReadT47(Err(region::EditRegionError::ModulatorUsedOutside { area: id(), users: 2 })));
    add("t48", "region::ReadRegionFeagiRequestMessageError::RegionNotFound", RefusalsResponses::ReadT48(Err(region::ReadRegionFeagiRequestMessageError::RegionNotFound)));
    add("t48", "region::ReadRegionFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT48(Err(region::ReadRegionFeagiRequestMessageError::NotImplemented)));
    add("t49", "region::CreateCloneFeagiRequestMessageError::RegionNotFound", RefusalsResponses::ReadT49(Err(region::CreateCloneFeagiRequestMessageError::RegionNotFound)));
    add("t49", "region::CreateCloneFeagiRequestMessageError::RootRegionNotCloneable", RefusalsResponses::ReadT49(Err(region::CreateCloneFeagiRequestMessageError::RootRegionNotCloneable)));
    add("t49", "region::CreateCloneFeagiRequestMessageError::AmalgamationAlreadyPending", RefusalsResponses::ReadT49(Err(region::CreateCloneFeagiRequestMessageError::AmalgamationAlreadyPending)));
    add("t49", "region::CreateCloneFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT49(Err(region::CreateCloneFeagiRequestMessageError::NotImplemented)));
    add("t50", "stub_errors::LegacyStubError::NotYetImplemented", RefusalsResponses::ReadT50(Err(stub_errors::LegacyStubError::NotYetImplemented)));
    add("t50", "stub_errors::LegacyStubError::NotImplemented", RefusalsResponses::ReadT50(Err(stub_errors::LegacyStubError::NotImplemented)));
    add("t51", "FeagiUnexpectedError::UnexpectedError", RefusalsResponses::ReadT51(Err(FeagiUnexpectedError::UnexpectedError)));
    add("t51", "FeagiUnexpectedError::NotImplemented", RefusalsResponses::ReadT51(Err(FeagiUnexpectedError::NotImplemented)));
    add("t52", "genome::ApplyChangeError::NotImplemented", RefusalsResponses::ReadT52(Err(genome::ApplyChangeError::NotImplemented)));
    add("t52", "genome::ApplyChangeError::NotFound", RefusalsResponses::ReadT52(Err(genome::ApplyChangeError::NotFound)));
    add("t52", "genome::ApplyChangeError::Taken", RefusalsResponses::ReadT52(Err(genome::ApplyChangeError::Taken)));
    add("t52", "genome::ApplyChangeError::Refused", RefusalsResponses::ReadT52(Err(genome::ApplyChangeError::Refused)));
    add("t52", "genome::ApplyChangeError::FieldsNotSupported", RefusalsResponses::ReadT52(Err(genome::ApplyChangeError::FieldsNotSupported(names()))));
    add("t52", "genome::ApplyChangeError::NothingToChange", RefusalsResponses::ReadT52(Err(genome::ApplyChangeError::NothingToChange)));
    add("t52", "genome::ApplyChangeError::PartlyMade", RefusalsResponses::ReadT52(Err(genome::ApplyChangeError::PartlyMade)));
    add("t52", "genome::ApplyChangeError::EngineFailed", RefusalsResponses::ReadT52(Err(genome::ApplyChangeError::EngineFailed)));
    add("t53", "connectome::ForgetAgentError::NotAnAgentId", RefusalsResponses::ReadT53(Err(connectome::ForgetAgentError::NotAnAgentId)));
    add("t53", "connectome::ForgetAgentError::UnknownAgent", RefusalsResponses::ReadT53(Err(connectome::ForgetAgentError::UnknownAgent)));
    add("t53", "connectome::ForgetAgentError::AgentConnected", RefusalsResponses::ReadT53(Err(connectome::ForgetAgentError::AgentConnected)));
    add("t53", "connectome::ForgetAgentError::NotImplemented", RefusalsResponses::ReadT53(Err(connectome::ForgetAgentError::NotImplemented)));
    add("t54", "connectome::EditAgentAreasScopeFeagiRequestMessageError::EmptyScope", RefusalsResponses::ReadT54(Err(connectome::EditAgentAreasScopeFeagiRequestMessageError::EmptyScope)));
    add("t54", "connectome::EditAgentAreasScopeFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT54(Err(connectome::EditAgentAreasScopeFeagiRequestMessageError::NotImplemented)));
    add("t55", "UnlockPlateError::Forget", RefusalsResponses::ReadT55(Err(UnlockPlateError::Forget(connectome::ForgetAgentError::NotAnAgentId))));
    add("t55", "UnlockPlateError::Forget", RefusalsResponses::ReadT55(Err(UnlockPlateError::Forget(connectome::ForgetAgentError::UnknownAgent))));
    add("t55", "UnlockPlateError::Forget", RefusalsResponses::ReadT55(Err(UnlockPlateError::Forget(connectome::ForgetAgentError::AgentConnected))));
    add("t55", "UnlockPlateError::NotImplemented", RefusalsResponses::ReadT55(Err(UnlockPlateError::NotImplemented)));
    add("t56", "EditIoPlatesMoveFeagiRequestMessageError::NotAvailable", RefusalsResponses::ReadT56(Err(EditIoPlatesMoveFeagiRequestMessageError::NotAvailable)));
    add("t56", "EditIoPlatesMoveFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT56(Err(EditIoPlatesMoveFeagiRequestMessageError::NotImplemented)));
    add("t57", "EditIoPlateScopeFeagiRequestMessageError::EmptyScope", RefusalsResponses::ReadT57(Err(EditIoPlateScopeFeagiRequestMessageError::EmptyScope)));
    add("t57", "EditIoPlateScopeFeagiRequestMessageError::NotImplemented", RefusalsResponses::ReadT57(Err(EditIoPlateScopeFeagiRequestMessageError::NotImplemented)));
    refusals
}

/// The status and the body of the reply, as sent
fn call(address: SocketAddr, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    write!(stream, "GET /refusals/{path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("response has a status line");
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .expect("response has a body");
    (status, body)
}

#[test]
fn every_refusal_is_answered_as_recorded() {
    let (calls, answers): (Vec<_>, VecDeque<_>) = every_refusal().into_iter().map(|(path, name, response)| ((path, name), response)).unzip();
    let (requester, responder) = RefusalsRequestCategory::spawn_alloc_requester_responser_pair(4);
    let responder_thread = std::thread::spawn(move || {
        let mut answers = answers;
        block_on_thread(async move {
            while responder
                .async_process_next(async |_request| answers.pop_front().expect("one answer per call"))
                .await
                .is_ok()
            {}
        })
    });
    let address = free_address();
    let configurables = RefusalsRequestCategory::EMPTY_CONFIGURABLES.expect("no configurables");
    // Nothing is asked about agents here
    let ((agents, _), _) = create_agent_question_channels();
    let (mut server, ()) = StdRestServerBuilder::<Group>::new(address)
        .with_forms(OldFormats::new(agents))
        .build_worker(&FeagiStdThreadSpawner, (requester, configurables))
        .expect("REST server starts");

    let mut replies = String::new();
    for (path, name) in calls {
        let (status, body) = call(address, path);
        writeln!(replies, "{name} {status} {body}").unwrap();
    }
    block_on_thread(server.stop()).expect("REST server acknowledges stopping");
    server.join().expect("REST server worker did not panic");
    responder_thread.join().unwrap();

    let recorded = include_str!("refusals_over_rest/recorded.txt");
    if replies != recorded {
        let written = std::env::temp_dir().join("refusals.txt");
        std::fs::write(&written, &replies).unwrap();
        let first = replies.lines().zip(recorded.lines()).find(|(reply, expected)| reply != expected);
        panic!(
            "replies differ from the recorded ones, first: {first:?}. All are in {}",
            written.display()
        );
    }
}
