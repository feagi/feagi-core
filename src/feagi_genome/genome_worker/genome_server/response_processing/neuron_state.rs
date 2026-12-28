//! The state of the neurons of an area, for tools, as columns. What the engine holds of each neuron is joined here with the settings of its
//! area, which the genome holds

use super::cortical_mapping::find_cortical_id;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::feagi_genome::data::genomes::designer::GenomeDesigner;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::connectome::NeuronStateField as Field;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{LeakRule, LeakSetPoint, LeakTarget};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_inspection::{NMNeuronStateTag, MOST_NEURONS_PER_ANSWER};
use serde::de::value::{Error as NameError, StrDeserializer};
use serde::Deserialize;
use std::collections::BTreeMap;

/// What the entries of a reply may take, which leaves room for the rest of it below 20 kB
const BUDGET_BYTES: usize = 18_000;
/// What the coordinates and each value of a neuron take in the reply, rounded up
const COORDINATE_BYTES: usize = 12;
/// An f32 is written with the digits of an f64
const VALUE_BYTES: usize = 24;

/// The fields asked for by name, all of them if none is named. None for an unknown name
fn fields_of(names: &str) -> Option<Vec<Field>> {
    let mut fields = vec![];
    for name in names.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        let field = Field::deserialize(StrDeserializer::<NameError>::new(name)).ok()?;
        if !fields.contains(&field) {
            fields.push(field);
        }
    }
    if fields.is_empty() {
        fields.extend(Field::ALL);
    }
    Some(fields)
}

/// The values of each neuron of a piece, in the order of `fields`. A field the model has no such thing for is None
fn rows(
    piece: &NMEnum<NMNeuronStateTag>,
    settings: &NMEnum<crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMCorticalPropertiesTag>,
    fields: &[Field],
) -> Vec<Vec<Option<f32>>> {
    let mut rows = vec![];
    match (piece, settings) {
        (NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(piece)), NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(settings))) => {
            let properties = &settings.cortical_properties;
            let homeostat = properties.homeostat.as_ref();
            for (place, potential) in piece.potentials.iter().enumerate() {
                let state = &piece.scratch[place].leak_state;
                // A counter keeps its level in `drive`, which only the engine can turn into a leak
                let driven = |target| {
                    homeostat
                        .filter(|homeostat| homeostat.target == target)
                        .map(|homeostat| (homeostat.rule != LeakRule::Counter).then(|| state.drive.quant_to_f32()))
                };
                let row = fields.iter().map(|field| match field {
                    Field::MembranePotential => Some(potential.quant_to_f32()),
                    Field::Threshold => Some((properties.firing_threshold + piece.variance[place].firing_threshold_offset).quant_to_f32()),
                    Field::ThresholdLimit => Some(properties.firing_threshold_limit.quant_to_f32()),
                    Field::LeakCoefficient => driven(LeakTarget::Coefficient).unwrap_or(Some(properties.leak_coefficient.quant_to_f32())),
                    Field::RefractoryPeriod => Some(properties.refractory_period.quant_to_f32()),
                    Field::RefractoryCountdown => Some(piece.internal[place].refractory_countdown.quant_to_f32()),
                    Field::Excitability => Some(properties.excitability.quant_to_f32()),
                    Field::ConsecutiveFireLimit => Some(properties.consecutive_fire_count_max as f32),
                    Field::SnoozePeriod => Some(properties.snooze_period.quant_to_f32()),
                    Field::MpChargeAccumulation => Some(f32::from(u8::from(properties.is_accumulating_charge))),
                    Field::RateEma => homeostat.map(|_| state.average.quant_to_f32()),
                    Field::RateTarget => homeostat.map(|homeostat| match homeostat.set_point {
                        LeakSetPoint::Area => homeostat.target_firing_per_burst.quant_to_f32(),
                        LeakSetPoint::PerNeuron => state.target.quant_to_f32(),
                    }),
                    // With a rate of each neuron's own, only the engine knows which neurons it leaves alone
                    Field::HomeostatRegulated => match homeostat.map(|homeostat| homeostat.set_point) {
                        None => Some(0.0),
                        Some(LeakSetPoint::Area) => Some(1.0),
                        Some(LeakSetPoint::PerNeuron) => None,
                    },
                    Field::HomeostaticLeakCurrent => driven(LeakTarget::Current).unwrap_or(Some(0.0)),
                    Field::RestingPotential | Field::NeuronType | Field::ConsecutiveFireCount => None,
                });
                rows.push(row.collect());
            }
        }
        (
            NMEnum::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(piece)),
            NMEnum::FeagiAdvanced(NMFeagiAdvancedQuantEnum::Standard32Bit(settings)),
        ) => {
            let properties = &settings.cortical_properties;
            for (place, potential) in piece.potentials.iter().enumerate() {
                let row = fields.iter().map(|field| match field {
                    Field::MembranePotential => Some(potential.quant_to_f32()),
                    Field::Threshold => Some((properties.firing_threshold + piece.variance[place].firing_threshold_offset).quant_to_f32()),
                    Field::LeakCoefficient => Some(properties.leak_coefficient.quant_to_f32()),
                    Field::RefractoryPeriod => Some(properties.refractory_period.quant_to_f32()),
                    Field::RefractoryCountdown => Some(piece.internal[place].refractory_countdown.quant_to_f32()),
                    _ => None,
                });
                rows.push(row.collect());
            }
        }
        (NMEnum::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(piece)), NMEnum::FeagiSimple(NMFeagiSimpleQuantEnum::Standard32Bit(settings))) => {
            let properties = &settings.cortical_properties;
            for (place, potential) in piece.potentials.iter().enumerate() {
                let row = fields.iter().map(|field| match field {
                    Field::MembranePotential => Some(potential.quant_to_f32()),
                    Field::Threshold => Some(properties.firing_threshold.quant_to_f32()),
                    Field::RefractoryPeriod => Some(properties.refractory_period.quant_to_f32()),
                    Field::RefractoryCountdown => Some(piece.internal[place].refractory_countdown.quant_to_f32()),
                    _ => None,
                });
                rows.push(row.collect());
            }
        }
        _ => {}
    }
    rows
}

pub(super) async fn read_neuron_state<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &ReadNeuronStateFeagiRequestMessage,
) -> Result<ReadNeuronStateFeagiRequestMessageResponse, ReadNeuronStateFeagiRequestMessageError> {
    use ReadNeuronStateFeagiRequestMessageError as Error;
    let fields = fields_of(request.fields.as_deref().unwrap_or_default()).ok_or(Error::UnknownField)?;
    let base64: CorticalIdentifierBase64 = request.cortical_id.parse().map_err(|_| Error::CorticalAreaNotFound)?;
    let id: CorticalIdentifier = find_cortical_id(graph, &base64).ok_or(Error::CorticalAreaNotFound)?;
    let index = graph.engine_cortical_index(&id).ok_or(Error::CorticalAreaNotFound)?;
    let (area, _) = graph.get_cortical_area(&id).ok_or(Error::CorticalAreaNotFound)?;
    let settings = area
        .neurogenesis
        .copy_neurogenesis_as_generator::<FIQ>()
        .copy_editable_cortical_properties();
    let total = super::cortical_area::neuron_count_of(area) as u32;
    // The neurons of a memory area are memories, which have calls of their own
    let total = if matches!(settings, NMEnum::FeagiLegacyMemory(_)) { 0 } else { total };

    let room = BUDGET_BYTES / (COORDINATE_BYTES + fields.len() * VALUE_BYTES);
    let most = request.limit.map_or(room, |limit| (limit as usize).min(room)).max(1) as u32;
    let skip = request.skip.unwrap_or(0).min(total);
    let end = skip.saturating_add(most).min(total);
    let voxel_of = graph.voxels_of_area(&id);
    let mut columns: Vec<Vec<Option<f32>>> = vec![vec![]; fields.len()];
    let (mut x, mut y, mut z) = (vec![], vec![], vec![]);
    let mut from = skip;
    while from < end {
        let quant = |place: u32| FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(place as usize);
        let piece = graph
            .query_neuron_state(index, quant(from)..quant(end))
            .await
            .map_err(|_| Error::EngineUnavailable)?
            .ok_or(Error::CorticalAreaNotFound)?;
        let mut rows = rows(&piece, &settings, &fields);
        if matches!(piece, NMEnum::ExclusivePower(_) | NMEnum::ExclusiveDeath(_)) {
            // Power and death areas have none of these values, and their neurons are answered all the same
            rows = vec![vec![None; fields.len()]; ((end - from) as usize).min(MOST_NEURONS_PER_ANSWER)];
        }
        if rows.is_empty() {
            break;
        }
        for row in rows {
            let [at_x, at_y, at_z] = voxel_of(from).unwrap_or([from, 0, 0]);
            x.push(at_x);
            y.push(at_y);
            z.push(at_z);
            for (column, value) in columns.iter_mut().zip(row) {
                column.push(value.filter(|value| value.is_finite()));
            }
            from += 1;
        }
    }
    Ok(ReadNeuronStateFeagiRequestMessageResponse {
        cortical_id: request.cortical_id.clone(),
        count: from - skip,
        total,
        next_skip: (from < total && from > skip).then_some(from),
        x,
        y,
        z,
        fields: fields.iter().copied().zip(columns).collect::<BTreeMap<_, _>>(),
    })
}
