//! Phases 2c and 1 and the neuron step give the same fires with a second quantization as with the 32-bit one

use super::connectome::{
    RayonConnectome, RayonDataCorticalModelElement, RayonDataNeuronModelElement, RayonInputSlotQuant, RayonTableCorticalCollection,
    RayonTableCorticalElement,
};
use super::delayed_inputs::RayonDelayedInputs;
use super::firing::{NeuronGroupIndex, RayonFiring};
use super::learned_links::RayonLearnedMappings;
use super::memory::{
    ByBirth, ByPlace, MemoryCorticalData, MemoryNeuronData, MemoryPotentialData, PastFires, PhaseOneReads, RayonMemoryArea, RayonMemoryInput,
    RayonMemorySource, RayonMemoryVector,
};
use super::modulation::RayonModulation;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::FiringFingerprint;
use crate::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUAreaState, NeuronCPUParallelDynamics};
use crate::burst_cpu::shared_structs::{InverseOutgoingConnectionCount, NeuronRandom, PerNeuronUbiquitousFlags, SeededRandom};
use crate::connectome_basis::modulation::ModulatorListIndex;
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::connectome_basis::neuron_layout::NeuronLayoutEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::SourceKey;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    wrapped, NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalScratch,
    NMFeagiLegacyMemoryDataCorticalVariance, NMFeagiLegacyMemoryDataNeuronInternal, NMFeagiLegacyMemoryDataNeuronScratch,
    NMFeagiLegacyMemoryDataNeuronVariance, NMFeagiLegacyMemoryTrait,
};
use crate::connectome_basis::neuron_models::neuron_models::NMKind;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationMini;
use crate::connectome_basis::spike_train::SpikeTrain;
use core::num::NonZeroU16;
use crate::basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use crate::basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use crate::basis::BurstDelta;

#[path = "../../../../crates/feagi-connectome/connectome-burst/burst-cpu/tests/memory_support/small.rs"]
mod small;

impl NeuronCPUAreaState for small::Small {
    type AreaState = ();
}

type Fiq = FeagiIndexQuantizationMini;
type Model = NMFeagiLegacyMemoryQuantStandard32Bit;

/// Neurons of the watched area, which also are the memory area's slots
const NEURONS: usize = 8;
const BURSTS: usize = 80;

fn area_index(area: usize) -> crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex<u8> {
    QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(area)
}

fn properties<NM: NMFeagiLegacyMemoryTrait>() -> NMFeagiLegacyMemoryDataCorticalProperties<NM> {
    let potential = CorticalAreaNeuronPotential::new;
    let settings: NMFeagiLegacyMemoryDataCorticalProperties<Model> = NMFeagiLegacyMemoryDataCorticalProperties::new(
        NonZeroU16::MIN,
        wrapped::Period::new(20.0),
        wrapped::Period::new(3.0),
        wrapped::Period::new(30.0),
        None,
        true,
        potential(1.5),
        potential(1.0),
        potential(0.0),
        wrapped::Period::new(3.0),
        1,
        wrapped::Period::new(2.0),
    );
    settings.requantize::<NM>().expect("the settings fit")
}

/// Which memory neurons fired, burst by burst. The area watches another area and itself
fn memory_fires<NM>() -> Vec<Vec<bool>>
where
    NM: NMFeagiLegacyMemoryTrait + NeuronCPUAreaState,
    NM::MembranePotentialQuant: RayonInputSlotQuant,
    RayonDataNeuronModelElement<NM>: Send + Sync,
    RayonDataCorticalModelElement<NM>: Send + Sync,
{
    let kind = NMFeagiLegacyMemoryQuantKind::Standard32Bit(NMFeagiLegacyMemoryQuantStandard32Bit);
    let layout = NeuronLayoutLinear::<Fiq>::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(NEURONS));
    let neurons: MemoryNeuronData<Fiq, NM> = QuantIndexedVector::from_store(
        (0..NEURONS)
            .map(|_| RayonDataNeuronModelElement {
                internal: NMFeagiLegacyMemoryDataNeuronInternal::<NM>::default(),
                scratch: NMFeagiLegacyMemoryDataNeuronScratch::new(),
                variance: NMFeagiLegacyMemoryDataNeuronVariance::new(),
                inversed_outgoing_connection_count: InverseOutgoingConnectionCount::new_from_count::<Fiq>(1),
            })
            .collect(),
    );
    let potentials: MemoryPotentialData<Fiq, NM> =
        QuantIndexedVector::from_store(vec![CorticalAreaNeuronPotential::new(QuantizedElementBase::QUANT_ZERO); NEURONS]);
    let cortical: MemoryCorticalData<Fiq, NM> = QuantIndexedVector::from_store(vec![RayonDataCorticalModelElement {
        properties: properties::<NM>(),
        internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
        scratch: NMFeagiLegacyMemoryDataCorticalScratch::new(),
        engine_state: Default::default(),
        variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
        cortical_level_psp: CorticalAreaNeuronPotential::new(QuantizedElementBase::QUANT_ZERO),
    }]);

    let element = |area: usize| RayonTableCorticalElement::<Fiq> {
        neuron_layout_enum: NeuronLayoutEnum::Linear(layout.clone()),
        engine_neuron_start: QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(area * NEURONS),
        model_neuron_quant_start: QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(0),
        model_cortical_quant_start: QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(0),
        neuron_model_quant_identifier: NMKind::FeagiLegacyMemory(kind),
        cortical_flags: Default::default(),
        modulation: ModulatorListIndex::NONE,
        first_group: NeuronGroupIndex::quant_from_usize_unchecked(area),
        visualization_start: None,
        delayed_inputs: None,
    };
    let table = RayonTableCorticalCollection::<Fiq> {
        cortical_lookups: QuantIndexedVector::from_store(vec![element(0), element(1)]),
    };
    // Only for its empty potential collections
    let empty = RayonConnectome::<Fiq>::default();

    let mut area = RayonMemoryArea::<Fiq>::new(
        area_index(1),
        QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(0),
        NEURONS,
        0,
        NEURONS,
        1,
    );
    area.inputs = vec![
        RayonMemoryInput {
            source: 0,
            key: SourceKey::new(11),
        },
        RayonMemoryInput {
            source: 1,
            key: SourceKey::new(22),
        },
    ];
    let mut memory = RayonMemoryVector::<Fiq, NM>::default();
    memory.areas.push(area);
    let sources = [
        RayonMemorySource::<Fiq> {
            cortical_index: area_index(0),
            engine_neurons: 0..NEURONS,
            memory: None,
        },
        RayonMemorySource::<Fiq> {
            cortical_index: area_index(1),
            engine_neurons: NEURONS..2 * NEURONS,
            memory: Some((kind, 0)),
        },
    ];

    let firing = RayonFiring::<Fiq>::default();
    let delayed = RayonDelayedInputs::<Fiq>::default();
    let learned = RayonLearnedMappings::<Fiq>::default();
    let modulation = RayonModulation::default();
    let mut flags = vec![PerNeuronUbiquitousFlags::default(); 2 * NEURONS];
    let mut fingerprints = [FiringFingerprint::default(); 2];
    let mut fires = Vec::new();

    for burst in 0..BURSTS {
        let flag_vector = QuantIndexedVector::from_store(flags.clone());
        // Phase 1, for the burst before
        let reads = PhaseOneReads {
            flags: &flag_vector,
            fires: PastFires {
                firing: &firing,
                table: &table,
            },
            all_potentials: &empty.neuron_potentials,
            delayed: &delayed,
            learned: &learned,
            levels: modulation.levels(),
        };
        memory.run_phase_1(&reads, &neurons, &potentials, &cortical, &fingerprints, &sources);

        // The neuron step
        let element = &cortical.store()[0];
        let stepped: Vec<bool> = (0..NEURONS)
            .map(|slot| {
                let index = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(slot);
                // SAFETY: one thread, and no other reference to the neuron is alive
                let neuron = unsafe { &mut *neurons.as_ptr().add(slot).cast_mut() };
                let mut input = CorticalAreaNeuronPotential::new(QuantizedElementBase::QUANT_ZERO);
                if burst % 3 == 0 {
                    input = element.properties.pattern_firing_potential;
                }
                <CPUParallelNeuronDynamics<Fiq, NMFeagiLegacyMemoryQuantKind> as NeuronCPUParallelDynamics<Fiq, NM>>::process_model_neuron_dynamics(
                    &mut input,
                    &BurstDelta::default(),
                    &layout,
                    &index,
                    &element.properties,
                    &element.internal,
                    &element.scratch,
                    &element.engine_state,
                    &mut neuron.internal,
                    &mut neuron.scratch,
                    &mut neuron.variance,
                    || SpikeTrain::new(&[]),
                    NeuronRandom::new(SeededRandom::from_seed(0), slot),
                )
            })
            .collect();

        // Phase 2c
        for (local, flags) in flags.iter_mut().enumerate().take(NEURONS) {
            flags.set_scratch_is_firing(burst % 7 < 4 && local % (burst % 7 + 2) == 0);
        }
        for (slot, fired) in stepped.iter().enumerate() {
            flags[NEURONS + slot].set_scratch_is_firing(*fired);
        }
        fingerprints = [
            sources[0].fingerprint(&flags, &ByPlace),
            sources[1].fingerprint(&flags, &ByBirth::<NM> { neurons: neurons.store() }),
        ];
        fires.push(stepped);
    }
    fires
}

#[test]
fn a_second_quantization_gives_the_same_memory_fires() {
    let fires = memory_fires::<Model>();
    let fired = fires.iter().flatten().filter(|fired| **fired).count();
    assert!(fired > 10, "only {fired} fires");
    assert_eq!(memory_fires::<small::Small>(), fires);
}
