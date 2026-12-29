//! Connectome Reshaping is a subset of connectome edits, and involve edits which add / remove
//! data from the connectome. Ergo, alloc access is required.

#![cfg(feature = "allow-reshape-edits")]

use crate::burst_basis::connectome_editing::{AxonBundleRemovalRefusal, ConnectomeEditEnum, ConnectomeEditResultantEnum, EngineConnectomeData};
use crate::connectome_basis::modulation::{ModulatorIndex, ModulatorListIndex, ModulatorSettings};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::stored_links::StoredLearnedSources;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::{NMCorticalPropertiesTag, NMInternalDataTag, NMNeurogenesisStorageOrGeneratorTag};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, EngineAxonBundleIndex, SynapseCount};
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    SMV2VPlasticPropertiesError, SMV2VPlasticQuantEnum,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisPropertiesTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMV2VInternalDataTag, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag};
use crate::connectome_basis::visualization::{NeuronVisualizationVoxelByteIndex, VisualizationStructureChangeCounter};
use alloc::vec::Vec;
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
    CheckRoom: ConnectomeReshapeStepCheckRoom<FIQ> => ConnectomeReshapeResultantCheckRoom,
    CorticalAreaAdd: ConnectomeReshapeStepCorticalAreaAdd<FIQ> => ConnectomeReshapeResultantCorticalAreaAdd<FIQ>,
    VoxelToVoxelMappingEntryAdd: ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ> => ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd<FIQ>,
    VoxelToVoxelMappingEntriesAdd: ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd<FIQ> => ConnectomeReshapeResultantVoxelToVoxelMappingEntriesAdd<FIQ>,
    MemoryInputAdd: ConnectomeReshapeStepMemoryInputAdd<FIQ> => ConnectomeReshapeResultantMemoryInputAdd,
    Clear: ConnectomeReshapeStepClear => ConnectomeReshapeResultantClear,
    MemoryReplayAdd: ConnectomeReshapeStepMemoryReplayAdd<FIQ> => ConnectomeReshapeResultantMemoryReplayAdd,
    MemoryInputRemove: ConnectomeReshapeStepMemoryInputRemove<FIQ> => ConnectomeReshapeResultantMemoryInputRemove,
    MemoryTemporalDepthSet: ConnectomeReshapeStepMemoryTemporalDepthSet<FIQ> => ConnectomeReshapeResultantMemoryTemporalDepthSet,
    ModulationReplace: ConnectomeReshapeStepModulationReplace<FIQ> => ConnectomeReshapeResultantModulationReplace,
    CorticalAreaRemove: ConnectomeReshapeStepCorticalAreaRemove<FIQ> => ConnectomeReshapeResultantVisualizationMoved<FIQ>,
    CorticalAreaResize: ConnectomeReshapeStepCorticalAreaResize<FIQ> => ConnectomeReshapeResultantCorticalAreaResize<FIQ>,
    AxonBundleRemove: ConnectomeReshapeStepAxonBundleRemove<FIQ> => ConnectomeReshapeResultantAxonBundleRemove,
    AxonBundlePlasticityReplace: ConnectomeReshapeStepAxonBundlePlasticityReplace<FIQ> => ConnectomeReshapeResultantAxonBundlePlasticityReplace,
    LearnedMappingAdd: ConnectomeReshapeStepLearnedMappingAdd<FIQ> => ConnectomeReshapeResultantLearnedMappingAdd,
    LearnedMappingRemove: ConnectomeReshapeStepLearnedMappingRemove<FIQ> => ConnectomeReshapeResultantLearnedMappingRemove,
    LearnedMappingSettingsReplace: ConnectomeReshapeStepLearnedMappingSettingsReplace<FIQ> => ConnectomeReshapeResultantLearnedMappingSettingsReplace,
    MemoriesForget: ConnectomeReshapeStepMemoriesForget<FIQ> => ConnectomeReshapeResultantMemoriesForget,
    CorticalAreaReadOut: ConnectomeReshapeStepCorticalAreaReadOut<FIQ> => ConnectomeReshapeResultantCorticalAreaReadOut,
    AxonBundleReadOut: ConnectomeReshapeStepAxonBundleReadOut<FIQ> => ConnectomeReshapeResultantAxonBundleReadOut,
    LearnedLinksReadOut: ConnectomeReshapeStepLearnedLinksReadOut<FIQ> => ConnectomeReshapeResultantLearnedLinksReadOut<FIQ>,
    LearnedLinksAdd: ConnectomeReshapeStepLearnedLinksAdd<FIQ> => ConnectomeReshapeResultantLearnedLinksAdd,
}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepEnum<FIQ> {
    /// Only steps that change nothing may return false. Lists every step, so a new one has to decide
    pub fn pauses_bursting(&self) -> bool {
        match self {
            Self::CheckRoom(_) | Self::CorticalAreaReadOut(_) | Self::AxonBundleReadOut(_) | Self::LearnedLinksReadOut(_) => false,
            Self::LearnedLinksAdd(_) => true,
            Self::CorticalAreaAdd(_) | Self::VoxelToVoxelMappingEntryAdd(_) | Self::VoxelToVoxelMappingEntriesAdd(_) | Self::Clear(_) => true,
            Self::MemoryInputAdd(_) | Self::MemoryReplayAdd(_) | Self::MemoryInputRemove(_) | Self::MemoryTemporalDepthSet(_) => true,
            Self::ModulationReplace(_) | Self::CorticalAreaRemove(_) | Self::CorticalAreaResize(_) | Self::AxonBundleRemove(_) => true,
            Self::AxonBundlePlasticityReplace(_) | Self::LearnedMappingAdd(_) | Self::LearnedMappingRemove(_) => true,
            Self::LearnedMappingSettingsReplace(_) | Self::MemoriesForget(_) => true,
        }
    }
}

//region Steps

//region Check Room

/// Asks if there is room for the steps of a change, in their order. Changes nothing, so bursting does not pause for it.
/// Each step counts what it adds to what is held and to what the earlier ones add, and nothing is counted as given back.
/// Refused with the error an add would give: `WouldExceedMemory` or `TooManySynapses`
#[derive(Debug, Clone)]
pub struct ConnectomeReshapeStepCheckRoom<FIQ: FeagiIndexQuantization> {
    pub steps: Vec<RoomStep<FIQ>>,
}

/// One step of a change that needs room
#[derive(Debug, Clone)]
pub enum RoomStep<FIQ: FeagiIndexQuantization> {
    /// An area that isn't there yet, as it will be added
    NewArea(NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>),
    /// What a resize takes out and adds again
    AddAgain(RoomToAddAgain<FIQ>),
}

/// The areas and mappings that are added again after they were taken out
#[derive(Debug, Clone)]
pub struct RoomToAddAgain<FIQ: FeagiIndexQuantization> {
    /// Every area that gets new neurons or has inputs added again, each once
    pub areas: Vec<AreaRoom<FIQ>>,
    /// Of all mappings added again, at their new sizes
    pub new_synapses: SynapseCount<FIQ::SynapseIndexCountQuant>,
    /// The longest of all mappings added again
    pub longest_delay: SynapticDelay,
}

/// What one area has once the edit is done
#[derive(Debug, Clone, Copy)]
pub struct AreaRoom<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// 0 if it keeps its neurons
    pub new_neurons: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>,
    /// All of them, not only the added ones: one per synapse entering it, and per neuron one per learned mapping into it
    pub input_slots: SynapseCount<FIQ::SynapseIndexCountQuant>,
}

/// There is room
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectomeReshapeResultantCheckRoom;

//endregion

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

/// Removes an area with its neurons, history and memories; everything behind it moves up. Refused while anything is attached to it.
/// Every check comes before the first change, so an error changes nothing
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

/// Removes axon bundles, their synapses and slots, in one cut. Neurons, areas and other bundles keep their indexes.
/// All checks come before the first change, so an error changes nothing.
pub struct ConnectomeReshapeStepAxonBundleRemove<FIQ: FeagiIndexQuantization> {
    /// Each one once. None changes nothing
    pub bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>,
}

/// Nothing to tell: the axon bundles are gone
#[derive(Debug)]
pub struct ConnectomeReshapeResultantAxonBundleRemove;

//endregion

//region Replace Plasticity Of An Axon Bundle

/// Gives a plastic axon bundle new plasticity settings, keeping synapses, weights and freeze; keep `start_weight` and `is_inhibitory` as they were.
/// An error changes nothing. A weight above a lowered `max_weight` comes down at its next learning step.
pub struct ConnectomeReshapeStepAxonBundlePlasticityReplace<FIQ: FeagiIndexQuantization> {
    pub bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    pub properties: SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisPropertiesTag>,
}

/// Nothing to tell: the axon bundle has its new settings
#[derive(Debug)]
pub struct ConnectomeReshapeResultantAxonBundlePlasticityReplace;

//endregion

//region Read Out

/// Copies what areas and their neurons hold, between two bursts. The asker chooses how many, as the next burst waits for the copy.
/// Changes nothing
pub struct ConnectomeReshapeStepCorticalAreaReadOut<FIQ: FeagiIndexQuantization> {
    pub areas: Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantCorticalAreaReadOut {
    /// One per area of the step, in its order
    pub areas: Vec<NMEnum<NMInternalDataTag>>,
}

/// Copies what ranges of synapses and their axon bundles hold, between two bursts. The asker chooses the ranges, as the next burst
/// waits for the copy. Changes nothing
pub struct ConnectomeReshapeStepAxonBundleReadOut<FIQ: FeagiIndexQuantization> {
    pub ranges: Vec<AxonBundleSynapseRange<FIQ>>,
}

/// Synapses of one axon bundle, in the order of their synapse index
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxonBundleSynapseRange<FIQ: FeagiIndexQuantization> {
    pub bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    pub first: AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
    pub count: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantAxonBundleReadOut {
    /// One per range of the step, in its order: exactly its synapses, and what their bundle holds
    pub ranges: Vec<SMV2VData<SMV2VInternalDataTag>>,
}

//endregion

//region Learned Links

/// Copies the links of ranges of memories of learned mappings, between two bursts. The asker chooses the ranges, as the next burst
/// waits for the copy. Changes nothing
pub struct ConnectomeReshapeStepLearnedLinksReadOut<FIQ: FeagiIndexQuantization> {
    pub ranges: Vec<LearnedLinkRange<FIQ>>,
}

/// Source slots of one learned mapping. The part past its last slot holds nothing
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LearnedLinkRange<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub first: CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    pub count: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>,
    /// The read stops after the source slot at which its links reach this many
    pub most_links: SynapseCount<FIQ::SynapseIndexCountQuant>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantLearnedLinksReadOut<FIQ: FeagiIndexQuantization> {
    /// One per range of the step, in its order
    pub ranges: Vec<LearnedLinksRead<FIQ>>,
}

/// What one range holds
#[derive(Debug)]
pub struct LearnedLinksRead<FIQ: FeagiIndexQuantization> {
    /// How many source slots the mapping has, so the asker knows where the ranges end
    pub source_slots: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>,
    /// How many slots of the range were read, from its first. Also those without links, and those past the last slot
    pub covered: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>,
    /// Those of the covered slots that have links, by slot
    pub sources: StoredLearnedSources<FIQ::NeuronIndexCountQuant>,
}

/// Puts saved links into a learned mapping, after its memory areas hold their memories. Links of a memory that isn't there with
/// the same birth number are left out. An error changes nothing
pub struct ConnectomeReshapeStepLearnedLinksAdd<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub sources: StoredLearnedSources<FIQ::NeuronIndexCountQuant>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantLearnedLinksAdd {
    /// Links left out, as a memory they name is not there
    pub links_dropped: u32,
}

//endregion

//region Resize Cortical Area

/// Gives an area new neurons with fresh state. The area keeps its index and settings, and nothing may be attached to it.
/// An error changes nothing.
pub struct ConnectomeReshapeStepCorticalAreaResize<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Of the neuron model the area has, which also fixes the type of its layout
    pub cortical_area_neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
}

/// Where the area's old neurons were in the visualization, and where its new ones start
#[derive(Debug)]
pub struct ConnectomeReshapeResultantCorticalAreaResize<FIQ: FeagiIndexQuantization> {
    pub moved: ConnectomeReshapeResultantVisualizationMoved<FIQ>,
}

//endregion

//region Set Temporal Depth

/// Gives a memory area new temporal depth properties. If it may forget, it loses its memories, with what was learned at its ends, and the
/// bursts it has seen lately, as no memory would be recognised at another depth. Memory areas that watch it are not looked at. Sent with
/// the depth the area has, it only makes the area forget. An error changes nothing.
pub struct ConnectomeReshapeStepMemoryTemporalDepthSet<FIQ: FeagiIndexQuantization> {
    pub memory_area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// All of them, with the new depth. Must be of the neuron model the area has
    pub new_properties: NMEnum<NMCorticalPropertiesTag>,
    /// If it may forget. If not, the step is refused for an area that holds memories
    pub may_forget: bool,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantMemoryTemporalDepthSet {
    /// How many memories the area held, which are gone now
    pub memories: u32,
}

//endregion

//region Forget Memories

/// Has a memory area forget every memory, with what was learned at its ends and the bursts it has seen lately. Settings, inputs and twins
/// stay. Memory areas that watch it are not looked at. An error changes nothing.
pub struct ConnectomeReshapeStepMemoriesForget<FIQ: FeagiIndexQuantization> {
    pub memory_area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantMemoriesForget {
    /// How many memories the area held, which are gone now
    pub memories: u32,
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

//region Add several voxel-to-voxel Cortical Mapping Entries

/// Adds several axon bundles, laying out the inputs of each destination once. All checks come before the first change, so an error
/// changes nothing
pub struct ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd<FIQ: FeagiIndexQuantization> {
    /// Get their indexes in this order. None changes nothing
    pub mappings: Vec<ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ>>,
}

#[derive(Debug)]
pub struct ConnectomeReshapeResultantVoxelToVoxelMappingEntriesAdd<FIQ: FeagiIndexQuantization> {
    /// In the order of the step's mappings
    pub mapping_axon_indexes: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>,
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

//region Clear

/// Drops the whole connectome, so another brain loads as into a new engine. The seed of chance and the limits stay, and the
/// visualization structure number rises by one
pub struct ConnectomeReshapeStepClear;

#[derive(Debug)]
pub struct ConnectomeReshapeResultantClear;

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

//region Add Learned Mapping

/// Adds a learned mapping from a memory area; links form as both fire. Takes one input slot per destination neuron, one per pair of areas at most.
/// An error changes nothing.
pub struct ConnectomeReshapeStepLearnedMappingAdd<FIQ: FeagiIndexQuantization> {
    /// Must be a memory area
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// The settings of a plastic axon bundle. `is_associative` must be on, and `start_weight` does nothing here: a new link starts with the
    /// size of one learning step
    pub properties: SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisPropertiesTag>,
    /// When what its links pass on arrives
    pub delay: SynapticDelay,
    /// The most links it holds. None: the default of the engine. The genome always gives a number
    pub most_links: Option<NonZeroU32>,
    /// What a mapping removed and added again had counted: the new links it had no room for
    pub links_refused: u32,
    /// And if it was ever full. False and 0 for a new mapping
    pub was_ever_full: bool,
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

/// Gives a learned mapping new settings, keeping its links, weights, traces, freeze, limit, modulator list and input still on its way.
/// An error changes nothing.
pub struct ConnectomeReshapeStepLearnedMappingSettingsReplace<FIQ: FeagiIndexQuantization> {
    pub source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// As in [`ConnectomeReshapeStepLearnedMappingAdd`]
    pub properties: SMV2VPlasticQuantEnum<SMVoxelToVoxelSynaptogenesisPropertiesTag>,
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

#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum ConnectomeReshapeError<FIQ: FeagiIndexQuantization> {
    #[error("Unknown Failure. Connectome Corruption assumed")]
    UnknownFailure,
    #[error("The neural engine can't run this kind of area. Nothing was changed")]
    NeuronModelNotRunnable,
    #[error("Cortical area index {0} is invalid and cannot be selected for this operation")]
    InvalidCorticalAreaIndex(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area index {0} is not a memory area, so it holds no memories to forget")]
    MemoriesForgetAreaNotMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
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
    #[error("Cortical area {0} still has a mapping, memory input or modulator attached to it. Nothing was changed")]
    CorticalAreaStillConnected(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Axon bundle {0} can't be removed, as it does not exist. Nothing was changed")]
    RemoveAxonBundleMissing(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("Axon bundle {0} can't be removed, as it has a list of modulators. Nothing was changed")]
    RemoveAxonBundleHasMappingList(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("Axon bundle {0} is named twice in the removal. Nothing was changed")]
    RemoveAxonBundleNamedTwice(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("The plasticity of axon bundle {0} can't be replaced, as it does not exist. Nothing was changed")]
    PlasticityReplaceBundleMissing(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("The plasticity of axon bundle {0} can't be replaced, as it is not plastic. Nothing was changed")]
    PlasticityReplaceBundleNotPlastic(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("Axon bundle {0} can't learn with these settings: {1}. Nothing was changed")]
    PlasticityReplaceInvalidSettings(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, SMV2VPlasticPropertiesError),
    #[error("Cortical area {0} can't be resized to another neuron model. Nothing was changed")]
    ResizeOtherNeuronModel(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is a memory area, which has no size. Nothing was changed")]
    ResizeMemoryArea(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area {0} is not a memory area with these properties, so it can't get a temporal depth. Nothing was changed")]
    TemporalDepthAreaNotMemory(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Memory area {0} can't get another temporal depth, as it holds memories, and they may not be forgotten. Nothing was changed")]
    TemporalDepthForgetsMemories(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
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
    #[error("A learned connection names a neuron that cortical area {0} does not have. Nothing was changed")]
    LearnedLinkOutsideArea(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("There are more learned connections than the learned mapping can hold. Nothing was changed")]
    LearnedLinksOverLimit,
    #[error("A learned connection is listed twice. Nothing was changed")]
    LearnedLinkNamedTwice,
    #[error("Axon bundle {0} can't be read out, as it does not exist. Nothing was changed")]
    ReadOutBundleMissing(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("The asked synapse range is outside axon bundle {0}. Nothing was changed")]
    ReadOutRangeOutsideBundle(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    #[error("The brain would need {needed_bytes} bytes, and the most is {most_bytes}. Nothing was changed")]
    WouldExceedMemory { needed_bytes: u64, most_bytes: u64 },
}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeError<FIQ> {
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

#[cfg(test)]
mod tests;
