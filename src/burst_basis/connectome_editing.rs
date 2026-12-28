//! Connectome Editing allows for changing the state of the connectome from the outside. This
//! includes anything from just forcing firing some neurons to editing genome properties to 
//! adding / removing cortical areas (these types of edits are considered "reshaping" and require
//! the flag for this to be enabled and requires alloc).

use crate::burst_basis::memory_inspection::{
    ConnectomeEditQueryMemories, ConnectomeEditQueryMemory, ConnectomeEditQueryMemoryLinks, ConnectomeEditQueryMemoryNeurons,
    ConnectomeEditResultantQueryMemories, ConnectomeEditResultantQueryMemory, ConnectomeEditResultantQueryMemoryLinks,
    ConnectomeEditResultantQueryMemoryNeurons,
};
use crate::burst_basis::fire_record::{
    ConnectomeEditHoldFireRecords, ConnectomeEditQueryFireRecord, ConnectomeEditResultantHoldFireRecords, ConnectomeEditResultantQueryFireRecord,
    ConnectomeEditResultantSetFireRecording, ConnectomeEditSetFireRecording,
};
use crate::burst_basis::metrics::BurstEngineMetrics;
use crate::burst_basis::neuron_inspection::{ConnectomeEditQueryNeuronState, ConnectomeEditResultantQueryNeuronState};
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMCorticalPropertiesTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use core::time::Duration;
#[cfg(feature = "allow-reshape-edits")]
use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepEnum, ConnectomeReshapeStepResultantEnum, ConnectomeReshapingAllocator};

macro_rules! create_step_and_result_enums {
    {
        $($StepSpecificName:ident : $Step:ty => $Resultant:ty),+ $(,)?
    } => {

        /// Commands relevant to a specific burst engine as a passable enum
        #[non_exhaustive]
        pub enum ConnectomeEditEnum<FIQ: FeagiIndexQuantization> {
            $($StepSpecificName($Step),)+
            #[cfg(feature = "allow-reshape-edits")]
            EditConnectomeStep(ConnectomeReshapeStepEnum<FIQ>),
        }

        #[non_exhaustive]
        pub enum ConnectomeEditResultantEnum<FIQ: FeagiIndexQuantization> {
            $($StepSpecificName($Resultant),)+
            #[cfg(feature = "allow-reshape-edits")]
            EditConnectomeStep(ConnectomeReshapeStepResultantEnum<FIQ>),
        }

        /// Edits connectomes in running burst engines
        #[cfg(feature = "allow-reshape-edits")]
        pub trait ConnectomeAllocator<FIQ: FeagiIndexQuantization, ConnectomeData: EngineConnectomeData<FIQ>>: Sized
        $(+ ConnectomeEditHandler<FIQ, $Step, ConnectomeData>)+
        + ConnectomeReshapingAllocator<FIQ, ConnectomeData>
        {
            /// Has the burst engine run some edit
            async fn handle_connectome_edit_enum(&mut self, edit: ConnectomeEditEnum<FIQ>, connectome_data: &mut ConnectomeData)
                -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {

                match edit {
                    $(
                        ConnectomeEditEnum::$StepSpecificName(edit) => {
                            <Self as ConnectomeEditHandler<FIQ, $Step, ConnectomeData>>
                                ::handle_edit(self, edit, connectome_data).await.map(Into::into)
                        }
                    )+
                    ConnectomeEditEnum::EditConnectomeStep(step) => {
                        self.handle_connectome_reshape_step_enum(step, connectome_data).await
                            .map(Into::into)
                            .map_err(|error| ConnectomeEditError::ConnectomeReshapingError(error))
                    }
                }
            }
        }

        /// Edits connectomes in running burst engines
        #[cfg(not(feature = "allow-reshape-edits"))]
        pub trait ConnectomeAllocator<FIQ: FeagiIndexQuantization, ConnectomeData: EngineConnectomeData<FIQ>>: Sized
        $(+ ConnectomeEditHandler<FIQ, $Step, ConnectomeData>)+
        {
            /// Has the burst engine run some edit
            async fn handle_connectome_edit_enum(&mut self, edit: ConnectomeEditEnum<FIQ>, connectome_data: &mut ConnectomeData)
                -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {

                match edit {
                    $(
                        ConnectomeEditEnum::$StepSpecificName(edit) => {
                            <Self as ConnectomeEditHandler<FIQ, $Step, ConnectomeData>>
                                ::handle_edit(self, edit, connectome_data).await.map(Into::into)
                        }
                    )+
                }
            }
        }

        $(
            impl<FIQ: FeagiIndexQuantization> ConnectomeEditStep<FIQ> for $Step {
                type Resultant = $Resultant;
            }

            impl<FIQ: FeagiIndexQuantization> ConnectomeEditResultant<FIQ> for $Resultant {}

            impl<FIQ: FeagiIndexQuantization> From<$Step> for ConnectomeEditEnum<FIQ> {
                fn from(value: $Step) -> Self {
                    Self::$StepSpecificName(value)
                }
            }

            impl<FIQ: FeagiIndexQuantization> From<$Resultant> for ConnectomeEditResultantEnum<FIQ> {
                fn from(value: $Resultant) -> Self {
                    Self::$StepSpecificName(value)
                }
            }
        )+
    }
}

//region Root Traits

/// The Connectome Data that is being edited by the allocator
pub trait EngineConnectomeData<FIQ: FeagiIndexQuantization> {}

/// Commands relevant to a specific burst engine
pub trait ConnectomeEditStep<FIQ: FeagiIndexQuantization>: Sized + Into<ConnectomeEditEnum<FIQ>> {
    /// What the response must be
    type Resultant: ConnectomeEditResultant<FIQ>;
}

/// A non-error response for a given edit
pub trait ConnectomeEditResultant<FIQ: FeagiIndexQuantization>: Sized + Into<ConnectomeEditResultantEnum<FIQ>> {}

/// Handling a specific edit to get a response or an error
pub trait ConnectomeEditHandler<FIQ: FeagiIndexQuantization, Command: ConnectomeEditStep<FIQ>, ConnectomeData: EngineConnectomeData<FIQ>> {

    /// Burst engine tries to process the request
    async fn handle_edit(&mut self, edit: Command, data: &mut ConnectomeData) -> Result<Command::Resultant, ConnectomeEditError<FIQ>>;
}

//endregion

// Generate `ConnectomeEditEnum`, `ConnectomeEditResultantEnum`, `ConnectomeEditEnumHandler`,
// and the trait / conversion impls for each edit, given as `VariantName: StepType => ResultantType`.
// The feature gated `EditConnectomeStep` (reshape) variant is added automatically.
create_step_and_result_enums! {
    Nothing: ConnectomeEditNothing => ConnectomeEditResultantNothing,
    CorticalAreaProperties: ConnectomeEditCorticalAreaProperties<FIQ> => ConnectomeEditResultantCorticalAreaProperties<FIQ>,
    QueryMetrics: ConnectomeEditQueryMetrics => ConnectomeEditResultantQueryMetrics,
    TimeBudget: ConnectomeEditTimeBudget => ConnectomeEditResultantTimeBudget,
    CheckAxonBundleRemoval: ConnectomeEditCheckAxonBundleRemoval<FIQ> => ConnectomeEditResultantCheckAxonBundleRemoval,
    QueryLearnedMapping: ConnectomeEditQueryLearnedMapping<FIQ> => ConnectomeEditResultantQueryLearnedMapping,
    QueryLearnedSynapseCounts: ConnectomeEditQueryLearnedSynapseCounts => ConnectomeEditResultantQueryLearnedSynapseCounts<FIQ>,
    QueryMemoryArea: ConnectomeEditQueryMemoryArea<FIQ> => ConnectomeEditResultantQueryMemoryArea,
    QueryMemories: ConnectomeEditQueryMemories<FIQ> => ConnectomeEditResultantQueryMemories,
    QueryMemory: ConnectomeEditQueryMemory<FIQ> => ConnectomeEditResultantQueryMemory,
    QueryMemoryNeurons: ConnectomeEditQueryMemoryNeurons<FIQ> => ConnectomeEditResultantQueryMemoryNeurons<FIQ>,
    QueryMemoryLinks: ConnectomeEditQueryMemoryLinks<FIQ> => ConnectomeEditResultantQueryMemoryLinks<FIQ>,
    LearningSwitch: ConnectomeEditLearningSwitch<FIQ> => ConnectomeEditResultantLearningSwitch,
    ResetWeights: ConnectomeEditResetWeights<FIQ> => ConnectomeEditResultantResetWeights,
    AreaReset: ConnectomeEditAreaReset<FIQ> => ConnectomeEditResultantAreaReset<FIQ>,
    SetFireRecording: ConnectomeEditSetFireRecording<FIQ> => ConnectomeEditResultantSetFireRecording,
    HoldFireRecords: ConnectomeEditHoldFireRecords => ConnectomeEditResultantHoldFireRecords,
    QueryFireRecord: ConnectomeEditQueryFireRecord<FIQ> => ConnectomeEditResultantQueryFireRecord<FIQ>,
    QueryNeuronState: ConnectomeEditQueryNeuronState<FIQ> => ConnectomeEditResultantQueryNeuronState,
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditEnum<FIQ> {
    /// Only commands that change nothing a burst reads may return false. Lists every command, so a new one has to decide
    pub fn pauses_bursting(&self) -> bool {
        match self {
            Self::QueryMetrics(_) | Self::CheckAxonBundleRemoval(_) | Self::QueryLearnedMapping(_) | Self::QueryLearnedSynapseCounts(_) | Self::QueryMemoryArea(_) => {
                false
            }
            Self::QueryMemories(_) | Self::QueryMemory(_) | Self::QueryMemoryNeurons(_) | Self::QueryMemoryLinks(_) => false,
            // The record of fires is read by nothing in a burst
            Self::SetFireRecording(_) | Self::HoldFireRecords(_) | Self::QueryFireRecord(_) | Self::QueryNeuronState(_) => false,
            Self::Nothing(_) | Self::CorticalAreaProperties(_) | Self::TimeBudget(_) | Self::LearningSwitch(_) | Self::ResetWeights(_) | Self::AreaReset(_) => true,
            #[cfg(feature = "allow-reshape-edits")]
            Self::EditConnectomeStep(step) => step.pauses_bursting(),
        }
    }
}

//region Steps

//region Nothing

/// Does nothing. Effectively a placeholder for some things

#[derive(Default)]
pub struct ConnectomeEditNothing;



/// Response to a Nothing Command. No possible error
pub struct ConnectomeEditResultantNothing;


//endregion

//region Edit Area properties In Place

/// Edits the cortical level neuron properties of a cortical area, replacing all of them. The Neuron
/// Model type / quant must NOT change, or it may result in an error if checked or corruption if not
pub struct ConnectomeEditCorticalAreaProperties<FIQ: FeagiIndexQuantization> {
    pub engine_cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub new_properties: NMEnum<NMCorticalPropertiesTag> // NOTE: Despite this being an enum, ensure the type remains the same!
}

pub struct ConnectomeEditResultantCorticalAreaProperties<FIQ: FeagiIndexQuantization> {
    pub engine_cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, // Operation is unlikely to change the index but just in case
}

//endregion

//region Metrics

/// Asks what the engine has measured. Changes nothing, so bursting does not pause for it
#[derive(Debug, Clone, Copy, Default)]
pub struct ConnectomeEditQueryMetrics;

/// What the engine has measured since its genome was loaded
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditResultantQueryMetrics(pub BurstEngineMetrics);

/// Tells the engine how long a burst may take from now on, and that the schedule starts again, so the time since
/// the previous burst is not counted as running time. Sent by whatever schedules the bursts
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditTimeBudget(pub Duration);

/// Response to a Time Budget command. No possible error
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditResultantTimeBudget;

//endregion

//region Check Removals

/// Why the engine would not remove one axon bundle. Nothing is changed in any case
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxonBundleRemovalRefusal {
    Missing,
    /// It carries a list of modulators
    HasMappingList,
}

/// Asks if the engine would refuse to remove one axon bundle. Changes nothing, so bursting does not pause for it
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditCheckAxonBundleRemoval<FIQ: FeagiIndexQuantization> {
    pub bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
}

/// None: the engine would remove it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectomeEditResultantCheckAxonBundleRemoval(pub Option<AxonBundleRemovalRefusal>);

//endregion

//region Query a learned mapping

/// Asks about the learned mapping between two areas: how many links it holds, its limit, and how many it refused. Changes nothing, so
/// bursting does not pause for it
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditQueryLearnedMapping<FIQ: FeagiIndexQuantization> {
    pub source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

/// What a learned mapping holds
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LearnedMappingReport {
    /// Links it holds now
    pub links: u32,
    /// The most it holds. A new link beyond it is refused
    pub most_links: u32,
    /// New links that were refused for lack of room, since the mapping was made. Stops at the highest value
    pub links_refused: u32,
    /// If a new link was ever refused, which is when it is first found to be full: it is set then, not at the moment its last room is used.
    /// Once true, it stays
    pub was_ever_full: bool,
    /// If the switch saved with the brain stops its learning. The switch of a memory area at either end stops it too, which is not said here
    pub is_learning_frozen: bool,
}

/// None: there is no learned mapping between these two areas
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectomeEditResultantQueryLearnedMapping(pub Option<LearnedMappingReport>);

/// The most learned mappings whose synapse counts one reply holds
pub const LEARNED_SYNAPSES_REPLY_CAPACITY: usize = 128;

/// Asks for the synapse counts of a range of the learned mappings. Changes nothing, so bursting does not pause for it
#[derive(Debug, Clone)]
pub struct ConnectomeEditQueryLearnedSynapseCounts {
    /// Places in the engine's list of learned mappings, at most [`LEARNED_SYNAPSES_REPLY_CAPACITY`] of them. A fixed type: a number
    /// of mappings has no quantization type
    pub mappings: core::ops::Range<u32>,
}

/// How many synapses one learned mapping holds and can hold
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LearnedSynapseCounts<FIQ: FeagiIndexQuantization> {
    pub source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub destination: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub count: FIQ::SynapseIndexCountQuant,
    /// How many synapses the mapping can hold
    pub limit: FIQ::SynapseIndexCountQuant,
}

/// The counts of the mappings in the range, in the order of their places. A place past the end of the list has none
pub struct ConnectomeEditResultantQueryLearnedSynapseCounts<FIQ: FeagiIndexQuantization>(
    pub heapless::Vec<LearnedSynapseCounts<FIQ>, LEARNED_SYNAPSES_REPLY_CAPACITY>,
);

//endregion

//region Query a memory area

/// Asks how many memories a memory area holds, and what became of the patterns it saw. Changes nothing, so bursting does not pause for it
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditQueryMemoryArea<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

/// What a memory area holds. The totals count since the area was added, and stop at the highest value
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryAreaReport {
    /// Memories it holds now, short-term and long-term
    pub memories: u32,
    /// Those of them that are long-term
    pub long_term: u32,
    /// The most it has room for, whatever its cap
    pub slots: u32,
    /// Memories that went to make room for a new one
    pub evicted: u32,
    /// New patterns that were not stored for lack of room
    pub no_room: u32,
    /// New patterns that were not stored because learning was stopped
    pub blocked: u32,
    /// Patterns that matched a memory
    pub matched: u32,
    /// If the switch saved with the brain stops its learning. A modulator can stop it too, which is not said here
    pub is_learning_frozen: bool,
}

/// None: there is no such area, or it is not a memory area
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectomeEditResultantQueryMemoryArea(pub Option<MemoryAreaReport>);

//endregion

//region Learning switch and weights

/// What learns, and can be kept as it is
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearningTarget<FIQ: FeagiIndexQuantization> {
    /// Its memories, and every learned mapping at either end of it
    MemoryArea(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    AxonBundle(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    LearnedMapping {
        source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        destination: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    },
}

/// Stops the learning of one target, or lets it go on. What was learned stays
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditLearningSwitch<FIQ: FeagiIndexQuantization> {
    pub target: LearningTarget<FIQ>,
    pub is_frozen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectomeEditResultantLearningSwitch;

/// What has weights that change
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeightsTarget<FIQ: FeagiIndexQuantization> {
    AxonBundle(EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>),
    LearnedMapping {
        source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        destination: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    },
}

/// Gives every synapse of one target the weight it was made with, and no trace. A learned mapping keeps its links. Works on a frozen target too
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditResetWeights<FIQ: FeagiIndexQuantization> {
    pub target: WeightsTarget<FIQ>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConnectomeEditResultantResetWeights {
    /// Synapses, or links, that got the weight
    pub synapses: u64,
    pub weight: f32,
}

//endregion

//region Area reset

/// Puts the neurons of an area to rest: charges, model state, one-burst marks and what is on its way to them. What was learned stays.
/// Refused for a memory area, which forgets with a reshape step
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditAreaReset<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectomeEditResultantAreaReset<FIQ: FeagiIndexQuantization> {
    pub neurons: FIQ::NeuronIndexCountQuant,
}

//endregion

// TODO Edit in place

// TODO Force Fire

// TODO Probes

/// Edits that require memory reallocation
#[cfg(feature = "allow-reshape-edits")]
pub mod reshape {
    use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultant, ConnectomeEditResultantEnum, ConnectomeEditStep};
    use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeStepEnum, ConnectomeReshapeStepResultantEnum};

    impl<FIQ: FeagiIndexQuantization> ConnectomeEditStep<FIQ> for ConnectomeReshapeStepEnum<FIQ> {
        type Resultant = ConnectomeReshapeStepResultantEnum<FIQ>;
    }

    impl<FIQ: FeagiIndexQuantization> From<ConnectomeReshapeStepEnum<FIQ>> for ConnectomeEditEnum<FIQ> {
        fn from(value: ConnectomeReshapeStepEnum<FIQ>) -> Self {
            ConnectomeEditEnum::EditConnectomeStep(value)
        }
    }

    impl<FIQ: FeagiIndexQuantization> ConnectomeEditResultant<FIQ> for ConnectomeReshapeStepResultantEnum<FIQ> {}

    impl<FIQ: FeagiIndexQuantization> From<ConnectomeReshapeStepResultantEnum<FIQ>> for ConnectomeEditResultantEnum<FIQ> {
        fn from(value: ConnectomeReshapeStepResultantEnum<FIQ>) -> Self {
            ConnectomeEditResultantEnum::EditConnectomeStep(value)
        }
    }
}


//endregion

impl<FIQ: FeagiIndexQuantization> ConnectomeEditResultantEnum<FIQ> {
    /// Whether the whole connectome was dropped
    pub fn is_clear(&self) -> bool {
        #[cfg(feature = "allow-reshape-edits")]
        return matches!(self, Self::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::Clear(_)));
        #[cfg(not(feature = "allow-reshape-edits"))]
        false
    }
}

#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum ConnectomeEditError<FIQ: FeagiIndexQuantization> {
    #[error("Burst Engine has failed! {0}")]
    GeneralEngineFailure(&'static str, bool), // second bool indicates if corrupt
    #[error("Cortical area index {0} is invalid and cannot be read for this operation")]
    InvalidCorticalAreaIndex(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("Cortical area index {0} is not of the neuron model / quantization of the edit")]
    MismatchedNeuronModel(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
    #[error("The connectome has nothing at the index or between the areas that the edit names")]
    LearningTargetMissing,
    #[error("What the edit names does not learn")]
    LearningTargetDoesNotLearn,
    #[error("A range of {0} learned mappings is longer than one reply holds")]
    LearnedMappingRangeTooLong(u32),
    #[error("A range of {0} places in a memory area is longer than one reply holds")]
    MemoryRangeTooLong(u32),

    #[cfg(feature = "allow-reshape-edits")]
    #[error("Error Reshaping")]
    ConnectomeReshapingError(ConnectomeReshapeError<FIQ>),

    #[cfg(not(feature = "allow-reshape-edits"))]
    /// This is to be returned on traits implementations where editing may be disabled
    #[error("Burst Engine has received a connectome edit request, but this feature is disabled! Ignoring!")]
    ConnectomeEditingNotAllowed,
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditError<FIQ> {
    /// Returns true if connectome is corrupted (IE not resumable)
    pub fn is_connectome_corrupted(&self) -> bool {
        match &self {
            ConnectomeEditError::GeneralEngineFailure(_, c) => *c,
            ConnectomeEditError::InvalidCorticalAreaIndex(_) => false,
            ConnectomeEditError::MismatchedNeuronModel(_) => false,
            ConnectomeEditError::LearningTargetMissing | ConnectomeEditError::LearningTargetDoesNotLearn => false,
            ConnectomeEditError::LearnedMappingRangeTooLong(_) => false,
            ConnectomeEditError::MemoryRangeTooLong(_) => false,

            #[cfg(feature = "allow-reshape-edits")]
            ConnectomeEditError::ConnectomeReshapingError(error) => error.is_corrupted(),

            #[cfg(not(feature = "allow-reshape-edits"))]
            ConnectomeEditError::ConnectomeEditingNotAllowed => false,
        }
    }
}
