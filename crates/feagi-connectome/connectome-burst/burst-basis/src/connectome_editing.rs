//! Connectome Editing allows for changing the state of the connectome from the outside. This
//! includes anything from just forcing firing some neurons to editing genome properties to 
//! adding / removing cortical areas (these types of edits are considered "reshaping" and require
//! the flag for this to be enabled and requires alloc).

use connectome_basis::neuron_model::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_models::neuron_models::models::{NMCorticalPropertiesTag, NMEnum};
#[cfg(feature = "allow-reshape-edits")]
use crate::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepEnum, ConnectomeReshapeStepResultantEnum, ConnectomeReshapingAllocator};

macro_rules! create_step_and_result_enums {
    {
        $($StepSpecificName:ident : $Step:ty => $Resultant:ty),+ $(,)?
    } => {

        /// Commands relevant to a specific burst engine as a passable enum
        pub enum ConnectomeEditEnum<FIQ: FeagiIndexQuantization> {
            $($StepSpecificName($Step),)+
            #[cfg(feature = "allow-reshape-edits")]
            EditConnectomeStep(ConnectomeReshapeStepEnum<FIQ>),
        }

        pub enum ConnectomeEditResultantEnum<FIQ: FeagiIndexQuantization> {
            $($StepSpecificName($Resultant),)+
            #[cfg(feature = "allow-reshape-edits")]
            EditConnectomeStep(ConnectomeReshapeStepResultantEnum<FIQ>),
        }

        /// Edits connectomes in running burst engines
        #[cfg(feature = "allow-reshape-edits")]
        pub trait ConnectomeAllocator<FIQ: FeagiIndexQuantization>:
        Sized
        + ConnectomeAllocatorData
        $(+ ConnectomeEditHandler<FIQ, $Step, ConnectomeData=<Self as ConnectomeAllocatorData>::AllocatorConnectomeData>)+
        + ConnectomeReshapingAllocator<FIQ>
        {
            /// Has the burst engine run some edit
            async fn handle_connectome_edit_enum(&mut self, edit: ConnectomeEditEnum<FIQ>, connectome_data: &mut Self::AllocatorConnectomeData)
                -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {

                match edit {
                    $(
                        ConnectomeEditEnum::$StepSpecificName(edit) => {
                            <Self as ConnectomeEditHandler<FIQ, $Step>>
                                ::handle_edit(self, edit, connectome_data).await.map(Into::into)
                        }
                    )+
                    ConnectomeEditEnum::EditConnectomeStep(step) => {
                        self.handle_connectome_reshape_step_enum(step, connectome_data).await
                            .map(Into::into)
                            .map_err(|error| ConnectomeEditError::ConnectomeReshapingError {
                                completed_steps: Vec::new(),
                                error,
                            })
                    }
                }
            }
        }

        /// Edits connectomes in running burst engines
        #[cfg(not(feature = "allow-reshape-edits"))]
        pub trait ConnectomeAllocator<FIQ: FeagiIndexQuantization>:
        Sized
        + ConnectomeAllocatorData
        $(+ ConnectomeEditHandler<FIQ, $Step, ConnectomeData=<Self as ConnectomeAllocatorData>::AllocatorConnectomeData>)+
        {
            /// Has the burst engine run some edit
            async fn handle_connectome_edit_enum(&mut self, edit: ConnectomeEditEnum<FIQ>, connectome_data: &mut Self::AllocatorConnectomeData)
                -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {

                match edit {
                    $(
                        ConnectomeEditEnum::$StepSpecificName(edit) => {
                            <Self as ConnectomeEditHandler<FIQ, $Step>>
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

pub trait ConnectomeAllocatorData {
    /// The Connectome Data that is being edited by the allocator
    type AllocatorConnectomeData;
}

/// Commands relevant to a specific burst engine
pub trait ConnectomeEditStep<FIQ: FeagiIndexQuantization>: Sized + Into<ConnectomeEditEnum<FIQ>> {
    /// What the response must be
    type Resultant: ConnectomeEditResultant<FIQ>;
}

/// A non-error response for a given edit
pub trait ConnectomeEditResultant<FIQ: FeagiIndexQuantization>: Sized + Into<ConnectomeEditResultantEnum<FIQ>> {}

/// Handling a specific edit to get a response or an error
pub trait ConnectomeEditHandler<FIQ: FeagiIndexQuantization, Command: ConnectomeEditStep<FIQ>> {
    /// The Connectome Data Struct that the handler uses / interfaces with that holds the actual
    /// connectome data (not the internal connectome allocator state)
    type ConnectomeData;

    /// Burst engine tries to process the request
    async fn handle_edit(&mut self, edit: Command, data: &mut Self::ConnectomeData) -> Result<Command::Resultant, ConnectomeEditError<FIQ>>;
}

//endregion

// Generate `ConnectomeEditEnum`, `ConnectomeEditResultantEnum`, `ConnectomeEditEnumHandler`,
// and the trait / conversion impls for each edit, given as `VariantName: StepType => ResultantType`.
// The feature gated `EditConnectomeStep` (reshape) variant is added automatically.
create_step_and_result_enums! {
    Nothing: ConnectomeEditNothing => ConnectomeEditResultantNothing,
    CorticalAreaProperties: ConnectomeEditCorticalAreaProperties<FIQ> => ConnectomeEditResultantCorticalAreaProperties<FIQ>,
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

/// Edits the cortical level neuron properties of a cortical area. The Neuron Model type / quant
/// must NOT change, or it may result in an error if checked or corruption if not
pub struct ConnectomeEditCorticalAreaProperties<FIQ: FeagiIndexQuantization> {
    pub engine_cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub new_properties: NMEnum<NMCorticalPropertiesTag> // NOTE: Despite this being an enum, ensure the type remains the same!
}

pub struct ConnectomeEditResultantCorticalAreaProperties<FIQ: FeagiIndexQuantization> {
    pub engine_cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, // Operation is unlikely to change the index but just in case
}

//endregion

// TODO Edit in place

// TODO Force Fire

// TODO Probes

/// Edits that require memory reallocation
#[cfg(feature = "allow-reshape-edits")]
pub mod reshape {
    use connectome_basis::quantization_levels::FeagiIndexQuantization;
    use crate::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultant, ConnectomeEditResultantEnum, ConnectomeEditStep};
    use crate::connectome_reshaping::{ConnectomeReshapeStepEnum, ConnectomeReshapeStepResultantEnum};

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

#[derive(Debug, thiserror::Error)]
pub enum ConnectomeEditError<FIQ: FeagiIndexQuantization> {
    #[error("Burst Engine has failed! {0}")]
    GeneralEngineFailure(&'static str, bool), // second bool indicates if corrupt
    #[error("Cortical area index {0} is invalid and cannot be read for this operation")]
    InvalidCorticalAreaIndex(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),

    #[cfg(feature = "allow-reshape-edits")]
    #[error("Error Reshaping")]
    ConnectomeReshapingError {
        completed_steps: Vec<ConnectomeReshapeStepResultantEnum<FIQ>>,
        error: ConnectomeReshapeError<FIQ>,
    },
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

            #[cfg(feature = "allow-reshape-edits")]
            ConnectomeEditError::ConnectomeReshapingError { error, .. } => error.is_corrupted(),

            #[cfg(not(feature = "allow-reshape-edits"))]
            ConnectomeEditError::ConnectomeEditingNotAllowed => false,
        }
    }
}
