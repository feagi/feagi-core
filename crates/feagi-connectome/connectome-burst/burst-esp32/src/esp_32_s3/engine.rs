//! The burst engine of the ESP32-S3 to whatever runs it

use super::burst::fired_neurons;
use super::connectome::{Potential, S3Connectome, S3ConnectomeError, S3NeuronModel, S3TableCorticalElement};
use super::edits::S3ConnectomeAllocator;
use super::memory_pieces::S3MemoryPieces;
use super::memory_plan::S3MemoryPlan;
use super::neuron_block::{mark_neuron, NeuronMask};
use super::neuron_model_dynamics::NeuronS3Dynamics;
use super::saving::S3SavedBrain;
use super::seeded_random::SeededRandom;
#[cfg(all(target_os = "none", not(feature = "allow-reshape-edits")))]
use burst_basis::burst_engine::BurstEngine;
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronIoError, NeuronSignal};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};

/// Keeps the chance of neurons apart from anything else worked out from the same seed. The same number as in `burst-cpu`, so
/// that the same neurons fire
const CHANCE_OF_NEURONS: u32 = 0x6E65_7572;

pub struct S3BurstEngine<FIQ: FeagiIndexQuantization> {
    pub(super) connectome: S3Connectome<FIQ>,
    pub(super) connectome_allocator: S3ConnectomeAllocator,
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

    /// Every neuron takes in a signal as it does what its inputs add up to in a burst
    fn add_input_to_model<NM: S3NeuronModel<FIQ>>(
        &mut self,
        index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        input: &[NeuronSignal<FIQ>],
    ) -> Result<(), NeuronIoError> {
        let S3Connectome { neurons, models, .. } = &mut self.connectome;
        let area = &neurons.table_cortical[index];
        if input.iter().any(|signal| signal.neuron.quant_to_usize() >= area.neurons()) {
            return Err(NeuronIoError::UnknownNeuron);
        }
        let properties = &NM::collection_mut(models).areas[area.model_cortical_index].properties.cortical_properties;
        let potentials = &mut neurons.potentials[area.potentials()];
        let got_input = &mut neurons.got_input[area.blocks()];
        for signal in input {
            let potential = Potential::new(QuantizedDecimalTrait::from_quantization(signal.potential));
            if potential == Potential::QUANT_ZERO {
                continue;
            }
            let neuron = signal.neuron.quant_to_usize();
            mark_neuron(got_input, neuron);
            NM::Dynamics::process_model_block_inputs(&mut potentials[neuron..=neuron], &mut [potential], NeuronMask::first(1), properties);
        }
        Ok(())
    }
}

pub struct S3BurstEngineInitParameters<FIQ: FeagiIndexQuantization> {
    /// Decides everything that is left to chance while running, as in every other engine
    pub run_seed: u64,
    pub saved_brain: S3SavedBrain<FIQ>,
    /// Made with [`S3SavedBrain::plan`] for the pieces, so a brain that is too large was refused before they are taken
    pub plan: S3MemoryPlan,
    pub pieces: S3MemoryPieces,
}

// Only on the chip, for the reason given at `ConnectomeAllocator`
#[cfg(all(target_os = "none", not(feature = "allow-reshape-edits")))]
impl<FIQ: FeagiIndexQuantization> BurstEngine<FIQ, ()> for S3BurstEngine<FIQ> {
    type InitParameters = S3BurstEngineInitParameters<FIQ>;
    type InitError = super::saving::S3LoadingError;
    type ConnectomeData = S3Connectome<FIQ>;
    type ConnectomeAllocator = S3ConnectomeAllocator;

    async fn init_burst_engine(
        parameters: Self::InitParameters,
        engine_index: BurstEngineIndex,
        _visualization_transmitter: (),
    ) -> Result<Self, Self::InitError> {
        let connectome = parameters.saved_brain.load(&parameters.plan, parameters.pieces)?;
        Ok(Self::new(connectome, parameters.run_seed, engine_index)?)
    }

    fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
        (&mut self.connectome_allocator, &mut self.connectome)
    }

    async fn run_burst(&mut self, _send_visualization: bool) {
        self.run_a_burst();
    }
}

impl<FIQ: FeagiIndexQuantization> BurstEngineNeuronIo<FIQ> for S3BurstEngine<FIQ> {
    /// Goes straight to the charge, one signal after another
    fn add_neuron_input(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        input: &[NeuronSignal<FIQ>],
    ) -> Result<(), NeuronIoError> {
        let element = self.connectome.neurons.table_cortical.get(area).ok_or(NeuronIoError::UnknownArea)?;
        match element.neuron_model {
            NMKind::ExclusivePower(_) => self.add_input_to_model::<NMExclusivePowerQuantFloat32>(area, input),
            NMKind::FeagiLegacy(_) => self.add_input_to_model::<NMFeagiLegacyQuantStandard32Bit>(area, input),
            // `check` lets no area of another model through
            _ => Err(NeuronIoError::UnknownArea),
        }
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
