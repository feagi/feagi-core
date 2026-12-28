//! What a whole registration would do to the brain, worked out and checked without a change (design 107). The apply
//! works it out again in the same call that carries it out

use super::connectable::{asks_changes_of_on_off, can_be_connected, is_supported};
use super::unit_owners::{area_fits, Locks, OwnedUnit, OwnerLabel, UnitFound};
use super::{CreateCorticalUnitError, DeleteCorticalAreasError, ForgettingMemoryArea, GenomeConnectomeEditError, GenomeDesigner, ResizeCorticalAreaError};
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCheckRoom, ConnectomeReshapeStepResultantEnum, RoomStep,
};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, NewArea, RequestError, Unit, UnitArea};
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::GenomeObjectCoordinate3D;
use crate::feagi_interop::node::agent_uuid::AgentUuidBytes;
use crate::feagi_io_units::{CheckedUnit, GivenName};
use core::num::NonZeroU16;
use std::collections::HashSet;

/// What a registration asks of the brain
pub(in crate::feagi_genome) struct Registration<'a> {
    pub owner: AgentUuidBytes,
    pub label: OwnerLabel,
    /// All the units of the agent, each with the group it asks for
    pub units: &'a [CorticalUnitSpawnRequest],
    /// Areas it asks to stimulate
    pub stimulated: &'a [CorticalIdentifier],
    /// The name given for each unit, by its place in `units`, for the areas that are made of it
    pub unit_names: &'a [Option<GivenName>],
    /// The numbers of the questions of its own older sessions, which end before anything is changed
    pub ending: &'a [u32],
}

/// What happens to a unit that is asked for. A unit of which areas are made and others resized is `Completed`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::feagi_genome) enum UnitAction {
    Kept,
    Made,
    Resized,
    /// It had no owner, and is taken with its connections
    TakenOver,
    Completed,
}

/// One area that gets another size or number of channels
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::feagi_genome) struct PlannedResize {
    pub id: CorticalIdentifier,
    pub dimensions: [u32; 3],
    pub channels: Option<NonZeroU16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::feagi_genome) struct PlannedUnit {
    pub kind: Unit,
    pub asked_group: u16,
    /// The group it is in once done
    pub group: u16,
    pub action: UnitAction,
    /// The areas of the unit that are there already and stay, resized ones included
    pub areas: Vec<CorticalIdentifier>,
    /// The areas to make, by their number in the unit
    pub make: Vec<u8>,
    pub resize: Vec<PlannedResize>,
    /// Areas that don't know their number of channels, with the number to write into them
    pub write_channels: Vec<(CorticalIdentifier, NonZeroU16)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::feagi_genome) struct RegistrationPlan {
    pub label: OwnerLabel,
    /// In the order they were asked for
    pub units: Vec<PlannedUnit>,
    /// Dropped units and areas of another coding, in the order they are deleted in, with any twins that go with them
    pub delete: Vec<CorticalIdentifier>,
    /// Modulators that lose their driver with what is deleted
    pub without_driver: Vec<ModulatorID>,
    /// The memory areas that forget for the resizes, each once
    pub forgetting: Vec<ForgettingMemoryArea>,
}

impl Registration<'_> {
    pub(super) fn locks(&self) -> Locks<'_> {
        Locks { ending: self.ending, owner: Some(self.owner) }
    }
}

impl RegistrationPlan {
    /// Whether no area is made, changed or deleted. The record may still change, as with a new label or a unit taken over
    pub(in crate::feagi_genome) fn leaves_areas_as_they_are(&self) -> bool {
        self.delete.is_empty() && self.units.iter().all(|unit| unit.make.is_empty() && unit.resize.is_empty() && unit.write_channels.is_empty())
    }
}

/// Why a registration is refused: the first reason found
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum RegistrationRefused<FIQ: FeagiIndexQuantization> {
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("A unit is asked for twice with the same group")]
    UnitAskedTwice { unit: usize },
    #[error("A unit can't be as asked: {error}")]
    Request { unit: usize, error: RequestError },
    #[error("A kind of area that is asked for can't be connected yet")]
    NotSupportedYet { unit: usize, area: u8 },
    #[error("No group is free for a unit")]
    NoFreeGroup { unit: usize },
    #[error("Cortical area {id} is where an area of the agent's unit belongs, and is not as asked for")]
    PlaceTaken { unit: usize, id: CorticalIdentifier },
    #[error("Cortical area {0} is used by something connected to the brain")]
    AreaUsedByAgent(CorticalIdentifier),
    #[error("An area of a unit can't be made: {error}")]
    Create { unit: usize, error: CreateCorticalUnitError<FIQ> },
    #[error("Cortical area {id} can't be resized: {error}")]
    Resize { id: CorticalIdentifier, error: ResizeCorticalAreaError<FIQ> },
    #[error(transparent)]
    Delete(DeleteCorticalAreasError<FIQ>),
    #[error("Cortical area {0} is asked to be stimulated and would be deleted")]
    StimulatedAreaDeleted(CorticalIdentifier),
    /// The most that the change holds on the way does not fit, or the neural engine could not be asked
    #[error("The neural engine has no room for the change: {0}")]
    Room(GenomeConnectomeEditError<FIQ>),
}

/// The lowest group that isn't taken
pub(super) fn lowest_free_group(is_taken: impl Fn(u16) -> bool) -> Option<u16> {
    (0..=u16::MAX).find(|group| !is_taken(*group))
}

/// The plan of one unit, while its areas are gone through
fn planned(kind: Unit, asked_group: u16, group: u16, action: UnitAction) -> PlannedUnit {
    PlannedUnit { kind, asked_group, group, action, areas: Vec::new(), make: Vec::new(), resize: Vec::new(), write_channels: Vec::new() }
}

pub(super) fn checked_in(request: CorticalUnitSpawnRequest, group: u16) -> CheckedUnit {
    request.with_group(group).check().expect("the group is no part of what is checked")
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Works out what the registration would do, checks all of it and asks the neural engine for room. Nothing changes
    pub(in crate::feagi_genome) async fn plan_registration(&mut self, asked: &Registration<'_>) -> Result<RegistrationPlan, RegistrationRefused<FIQ>> {
        let (plan, steps) = self.work_out_registration(asked)?;
        if !steps.is_empty() {
            let answer = self.request_edit(ConnectomeReshapeStepCheckRoom { steps }.into()).await;
            match answer {
                Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CheckRoom(_))) => {}
                Ok(_) => return Err(RegistrationRefused::Room(FeagiRequestResponseError::UnexpectedResponse.into())),
                Err(error) => return Err(RegistrationRefused::Room(error)),
            }
        }
        Ok(plan)
    }

    /// The plan and what it adds, in the order it is applied in: areas are made, then resized. Deleting gives nothing back.
    /// The genome is only read
    fn work_out_registration(&self, asked: &Registration) -> Result<(RegistrationPlan, Vec<RoomStep<FIQ>>), RegistrationRefused<FIQ>> {
        use RegistrationRefused as Refused;
        if self.is_engine_damaged {
            return Err(Refused::EngineDamaged);
        }
        let mut seen = HashSet::new();
        for (unit, request) in asked.units.iter().enumerate() {
            if !seen.insert((request.unit(), request.group())) {
                return Err(Refused::UnitAskedTwice { unit });
            }
            let checked = request.check().map_err(|error| Refused::Request { unit, error })?;
            // Whatever can't be connected is refused here, before the change
            if asks_changes_of_on_off(request) {
                return Err(Refused::NotSupportedYet { unit, area: 0 });
            }
            if let Some(new) = checked.areas(0).find(|new| !is_supported(&new.unit_area())) {
                return Err(Refused::NotSupportedYet { unit, area: new.unit_area().area() });
            }
        }
        // A registration without units says nothing of the agent's areas (design 107, rule 7)
        if asked.units.is_empty() {
            let plan = RegistrationPlan { label: asked.label.clone(), units: Vec::new(), delete: Vec::new(), without_driver: Vec::new(), forgetting: Vec::new() };
            return Ok((plan, Vec::new()));
        }

        let locks = asked.locks();
        let record = self.unit_owners.get(&asked.owner);
        let mut taken = self.taken_positions();
        let mut steps = Vec::new();
        let mut units: Vec<Option<PlannedUnit>> = asked.units.iter().map(|_| None).collect();
        let mut chosen: HashSet<(Unit, u16)> = HashSet::new();
        let mut displaced = Vec::new();
        // Its own units first, then those that can have the group they ask for, so that the others get what is left
        for (unit, request) in asked.units.iter().enumerate() {
            let (kind, asked_group) = (request.unit(), request.group());
            if let Some(own) = self.own_unit(&asked.owner, kind, asked_group) {
                if self.is_own_place_lost(asked, *request, own) {
                    displaced.push(unit);
                    continue;
                }
                units[unit] = Some(self.plan_own_unit(asked, unit, own, &mut taken, &mut steps)?);
                continue;
            }
            if self.is_group_held(kind, asked_group) {
                displaced.push(unit);
                continue;
            }
            let checked = checked_in(*request, asked_group);
            match self.compare_unit(&checked, |id| self.owner_of(id).is_none()).found {
                UnitFound::Nothing => {
                    chosen.insert((kind, asked_group));
                    units[unit] = Some(self.plan_new_unit(asked, unit, asked_group, &mut taken, &mut steps)?);
                }
                UnitFound::Fits(ids) | UnitFound::ChannelsNotTold(ids) if self.are_connectable(&ids) => {
                    chosen.insert((kind, asked_group));
                    units[unit] = Some(self.plan_taken_unit(asked, &checked, asked_group, ids)?);
                }
                _ => displaced.push(unit),
            }
        }
        for unit in displaced {
            let kind = asked.units[unit].unit();
            // A unit without an owner keeps its wiring, so it is taken before a new one is made
            if let Some((group, ids)) = self.lowest_free_fitting(asked, unit, &chosen) {
                chosen.insert((kind, group));
                units[unit] = Some(self.plan_taken_unit(asked, &checked_in(asked.units[unit], group), asked.units[unit].group(), ids)?);
                continue;
            }
            let group = lowest_free_group(|group| {
                chosen.contains(&(kind, group)) || self.is_group_held(kind, group) || self.has_areas_in_group(kind, group)
            })
            .ok_or(Refused::NoFreeGroup { unit })?;
            chosen.insert((kind, group));
            units[unit] = Some(self.plan_new_unit(asked, unit, group, &mut taken, &mut steps)?);
        }
        let units: Vec<PlannedUnit> = units.into_iter().flatten().collect();
        // And those that are there, which may have been edited by hand
        for (unit, planned) in units.iter().enumerate() {
            for (area, _) in planned.areas.iter().filter_map(|id| self.cortical_areas.get(id)) {
                if !can_be_connected(area) {
                    let area = area.unit_area.map_or(0, |there| there.area());
                    return Err(Refused::NotSupportedYet { unit, area });
                }
            }
        }

        let mut forgetting: Vec<ForgettingMemoryArea> = Vec::new();
        let mut layouts = Vec::new();
        for resize in units.iter().flat_map(|unit| &unit.resize) {
            let room = self
                .check_planned_resize(&resize.id, resize.dimensions, resize.channels, locks, &mut layouts)
                .map_err(|error| Refused::Resize { id: resize.id, error })?;
            // Another number of channels alone leaves the neurons, and so the memories
            let Some(room) = room else { continue };
            steps.push(RoomStep::AddAgain(room));
            for area in self.memories_forgotten_with(&resize.id) {
                match forgetting.iter_mut().find(|known| known.memory == area.memory) {
                    Some(known) if area.learned_directly && !known.learned_directly => *known = area,
                    Some(_) => {}
                    None => forgetting.push(area),
                }
            }
        }

        // What its record has and no planned unit keeps
        let stays: HashSet<CorticalIdentifier> = units.iter().flat_map(|unit| unit.areas.iter().copied()).collect();
        let mut gone: Vec<CorticalIdentifier> = record
            .into_iter()
            .flat_map(|record| &record.units)
            .flat_map(|unit| unit.areas.iter().copied())
            .filter(|id| !stays.contains(id))
            .collect();
        gone.sort_by_key(|id| id.to_bytes());
        let (mut delete, mut without_driver) = (Vec::new(), Vec::new());
        if !gone.is_empty() {
            let (order, own_modulators) = self.check_delete(&gone, locks).map_err(Refused::Delete)?;
            without_driver = self.modulators_watching(&order);
            without_driver.retain(|modulator| !own_modulators.contains(modulator));
            delete = order;
        }
        if let Some(id) = asked.stimulated.iter().find(|id| delete.contains(id)) {
            return Err(Refused::StimulatedAreaDeleted(*id));
        }

        Ok((RegistrationPlan { label: asked.label.clone(), units, delete, without_driver, forgetting }, steps))
    }

    /// Whether any owner has a unit of this kind in the group, connected or not
    fn is_group_held(&self, kind: Unit, group: u16) -> bool {
        self.unit_owners.values().any(|record| record.units.iter().any(|unit| unit.kind == kind && unit.group == group))
    }

    fn has_areas_in_group(&self, kind: Unit, group: u16) -> bool {
        self.cortical_areas
            .values()
            .any(|(area, _)| area.unit_area.is_some_and(|there| there.unit() == kind && there.group() == group))
    }

    /// The lowest group with a unit without an owner that fits, which no other unit of the registration asks for
    fn lowest_free_fitting(
        &self,
        asked: &Registration,
        unit: usize,
        chosen: &HashSet<(Unit, u16)>,
    ) -> Option<(u16, Vec<CorticalIdentifier>)> {
        let request = asked.units[unit];
        let kind = request.unit();
        let mut groups: Vec<u16> = self
            .cortical_areas
            .values()
            .filter_map(|(area, _)| area.unit_area.filter(|there| there.unit() == kind).map(|there| there.group()))
            .collect();
        groups.sort_unstable();
        groups.dedup();
        // The unit's own asked group is open to it, as it may have lost its place in another one
        let is_asked = |group| asked.units.iter().enumerate().any(|(other, asked)| other != unit && asked.unit() == kind && asked.group() == group);
        groups
            .into_iter()
            .filter(|group| !chosen.contains(&(kind, *group)) && !self.is_group_held(kind, *group) && !is_asked(*group))
            .find_map(|group| match self.compare_unit(&checked_in(request, group), |id| self.owner_of(id).is_none()).found {
                UnitFound::Fits(ids) | UnitFound::ChannelsNotTold(ids)
                    if self.are_connectable(&ids) && !ids.iter().any(|id| self.is_used_besides(id, asked.ending)) =>
                {
                    Some((group, ids))
                }
                _ => None,
            })
    }

    fn are_connectable(&self, ids: &[CorticalIdentifier]) -> bool {
        ids.iter().all(|id| self.cortical_areas.get(id).is_some_and(|(area, _)| can_be_connected(area)))
    }

    /// If nothing of its own unit is where the request wants it, and something that can't complete it is
    fn is_own_place_lost(&self, asked: &Registration, request: CorticalUnitSpawnRequest, own: &OwnedUnit) -> bool {
        let mut is_blocked = false;
        for new in checked_in(request, own.group).areas(0) {
            let wanted = new.unit_area();
            for (id, (area, _)) in &self.cortical_areas {
                if !area.unit_area.is_some_and(|there| there.occupies_same_place(&wanted)) {
                    continue;
                }
                if own.areas.contains(id) {
                    return false;
                }
                is_blocked |= self.owner_of(id).is_some_and(|owner| owner != asked.owner) || !area_fits(area, &new);
            }
        }
        is_blocked
    }

    fn check_new_area(
        &self,
        unit: usize,
        new: &NewArea,
        taken: &mut HashSet<GenomeObjectCoordinate3D>,
        steps: &mut Vec<RoomStep<FIQ>>,
    ) -> Result<u8, RegistrationRefused<FIQ>> {
        let area = new.unit_area().area();
        // Built as it will be, so that whatever stands in the way of that is found now, and the engine is asked about it
        let (_, container) = self
            .new_unit_area(new, self.root_place(), None, taken, None)
            .map_err(|error| RegistrationRefused::Create { unit, error })?;
        steps.push(RoomStep::NewArea(container.neurogenesis.into_storage_or_generator().into()));
        Ok(area)
    }

    fn plan_new_unit(
        &self,
        asked: &Registration,
        unit: usize,
        group: u16,
        taken: &mut HashSet<GenomeObjectCoordinate3D>,
        steps: &mut Vec<RoomStep<FIQ>>,
    ) -> Result<PlannedUnit, RegistrationRefused<FIQ>> {
        let request = asked.units[unit];
        let mut plan = planned(request.unit(), request.group(), group, UnitAction::Made);
        for new in checked_in(request, group).areas(0) {
            plan.make.push(self.check_new_area(unit, &new, taken, steps)?);
        }
        Ok(plan)
    }

    /// A unit without an owner that fits
    fn plan_taken_unit(
        &self,
        asked: &Registration,
        checked: &CheckedUnit,
        asked_group: u16,
        ids: Vec<CorticalIdentifier>,
    ) -> Result<PlannedUnit, RegistrationRefused<FIQ>> {
        let mut plan = planned(checked.unit(), asked_group, checked.group(), UnitAction::TakenOver);
        for new in checked.areas(0) {
            let wanted = new.unit_area();
            for id in &ids {
                let Some((area, _)) = self.cortical_areas.get(id) else { continue };
                if !area.unit_area.is_some_and(|there| there.occupies_same_place(&wanted)) {
                    continue;
                }
                if self.is_used_besides(id, asked.ending) {
                    return Err(RegistrationRefused::AreaUsedByAgent(*id));
                }
                if let (None, Some(channels)) = (area.unit_area.and_then(|there| there.channels()), wanted.channels()) {
                    plan.write_channels.push((*id, channels));
                }
                plan.areas.push(*id);
            }
        }
        Ok(plan)
    }

    /// The unit in the agent's record: kept, resized or completed in the group it is in
    fn plan_own_unit(
        &self,
        asked: &Registration,
        unit: usize,
        own: &OwnedUnit,
        taken: &mut HashSet<GenomeObjectCoordinate3D>,
        steps: &mut Vec<RoomStep<FIQ>>,
    ) -> Result<PlannedUnit, RegistrationRefused<FIQ>> {
        let request = asked.units[unit];
        let mut plan = planned(request.unit(), own.asked_group, own.group, UnitAction::Kept);
        for new in checked_in(request, own.group).areas(0) {
            let wanted = new.unit_area();
            let is_there = |id: &CorticalIdentifier| {
                let (area, _) = self.cortical_areas.get(id)?;
                area.unit_area.is_some_and(|there| there.occupies_same_place(&wanted)).then_some((*id, area))
            };
            let found = match own.areas.iter().find_map(is_there) {
                Some(found) => Some(found),
                // Not in the record. One without an owner that fits completes the unit, and any other stands in the way
                None => match self.cortical_areas.keys().find_map(is_there) {
                    Some((id, area)) if self.owner_of(&id).is_none() && area_fits(area, &new) => {
                        if self.is_used_besides(&id, asked.ending) {
                            return Err(RegistrationRefused::AreaUsedByAgent(id));
                        }
                        plan.action = UnitAction::Completed;
                        Some((id, area))
                    }
                    Some((id, _)) => return Err(RegistrationRefused::PlaceTaken { unit, id }),
                    None => None,
                },
            };
            let Some((id, area)) = found else {
                plan.make.push(self.check_new_area(unit, &new, taken, steps)?);
                continue;
            };
            plan.areas.push(id);
            let known = area.unit_area.and_then(|there| there.channels());
            if !area_fits(area, &new) {
                plan.resize.push(PlannedResize { id, dimensions: new.size(), channels: wanted.channels() });
            } else if let (None, Some(channels)) = (known, wanted.channels()) {
                plan.write_channels.push((id, channels));
            }
        }
        if !plan.make.is_empty() {
            plan.action = if plan.areas.is_empty() { UnitAction::Made } else { UnitAction::Completed };
        } else if !plan.resize.is_empty() && plan.action == UnitAction::Kept {
            plan.action = UnitAction::Resized;
        }
        Ok(plan)
    }
}
