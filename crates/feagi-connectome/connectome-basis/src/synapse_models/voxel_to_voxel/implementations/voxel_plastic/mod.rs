//! The `VoxelPlastic` synapse model: a voxel to voxel model in which every synapse has a weight of its
//! own, and learns it by the settings in [`crate::synapse_models::plasticity`]

pub mod float_32;

use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::plasticity::{PlasticityRuleError, PlasticityRuleSettings, SynapseLearning};
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapperEnum, VoxelToVoxelGeneratedSynapseMapping};
use crate::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::synapse_models::voxel_to_voxel::payload_tag::{
    SMV2VDataTag, SMVoxelToVoxelSynaptogenesisGeneratorParametersTag, SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisPropertiesTag,
};
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageTag};
use crate::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use crate::synapse_models::voxel_to_voxel::synaptogenesis::synapse_functions::VoxelToVoxelSynapseInternalGeneration;
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::synaptogenesis::{VoxelToVoxelSynaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator};
use crate::synapse_models::voxel_to_voxel::{SynapseV2VModelDefinition, SynapseV2VModelParameter};
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedElementBase};

/// The Plastic V2V synapse passes on what it gets by a weight, which changes with what both of its ends do
pub trait SMV2VPlasticDefinition:
    SynapseV2VModelDefinition<
        AxonBundleDataProperties = SMV2VPlasticDataAxonBundleProperties,
        AxonBundleDataInternal = SMV2VPlasticDataAxonBundleInternal,
        AxonBundleDataScratch = SMV2VPlasticDataAxonBundleScratch<Self>,
        AxonBundleDataVariance = (),
        SynapseDataInternal = SynapseLearning<<Self as SMV2VPlasticDefinition>::Weight>,
        SynapseDataScratch = (),
        SynapseDataVariance = (),
        DefinitionQuantEnum = SMV2VPlasticQuantDefinition,
    >
{
    /// Of the weight and the trace of a synapse
    type Weight: QuantizedDecimalUnwrappedTrait;
}

//region Enums

/// Describes the quantization of the Voxel Plastic Synapse Model
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub enum SMV2VPlasticQuantDefinition {
    Float32(SMV2VPlasticFloat32Definition),
}

/// Data of payload tag `P` for a given quantization of the Voxel Plastic Synapse Model
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "P::Of<SMV2VPlasticFloat32Definition>: ::serde::Serialize",
    deserialize = "P::Of<SMV2VPlasticFloat32Definition>: ::serde::Deserialize<'de>"
))]
pub enum SMV2VPlasticQuantEnum<P: SMV2VDataTag> {
    Float32(P::Of<SMV2VPlasticFloat32Definition>),
}

impl<P: SMV2VDataTag> SMV2VPlasticQuantEnum<P> {
    /// The quantization of the data held
    pub const fn quant_kind(&self) -> SMV2VPlasticQuantDefinition {
        match self {
            Self::Float32(_) => SMV2VPlasticQuantDefinition::Float32(SMV2VPlasticFloat32Definition),
        }
    }
}

impl<P: SMV2VDataTag> Clone for SMV2VPlasticQuantEnum<P>
where
    P::Of<SMV2VPlasticFloat32Definition>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Float32(v) => Self::Float32(v.clone()),
        }
    }
}

impl<P: SMV2VDataTag> core::fmt::Debug for SMV2VPlasticQuantEnum<P>
where
    P::Of<SMV2VPlasticFloat32Definition>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Float32(v) => f.debug_tuple("Float32").field(v).finish(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
    /// Copies out the parameters of the generator, leaving its connectivity rule mapper behind
    pub fn copy_parameters(&self) -> SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorParametersTag> {
        match self {
            Self::Float32(generator) => SMV2VPlasticQuantEnum::Float32(generator.copy_parameters()),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
    /// Copies out the properties of the generator, which is all a genome says about it
    pub fn copy_properties(&self) -> SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisPropertiesTag> {
        match self {
            Self::Float32(generator) => SMV2VPlasticQuantEnum::Float32(generator.copy_properties()),
        }
    }
}

impl SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisPropertiesTag> {
    /// Builds the generator from these properties and the mapper of its connectivity rule. The brain's
    /// part starts at its default (not frozen) and the rest is worked out again. Refuses properties the
    /// model cannot learn with
    pub fn into_generator_with_mapper<FIQ: FeagiIndexQuantization>(
        self,
        mapper: ConnectivityRuleMapperEnum<FIQ>,
    ) -> Result<SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>, SMV2VPlasticPropertiesError> {
        match self {
            Self::Float32(properties) => Ok(SMV2VPlasticQuantEnum::Float32(VoxelToVoxelSynaptogenesisGenerator::new(
                mapper,
                plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties)?,
            ))),
        }
    }
}

impl SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorParametersTag> {
    /// Builds the generator from these parameters and the mapper of its connectivity rule
    pub fn into_generator_with_mapper<FIQ: FeagiIndexQuantization>(
        self,
        mapper: ConnectivityRuleMapperEnum<FIQ>,
    ) -> SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Float32(parameters) => SMV2VPlasticQuantEnum::Float32(VoxelToVoxelSynaptogenesisGenerator::new(mapper, parameters)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>>
    for SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>
{
    fn from(value: SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            SMV2VPlasticQuantEnum::Float32(g) => Self::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Generator(g)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>>>
    for SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>
{
    fn from(value: SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>>) -> Self {
        match value {
            SMV2VPlasticQuantEnum::Float32(s) => Self::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(s)),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    /// Converts to a generator. What the synapses learned is dropped
    pub fn into_generator(self) -> SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Float32(v) => SMV2VPlasticQuantEnum::Float32(v.into_generator()),
        }
    }

    /// Copies this as a generator. What the synapses learned is left out
    pub fn copy_as_generator(&self) -> SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
        match self {
            Self::Float32(v) => SMV2VPlasticQuantEnum::Float32(v.copy_as_generator()),
        }
    }
}

impl<P: SMV2VDataTag> From<SMV2VPlasticQuantEnum<P>> for SMV2VData<P> {
    fn from(value: SMV2VPlasticQuantEnum<P>) -> Self {
        SMV2VData::Plastic(value)
    }
}

//endregion

//region Data

/// When the synapses of an axon bundle learn.
///
/// Genome files store the variants by position, so new ones go last and the order stays as it is
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
pub enum PlasticityMode {
    /// Never, but they keep what they learned before
    #[default]
    Off,
    /// Whenever their ends fire together or apart. If a reward modulator acts on the axon bundle, only
    /// with its reward
    CoFiring,
    /// Only with the reward of a modulator. Without any modulator that gives one, never
    RewardGated,
}

/// What a genome says about a plastic axon bundle.
///
/// Genome files store the fields by position, so a change of the fields changes the genome file
#[derive(Clone, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMV2VPlasticDataAxonBundleProperties {
    /// The weight every synapse starts with. Not below 0
    pub start_weight: f32,
    /// If synapses lower the potential of their destination neuron instead of raising it. Learning never
    /// turns one into the other
    pub is_inhibitory: bool,
    pub mode: PlasticityMode,
    pub rule: PlasticityRuleSettings,
}

impl<SM: SMV2VPlasticDefinition> SynapseV2VModelParameter<SM> for SMV2VPlasticDataAxonBundleProperties {}

/// Belongs to a brain and not to its genome
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMV2VPlasticDataAxonBundleInternal {
    /// Keeps all weights and traces exactly as they are until it is switched off again
    pub is_frozen: bool,
}

impl<SM: SMV2VPlasticDefinition> SynapseV2VModelParameter<SM> for SMV2VPlasticDataAxonBundleInternal {}

/// What the synapses of an axon bundle do in a burst
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BurstLearning {
    /// Nothing, not even their traces change
    #[default]
    Rests,
    /// Their traces change, their weights don't
    TracesOnly,
    Reward,
    Punishment,
}

/// What a burst engine works out from the settings for the burst it runs, anew in every burst
#[derive(Clone, Copy, PartialEq, Debug, ::serde::Serialize, ::serde::Deserialize)]
#[serde(from = "ScratchSaved", into = "ScratchSaved", bound = "")]
pub struct SMV2VPlasticDataAxonBundleScratch<SM: SMV2VPlasticDefinition> {
    pub learning: BurstLearning,
    /// What is left of a trace after this burst
    pub trace_decay: SM::Weight,
    /// Learning rate and signal together
    pub scale: SM::Weight,
    pub step_up: SM::Weight,
    pub step_down: SM::Weight,
    /// What the trace goes down by if only one end fired: 1 or 0
    pub apart: SM::Weight,
    /// Raising a weight stops here. Infinity for no limit, which is why none of this is saved
    pub max_weight: SM::Weight,
    /// Times what a synapse passes on: -1 for inhibitory synapses, else 1
    pub sign: SM::Weight,
}

impl<SM: SMV2VPlasticDefinition> Default for SMV2VPlasticDataAxonBundleScratch<SM> {
    fn default() -> Self {
        let zero = SM::Weight::QUANT_ZERO;
        Self {
            learning: BurstLearning::Rests,
            trace_decay: zero,
            scale: zero,
            step_up: zero,
            step_down: zero,
            apart: zero,
            max_weight: zero,
            sign: zero,
        }
    }
}

/// The saved form of the scratch: nothing
#[derive(::serde::Serialize, ::serde::Deserialize)]
struct ScratchSaved;

impl<SM: SMV2VPlasticDefinition> From<ScratchSaved> for SMV2VPlasticDataAxonBundleScratch<SM> {
    fn from(_: ScratchSaved) -> Self {
        Self::default()
    }
}

impl<SM: SMV2VPlasticDefinition> From<SMV2VPlasticDataAxonBundleScratch<SM>> for ScratchSaved {
    fn from(_: SMV2VPlasticDataAxonBundleScratch<SM>) -> Self {
        ScratchSaved
    }
}

impl<SM: SMV2VPlasticDefinition> SynapseV2VModelParameter<SM> for SMV2VPlasticDataAxonBundleScratch<SM> {}

impl<SM: SMV2VPlasticDefinition> SynapseV2VModelParameter<SM> for SynapseLearning<SM::Weight> {}

/// Starts every synapse with the weight of its axon bundle
#[derive(Clone, Copy, Debug, Default, ::serde::Serialize, ::serde::Deserialize)]
pub struct SMV2VPlasticSynapseInternalGeneration;

impl<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticDefinition> VoxelToVoxelSynapseInternalGeneration<FIQ, SM> for SMV2VPlasticSynapseInternalGeneration {
    fn generate_synapse_internal(
        _synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
        _source_layout: &NeuronLayoutVoxel<FIQ>,
        _destination_layout: &NeuronLayoutVoxel<FIQ>,
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
    ) -> SynapseLearning<SM::Weight> {
        SynapseLearning::new(SM::Weight::from_quantization(axon_bundle_properties.start_weight))
    }
}

/// What a generator of this model needs, with everything that follows from the properties worked out
pub fn plastic_generator_parameters<SM: SMV2VPlasticDefinition>(
    properties: SMV2VPlasticDataAxonBundleProperties,
) -> Result<VoxelToVoxelSynaptogenesisGeneratorParameters<SM>, SMV2VPlasticPropertiesError> {
    if !(properties.start_weight >= 0.0 && properties.start_weight.is_finite()) {
        return Err(SMV2VPlasticPropertiesError::InvalidStartWeight(properties.start_weight));
    }
    properties.rule.check::<SM::Weight>()?;
    Ok(VoxelToVoxelSynaptogenesisGeneratorParameters {
        axon_bundle_properties: properties,
        axon_bundle_internal: SMV2VPlasticDataAxonBundleInternal::default(),
        axon_bundle_scratch: SMV2VPlasticDataAxonBundleScratch::default(),
        axon_bundle_variance: (),
    })
}

#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq)]
pub enum SMV2VPlasticPropertiesError {
    #[error("A starting weight of {0} is not possible, it must not be below 0!")]
    InvalidStartWeight(f32),
    #[error(transparent)]
    Rule(#[from] PlasticityRuleError),
}

//endregion
