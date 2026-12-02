//! Connectome Editing allows for changing the state of the connectome from the outside. This
//! includes anything from just forcing firing some neurons to editing genome properties to 
//! adding / removing cortical areas (these types of edits are considered "reshaping" and require
//! the flag for this to be enabled and requires alloc).

use connectome_basis::neuron_model::wrapped_indexing::CorticalAreaEngineIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepEnum, ConnectomeReshapeStepResultantEnum};

macro_rules! _impl_connectome_edit_step_requirements {
    {$StepSpecificName:ident $(<$Generic:ident>)?} => {
        paste::paste! {

            impl<FIQ: FeagiIndexQuantization> ConnectomeEditStep<FIQ> for [<ConnectomeEdit $StepSpecificName>]$(<$Generic>)? {
                type Resultant = [<ConnectomeEditResultant $StepSpecificName>]$(<$Generic>)?;
            }

            impl<FIQ: FeagiIndexQuantization> ConnectomeEditResultant<FIQ> for [<ConnectomeEditResultant $StepSpecificName>]$(<$Generic>)? {}

            impl<FIQ: FeagiIndexQuantization> From<[<ConnectomeEdit $StepSpecificName>]$(<$Generic>)?> for ConnectomeEditEnum<FIQ> {
                fn from(value: [<ConnectomeEdit $StepSpecificName>]$(<$Generic>)?) -> Self {
                    ConnectomeEditEnum::$StepSpecificName(value)
                }
            }

            impl<FIQ: FeagiIndexQuantization> From<[<ConnectomeEditResultant $StepSpecificName>]$(<$Generic>)?> for ConnectomeEditResultantEnum<FIQ> {
                fn from(value: [<ConnectomeEditResultant $StepSpecificName>]$(<$Generic>)?) -> Self {
                    ConnectomeEditResultantEnum::$StepSpecificName(value)
                }
            }
        }
    };
}

macro_rules! create_step_and_result_enums {
    {
        $($StepSpecificName:ident $(<$Generic:ident>)?, )+
    } => {

        paste::paste! {

            /// Commands relevant to a specific burst engine as a passable enum
            pub enum ConnectomeEditEnum<FIQ: FeagiIndexQuantization> {
                $($StepSpecificName([<ConnectomeEdit $StepSpecificName>]$(<$Generic>)?),)+
                #[cfg(feature = "allow-reshape-edits")]
                EditConnectomeStep(ConnectomeReshapeStepEnum<FIQ>),
            }

            pub enum ConnectomeEditResultantEnum<FIQ: FeagiIndexQuantization> {
                $($StepSpecificName([<ConnectomeEditResultant $StepSpecificName>]$(<$Generic>)?),)+
                #[cfg(feature = "allow-reshape-edits")]
                EditConnectomeStep(ConnectomeReshapeStepResultantEnum<FIQ>),
            }

            /// Implemented by burst engines that can handle every edit
            #[cfg(feature = "allow-reshape-edits")]
            pub trait ConnectomeEditEnumHandler<FIQ: FeagiIndexQuantization>:
            Sized
            $(+ ConnectomeEditHandler<FIQ, [<ConnectomeEdit $StepSpecificName>]$(<$Generic>)?>)+
            + ConnectomeEditHandler<FIQ, ConnectomeReshapeStepEnum<FIQ>>
            {
                /// Has the burst engine run some edit
                async fn handle_connectome_edit_enum(&mut self, edit: ConnectomeEditEnum<FIQ>)
                    -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {

                    match edit {
                        $(
                            ConnectomeEditEnum::$StepSpecificName(edit) => {
                                <Self as ConnectomeEditHandler<FIQ, [<ConnectomeEdit $StepSpecificName>]$(<$Generic>)?>>
                                    ::handle_edit(self, edit).await.map(Into::into)
                            }
                        )+
                        ConnectomeEditEnum::EditConnectomeStep(edit) => {
                            <Self as ConnectomeEditHandler<FIQ, ConnectomeReshapeStepEnum<FIQ>>>
                                ::handle_edit(self, edit).await.map(Into::into)
                        }
                    }
                }
            }

            /// Implemented by burst engines that can handle every edit
            #[cfg(not(feature = "allow-reshape-edits"))]
            pub trait ConnectomeEditEnumHandler<FIQ: FeagiIndexQuantization>:
            Sized
            $(+ ConnectomeEditHandler<FIQ, [<ConnectomeEdit $StepSpecificName>]$(<$Generic>)?>)+
            {
                /// Has the burst engine run some edit
                async fn handle_connectome_edit_enum(&mut self, edit: ConnectomeEditEnum<FIQ>)
                    -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {

                    match edit {
                        $(
                            ConnectomeEditEnum::$StepSpecificName(edit) => {
                                <Self as ConnectomeEditHandler<FIQ, [<ConnectomeEdit $StepSpecificName>]$(<$Generic>)?>>
                                    ::handle_edit(self, edit).await.map(Into::into)
                            }
                        )+
                    }
                }
            }

            $( _impl_connectome_edit_step_requirements!($StepSpecificName $(<$Generic>)?); )+

        }

    }
}

//region Root Traits

/// Commands relevant to a specific burst engine
pub trait ConnectomeEditStep<FIQ: FeagiIndexQuantization>: Sized + Into<ConnectomeEditEnum<FIQ>> {
    /// What the response must be
    type Resultant: ConnectomeEditResultant<FIQ>;
}

/// A non-error response for a given edit
pub trait ConnectomeEditResultant<FIQ: FeagiIndexQuantization>: Sized + Into<ConnectomeEditResultantEnum<FIQ>> {}

/// Handling a specific edit to get a response or an error
pub trait ConnectomeEditHandler<FIQ: FeagiIndexQuantization, Command: ConnectomeEditStep<FIQ>> {
    /// Burst engine tries to process the request
    async fn handle_edit(&mut self, edit: Command) -> Result<Command::Resultant, ConnectomeEditError<FIQ>>;
}

//endregion

// Generate `ConnectomeEditEnum`, `ConnectomeEditResultantEnum`, `ConnectomeEditEnumHandler`,
// and the trait / conversion impls for each edit. Append `<FIQ>` if the edit structs are generic over FIQ.
// The feature gated `EditConnectomeStep` (reshape) variant is added automatically.
create_step_and_result_enums! {
    Nothing<FIQ>,
}

//region Steps

//region Nothing

/// Does nothing. Effectively a placeholder for some things

#[derive(Default)]
pub struct ConnectomeEditNothing<FIQ: FeagiIndexQuantization>(core::marker::PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization> ConnectomeEditNothing<FIQ> {
    pub fn new() -> Self { Self(core::marker::PhantomData) }
}


/// Response to a Nothing Command. No possible error
pub struct ConnectomeEditResultantNothing<FIQ: FeagiIndexQuantization>(core::marker::PhantomData<FIQ>);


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

    impl<FIQ: FeagiIndexQuantization> Into<ConnectomeEditEnum<FIQ>> for ConnectomeReshapeStepEnum<FIQ> {
        fn into(self) -> ConnectomeEditEnum<FIQ> {
            ConnectomeEditEnum::EditConnectomeStep(self)
        }
    }

    impl<FIQ: FeagiIndexQuantization> ConnectomeEditResultant<FIQ> for ConnectomeReshapeStepResultantEnum<FIQ> {}

    impl<FIQ: FeagiIndexQuantization> Into<ConnectomeEditResultantEnum<FIQ>> for ConnectomeReshapeStepResultantEnum<FIQ> {
        fn into(self) -> ConnectomeEditResultantEnum<FIQ> {
            ConnectomeEditResultantEnum::EditConnectomeStep(self)
        }
    }
}


//endregion

#[derive(Debug, thiserror::Error)]
pub enum ConnectomeEditError<FIQ: FeagiIndexQuantization> {
    #[error("Burst Engine has failed! {0}")]
    GeneralEngineFailure(&'static str, bool), // second bool indicates if corrupt
    #[error("Cortical area index {0} is invalid and cannot be read for this operation")]
    InvalidCorticalAreaIndex(CorticalAreaEngineIndex<FIQ::CorticalAreaIndexCountQuant>),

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
            ConnectomeEditError::InvalidCorticalAreaIndex(i) => false,

            #[cfg(feature = "allow-reshape-edits")]
            ConnectomeEditError::ConnectomeReshapingError { error, .. } => error.is_corrupted(),

            #[cfg(not(feature = "allow-reshape-edits"))]
            ConnectomeEditError::ConnectomeEditingNotAllowed => false,
        }
    }
}
