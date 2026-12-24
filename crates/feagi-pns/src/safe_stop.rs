//! What a body does while no brain controls it

/// Who brings the body to a safe state when the brain or the link to it is gone
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafeStop {
    /// The controller does. The agent library only reports that the brain is lost or paused, and moves no motor. The motor values
    /// stay those of the last burst, so the controller has to act by itself. If it doesn't, the body does whatever its motors do
    /// with their last command
    LeftToController,
    // TODO steps the agent library runs by itself, such as holding or moving to a pose
}
