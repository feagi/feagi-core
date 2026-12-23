//! The burst engine of the ESP32-S3 to whatever runs it

use super::burst::fired_neurons;
use super::connectome::{Potential, S3Connectome, S3ConnectomeError, S3TableCorticalElement};
use super::edits::S3ConnectomeAllocator;
use super::neuron_block::mark_neuron;
use super::seeded_random::SeededRandom;
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronIoError, NeuronSignal};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};

/// Keeps the chance of neurons apart from anything else worked out from the same seed. The same number as in `burst-cpu`, so
/// that the same neurons fire
const CHANCE_OF_NEURONS: u32 = 0x6E65_7572;

pub struct S3BurstEngine<FIQ: FeagiIndexQuantization> {
    pub connectome: S3Connectome<FIQ>,
    pub connectome_allocator: S3ConnectomeAllocator,
    /// What everything that neurons leave to chance starts from
    run_random: SeededRandom,
}

impl<FIQ: FeagiIndexQuantization> S3BurstEngine<FIQ> {
    /// `run_seed` decides everything that is left to chance while running, as in every other engine
    pub fn new(connectome: S3Connectome<FIQ>, run_seed: u64, engine_index: BurstEngineIndex) -> Result<Self, S3ConnectomeError> {
        connectome.check()?;
        Ok(Self {
            connectome,
            connectome_allocator: S3ConnectomeAllocator,
            run_random: SeededRandom::from_seed(run_seed).with(CHANCE_OF_NEURONS).with(u32::from(engine_index.0)),
        })
    }

    pub fn run_a_burst(&mut self) {
        self.connectome.run_burst(&self.run_random);
    }
}

impl<FIQ: FeagiIndexQuantization> BurstEngineNeuronIo<FIQ> for S3BurstEngine<FIQ> {
    /// Goes straight to the charge, one signal after another
    fn add_neuron_input(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        input: &[NeuronSignal<FIQ>],
    ) -> Result<(), NeuronIoError> {
        let neurons = &mut self.connectome.neurons;
        let area = neurons.table_cortical.get(area).ok_or(NeuronIoError::UnknownArea)?;
        if input.iter().any(|signal| signal.neuron.quant_to_usize() >= area.neurons()) {
            return Err(NeuronIoError::UnknownNeuron);
        }
        let potentials = &mut neurons.potentials[area.potentials()];
        let got_input = &mut neurons.got_input[area.blocks()];
        for signal in input {
            let potential = Potential::new(QuantizedDecimalTrait::from_quantization(signal.potential));
            if potential == Potential::QUANT_ZERO {
                continue;
            }
            let neuron = signal.neuron.quant_to_usize();
            mark_neuron(got_input, neuron);
            if potential > Potential::QUANT_ZERO || area.is_lowered_by_negative_input {
                potentials[neuron] += potential;
            }
        }
        Ok(())
    }

    fn for_each_fired_neuron(
        &self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        mut read: impl FnMut(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>),
    ) -> Result<(), NeuronIoError> {
        let neurons = &self.connectome.neurons;
        let area: &S3TableCorticalElement<FIQ> = neurons.table_cortical.get(area).ok_or(NeuronIoError::UnknownArea)?;
        fired_neurons(&neurons.fired[area.blocks()]).for_each(|neuron| read(CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron)));
        Ok(())
    }
}
