pub mod exclusive_death;
pub mod exclusive_power;
pub mod feagi_advanced;
pub mod feagi_legacy;
pub mod feagi_simple;
pub mod feagi_legacy_memory;

use burst_basis::neuron_io::NeuronSignal;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerTrait};
use feagi_basis::{BurstDelta, BurstIndex};
use crate::modulator_dynamics::ModulatorList;
use connectome_basis::neuron_models::model_basis::{NeuronModel};
use connectome_basis::neuron_layout::NeuronLayoutOf;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::spike_train::SpikeTrain;
use crate::shared_structs::{CorticalAreaUbiquitousFlags, InverseOutgoingConnectionCount, NeuronOverride, NeuronRandom, PerNeuronUbiquitousFlags};

/// Adds signals from outside to what the neurons of an area hold, in the order they came
fn add_signals<FIQ: FeagiIndexQuantization, Q: QuantizedDecimalUnwrappedTrait>(
    potentials: &mut [CorticalAreaNeuronPotential<Q>],
    signals: &[NeuronSignal<FIQ>],
) {
    for signal in signals {
        potentials[signal.neuron.quant_to_usize()] += CorticalAreaNeuronPotential::new(Q::from_quantization(signal.potential));
    }
}

pub struct CPUParallelNeuronDynamics<FIQ: FeagiIndexQuantization, Kind>(core::marker::PhantomData<(FIQ, Kind)>);

/// A neuron model with what the CPU engine keeps of an area of it
pub trait NeuronCPUAreaState: NeuronModel {
    /// What the CPU engine keeps of an area of this model. Never saved. Starts from its default when the area is added or loaded, and a
    /// property edit leaves it. `()` for a model that keeps nothing
    type AreaState: Clone + Default + core::fmt::Debug + PartialEq + Send + Sync;
}

pub trait NeuronCPUParallelDynamics<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronCPUAreaState,
{
    /// called per area in every burst, before its neurons
    fn process_model_cortical_area_dynamics(
        // TODO does this need BurstDelta?
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        // The modulators of the area, with their signals of the burst before. Models that take none ignore them
        modulators: ModulatorList<'_, FIQ::CorticalAreaIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
        // What the engine keeps of the area. Filled here, and read by the neurons of the area
        area_state: &mut NM::AreaState,
        // TODO should it be able to read/write neuron data? Other data? This question is relevant for memory
        // TODO may be best to have the ability to read prior neuron spiking data for memory
    ) -> (); // TODO return type?

    /// called per neuron, outputs the firing potential (to processing buffer) to be further post processed (or ignored) and if we are firing
    fn process_model_neuron_dynamics(
        // Inputs as the incoming potential, but is output as the firing potential
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        burst_delta: &BurstDelta,

        layout_context: &NeuronLayoutOf<FIQ, NM>,
        neuron_linear_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &NM::CorticalDataInternal,
        cortical_scratch: &NM::CorticalDataScratch,
        // As `process_model_cortical_area_dynamics` left it in this burst
        area_state: &NM::AreaState,
        neuron_internal:&mut NM::NeuronDataInternal,
        neuron_scratch:&mut NM::NeuronDataScratch,
        neuron_variance:&mut NM::NeuronDataVariance,
        // What the neuron did up to the burst before, as far back as its model or anything else asked for. Empty if
        // nothing asked (`RayonNeuronModel::spike_train_bursts`) or its model does not read it (`READS_SPIKE_TRAIN`)
        spike_train: SpikeTrain<'_>,
        // For anything left to chance
        random: NeuronRandom,
    ) -> bool; // true if firing

    /// Puts what a neuron carries from one burst to the next back to rest, between bursts. What it has learned stays
    fn rest_neuron(neuron_internal: &mut NM::NeuronDataInternal);

    /// If a neuron of this model can only fire in bursts it gets input in. Power, for one, needs none
    const FIRES_ONLY_WITH_INPUT: bool = false;

    /// If a neuron of this model reads its spike train. Power, for one, does not
    const READS_SPIKE_TRAIN: bool = false;

    /// The spike train to pass to a neuron. `read` only runs for models that read it
    #[inline(always)]
    fn own_spike_train<'a>(read: impl FnOnce() -> SpikeTrain<'a>) -> SpikeTrain<'a> {
        if Self::READS_SPIKE_TRAIN {
            read()
        } else {
            SpikeTrain::new(&[])
        }
    }

    /// A burst in which the neuron got no input, so it can't fire. Only called for models that fire
    /// only with input
    fn process_model_neuron_without_input(
        _processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        _cortical_properties: &NM::CorticalDataProperties,
        _cortical_scratch: &NM::CorticalDataScratch,
        _area_state: &NM::AreaState,
        _neuron_internal: &mut NM::NeuronDataInternal,
        _neuron_scratch: &mut NM::NeuronDataScratch,
        _spike_train: SpikeTrain<'_>,
    ) {
    }

    /// called per area with signals from outside, all for neurons it has. Adds to each potential what the neuron takes in of them
    fn process_model_outside_signals(
        potentials: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        signals: &[NeuronSignal<FIQ>],
        cortical_properties: &NM::CorticalDataProperties,
    );

    /// If inputs that add up to less than nothing lower the charge of a neuron
    fn is_lowered_by_negative_input(_cortical_properties: &NM::CorticalDataProperties) -> bool {
        true
    }


    /// called per neuron, calls `process_model_neuron_dynamics`, stores if the neuron is firing in
    /// its flags, and if it is, does the psp postprocessing upon it. The caller has already summed
    /// the incoming potentials into `processing_buffer`. DO NOT override this implementation!
    fn process_neuron_dynamics_for_psp(
        // Inputs as the incoming potential, but is output as the firing potential
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        current_burst_index: &BurstIndex,
        burst_index_of_last_firing: &mut BurstIndex,
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        neuron_linear_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &NM::CorticalDataInternal,
        cortical_scratch: &NM::CorticalDataScratch,
        area_state: &NM::AreaState,
        neuron_internal:&mut NM::NeuronDataInternal,
        neuron_scratch:&mut NM::NeuronDataScratch,
        neuron_variance:&mut NM::NeuronDataVariance,
        cortical_flags: &CorticalAreaUbiquitousFlags,
        cortical_level_psp: &CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        neuron_inversed_outgoing_connection_count: &InverseOutgoingConnectionCount<NM::MembranePotentialQuant>,
        neuron_flags: &mut PerNeuronUbiquitousFlags,
        spike_train: SpikeTrain<'_>,
        random: NeuronRandom,
    ) {
        
        let burst_delta = BurstDelta::from_burst_indexes(current_burst_index, burst_index_of_last_firing);

        let neuron_override = neuron_flags.take_override();
        let mut model_is_firing = false;
        if neuron_override == NeuronOverride::StaySilent {
            // Held silent: the model does not run, and the input is lost
            *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
        } else {
            // The model may change the buffer, so what a forced neuron sends is kept from before
            let forced_potential = (neuron_override == NeuronOverride::Fire).then_some(*processing_buffer);
            if Self::FIRES_ONLY_WITH_INPUT && !neuron_flags.scratch_is_getting_incoming_fire() {
                Self::process_model_neuron_without_input(processing_buffer, cortical_properties, cortical_scratch, area_state, neuron_internal, neuron_scratch, spike_train);
            } else {
                model_is_firing = Self::process_model_neuron_dynamics(
                    processing_buffer,
                    &burst_delta,
                    layout_context,
                    neuron_linear_index,
                    cortical_properties,
                    cortical_internal,
                    cortical_scratch,
                    area_state,
                    neuron_internal,
                    neuron_scratch,
                    neuron_variance,
                    spike_train,
                    random,
                );
            }
            if let (Some(potential), false) = (forced_potential, model_is_firing) {
                *processing_buffer = potential;
                model_is_firing = true;
            }
        }

        // At this point processing_buffer holds the firing potential if the model fired, otherwise
        // the charge the neuron retained

        // This struct will apply any force fires / probe overrides and store firing state
        let is_firing = neuron_flags.process_neuron_firing(model_is_firing);

        // The modifiers of the outgoing potential only apply to a neuron that is firing. One that
        // is not keeps what the model left it, as that is the charge it starts its next burst with
        if !is_firing {
            // TODO shouldn't we be setting our PSP to something?
            return;
        }

        // We are firing
        
        *burst_index_of_last_firing = current_burst_index.clone();
        
        if !cortical_flags.property_is_psp_using_neuron_potential() {
            *processing_buffer = *cortical_level_psp;
        }

        // We divide out the outgoing potential when PSP Uniformity is DISABLED!!!!!!!!!!!
        if !cortical_flags.property_is_psp_uniform() {
            *processing_buffer *= CorticalAreaNeuronPotential::new(neuron_inversed_outgoing_connection_count.deref());
        }
    }
}