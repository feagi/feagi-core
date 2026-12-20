//! Connectome Reshaping is a subset of connectome edits, and involve edits which add / remove
//! data from the connectome. Ergo, alloc access is required.

#![cfg(feature = "allow-reshape-edits")]

use crate::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultantEnum, EngineConnectomeData};
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use connectome_basis::visualization::{NeuronVisualizationVoxelByteIndex, VisualizationStructureChangeCounter};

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
}

//region Steps

//region Add Cortical Area

pub struct ConnectomeReshapeStepCorticalAreaAdd<FIQ: FeagiIndexQuantization> {
    pub cortical_area_neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
    /// Tells the area from all others when its neurons draw. Areas with the same one draw the same, so those
    /// with anything left to chance each need their own. Draws stay the same for as long as this does, so use
    /// something that lasts, such as the ID in the genome
    pub draw_key: u64,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantCorticalAreaAdd<FIQ: FeagiIndexQuantization> {
    pub new_cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub visualization_start_index: NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>,
    /// Of all visualization from now on, until the structure next changes
    pub visualization_change_counter: VisualizationStructureChangeCounter,
}

//endregion

// TODO DELETE Cortical Area

// TODO DOWNLOAD Cortical Area (good for backing up before deletion)

// TODO RESIZE Cortical Area (grow?)

//region Add voxel-to-voxel Cortical Mapping Entry

pub struct ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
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
    #[error("The mapping needs more synapses or axon bundles than can be indexed. Nothing was changed")]
    TooManySynapses,
    #[error("Cortical area {0} is not a memory area, so it can't take a memory input. Nothing was changed")]
    MemoryInputDestinationNotMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} can't be its own memory input. Nothing was changed")]
    MemoryInputIsOwnSource(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("The source is already an input of this memory area. Nothing was changed")]
    MemoryInputExists,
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
}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeError<FIQ> {
    pub fn is_corrupted(&self) -> bool {
        match &self {
            ConnectomeReshapeError::UnknownFailure => true,
            ConnectomeReshapeError::ExceedsIndexQuantization => true, // if this happens, something went VERY wrong
            _ => false,
        }
    }
}
