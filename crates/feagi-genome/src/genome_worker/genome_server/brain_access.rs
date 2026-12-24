//! Whether the brain can be read and edited. The genome manager sends it on a signal whenever it changes, so whoever
//! takes requests can refuse at once what has no chance. The manager still answers every request safely itself, as one
//! can reach it just after a change

/// Where the genome manager is with its brain
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrainAccess {
    /// There is a brain, and it may be edited
    Running,
    /// A new genome is checked. The old brain can be read
    Checking,
    /// There is no brain yet, or the old one is replaced
    Replacing,
    /// A load failed after the old brain was stopped, or the brain was reset
    NoBrain,
}
