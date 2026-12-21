//! Connectome Reshaping is a subset of connectome edits, and involve edits which add / remove
//! data from the connectome. Ergo, alloc access is required.

#![cfg(feature = "allow-reshape-edits")]

use crate::connectome_editing::{AxonBundleRemovalRefusal, CorticalAreaRemovalRefusal, ConnectomeEditEnum, ConnectomeEditResultantEnum, EngineConnectomeData};
use connectome_basis::leak_regulation::{LeakRegulationError, LeakRegulationSettings};
use connectome_basis::modulation::{ModulatorIndex, ModulatorListIndex, ModulatorSettings};
use connectome_basis::neuron_models::model_basis::payload_tag::{NMCorticalPropertiesTag, NMNeurogenesisStorageOrGeneratorTag};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticPropertiesError, SMV2VPlasticQuantEnum,
};
use connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisPropertiesTag;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use connectome_basis::visualization::{NeuronVisualizationVoxelByteIndex, VisualizationStructureChangeCounter};
use core::num::NonZeroU32;

macro_rules! create_step_and_result_enums {
    {
        $($StepSpecificName:ident : $Step:ty => $Resultant:ty),+ $(,)?
    } => {


        pub enum ConnectomeReshapeStepEnum<FIQ: FeagiIndexQuantization> {
            $($StepSpecificName($Step),)+
        }

        #[derive(Debug)]
        pub enum ConnectomeReshapeStepResultantEnum<FIQ: FeagiIndexQuantization> {
            $($StepSpecificName($Resultant),)+
        }

        /// Implemented by burst engines that can handle every reshape step
        pub trait ConnectomeReshapingAllocator<FIQ: FeagiIndexQuantization, ConnectomeData: EngineConnectomeData<FIQ>>: Sized
        $(+ ConnectomeReshapeStepHandler<FIQ, $Step, ConnectomeData>)+
        {
            async fn handle_connectome_reshape_step_enum(&mut self, step: ConnectomeReshapeStepEnum<FIQ>, connectome_data: &mut ConnectomeData)
                -> Result<ConnectomeReshapeStepResultantEnum<FIQ>, ConnectomeReshapeError<FIQ>> {

                match step {
                    $(
                        ConnectomeReshapeStepEnum::$StepSpecificName(step) => {
                            <Self as ConnectomeReshapeStepHandler<FIQ, $Step, ConnectomeData>>::handle_reshape(self, step, connectome_data).await.map(Into::into)
                        }
                    )+
                }
            }
        }

        $(

            impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStep<FIQ> for $Step {
                type Resultant = $Resultant;
            }

            impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepResultant<FIQ> for $Resultant {}

            impl<FIQ: FeagiIndexQuantization> From<$Step> for ConnectomeReshapeStepEnum<FIQ> {
                fn from(value: $Step) -> Self {
                    ConnectomeReshapeStepEnum::$StepSpecificName(value)
                }
            }

            impl<FIQ: FeagiIndexQuantization> From<$Step> for ConnectomeEditEnum<FIQ> {
                fn from(value: $Step) -> Self {
                    let reshape_enum: ConnectomeReshapeStepEnum<FIQ> = value.into();
                    reshape_enum.into()
                }
            }

            impl<FIQ: FeagiIndexQuantization> From<$Resultant> for ConnectomeReshapeStepResultantEnum<FIQ> {
                fn from(value: $Resultant) -> Self {
                    Self::$StepSpecificName(value)
                }
            }

            impl<FIQ: FeagiIndexQuantization> From<$Resultant> for ConnectomeEditResultantEnum<FIQ> {
                fn from(value: $Resultant) -> Self {
                    let reshape_enum: ConnectomeReshapeStepResultantEnum<FIQ> = value.into();
                    reshape_enum.into()
                }
            }


        )+
    }
}

//region Root Traits

/// Defines some sort of reshape step for the connectome, and the result that should be returned
pub trait ConnectomeReshapeStep<FIQ: FeagiIndexQuantization>: Sized + Into<ConnectomeReshapeStepEnum<FIQ>> {
    /// What would be returned if everything went fine
    type Resultant: ConnectomeReshapeStepResultant<FIQ>;
}

/// What an reshape step returns
pub trait ConnectomeReshapeStepResultant<FIQ: FeagiIndexQuantization>: Sized + Into<ConnectomeReshapeStepResultantEnum<FIQ>> {}

/// A variant of this is implemented for every reshape step on an reshapeable burst engine
pub trait ConnectomeReshapeStepHandler<FIQ: FeagiIndexQuantization, Reshape: ConnectomeReshapeStep<FIQ>, ConnectomeData: EngineConnectomeData<FIQ>> {

    /// Handle running the reshape
    async fn handle_reshape(&mut self, step: Reshape, data: &mut ConnectomeData) -> Result<Reshape::Resultant, ConnectomeReshapeError<FIQ>>;
}

//endregion

create_step_and_result_enums! {
    CorticalAreaAdd: ConnectomeReshapeStepCorticalAreaAdd<FIQ> => ConnectomeReshapeResultantCorticalAreaAdd<FIQ>,
    VoxelToVoxelMappingEntryAdd: ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ> => ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd<FIQ>,
    MemoryInputAdd: ConnectomeReshapeStepMemoryInputAdd<FIQ> => ConnectomeReshapeResultantMemoryInputAdd,
    MemoryReplayAdd: ConnectomeReshapeStepMemoryReplayAdd<FIQ> => ConnectomeReshapeResultantMemoryReplayAdd,
    MemoryInputRemove: ConnectomeReshapeStepMemoryInputRemove<FIQ> => ConnectomeReshapeResultantMemoryInputRemove,
    MemoryTemporalDepthSet: ConnectomeReshapeStepMemoryTemporalDepthSet<FIQ> => ConnectomeReshapeResultantMemoryTemporalDepthSet<FIQ>,
    ModulationReplace: ConnectomeReshapeStepModulationReplace<FIQ> => ConnectomeReshapeResultantModulationReplace,
    LeakRegulationSet: ConnectomeReshapeStepLeakRegulationSet<FIQ> => ConnectomeReshapeResultantLeakRegulationSet,
    CorticalAreaRemove: ConnectomeReshapeStepCorticalAreaRemove<FIQ> => ConnectomeReshapeResultantVisualizationMoved<FIQ>,
    CorticalAreaResize: ConnectomeReshapeStepCorticalAreaResize<FIQ> => ConnectomeReshapeResultantCorticalAreaResize<FIQ>,
    AxonBundleRemove: ConnectomeReshapeStepAxonBundleRemove<FIQ> => ConnectomeReshapeResultantAxonBundleRemove,
    AxonBundlePlasticityReplace: ConnectomeReshapeStepAxonBundlePlasticityReplace<FIQ> => ConnectomeReshapeResultantAxonBundlePlasticityReplace,
    LearnedMappingAdd: ConnectomeReshapeStepLearnedMappingAdd<FIQ> => ConnectomeReshapeResultantLearnedMappingAdd,
    LearnedMappingRemove: ConnectomeReshapeStepLearnedMappingRemove<FIQ> => ConnectomeReshapeResultantLearnedMappingRemove,
    LearnedMappingSettingsReplace: ConnectomeReshapeStepLearnedMappingSettingsReplace<FIQ> => ConnectomeReshapeResultantLearnedMappingSettingsReplace,
}

//region Steps

//region Add Cortical Area

pub struct ConnectomeReshapeStepCorticalAreaAdd<FIQ: FeagiIndexQuantization> {
    pub cortical_area_neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantCorticalAreaAdd<FIQ: FeagiIndexQuantization> {
    pub new_cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub visualization_start_index: NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>,
    /// Of all visualization from now on, until the structure next changes
    pub visualization_change_counter: VisualizationStructureChangeCounter,
}

//endregion

//region Remove Cortical Area

/// Removes an area with its neurons, every axon bundle that enters or leaves it, its history, and its part in memory areas. Everything
/// behind it moves up, so nothing is left for a burst to skip. Every check comes before the first change, so an error changes nothing
pub struct ConnectomeReshapeStepCorticalAreaRemove<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

/// Where the visualization of areas moved to
#[derive(Debug)]
pub struct ConnectomeReshapeResultantVisualizationMoved<FIQ: FeagiIndexQuantization> {
    /// Areas that started behind this now start `freed_bytes` earlier
    pub freed_start: NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>,
    pub freed_bytes: NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>,
    /// Where the area starts now, at the end of the visualization. None once it is removed
    pub new_start: Option<NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>>,
    pub visualization_change_counter: VisualizationStructureChangeCounter,
}

//endregion

//region Remove Axon Bundle

/// Removes one axon bundle: its synapses are cut out of every array, its slot and its synapse model's slot are freed, and it leaves the
/// lists of both its areas. The destination's input slots are laid out again and the source's outputs counted again. Neurons, areas and
/// other axon bundles keep their indexes. Every check comes before the first change, so an error changes nothing
pub struct ConnectomeReshapeStepAxonBundleRemove<FIQ: FeagiIndexQuantization> {
    pub bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
}

/// Nothing to tell: the axon bundle is gone
#[derive(Debug)]
pub struct ConnectomeReshapeResultantAxonBundleRemove;

//endregion

//region Replace Plasticity Of An Axon Bundle

/// Gives one plastic axon bundle new plasticity settings. Its synapses, their weights and traces, its place in lists and whether learning
/// is frozen stay. The caller keeps `start_weight` and `is_inhibitory` as they were: the synapses already have their weights, and learning
/// never turns an inhibitory bundle into an excitatory one. A weight above a lowered `max_weight` comes down at its next learning step.
/// Every check comes before the first change, so an error changes nothing
pub struct ConnectomeReshapeStepAxonBundlePlasticityReplace<FIQ: FeagiIndexQuantization> {
    pub bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    pub properties: SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisPropertiesTag>,
}

/// Nothing to tell: the axon bundle has its new settings
#[derive(Debug)]
pub struct ConnectomeReshapeResultantAxonBundlePlasticityReplace;

//endregion

// TODO DOWNLOAD Cortical Area (good for backing up before deletion)

//region Resize Cortical Area

/// The most areas one resize can give new neurons, and the most memory areas a resize or a new temporal depth can have forget. The results
/// have room for this many
pub const MOST_AREAS_PER_RESIZE: usize = 32;

/// Gives areas new neurons, and every axon bundle that enters or leaves one of them new synapses. The areas and their axon bundles keep
/// their indexes, and each axon bundle keeps its place in the lists of both its areas, as the order of inputs decides the last digit of a
/// sum. The new neurons and synapses go to the end of their arrays, with a fresh state. Every check comes before the first change,
/// so an error changes nothing
pub struct ConnectomeReshapeStepCorticalAreaResize<FIQ: FeagiIndexQuantization> {
    /// Each area once, with its new neurons, which must be of the neuron model it has. A source of a memory area comes with every twin it
    /// has, at the same size
    pub areas: Vec<(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>)>,
    /// Each axon bundle of the areas exactly once, with its synapses for the new sizes
    pub mappings: Vec<ResizeMapping<FIQ>>,
    pub memories: ResizeMemories,
}

/// What a step does with memories that can't stay. For a resize, those of the memory areas that watch an area it resizes, as they name its
/// neurons by place. For a new temporal depth, those of the memory area itself, as none would be recognised again
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeMemories {
    /// Refuse the step
    Refuse,
    /// Forget every memory of those areas, and of the memory areas that watch them in turn, with everything learned at either end of them
    Forget,
}

/// An axon bundle of a resized area, with its synapses at the new size and the delay it has from now on, which may be another one
pub type ResizeMapping<FIQ> = (
    EngineAxonBundleIndex<<FIQ as FeagiIndexQuantization>::AxonBundleIndexCountQuant>,
    SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
    SynapticDelay,
);

/// What a resize did
#[derive(Debug)]
pub struct ConnectomeReshapeResultantCorticalAreaResize<FIQ: FeagiIndexQuantization> {
    /// Of each area in the order of the step: what its old neurons freed in the visualization, one after the other, and where it starts
    /// once the step is done
    pub moved: heapless::Vec<ConnectomeReshapeResultantVisualizationMoved<FIQ>, MOST_AREAS_PER_RESIZE>,
    /// The memory areas that forgot
    pub forgotten: heapless::Vec<ForgottenMemories<FIQ>, MOST_AREAS_PER_RESIZE>,
}

/// A memory area that holds no memories any more
#[derive(Clone, Copy, Debug)]
pub struct ForgottenMemories<FIQ: FeagiIndexQuantization> {
    pub memory_area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// How many it held
    pub memories: u32,
}

//endregion

//region Set Temporal Depth

/// Gives a memory area new properties, for when they have another temporal depth. Its window starts empty, and the spike trains kept for it
/// get the new length. If it holds memories, they are forgotten, and with them those of the memory areas that watch it, and that watch
/// those in turn, with everything learned at either end of them. If it holds none, nothing is forgotten anywhere. Every check comes before
/// the first change, so an error changes nothing
pub struct ConnectomeReshapeStepMemoryTemporalDepthSet<FIQ: FeagiIndexQuantization> {
    pub memory_area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// All of them, with the new depth. Must be of the neuron model the area has
    pub new_properties: NMEnum<NMCorticalPropertiesTag>,
    pub memories: ResizeMemories,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantMemoryTemporalDepthSet<FIQ: FeagiIndexQuantization> {
    /// The memory areas that forgot, the area itself first
    pub forgotten: heapless::Vec<ForgottenMemories<FIQ>, MOST_AREAS_PER_RESIZE>,
}

//endregion

//region Add voxel-to-voxel Cortical Mapping Entry

pub struct ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
    /// When what its synapses pass on arrives
    pub delay: SynapticDelay,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd<FIQ: FeagiIndexQuantization> {
    pub mapping_axon_index: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>
}

//endregion

//region Add Memory Input

/// The neurons of `source_index` that fire become patterns of `memory_index`. Makes no synapses
pub struct ConnectomeReshapeStepMemoryInputAdd<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub memory_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Tells the sources of a memory area apart in its stored patterns. From the genome (the id of the source area), so it survives
    /// a reload and doesn't depend on the order areas were loaded in
    pub source_key: u64,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantMemoryInputAdd;

//endregion

//region Add Memory Replay

/// `twin_index` plays back what `memory_index` saw in `source_index`. `source_index` must be an input of the memory area already. Both
/// areas must have the same layout, and the twin is written by this memory area only
pub struct ConnectomeReshapeStepMemoryReplayAdd<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub memory_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub twin_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantMemoryReplayAdd;

//endregion

//region Remove Memory Input

/// The neurons of `source_index` are no patterns of `memory_index` any more. What the memory area stored for a twin of this input goes, and
/// the twin is an area like any other afterwards. The memories stay: the ones seen with this input match again once it is back
pub struct ConnectomeReshapeStepMemoryInputRemove<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub memory_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantMemoryInputRemove;

//endregion

//region Replace Modulators

/// Replaces all modulators of the connectome, and who lists them. Everything is checked first, so an error means
/// nothing was changed
pub struct ConnectomeReshapeStepModulationReplace<FIQ: FeagiIndexQuantization> {
    pub modulators: Vec<ModulatorPlacement<FIQ>>,
    /// The first is list 1, as list 0 holds no modulators. Each in the order of the genome, as that decides the last digit. Several
    /// targets may use the same one
    pub lists: Vec<Vec<ModulatorIndex<FIQ::CorticalAreaIndexCountQuant>>>,
    /// Which list each target uses. A target that isn't here has none. Areas of the legacy neuron model and memory areas only
    pub areas: Vec<(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, ModulatorListIndex<FIQ::CorticalAreaIndexCountQuant>)>,
    pub mappings: Vec<(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, ModulatorListIndex<FIQ::AxonBundleIndexCountQuant>)>,
    pub learned_mappings: Vec<LearnedMappingModulation<FIQ>>,
}

/// Which list a learned mapping uses. It is named by its two areas, which have at most one
#[derive(Clone, Copy, Debug)]
pub struct LearnedMappingModulation<FIQ: FeagiIndexQuantization> {
    pub source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub list: ModulatorListIndex<FIQ::AxonBundleIndexCountQuant>,
}

/// One modulator of a plan
#[derive(Clone, Copy, Debug)]
pub struct ModulatorPlacement<FIQ: FeagiIndexQuantization> {
    pub settings: ModulatorSettings,
    /// The area it watches, of any size. It has fired if any of its neurons did. None: nothing starts the modulator
    pub driver: Option<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
    /// Its position before this edit, so that a running effect continues, unless the driver is another one now. None: it is new
    pub previous: Option<ModulatorIndex<FIQ::CorticalAreaIndexCountQuant>>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantModulationReplace;

//endregion

//region Set Leak Regulation

/// Sets the constant leak and the self-tuning leak of one area, or takes them away (`None`). Only for areas of the legacy
/// neuron model. Everything is checked first, so an error means nothing was changed
pub struct ConnectomeReshapeStepLeakRegulationSet<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub settings: Option<LeakRegulationSettings>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantLeakRegulationSet;

//endregion

//region Add Learned Mapping

/// Adds a learned mapping from a memory area to another area. It starts without links: the engine makes them while the brain runs, when
/// memories of the source and neurons of the destination fire together, and they learn like the synapses of a plastic axon bundle. It is no
/// axon bundle and has no connectivity rule. Takes one input slot of every neuron of the destination. A pair of areas has at most one.
/// Every check comes before the first change, so an error changes nothing
pub struct ConnectomeReshapeStepLearnedMappingAdd<FIQ: FeagiIndexQuantization> {
    /// Must be a memory area
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// The settings of a plastic axon bundle. `is_associative` must be on, and `start_weight` does nothing here: a new link starts with the
    /// size of one learning step
    pub properties: SMV2VPlasticDataAxonBundleProperties,
    /// When what its links pass on arrives
    pub delay: SynapticDelay,
    /// The most links it holds. None: the default, which is in `learned_links.rs`
    pub most_links: Option<NonZeroU32>,
}

/// Nothing to tell: the mapping is there
#[derive(Debug)]
pub struct ConnectomeReshapeResultantLearnedMappingAdd;

//endregion

//region Remove Learned Mapping

/// Removes the learned mapping between two areas with all its links. Both areas stay, and the destination gets back the input slots it took.
/// What its links sent with a delay before still arrives. Every check comes before the first change, so an error changes nothing
pub struct ConnectomeReshapeStepLearnedMappingRemove<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

/// Nothing to tell: the mapping is gone
#[derive(Debug)]
pub struct ConnectomeReshapeResultantLearnedMappingRemove;

//endregion

//region Replace Settings of Learned Mapping

/// Gives a learned mapping other settings, and keeps what it learned: its links with their weights and traces, and whether it is frozen.
/// Its limit and its list of modulators stay too. What its links sent before still arrives when it would have. Every check comes before the
/// first change, so an error changes nothing
pub struct ConnectomeReshapeStepLearnedMappingSettingsReplace<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// As in [`ConnectomeReshapeStepLearnedMappingAdd`]
    pub properties: SMV2VPlasticDataAxonBundleProperties,
    pub delay: SynapticDelay,
}

/// Nothing to tell: the mapping has these settings
#[derive(Debug)]
pub struct ConnectomeReshapeResultantLearnedMappingSettingsReplace;

//endregion

// TODO ADD Cortical Mappings

// TODO DELETE Cortical Mappings

// TODO GROW Cortical Mappings

//endregion

#[derive(Debug, thiserror::Error)]
pub enum ConnectomeReshapeError<FIQ: FeagiIndexQuantization> {
    #[error("Unknown Failure. Connectome Corruption assumed")]
    UnknownFailure,
    #[error("Cortical area index {0} is invalid and cannot be selected for this operation")]
    InvalidCorticalAreaIndex(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("A computation exceeding possible quantized indexing limits was attempted!")]
    ExceedsIndexQuantization,
    #[error("The stored synapse data does not match its connectivity rule. Nothing was changed")]
    InvalidSynaptogenesis,
    #[error("A list of modulators names modulator {0}, which does not exist. Nothing was changed")]
    ModulationListUnknownModulator(ModulatorIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("The modulator plan names mapping {0}, which does not exist. Nothing was changed")]
    ModulationUnknownMapping(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("The modulator plan names a learned mapping from area {0} to area {1}, which does not exist. Nothing was changed")]
    ModulationUnknownLearnedMapping(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("The modulator plan names a previous position {0} that does not exist. Nothing was changed")]
    ModulationUnknownPrevious(ModulatorIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("The modulator plan names the previous position {0} twice. Nothing was changed")]
    ModulationPreviousNamedTwice(ModulatorIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Area {0} has a neuron model that has no modulators. Nothing was changed")]
    ModulationNeuronModelHasNone(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("A target names list 0, which holds no modulators. Nothing was changed")]
    ModulationTargetListIsNone,
    #[error("A target names a list that does not exist, or that holds no modulator of a kind that acts on it. Nothing was changed")]
    ModulationTargetListDoesNotFit,
    #[error("The modulator plan gives one target two lists. Nothing was changed")]
    ModulationTargetNamedTwice,
    #[error("The leak settings are refused: {0}. Nothing was changed")]
    LeakRegulationRefused(LeakRegulationError),
    #[error("Area {0} has a neuron model that has no regulated leak. Nothing was changed")]
    LeakRegulationNeuronModelHasNone(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("The mapping needs more synapses or axon bundles than can be indexed. Nothing was changed")]
    TooManySynapses,
    #[error("Cortical area {0} is not a memory area, so it can't take a memory input. Nothing was changed")]
    MemoryInputDestinationNotMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be its own memory input. Nothing was changed")]
    MemoryInputIsOwnSource(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("The source is already an input of this memory area. Nothing was changed")]
    MemoryInputExists,
    #[error("Cortical area {0} is not an input of the memory area, so it can't be removed from it. Nothing was changed")]
    MemoryInputMissing(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is not a memory area, so it can't have a replay twin. Nothing was changed")]
    MemoryReplayAreaNotMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is not an input of the memory area, so there is nothing to replay for it. Nothing was changed")]
    MemoryReplaySourceNotInput(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is a memory area itself. Its neurons have no places to copy, so it can't have a twin. Nothing was changed")]
    MemoryReplaySourceIsMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is a memory area, so it can't be a replay twin. Nothing was changed")]
    MemoryReplayTwinIsMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is the source itself, so it can't be its own replay twin. Nothing was changed")]
    MemoryReplayTwinIsSource(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("The twin has another layout than the source. Nothing was changed")]
    MemoryReplayTwinLayoutDiffers,
    #[error("Cortical area {0} is the twin of something already. Nothing was changed")]
    MemoryReplayTwinTaken(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("The memory area has as many replay twins as it can hold. Nothing was changed")]
    MemoryReplayTooManyTwins,
    #[error("Cortical area {0} can't be removed, as it does not exist. Nothing was changed")]
    RemoveAreaMissing(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be removed, as it is the twin of a memory area. Nothing was changed")]
    RemoveAreaIsTwin(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be removed, as it drives a modulator. Nothing was changed")]
    RemoveAreaDrivesModulator(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be removed, as it has a list of modulators. Nothing was changed")]
    RemoveAreaHasModulatorList(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be removed, as an axon bundle of it has a list of modulators. Nothing was changed")]
    RemoveBundleHasMappingList(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Axon bundle {0} can't be removed, as it does not exist. Nothing was changed")]
    RemoveAxonBundleMissing(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("Axon bundle {0} can't be removed, as it has a list of modulators. Nothing was changed")]
    RemoveAxonBundleHasMappingList(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("The plasticity of axon bundle {0} can't be replaced, as it does not exist. Nothing was changed")]
    PlasticityReplaceBundleMissing(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("The plasticity of axon bundle {0} can't be replaced, as it is not plastic. Nothing was changed")]
    PlasticityReplaceBundleNotPlastic(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("Axon bundle {0} can't learn with these settings: {1}. Nothing was changed")]
    PlasticityReplaceInvalidSettings(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, SMV2VPlasticPropertiesError),
    #[error("Cortical area {0} can't be resized, as it does not exist. Nothing was changed")]
    ResizeAreaMissing(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be resized to another neuron model. Nothing was changed")]
    ResizeOtherNeuronModel(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is a memory area, which has no size, or it is a source or a twin of one, whose memories may not be forgotten. Nothing was changed")]
    ResizeAreaFeedsMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is named twice in the resize. Nothing was changed")]
    ResizeAreaNamedTwice(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is a twin of an area to resize, and has to be resized with it. Nothing was changed")]
    ResizeTwinMissing(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is a twin, and can only be resized with its source. Nothing was changed")]
    ResizeTwinAlone(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is a twin, and would have another size than its source. Nothing was changed")]
    ResizeTwinDiffers(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("A resize takes one to {MOST_AREAS_PER_RESIZE} areas, and has as many memory areas forget at the most. Nothing was changed")]
    ResizeNumberOfAreas,
    #[error("Cortical area {0} is not a memory area with these properties, so it can't get a temporal depth. Nothing was changed")]
    TemporalDepthAreaNotMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Memory area {0} can't get another temporal depth, as it holds memories, and they may not be forgotten. Nothing was changed")]
    TemporalDepthForgetsMemories(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("More than {MOST_AREAS_PER_RESIZE} memory areas would forget with memory area {0}. Nothing was changed")]
    TemporalDepthTooManyAreas(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be resized, as it drives a modulator. Nothing was changed")]
    ResizeAreaDrivesModulator(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be resized, as it has a list of modulators. Nothing was changed")]
    ResizeAreaHasModulatorList(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be resized, as an axon bundle of it has a list of modulators. Nothing was changed")]
    ResizeBundleHasMappingList(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Axon bundle {0} is not one of the area to resize. Nothing was changed")]
    ResizeBundleNotOfArea(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("Axon bundle {0} is named twice in the resize. Nothing was changed")]
    ResizeBundleNamedTwice(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("Axon bundle {0} of the area to resize is not named. Nothing was changed")]
    ResizeBundleMissing(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("The connectivity rule of axon bundle {0} does not have the layouts of the two areas at their new size. Nothing was changed")]
    ResizeMapperLayoutDiffers(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("The neurogenesis of area {0} does not match its layout. Nothing was changed")]
    ResizeInvalidNeurogenesis(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Area {0} would have more neurons than can be indexed. Nothing was changed")]
    ResizeTooManyNeurons(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is a memory area, which only learned mappings and patterns of other memory areas leave. Nothing was changed")]
    MappingSourceIsMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is not a memory area, so it can't be the source of a learned mapping. Nothing was changed")]
    LearnedMappingSourceNotMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("A learned mapping only works with associative settings, and these are not. Nothing was changed")]
    LearnedMappingNotAssociative,
    #[error("The settings of the learned mapping are refused: {0}. Nothing was changed")]
    LearnedMappingSettingsRefused(SMV2VPlasticPropertiesError),
    #[error("These two areas have a learned mapping already. Nothing was changed")]
    LearnedMappingExists,
    #[error("These two areas have no learned mapping. Nothing was changed")]
    LearnedMappingMissing,
    #[error("The learned mapping has a list of modulators, which must be removed first. Nothing was changed")]
    LearnedMappingHasModulatorList,
    #[error("The brain would need {needed_bytes} bytes, and the most is {most_bytes}. Nothing was changed")]
    WouldExceedMemory { needed_bytes: u64, most_bytes: u64 },
}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeError<FIQ> {
    /// What a refusal to remove `area` is as an error
    pub fn from_removal_refusal(area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, refusal: CorticalAreaRemovalRefusal) -> Self {
        match refusal {
            CorticalAreaRemovalRefusal::AreaMissing => Self::RemoveAreaMissing(area),
            CorticalAreaRemovalRefusal::AreaIsTwin => Self::RemoveAreaIsTwin(area),
            CorticalAreaRemovalRefusal::AreaDrivesModulator => Self::RemoveAreaDrivesModulator(area),
            CorticalAreaRemovalRefusal::AreaHasModulatorList => Self::RemoveAreaHasModulatorList(area),
            CorticalAreaRemovalRefusal::BundleHasMappingList => Self::RemoveBundleHasMappingList(area),
        }
    }

    /// What a refusal to remove `bundle` is as an error
    pub fn from_bundle_removal_refusal(bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, refusal: AxonBundleRemovalRefusal) -> Self {
        match refusal {
            AxonBundleRemovalRefusal::Missing => Self::RemoveAxonBundleMissing(bundle),
            AxonBundleRemovalRefusal::HasMappingList => Self::RemoveAxonBundleHasMappingList(bundle),
        }
    }

    pub fn is_corrupted(&self) -> bool {
        match &self {
            ConnectomeReshapeError::UnknownFailure => true,
            ConnectomeReshapeError::ExceedsIndexQuantization => true, // if this happens, something went VERY wrong
            _ => false,
        }
    }
}
