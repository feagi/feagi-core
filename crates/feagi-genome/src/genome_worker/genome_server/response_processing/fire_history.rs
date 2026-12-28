//! The fires of past bursts, for tools. A reply holds at most about 18 kB, as assistants read them, so it comes in pages. Which areas are
//! recorded, and when each was last read, is kept here: the engine has no clock of its own for it

use super::cortical_mapping::find_cortical_id;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::data::genomes::designer::GenomeDesigner;
use crate::genome_worker::genome_server::requests::categories::burst_engine::{FireHistoryArea, FireHistoryFrame};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use core::num::NonZeroU32;
use core::ops::Range;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::{BurstDelta, BurstIndex};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::fire_record::{ConnectomeEditQueryFireRecord, FireRecordingChange, FiredInBursts};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The most areas of one request
const MOST_AREAS: usize = 64;
/// The most bursts recorded for an area
const MOST_BURSTS: u32 = 2000;
/// A recording nobody reads for this long is dropped, as in the previous engine
const SUBSCRIPTION_TTL: Duration = Duration::from_secs(300);
const DEFAULT_BURSTS: u32 = 100;
/// What the entries of a reply may take, which leaves room for the rest of it below 20 kB
const BUDGET_BYTES: usize = 18_000;
/// What a frame without fires takes in the reply, rounded up
const FRAME_BYTES: usize = 56;
/// What a fired neuron takes in the reply, rounded up
const VOXEL_BYTES: usize = 14;
/// What an area takes besides its frames
const AREA_BYTES: usize = 160;

/// The areas that are recorded for tools, and when each was last read
#[derive(Default)]
pub(crate) struct FireSubscriptions {
    last_read: Vec<(CorticalIdentifier, Instant)>,
}

impl FireSubscriptions {
    fn touch(&mut self, id: CorticalIdentifier) {
        match self.last_read.iter_mut().find(|(area, _)| *area == id) {
            Some((_, read)) => *read = Instant::now(),
            None => self.last_read.push((id, Instant::now())),
        }
    }

    fn forget(&mut self, id: CorticalIdentifier) -> bool {
        let before = self.last_read.len();
        self.last_read.retain(|(area, _)| *area != id);
        before != self.last_read.len()
    }

    /// Ends the recordings nobody has read for a while
    async fn expire<FIQ: FeagiIndexQuantization>(&mut self, graph: &mut GenomeDesigner<FIQ>) {
        let idle: Vec<CorticalIdentifier> = self
            .last_read
            .iter()
            .filter(|(_, read)| read.elapsed() > SUBSCRIPTION_TTL)
            .map(|(id, _)| *id)
            .collect();
        for id in idle {
            self.forget(id);
            if let Some(index) = graph.engine_cortical_index(&id) {
                // A recording that stays only costs memory and a copy per burst
                let _ = graph.set_fire_recording(index, FireRecordingChange::Drop).await;
            }
        }
    }
}

enum AreaError {
    Invalid,
    Unknown,
}

/// The areas named in a list separated by commas, without doubles
fn named_areas<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, names: &str) -> Result<Vec<(CorticalIdentifier, String)>, AreaError> {
    let mut areas: Vec<(CorticalIdentifier, String)> = vec![];
    for name in names.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        let base64: CorticalIdentifierBase64 = name.parse().map_err(|_| AreaError::Unknown)?;
        let id = find_cortical_id(graph, &base64).ok_or(AreaError::Unknown)?;
        if !areas.iter().any(|(area, _)| *area == id) {
            areas.push((id, name.to_string()));
        }
    }
    if areas.is_empty() || areas.len() > MOST_AREAS {
        return Err(AreaError::Invalid);
    }
    Ok(areas)
}

/// What the engine holds of an area's record
#[derive(Clone, Copy)]
struct Probe {
    at: BurstIndex,
    window: Option<u32>,
}

async fn probe<FIQ: FeagiIndexQuantization>(graph: &mut GenomeDesigner<FIQ>, id: &CorticalIdentifier) -> Option<Probe> {
    let area = graph.engine_cortical_index(id)?;
    let query = ConnectomeEditQueryFireRecord {
        area,
        at: None,
        ages: 1..1,
        is_oldest_first: false,
        from_neuron: FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(0),
    };
    let answer = graph.query_fire_record(query).await.ok()?;
    Some(Probe {
        at: answer.at,
        window: answer.record.map(|record| record.window),
    })
}

/// What one answer of the engine held of an area, by age
struct Part {
    fired: Vec<(u32, u32)>,
    is_memory: bool,
    /// How many bursts the record holds at `at`
    held: u32,
    /// The age and position the walk stopped at
    reached: Option<(u32, u64)>,
}

impl Part {
    /// Whether all fires of the burst of this age were read. One that is gone counts, as it has none to read
    fn is_whole(&self, age: u32, is_oldest_first: bool) -> bool {
        let is_before = |(stopped, _): (u32, u64)| if is_oldest_first { age > stopped } else { age < stopped };
        age > self.held || self.reached.is_none_or(is_before)
    }
}

/// The fires of one area, asked for at one burst
#[derive(Clone, Copy)]
struct Reader<'a> {
    id: &'a CorticalIdentifier,
    at: BurstIndex,
    is_oldest_first: bool,
}

impl Reader<'_> {
    async fn part<FIQ: FeagiIndexQuantization>(&self, graph: &mut GenomeDesigner<FIQ>, ages: Range<u32>, from_neuron: u64) -> Option<Part> {
        let area = graph.engine_cortical_index(self.id)?;
        let query = ConnectomeEditQueryFireRecord {
            area,
            at: Some(self.at),
            ages,
            is_oldest_first: self.is_oldest_first,
            from_neuron: FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(from_neuron as usize),
        };
        let answer = graph.query_fire_record(query).await.ok()?;
        let (fired, is_memory) = match answer.fired {
            FiredInBursts::Neurons(list) => (list.iter().map(|(age, neuron)| (*age, neuron.quant_to_u32_unchecked())).collect(), false),
            FiredInBursts::Memories(list) => (list.iter().copied().collect(), true),
        };
        Some(Part {
            fired,
            is_memory,
            held: answer.record.map_or(0, |record| record.held),
            reached: answer.reached.map(|(age, neuron)| (age, neuron.quant_to_usize() as u64)),
        })
    }

    /// Everything of `ages`, or more than `enough` fires of it, which is more than a reply holds. `reached` then says where it stopped
    async fn read<FIQ: FeagiIndexQuantization>(&self, graph: &mut GenomeDesigner<FIQ>, ages: Range<u32>, enough: usize) -> Option<Part> {
        let mut all = self.part(graph, ages.clone(), 0).await?;
        while let Some((age, from_neuron)) = all.reached.filter(|_| all.fired.len() <= enough) {
            let rest = if self.is_oldest_first { ages.start..age + 1 } else { age..ages.end };
            let next = self.part(graph, rest, from_neuron).await?;
            all.fired.extend(next.fired);
            // Bursts went on: a frame overwritten since an earlier answer is left out, or it would look silent or short.
            // Its fires go at once, so that they don't count toward `enough`
            all.held = all.held.min(next.held);
            all.fired.retain(|(age, _)| *age <= all.held);
            all.reached = next.reached;
        }
        Some(all)
    }
}

/// The fires of one burst, per area asked for. None for an area without a record of that burst
struct Burst {
    number: u32,
    areas: Vec<Option<(Vec<u32>, bool)>>,
}

impl Burst {
    fn bytes(&self) -> usize {
        self.areas
            .iter()
            .flatten()
            .map(|(fired, _)| FRAME_BYTES + fired.len() * VOXEL_BYTES)
            .sum()
    }
}

/// What fits in one reply
struct History {
    current_burst: u32,
    /// In the order they were walked
    bursts: Vec<Burst>,
    truncated: bool,
    next_since: Option<u32>,
    next_skip: Option<u64>,
}

/// Where a burst that is too large for one reply goes on: the area, by its place in the request, and the neuron or memory slot
fn skip_of(place: usize, from_neuron: u64) -> u64 {
    ((place as u64) << 32) | from_neuron
}

/// As much of one burst as fits, from `skip` on. Also where it goes on, if it does not fit
async fn read_part<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    areas: &[(CorticalIdentifier, String)],
    reader: (BurstIndex, u32, u32),
    skip: u64,
    budget: usize,
) -> Option<(Burst, Option<u64>)> {
    let (at, age, number) = reader;
    let (first_place, mut from_neuron) = ((skip >> 32) as usize, skip & u64::from(u32::MAX));
    let mut burst = Burst {
        number,
        areas: areas.iter().map(|_| None).collect(),
    };
    let mut used = 0;
    for (place, (id, _)) in areas.iter().enumerate() {
        let reader = Reader {
            id,
            at,
            is_oldest_first: false,
        };
        if place < first_place {
            // Delivered by an earlier page, so only the frame is there
            let part = reader.part(graph, age..age, 0).await?;
            burst.areas[place] = (age <= part.held).then(|| (vec![], part.is_memory));
            used += if age <= part.held { FRAME_BYTES } else { 0 };
            continue;
        }
        loop {
            let part = reader.part(graph, age..age + 1, from_neuron).await?;
            if age > part.held {
                // Overwritten while it was read: no frame, rather than a short one
                burst.areas[place] = None;
                break;
            }
            let frame = if burst.areas[place].is_none() { FRAME_BYTES } else { 0 };
            let bytes = frame + part.fired.len() * VOXEL_BYTES;
            if used + bytes > budget && used > 0 {
                return Some((burst, Some(skip_of(place, from_neuron))));
            }
            used += bytes;
            let (fired, _) = burst.areas[place].get_or_insert_with(|| (vec![], part.is_memory));
            fired.extend(part.fired.iter().map(|(_, value)| *value));
            match part.reached {
                Some((_, position)) => from_neuron = position,
                None => break,
            }
        }
        from_neuron = 0;
    }
    Some((burst, None))
}

/// Asks the engine for bursts until the reply is full or all that were wanted are in
async fn collect<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    areas: &[(CorticalIdentifier, String)],
    at: BurstIndex,
    bursts: u32,
    since: Option<u32>,
    skip: u64,
) -> Option<History> {
    let newest_first = since.is_none();
    // `skip` says where the burst `since` goes on
    let mut skip = if newest_first { 0 } else { skip };
    let budget = BUDGET_BYTES.saturating_sub(areas.len() * AREA_BYTES);
    // What one round asks for: no more than a reply of silent bursts holds
    let per_round = (budget / (areas.len() * FRAME_BYTES)).max(1) as u32;
    let current_burst = *BurstDelta::from_burst_indexes(&at, &BurstIndex::HALF_WAY).get_u32();
    let mut history = History {
        current_burst,
        bursts: vec![],
        truncated: false,
        next_since: None,
        next_skip: None,
    };
    let (first, last) = match since {
        None => (current_burst.saturating_sub(bursts - 1).max(1), current_burst),
        Some(since) => (since.max(1), since.saturating_add(bursts - 1).min(current_burst)),
    };
    if first > last {
        return Some(history);
    }
    // A burst `number` is `current_burst - number + 1` bursts old
    let age_of = |number: u32| current_burst - number + 1;
    let mut used = 0;
    let mut left = last - first + 1;
    let mut next = if newest_first { last } else { first };
    while left > 0 {
        let number = next;
        let round = if skip > 0 { 1 } else { left.min(per_round) };
        let (low, high) = if newest_first {
            (number - (round - 1), number)
        } else {
            (number, number + (round - 1))
        };
        let mut parts = vec![];
        if skip == 0 {
            for (id, _) in areas {
                let reader = Reader {
                    id,
                    at,
                    is_oldest_first: !newest_first,
                };
                parts.push(reader.read(graph, age_of(high)..age_of(low) + 1, budget / VOXEL_BYTES).await?);
            }
        }
        for step in 0..round {
            let number = if newest_first { high - step } else { low + step };
            let age = age_of(number);
            let mut burst = Burst {
                number,
                areas: parts
                    .iter()
                    .map(|part| {
                        (age <= part.held).then(|| {
                            let fired = part.fired.iter().filter(|(of, _)| *of == age).map(|(_, value)| *value).collect();
                            (fired, part.is_memory)
                        })
                    })
                    .collect(),
            };
            // A round's read stops early, and `read_part` below may drop a burst whose fires counted toward that stop
            let is_whole = parts.iter().all(|part| part.is_whole(age, !newest_first));
            let is_cut = skip > 0 || !is_whole || used + burst.bytes() > budget;
            if is_cut {
                if !history.bursts.is_empty() && skip == 0 {
                    history.truncated = true;
                    history.next_since = Some(if newest_first { first } else { number });
                    break;
                }
                // One burst alone is too large or not read to its end, or the last page stopped in it
                let (part, goes_on) = read_part(graph, areas, (at, age, number), skip, budget).await?;
                burst = part;
                skip = 0;
                if let Some(goes_on) = goes_on {
                    history.truncated = true;
                    history.next_since = Some(number);
                    history.next_skip = Some(goes_on);
                    history.bursts.push(burst);
                    break;
                }
            }
            used += burst.bytes();
            history.bursts.push(burst);
        }
        if history.truncated {
            break;
        }
        left -= round;
        if left > 0 {
            next = if newest_first { low - 1 } else { high + 1 };
        }
    }
    if newest_first {
        history.bursts.reverse();
    }
    Some(history)
}

pub(super) async fn read_fire_history<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    subscriptions: &mut FireSubscriptions,
    request: &ReadFireHistoryFeagiRequestMessage,
) -> Result<ReadFireHistoryFeagiRequestMessageResponse, ReadFireHistoryFeagiRequestMessageError> {
    use ReadFireHistoryFeagiRequestMessageError as Error;
    let areas = named_areas(graph, &request.areas).map_err(|error| match error {
        AreaError::Invalid => Error::InvalidAreas,
        AreaError::Unknown => Error::CorticalAreaNotFound,
    })?;
    let bursts = request.bursts.unwrap_or(DEFAULT_BURSTS);
    let Some(wanted) = NonZeroU32::new(bursts).filter(|_| bursts <= MOST_BURSTS) else {
        return Err(Error::InvalidBursts);
    };
    subscriptions.expire(graph).await;
    let mut windows = vec![];
    for (id, _) in &areas {
        // A record only grows here
        let held = probe(graph, id).await.ok_or(Error::EngineUnavailable)?.window;
        let change = FireRecordingChange::Keep(held.and_then(NonZeroU32::new).map_or(wanted, |held| held.max(wanted)));
        let index = graph.engine_cortical_index(id).ok_or(Error::CorticalAreaNotFound)?;
        windows.push(
            graph
                .set_fire_recording(index, change)
                .await
                .map_err(|_| Error::EngineUnavailable)?
                .unwrap_or(0),
        );
        subscriptions.touch(*id);
    }
    // Every area is read as of this burst, so that they line up
    let at = probe(graph, &areas[0].0).await.ok_or(Error::EngineUnavailable)?.at;
    let history = collect(graph, &areas, at, bursts, request.since, request.skip.unwrap_or(0))
        .await
        .ok_or(Error::EngineUnavailable)?;

    let mut reply = BTreeMap::new();
    for (place, (id, name)) in areas.iter().enumerate() {
        let voxel_of = graph.voxels_of_area(id);
        let frames = history
            .bursts
            .iter()
            .filter_map(|burst| {
                let (fired, is_memory) = burst.areas.get(place)?.as_ref()?;
                let mut frame = FireHistoryFrame {
                    burst: burst.number,
                    voxels: vec![],
                    memory_neuron_ids: vec![],
                };
                if *is_memory {
                    // The number people see counts from 1
                    frame.memory_neuron_ids = fired.iter().map(|birth_number| birth_number.saturating_add(1)).collect();
                } else {
                    frame.voxels = fired.iter().map(|neuron| voxel_of(*neuron).unwrap_or([*neuron, 0, 0])).collect();
                }
                Some(frame)
            })
            .collect();
        let area_name = graph
            .get_cortical_area(id)
            .map(|(area, _)| area.metadata.name.clone())
            .unwrap_or_default();
        let cortical_idx = graph
            .engine_cortical_index(id)
            .ok_or(Error::CorticalAreaNotFound)?
            .quant_to_u32_unchecked();
        reply.insert(
            name.clone(),
            FireHistoryArea {
                cortical_idx,
                name: area_name,
                window: windows[place],
                frames,
            },
        );
    }
    Ok(ReadFireHistoryFeagiRequestMessageResponse {
        current_burst: history.current_burst,
        bursts,
        max_bursts: MOST_BURSTS,
        max_areas: MOST_AREAS as u32,
        subscription_ttl_s: SUBSCRIPTION_TTL.as_secs() as u32,
        truncated: history.truncated,
        next_since: history.next_since,
        next_skip: history.next_skip,
        areas: reply,
    })
}

pub(super) async fn delete_fire_history<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    subscriptions: &mut FireSubscriptions,
    request: &DeleteFireHistoryFeagiRequestMessage,
) -> Result<DeleteFireHistoryFeagiRequestMessageResponse, DeleteFireHistoryFeagiRequestMessageError> {
    use DeleteFireHistoryFeagiRequestMessageError as Error;
    let areas = named_areas(graph, &request.areas).map_err(|error| match error {
        AreaError::Invalid => Error::InvalidAreas,
        AreaError::Unknown => Error::CorticalAreaNotFound,
    })?;
    let mut unsubscribed = 0;
    for (id, _) in &areas {
        let index = graph.engine_cortical_index(id).ok_or(Error::CorticalAreaNotFound)?;
        graph
            .set_fire_recording(index, FireRecordingChange::Drop)
            .await
            .map_err(|_| Error::EngineUnavailable)?;
        unsubscribed += u32::from(subscriptions.forget(*id));
    }
    Ok(DeleteFireHistoryFeagiRequestMessageResponse {
        unsubscribed,
        areas: areas.into_iter().map(|(_, name)| name).collect(),
    })
}

/// The area with this engine index
fn area_of_index<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, cortical_idx: u32) -> Option<CorticalIdentifier> {
    graph
        .get_cortical_areas()
        .keys()
        .find(|id| {
            graph
                .engine_cortical_index(id)
                .is_some_and(|index| index.quant_to_u32_unchecked() == cortical_idx)
        })
        .copied()
}

pub(super) async fn read_window_size<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &ReadFireLedgerAreaWindowSizeFeagiRequestMessage,
) -> Result<ReadFireLedgerAreaWindowSizeFeagiRequestMessageResponse, ReadFireLedgerAreaWindowSizeFeagiRequestMessageError> {
    use ReadFireLedgerAreaWindowSizeFeagiRequestMessageError as Error;
    let id = area_of_index(graph, request.area_id).ok_or(Error::AreaNotFound)?;
    let window = probe(graph, &id).await.ok_or(Error::EngineUnavailable)?.window;
    Ok(ReadFireLedgerAreaWindowSizeFeagiRequestMessageResponse {
        window_size: window.unwrap_or(0),
    })
}

pub(super) async fn set_window_size<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    subscriptions: &mut FireSubscriptions,
    request: &EditFireLedgerAreaWindowSizeFeagiRequestMessage,
) -> Result<EditFireLedgerAreaWindowSizeFeagiRequestMessageResponse, EditFireLedgerAreaWindowSizeFeagiRequestMessageError> {
    use EditFireLedgerAreaWindowSizeFeagiRequestMessageError as Error;
    let Some(bursts) = NonZeroU32::new(request.window_size).filter(|_| request.window_size <= MOST_BURSTS) else {
        return Err(Error::InvalidWindowSize);
    };
    let id = area_of_index(graph, request.area_id).ok_or(Error::AreaNotFound)?;
    let index = graph.engine_cortical_index(&id).ok_or(Error::AreaNotFound)?;
    subscriptions.expire(graph).await;
    let window = graph
        .set_fire_recording(index, FireRecordingChange::Keep(bursts))
        .await
        .map_err(|_| Error::EngineUnavailable)?;
    subscriptions.touch(id);
    Ok(EditFireLedgerAreaWindowSizeFeagiRequestMessageResponse {
        success: true,
        cortical_idx: request.area_id,
        window_size: window.unwrap_or(0),
    })
}
