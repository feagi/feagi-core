//! Modulators of a genome: signals that change how areas and connections work while an area they watch is firing

use crate::basis::feagi_id::feagi_id;

feagi_id! {
    /// Defines a specific modulator of a genome. What lists it names it by this, so its name can change
    pub ModulatorID: 8,
    random,
    base64 = Base64EncodedModulatorID,
}
