//! What a body does while no brain controls it

/// Who brings the body to a safe state when the brain or the link to it is gone
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafeStop {
    /// The controller does. The library only reports a lost or paused brain; motor values stay, so the controller MUST act itself.
    LeftToController,
    // TODO steps the agent library runs by itself, such as holding or moving to a pose
}
