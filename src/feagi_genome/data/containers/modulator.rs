//! A modulator as held by a genome, and the rules for who may list which

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorTarget};

/// A modulator as held by a genome. Who uses it is kept where it is used: every area and connection has its list
#[derive(Debug, Clone, PartialEq)]
pub struct ModulatorContainer {
    pub(in crate::feagi_genome) name: String,
    pub(in crate::feagi_genome) settings: ModulatorSettings,
    /// The area it watches. None if that was deleted: nothing starts it then, and it gives no signal. Never None for one that made its
    /// driver for itself
    pub(in crate::feagi_genome) driver: Option<CorticalIdentifier>,
}

impl ModulatorContainer {
    /// Users pick modulators by name, so no two of a genome have the same
    pub fn get_name(&self) -> &str {
        &self.name
    }

    pub fn get_settings(&self) -> ModulatorSettings {
        self.settings
    }

    pub fn get_driver(&self) -> Option<CorticalIdentifier> {
        self.driver
    }

    /// The area it made to be its driver, if it did. The ID of the area says so
    pub fn get_own_driver(&self) -> Option<CorticalIdentifier> {
        self.driver.filter(CSTProcessingModulatorDriver::owns_cortical_identifier)
    }
}

/// Why something can't list these modulators
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ModulatorListError {
    #[error("modulator {0} is not in the genome")]
    Unknown(ModulatorID),
    #[error("modulator {0} is listed twice")]
    ListedTwice(ModulatorID),
    #[error("modulator {0} is of a kind that does not act on this")]
    WrongTarget(ModulatorID),
}

/// If modulators of this kind are listed on mappings
pub(in crate::feagi_genome) fn acts_on_mappings(kind: ModulatorKind) -> bool {
    kind.target() == ModulatorTarget::Mapping
}

/// Checks a list for something that takes the kinds `takes` says. One that takes none only allows an empty list
pub(in crate::feagi_genome) fn check_modulator_list(
    list: &[ModulatorID],
    takes: impl Fn(ModulatorKind) -> bool,
    kind_of: impl Fn(&ModulatorID) -> Option<ModulatorKind>,
) -> Result<(), ModulatorListError> {
    for (place, id) in list.iter().enumerate() {
        let kind = kind_of(id).ok_or(ModulatorListError::Unknown(*id))?;
        if list[..place].contains(id) {
            return Err(ModulatorListError::ListedTwice(*id));
        }
        if !takes(kind) {
            return Err(ModulatorListError::WrongTarget(*id));
        }
    }
    Ok(())
}
