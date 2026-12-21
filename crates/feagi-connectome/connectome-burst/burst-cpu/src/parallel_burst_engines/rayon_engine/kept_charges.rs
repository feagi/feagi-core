//! The charge neurons enter the neuron step with. A neuron fires with it, and after the step it holds its outgoing potential instead, so
//! whoever needs it once the neurons ran has it kept here

use super::connectome::{with_neuron_model, RayonDataNeuronMembranePotentialsCollection, RayonNeuronModel, RayonTableCorticalCollection};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
use rayon::iter::{IndexedParallelIterator, IntoParallelRefMutIterator, ParallelIterator};

/// Below this, splitting the neurons up takes longer than copying a number for each
const MIN_NEURONS_PER_TASK: usize = 1024;

struct KeptNeuron {
    area: EngineCorticalIndex<u32>,
    /// Its index in the area
    local_index: u32,
    /// The charge it entered the neuron step of the last burst with
    charge: f32,
}

/// The neurons follow each other in the order their areas were added. They are named by their area, not by their place in the engine, so
/// they may move there
#[derive(Default)]
pub(super) struct KeptCharges {
    neurons: Vec<KeptNeuron>,
}

impl KeptCharges {
    /// Adds all neurons of an area, and gives the index of the first one in here
    pub(super) fn add_area<FIQ: FeagiIndexQuantization>(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        number_neurons: usize,
    ) -> usize {
        let start = self.neurons.len();
        let area = EngineCorticalIndex::quant_from_usize_unchecked(area.quant_to_usize());
        self.neurons.extend((0..number_neurons as u32).map(|local_index| KeptNeuron {
            area,
            local_index,
            charge: 0.0,
        }));
        start
    }

    /// Of [`Self::add_area`] plus the index of the neuron in its area
    pub(super) fn charge(&self, index: usize) -> f32 {
        self.neurons[index].charge
    }

    pub(super) fn clear(&mut self) {
        self.neurons.clear();
    }

    pub(super) fn bytes_held(&self) -> usize {
        self.neurons.len() * core::mem::size_of::<KeptNeuron>()
    }

    /// The loop of the phase. Does nothing if there are no neurons
    pub(super) fn keep<FIQ: FeagiIndexQuantization>(
        &mut self,
        table_cortical: &RayonTableCorticalCollection<FIQ>,
        potentials: &RayonDataNeuronMembranePotentialsCollection<FIQ>,
    ) {
        self.neurons.par_iter_mut().with_min_len(MIN_NEURONS_PER_TASK).for_each(|neuron| {
            // A neuron that is gone keeps what it had. Nobody gets to read it
            let Some(area) = table_cortical
                .cortical_lookups
                .get(EngineCorticalIndex::quant_from_usize_unchecked(neuron.area.quant_to_usize()))
            else {
                return;
            };
            let index = area.model_neuron_quant_start.quant_to_usize() + neuron.local_index as usize;
            with_neuron_model!(
                area.neuron_model_quant_identifier,
                NM => if let Some(potential) = NM::potentials(potentials).get(NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(index)) {
                    neuron.charge = potential.quant_to_f32();
                },
                _ => {}
            );
        });
    }
}

struct AreaWithCharges<FIQ: FeagiIndexQuantization> {
    area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    number_neurons: usize,
    /// The index of its first neuron in the charges
    start: usize,
}

/// The areas somebody outside of the engine wants the charges of, such as motors
pub(super) struct AreasWithCharges<FIQ: FeagiIndexQuantization> {
    areas: Vec<AreaWithCharges<FIQ>>,
    pub(super) charges: KeptCharges,
}

impl<FIQ: FeagiIndexQuantization> Default for AreasWithCharges<FIQ> {
    fn default() -> Self {
        Self {
            areas: Vec::new(),
            charges: KeptCharges::default(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> AreasWithCharges<FIQ> {
    /// Makes these the only areas, given with how many neurons they have. As this runs before every burst, it only builds the list anew if
    /// something changed
    pub(super) fn choose(&mut self, areas: impl Iterator<Item = (EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, usize)> + Clone) {
        if self.areas.iter().map(|kept| (kept.area, kept.number_neurons)).eq(areas.clone()) {
            return;
        }
        self.areas.clear();
        self.charges.clear();
        for (area, number_neurons) in areas {
            let start = self.charges.add_area::<FIQ>(area, number_neurons);
            self.areas.push(AreaWithCharges { area, number_neurons, start });
        }
    }

    /// The index of the first neuron of an area in the charges. None if they aren't kept, or were for another size of the area
    pub(super) fn start_of(&self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, number_neurons: usize) -> Option<usize> {
        let kept = self.areas.iter().find(|kept| kept.area == area && kept.number_neurons == number_neurons);
        kept.map(|kept| kept.start)
    }
}
