use connectome_basis::modulation::{MappingModulation, MemoryModulation, ModulationLevels, NeuronModulation};

/// The modulators of a connectome, and what they make of their targets in this burst. Written only by the
/// level step, between the synapses and the consolidation. Everything else reads `levels`
pub struct RayonModulation {
    mapping_levels: Vec<MappingModulation>,
    neuron_levels: Vec<NeuronModulation>,
    memory_levels: Vec<MemoryModulation>,
}

impl Default for RayonModulation {
    /// Each table has one entry, `NONE`, at index 0
    fn default() -> Self {
        Self {
            mapping_levels: vec![MappingModulation::NONE],
            neuron_levels: vec![NeuronModulation::NONE],
            memory_levels: vec![MemoryModulation::NONE],
        }
    }
}

impl RayonModulation {
    /// The levels of the three tables, for reading
    pub fn levels(&self) -> ModulationLevels<'_> {
        ModulationLevels::new(&self.mapping_levels, &self.neuron_levels, &self.memory_levels)
    }
}

#[cfg(test)]
impl RayonModulation {
    /// Sets the levels of every list of mappings by hand, for testing what reads them
    pub(super) fn set_mapping_levels(&mut self, levels: Vec<MappingModulation>) {
        self.mapping_levels = levels;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use connectome_basis::modulation::{MappingModulationIndex, MemoryModulationIndex, NeuronModulationIndex};

    #[test]
    fn default_levels_hold_none_at_index_zero() {
        let modulation = RayonModulation::default();
        let levels = modulation.levels();
        assert_eq!(levels.mapping(MappingModulationIndex::<u32>::NONE), MappingModulation::NONE);
        assert_eq!(levels.neuron(NeuronModulationIndex::<u32>::NONE), NeuronModulation::NONE);
        assert_eq!(levels.memory(MemoryModulationIndex::<u32>::NONE), MemoryModulation::NONE);
    }
}
