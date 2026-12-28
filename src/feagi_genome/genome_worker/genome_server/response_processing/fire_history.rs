//! The fires of past bursts, for tools. A reply holds at most about 18 kB, as assistants read them, so it comes in pages. Which areas are
//! recorded, and when each was last read, is kept here: the engine has no clock of its own for it
//!
//! A page is read from a copy the engine holds, as it takes several queries and bursts run between them

use super::cortical_mapping::find_cortical_id;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::feagi_genome::data::genomes::designer::GenomeDesigner;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::{FireHistoryArea, FireHistoryFrame};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use core::num::NonZeroU32;
use core::ops::Range;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::{BurstDelta, BurstIndex};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::fire_record::{
    ConnectomeEditHoldFireRecords, ConnectomeEditQueryFireRecord, ConnectomeEditResultantQueryFireRecord, FireRecordingChange, FiredInBursts,
};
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
pub(in crate::feagi_genome) struct FireSubscriptions {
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

/// The burst the engine is at, and the bursts the record of the area has room for. None for the latter without a record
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

/// The number of a burst, as counted since the brain was loaded
fn number_of(at: BurstIndex) -> u32 {
    *BurstDelta::from_burst_indexes(&at, &BurstIndex::HALF_WAY).get_u32()
}

/// What was read of an area from the copy
struct Part {
    fired: Vec<(u32, u32)>,
    is_memory: bool,
    /// The ages the copy has of the area. A burst of another age has no frame of it
    ages: Range<u32>,
    /// Whether the record held wanted bursts that the copy leaves out
    is_cut: bool,
    /// The age and position the walk stopped at
    reached: Option<(u32, u64)>,
}

impl Part {
    fn new<FIQ: FeagiIndexQuantization>(answer: ConnectomeEditResultantQueryFireRecord<FIQ>) -> Self {
        let (fired, is_memory) = match answer.fired {
            FiredInBursts::Neurons(list) => (list.iter().map(|(age, neuron)| (*age, neuron.quant_to_u32_unchecked())).collect(), false),
            FiredInBursts::Memories(list) => (list.iter().copied().collect(), true),
        };
        Part {
            fired,
            is_memory,
            ages: answer.record.map_or(1..1, |record| record.first..record.held.saturating_add(1)),
            is_cut: answer.record.is_some_and(|record| record.is_cut),
            reached: answer.reached.map(|(age, neuron)| (age, neuron.quant_to_usize() as u64)),
        }
    }

    /// Whether all fires of the burst of this age were read. One the copy has not counts, as it has none to read
    fn is_whole(&self, age: u32, is_oldest_first: bool) -> bool {
        let is_before = |(stopped, _): (u32, u64)| if is_oldest_first { age > stopped } else { age < stopped };
        !self.ages.contains(&age) || self.reached.is_none_or(is_before)
    }
}

/// The fires of one area, from the copy held at one burst
#[derive(Clone, Copy)]
struct Reader<'a> {
    id: &'a CorticalIdentifier,
    at: BurstIndex,
    is_oldest_first: bool,
}

impl Reader<'_> {
    fn query<FIQ: FeagiIndexQuantization>(
        &self,
        graph: &GenomeDesigner<FIQ>,
        ages: Range<u32>,
        from_neuron: u64,
    ) -> Option<ConnectomeEditQueryFireRecord<FIQ>> {
        Some(ConnectomeEditQueryFireRecord {
            area: graph.engine_cortical_index(self.id)?,
            at: Some(self.at),
            ages,
            is_oldest_first: self.is_oldest_first,
            from_neuron: FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(from_neuron as usize),
        })
    }

    async fn part<FIQ: FeagiIndexQuantization>(&self, graph: &mut GenomeDesigner<FIQ>, ages: Range<u32>, from_neuron: u64) -> Option<Part> {
        let query = self.query(graph, ages, from_neuron)?;
        graph.query_fire_record(query).await.ok().map(Part::new)
    }

    /// Goes on from the first answer until all of `ages` is read, or more than `enough` fires of it, which is more than a reply holds
    async fn read_on<FIQ: FeagiIndexQuantization>(
        &self,
        graph: &mut GenomeDesigner<FIQ>,
        all: &mut Part,
        ages: Range<u32>,
        enough: usize,
    ) -> Option<()> {
        while let Some((age, from_neuron)) = all.reached.filter(|_| all.fired.len() <= enough) {
            let rest = if self.is_oldest_first { ages.start..age + 1 } else { age..ages.end };
            let next = self.part(graph, rest, from_neuron).await?;
            all.fired.extend(next.fired);
            all.reached = next.reached;
        }
        Some(())
    }
}

/// The fires of one burst, per area asked for. None for an area without a frame of that burst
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
    parts: &[Part],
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
    // A page that gives nothing of what is left would be asked for again and again
    let mut has_read = false;
    for (place, (id, _)) in areas.iter().enumerate() {
        let has_frame = parts[place].ages.contains(&age);
        if place < first_place {
            // Delivered by an earlier page, so only the frame is there
            burst.areas[place] = has_frame.then(|| (vec![], parts[place].is_memory));
            used += if has_frame { FRAME_BYTES } else { 0 };
            continue;
        }
        let reader = Reader {
            id,
            at,
            is_oldest_first: false,
        };
        if has_frame {
            loop {
                let part = reader.part(graph, age..age + 1, from_neuron).await?;
                let frame = if burst.areas[place].is_none() { FRAME_BYTES } else { 0 };
                let bytes = frame + part.fired.len() * VOXEL_BYTES;
                if used + bytes > budget && has_read {
                    return Some((burst, Some(skip_of(place, from_neuron))));
                }
                used += bytes;
                has_read = true;
                let (fired, _) = burst.areas[place].get_or_insert_with(|| (vec![], part.is_memory));
                fired.extend(part.fired.iter().map(|(_, value)| *value));
                match part.reached {
                    Some((_, position)) => from_neuron = position,
                    None => break,
                }
            }
        }
        from_neuron = 0;
    }
    Some((burst, None))
}

/// What a request asks for, and what a reply has room for
struct Wanted {
    bursts: u32,
    since: Option<u32>,
    skip: u64,
    budget: usize,
}

/// Has the engine hold what is wanted, and builds the reply that fits from it
async fn collect<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    areas: &[(CorticalIdentifier, String)],
    wanted: Wanted,
) -> Option<History> {
    let Wanted { bursts, since, skip, budget } = wanted;
    let newest_first = since.is_none();
    let mut history = History {
        current_burst: 0,
        bursts: vec![],
        truncated: false,
        next_since: None,
        next_skip: None,
    };
    // What a reply of silent bursts holds, so no more of an area is shown in one
    let most = (budget / (areas.len() * FRAME_BYTES)).max(1) as u32;
    // With `since`, the ages of its bursts are counted from the burst that ran last now
    let (at, ages) = match since {
        None => (None, 1..bursts.saturating_add(1)),
        Some(since) => {
            let at = probe(graph, &areas[0].0).await?.at;
            history.current_burst = number_of(at);
            let (first, last) = (since.max(1), since.saturating_add(bursts - 1).min(history.current_burst));
            if first > last {
                return Some(history);
            }
            (Some(at), history.current_burst - last + 1..history.current_burst - first + 2)
        }
    };
    let step = ConnectomeEditHoldFireRecords {
        at,
        ages: ages.clone(),
        most,
        is_oldest_first: !newest_first,
    };
    let held = graph.hold_fire_records(step).await.ok()?;
    let current_burst = number_of(held.at);
    history.current_burst = current_burst;
    // The first and the last burst wanted. A burst `number` is `current_burst - number + 1` bursts old, and no age passes the count
    let first = since.unwrap_or(current_burst.saturating_sub(bursts - 1)).max(1);
    let ages = ages.start..ages.end.min(current_burst.saturating_add(1));
    if ages.is_empty() {
        return Some(history);
    }
    // `skip` says where the burst `since` goes on. That burst is then read by itself, so it is left out of the rest
    let mut skip = if newest_first { 0 } else { skip };
    let walked = if skip > 0 { ages.start..ages.end - 1 } else { ages.clone() };
    let readers: Vec<Reader> = areas
        .iter()
        .map(|(id, _)| Reader {
            id,
            at: held.at,
            is_oldest_first: !newest_first,
        })
        .collect();
    let queries = readers
        .iter()
        .map(|reader| reader.query(graph, walked.clone(), 0))
        .collect::<Option<Vec<_>>>()?;
    let mut parts: Vec<Part> = graph.query_fire_records_ahead(&queries).await.ok()?.into_iter().map(Part::new).collect();

    // The ages shown: with `since` from the oldest burst any area has, and only as far as the copy of that area goes, else from the newest
    // burst to the oldest any area has
    let copied = || parts.iter().map(|part| &part.ages).filter(|of| !of.is_empty());
    let (Some(lowest), Some(highest)) = (
        if newest_first {
            copied().map(|of| of.start).min()
        } else {
            copied().map(|of| of.start).max()
        },
        copied().map(|of| of.end - 1).max(),
    ) else {
        // All that was wanted is gone
        return Some(history);
    };
    for (reader, part) in readers.iter().zip(&mut parts) {
        reader.read_on(graph, part, walked.clone(), budget / VOXEL_BYTES).await?;
    }

    // Only the areas asked for: the records of others are copied too
    let is_cut = parts.iter().any(|part| part.is_cut);
    let mut used = 0;
    for step in 0..(highest + 1).saturating_sub(lowest) {
        let age = if newest_first { lowest + step } else { highest - step };
        let number = current_burst - age + 1;
        let skip_here = if number == first { core::mem::take(&mut skip) } else { 0 };
        let mut burst = Burst {
            number,
            areas: parts
                .iter()
                .map(|part| {
                    part.ages.contains(&age).then(|| {
                        let fired = part.fired.iter().filter(|(of, _)| *of == age).map(|(_, value)| *value).collect();
                        (fired, part.is_memory)
                    })
                })
                .collect(),
        };
        // An area's read stops early, and the burst it stopped in can't be shown from it
        let is_whole = parts.iter().all(|part| part.is_whole(age, !newest_first));
        if skip_here == 0 && is_whole && used + burst.bytes() <= budget {
            used += burst.bytes();
            history.bursts.push(burst);
            continue;
        }
        // One burst alone is too large or not read to its end, or the last page stopped in it
        if !history.bursts.is_empty() {
            history.truncated = true;
            history.next_since = Some(if newest_first { first } else { number });
            break;
        }
        let (part, goes_on) = read_part(graph, areas, &parts, (held.at, age, number), skip_here, budget).await?;
        burst = part;
        used += burst.bytes();
        history.bursts.push(burst);
        if let Some(goes_on) = goes_on {
            history.truncated = true;
            // Older bursts wanted come first: the pages from there on give this one whole
            if newest_first && (age < highest || is_cut) {
                history.next_since = Some(first);
            } else {
                history.next_since = Some(number);
                history.next_skip = Some(goes_on);
            }
            break;
        }
    }
    if !history.truncated {
        if newest_first {
            // Older bursts that are still held did not fit in the copy
            if is_cut {
                history.truncated = true;
                history.next_since = Some(first);
            }
        } else if lowest > ages.start {
            // The copy of the area with the oldest burst ends before the last burst wanted
            history.truncated = true;
            history.next_since = Some(current_burst - lowest + 2);
        }
    }
    if newest_first {
        history.bursts.reverse();
    }
    Some(history)
}

/// What a name takes in a reply beyond the room every area has
fn name_bytes(name: &str) -> usize {
    name.len() + 5 * name.chars().filter(|sign| *sign == '"' || *sign == '\\' || sign.is_control()).count()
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
    let indexes = areas
        .iter()
        .map(|(id, _)| graph.engine_cortical_index(id))
        .collect::<Option<Vec<_>>>()
        .ok_or(Error::CorticalAreaNotFound)?;
    let windows: Vec<u32> = graph
        .grow_fire_records(&indexes, wanted)
        .await
        .map_err(|_| Error::EngineUnavailable)?
        .into_iter()
        .map(|window| window.unwrap_or(0))
        .collect();
    let mut budget = BUDGET_BYTES;
    for (id, _) in &areas {
        subscriptions.touch(*id);
        let name_length = graph.get_cortical_area(id).map_or(0, |(area, _)| name_bytes(&area.metadata.name));
        budget = budget.saturating_sub(AREA_BYTES + name_length);
    }
    let wanted = Wanted {
        bursts,
        since: request.since,
        skip: request.skip.unwrap_or(0),
        budget,
    };
    let history = collect(graph, &areas, wanted).await.ok_or(Error::EngineUnavailable)?;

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
