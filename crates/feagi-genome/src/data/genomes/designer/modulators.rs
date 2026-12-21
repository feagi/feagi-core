//! The modulators of the genome, and sending them to the connectome. That takes all of them and all their lists at once

use super::{GenomeConnectomeEditError, GenomeDesigner};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::modulator::ModulatorID;
use feagi_basis::feagi_id::feagi_id::FeagiID;
use feagi_basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::modulation::{ModulatorIndex, ModulatorListIndex};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepModulationReplace, ConnectomeReshapeStepResultantEnum, LearnedMappingModulation, ModulatorPlacement,
};
use std::collections::HashMap;

/// The lists of a set, each once however many targets use it
struct ModulatorLists<'a> {
    places: &'a HashMap<ModulatorID, usize>,
    /// What number each list got. List 0 is no modulators
    numbers: HashMap<&'a [ModulatorID], usize>,
    /// By number, from 1 on
    lists: Vec<Vec<usize>>,
}

impl<'a> ModulatorLists<'a> {
    fn number_of(&mut self, list: &'a [ModulatorID]) -> usize {
        *self.numbers.entry(list).or_insert_with(|| {
            self.lists.push(list.iter().map(|id| self.places[id]).collect());
            self.lists.len()
        })
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Sends all modulators to the connectome with who lists them, as the genome has them now. An effect that is running goes on there if
    /// its modulator still watches the same area
    ///
    /// This pauses the connectome, so call `resume_connectome` once done with all edits
    pub(super) async fn send_modulators(&mut self) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        // The order does not matter for what they do, so any that is the same at every start will do
        let mut ids: Vec<ModulatorID> = self.modulators.keys().copied().collect();
        ids.sort_by_key(|id| id.into_id_bytes());
        let places: HashMap<ModulatorID, usize> = ids.iter().enumerate().map(|(place, id)| (*id, place)).collect();
        let step = self.modulation_step(&ids, &places)?;
        match self.request_edit(step.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::ModulationReplace(_)) => {}
            _ => return Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
        self.modulator_places = places;
        Ok(())
    }

    pub(super) fn modulation_step(&self, ids: &[ModulatorID], places: &HashMap<ModulatorID, usize>) -> Result<ConnectomeReshapeStepModulationReplace<FIQ>, GenomeConnectomeEditError<FIQ>> {
        let index_of = |area: &CorticalIdentifier| self.cortical_areas[area].1.cortical_area_index;
        let modulators = ids.iter().map(|id| {
            let modulator = &self.modulators[id];
            ModulatorPlacement {
                settings: modulator.settings,
                driver: modulator.driver.as_ref().map(index_of),
                previous: self.modulator_places.get(id).map(|place| ModulatorIndex::quant_from_usize_unchecked(*place)),
            }
        });

        let mut lists = ModulatorLists { places, numbers: HashMap::new(), lists: Vec::new() };
        let mut areas = Vec::new();
        for (area, context) in self.cortical_areas.values().filter(|(area, _)| !area.modulators.is_empty()) {
            areas.push((context.cortical_area_index, lists.number_of(&area.modulators)));
        }
        let mut mappings = Vec::new();
        for (mapping, context) in self.mappings_voxel_to_voxel.values() {
            for (entry, container) in mapping.get_mappings().iter().filter(|(_, container)| !container.modulators().is_empty()) {
                mappings.push((context.axon_bundle_indexes[entry], lists.number_of(container.modulators())));
            }
        }
        let mut learned_mappings = Vec::new();
        for (id, learned) in self.learned_mappings.iter().filter(|(_, learned)| !learned.modulators.is_empty()) {
            learned_mappings.push((id, lists.number_of(&learned.modulators)));
        }

        // Whatever is counted here must have an index
        let most = ModulatorListIndex::<FIQ::CorticalAreaIndexCountQuant>::QUANT_MAX_USIZE.min(ModulatorListIndex::<FIQ::AxonBundleIndexCountQuant>::QUANT_MAX_USIZE);
        if ids.len() > most || lists.lists.len() > most {
            return Err(GenomeConnectomeEditError::TooManyModulators);
        }
        Ok(ConnectomeReshapeStepModulationReplace {
            modulators: modulators.collect(),
            lists: lists.lists.into_iter().map(|list| list.into_iter().map(ModulatorIndex::quant_from_usize_unchecked).collect()).collect(),
            areas: areas.into_iter().map(|(area, list)| (area, ModulatorListIndex::quant_from_usize_unchecked(list))).collect(),
            mappings: mappings.into_iter().map(|(mapping, list)| (mapping, ModulatorListIndex::quant_from_usize_unchecked(list))).collect(),
            learned_mappings: learned_mappings
                .into_iter()
                .map(|(id, list)| LearnedMappingModulation {
                    source: index_of(&id.source),
                    destination: index_of(&id.destination),
                    list: ModulatorListIndex::quant_from_usize_unchecked(list),
                })
                .collect(),
        })
    }
}
