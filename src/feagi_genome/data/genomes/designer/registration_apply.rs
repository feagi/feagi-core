//! Carries out a registration: the plan is worked out again, and then made in one pause (design 107)

use super::registration_plan::{checked_in, PlannedUnit, Registration, RegistrationPlan, RegistrationRefused, UnitAction};
use super::unit_owners::{OwnedUnit, OwnerRecord, WrongOwnerRecord};
use super::{CreateCorticalUnitError, DeleteCorticalAreasError, GenomeConnectomeEditError, GenomeDesigner, ResizeCorticalAreaError, ResizeMemories};
use super::units::{area_size, NewContainer};
use crate::basis::feagi_warn;
use crate::basis::observability::component;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_unit::{Unit, UnitArea};
use crate::feagi_genome::basis::modulator::ModulatorID;
use core::num::NonZeroU16;

/// A unit that was asked for, once the change is done
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::feagi_genome) struct AppliedUnit {
    pub kind: Unit,
    pub asked_group: u16,
    /// The group in use
    pub group: u16,
    pub action: UnitAction,
}

/// What was done. After a change that was made in part, only what was done by then
#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::feagi_genome) struct AppliedRegistration {
    /// In the order they were asked for
    pub units: Vec<AppliedUnit>,
    /// The areas that are new
    pub made: Vec<CorticalIdentifier>,
    /// Those with another size or number of channels
    pub resized: Vec<CorticalIdentifier>,
    /// The areas of the units that had no owner
    pub taken_over: Vec<CorticalIdentifier>,
    /// The areas of the units that lacked some
    pub completed: Vec<CorticalIdentifier>,
    pub deleted: Vec<CorticalIdentifier>,
    /// The memory areas that forgot, and how many memories each held
    pub forgotten: Vec<(CorticalIdentifier, u32)>,
    /// Modulators that lost their driver
    pub without_driver: Vec<ModulatorID>,
}

/// The step that failed
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum FailedStep<FIQ: FeagiIndexQuantization> {
    #[error("The bursts could not be paused: {0}")]
    Pause(GenomeConnectomeEditError<FIQ>),
    #[error("An area of a unit can't be made: {error}")]
    Make { unit: usize, error: GenomeConnectomeEditError<FIQ> },
    /// A resize the engine refused and took back leaves the area with its old size and connections, but the learned weights of
    /// its mappings start over
    #[error("Cortical area {id} can't be resized: {error}")]
    Resize { id: CorticalIdentifier, error: ResizeCorticalAreaError<FIQ> },
    #[error("Memories could not be forgotten: {0}")]
    Forget(GenomeConnectomeEditError<FIQ>),
    #[error(transparent)]
    Delete(DeleteCorticalAreasError<FIQ>),
    #[error("The owner of the areas could not be written down: {0}")]
    Record(WrongOwnerRecord),
}

#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum RegistrationFailed<FIQ: FeagiIndexQuantization> {
    /// Nothing changed
    #[error(transparent)]
    Refused(#[from] RegistrationRefused<FIQ>),
    /// The first step failed, so no area changed. See [`FailedStep::Resize`] for what a resize that was taken back loses
    #[error(transparent)]
    Step(FailedStep<FIQ>),
    /// As `Step`, but the brain then could not be resumed
    #[error("The brain stays paused, as it could not be resumed: {error}. No area was changed: {step}")]
    FailedAndNotResumed { step: FailedStep<FIQ>, error: GenomeConnectomeEditError<FIQ> },
    /// Everything was done, but the brain could not be resumed
    #[error("The change was made, but the brain could not be resumed and stays paused: {error}")]
    NotResumed { done: AppliedRegistration, error: GenomeConnectomeEditError<FIQ> },
    /// The brain stays paused, and takes no more edits
    #[error("The change was made in part, and the brain stays paused: {step}")]
    ChangedInPart { done: AppliedRegistration, step: FailedStep<FIQ> },
}

/// How far a change got
#[derive(Default)]
struct Progress {
    /// Made areas, with the place of their unit in the request
    made: Vec<(usize, CorticalIdentifier)>,
    /// Areas with new neurons, their twins included
    resized: Vec<CorticalIdentifier>,
    /// Areas of which the number of channels was written
    written: Vec<CorticalIdentifier>,
    /// Whether the units that had no owner are the agent's now
    is_taken_over: bool,
    forgotten: Vec<(CorticalIdentifier, u32)>,
    without_driver: Vec<ModulatorID>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Makes the areas of the agent exactly those it asks for. Without a difference nothing is paused or changed
    #[allow(clippy::result_large_err)]
    pub(in crate::feagi_genome) async fn apply_registration(&mut self, asked: &Registration<'_>) -> Result<AppliedRegistration, RegistrationFailed<FIQ>> {
        let plan = self.plan_registration(asked).await?;
        if asked.units.is_empty() {
            return Ok(AppliedRegistration::default());
        }
        let containers = self.new_containers(asked, &plan)?;
        // A resize to the size it has only changes the channels, which the genome alone knows of
        let has_other_size = |id: &CorticalIdentifier, dimensions| self.cortical_areas.get(id).is_some_and(|(area, _)| area_size(area) != Some(dimensions));
        let resizes: Vec<_> = plan.units.iter().flat_map(|unit| &unit.resize).copied().filter(|resize| has_other_size(&resize.id, resize.dimensions)).collect();

        let mut progress = Progress::default();
        let mut failed = None;
        let changes_areas = !containers.is_empty() || !resizes.is_empty() || !plan.delete.is_empty();
        let edit_paused = changes_areas && !matches!(self.state, super::DesignerGenomeState::Paused);
        if changes_areas {
            if let Err(error) = self.hold_connectome().await {
                return Err(RegistrationFailed::Step(FailedStep::Pause(error)));
            }
        }
        'steps: {
            for (unit, (id, container)) in containers {
                if let Err(error) = self.insert_cortical_area(id, container).await {
                    failed = Some(FailedStep::Make { unit, error });
                    break 'steps;
                }
                progress.made.push((unit, id));
            }
            for resize in &resizes {
                let done = self
                    .resize_cortical_area_edit(&resize.id, resize.dimensions, resize.channels, None, None, ResizeMemories::Forget, asked.locks(), false)
                    .await;
                match done {
                    Ok(done) => {
                        progress.resized.push(resize.id);
                        progress.resized.extend(done.twins);
                    }
                    Err(error) => {
                        failed = Some(FailedStep::Resize { id: resize.id, error });
                        break 'steps;
                    }
                }
            }
            progress.is_taken_over = true;
            // Worked out while the areas in between are still there
            let forgetting = self.memory_areas_forgetting(&progress.resized);
            if !plan.delete.is_empty() {
                let deleted = match self.check_delete(&plan.delete, asked.locks()) {
                    Ok((order, own_modulators)) => {
                        let mut watching = self.modulators_watching(&order);
                        watching.retain(|modulator| !own_modulators.contains(modulator));
                        let deleted = self.delete_checked(&order, &own_modulators).await;
                        // Also after a delete that stopped half way: those whose driver is gone by now
                        watching.retain(|modulator| {
                            let driver = self.modulators.get(modulator).and_then(|modulator| modulator.driver);
                            driver.is_none_or(|driver| !self.cortical_areas.contains_key(&driver))
                        });
                        progress.without_driver = watching;
                        deleted.map(|_| ())
                    }
                    Err(error) => Err(error),
                };
                if let Err(error) = deleted {
                    failed = Some(FailedStep::Delete(error));
                    break 'steps;
                }
            }
            // Behind the last step that can fail, as nothing brings memories back
            if let Err(error) = self.forget_memories_into(&forgetting, &mut progress.forgotten).await {
                failed = Some(FailedStep::Forget(error));
            }
        }
        if failed.is_none() {
            failed = self.write_channels(asked, &plan, &mut progress.written).await.err();
        }

        // What is left of a change that stopped is one nobody asked for, so it must not run or be edited
        let has_changed = !progress.made.is_empty() || !progress.resized.is_empty() || !progress.written.is_empty();
        let is_in_part = failed.is_some() && (has_changed || self.is_engine_damaged);
        if is_in_part {
            self.is_engine_damaged = true;
        }
        let done = applied(&plan, &progress, &self.cortical_areas.keys().copied().collect::<Vec<_>>());
        if failed.is_none() || is_in_part {
            if let Err(error) = self.record_registration(asked, &plan, &progress) {
                // Areas without their owner are not what was asked for either
                self.is_engine_damaged = true;
                failed.get_or_insert(FailedStep::Record(error));
            }
        }
        self.refresh_ports();
        let resumed = if edit_paused && !self.is_engine_damaged { self.resume_connectome().await } else { Ok(()) };

        match (failed, resumed) {
            (None, Ok(())) => Ok(done),
            (None, Err(error)) => Err(RegistrationFailed::NotResumed { done, error }),
            (Some(step), _) if is_in_part || matches!(step, FailedStep::Record(_)) => {
                feagi_warn!(component::GENOME, "A registration was made in part: {}", step);
                Err(RegistrationFailed::ChangedInPart { done, step })
            }
            (Some(step), Ok(())) => Err(RegistrationFailed::Step(step)),
            (Some(step), Err(error)) => Err(RegistrationFailed::FailedAndNotResumed { step, error }),
        }
    }

    /// The areas to make, ready to be inserted, before anything is changed
    fn new_containers(&self, asked: &Registration<'_>, plan: &RegistrationPlan) -> Result<Vec<(usize, NewContainer<FIQ>)>, RegistrationRefused<FIQ>> {
        let mut taken = self.taken_positions();
        let mut containers = Vec::new();
        for (unit, (request, planned)) in asked.units.iter().zip(&plan.units).enumerate() {
            let given = asked.unit_names.get(unit).and_then(Option::as_ref);
            for new in checked_in(*request, planned.group).areas(0) {
                if !planned.make.contains(&new.unit_area().area()) {
                    continue;
                }
                let name = given.map(|given| new.name_from(given).to_string());
                let container = self
                    .new_unit_area(&new, self.root_place(), name.as_deref(), &mut taken, None)
                    .map_err(|error: CreateCorticalUnitError<FIQ>| RegistrationRefused::Create { unit, error })?;
                containers.push((unit, container));
            }
        }
        Ok(containers)
    }

    /// What only the genome knows: the numbers of channels
    async fn write_channels(
        &mut self,
        asked: &Registration<'_>,
        plan: &RegistrationPlan,
        written: &mut Vec<CorticalIdentifier>,
    ) -> Result<(), FailedStep<FIQ>> {
        for unit in &plan.units {
            for resize in &unit.resize {
                // Those with new neurons have their channels already, and this leaves them as they are
                self.resize_cortical_area_edit(&resize.id, resize.dimensions, resize.channels, None, None, ResizeMemories::Forget, asked.locks(), false)
                    .await
                    .map_err(|error| FailedStep::Resize { id: resize.id, error })?;
                written.push(resize.id);
            }
            for (id, channels) in &unit.write_channels {
                self.write_channel_count(id, *channels);
            }
        }
        Ok(())
    }

    fn write_channel_count(&mut self, id: &CorticalIdentifier, channels: NonZeroU16) {
        let Some((area, _)) = self.cortical_areas.get_mut(id) else { return };
        let Some(there) = area.unit_area else { return };
        if let Ok(with_count) = UnitArea::new(there.role(), there.area(), there.group(), Some(channels), there.coding()) {
            area.unit_area = Some(with_count);
        }
    }

    /// Writes down what the agent has now: after a change that stopped, the areas of its units that are there
    fn record_registration(&mut self, asked: &Registration<'_>, plan: &RegistrationPlan, progress: &Progress) -> Result<(), WrongOwnerRecord> {
        let old = self.unit_owners.get(&asked.owner).cloned().unwrap_or_default();
        let old_of = |kind: Unit, asked_group: u16| old.units.iter().find(|unit| unit.kind == kind && unit.asked_group == asked_group);
        let mut record = OwnerRecord { label: plan.label.clone(), units: Vec::new() };
        for (number, planned) in plan.units.iter().enumerate() {
            let before = old_of(planned.kind, planned.asked_group);
            let had = |id: &CorticalIdentifier| before.is_some_and(|before| before.areas.contains(id));
            let made = progress.made.iter().filter(|(unit, _)| *unit == number).map(|(_, id)| *id);
            let mut areas: Vec<CorticalIdentifier> = planned.areas.iter().copied().filter(|id| progress.is_taken_over || had(id)).chain(made).collect();
            let mut group = planned.group;
            if let Some(before) = before {
                if areas.is_empty() {
                    // Nothing of the new one is there yet, so the agent still has the old one
                    group = before.group;
                }
                // Those of another coding that are not deleted yet come last, as far as a unit has places. Those in another group,
                // and those past the places, are left out. Only a change that stopped has any, and that brain can't be edited or saved
                if before.group == group {
                    areas.extend(before.areas.iter().copied());
                }
            }
            self.add_unit(&mut record, planned.kind, planned.asked_group, group, areas.into_iter());
        }
        // Dropped units of which some areas are still there
        for unit in &old.units {
            if !plan.units.iter().any(|planned| planned.kind == unit.kind && planned.asked_group == unit.asked_group) {
                self.add_unit(&mut record, unit.kind, unit.asked_group, unit.group, unit.areas.iter().copied());
            }
        }
        if record.units.is_empty() {
            self.forget_unit_owner(&asked.owner);
            return Ok(());
        }
        self.set_unit_owner(asked.owner, record)
    }

    /// Areas past the places of a unit are left out, which only a change that stopped can have: that brain can't be edited or saved
    fn add_unit(&self, record: &mut OwnerRecord, kind: Unit, asked_group: u16, group: u16, areas: impl Iterator<Item = CorticalIdentifier>) {
        let mut unit = OwnedUnit { kind, asked_group, group, areas: heapless::Vec::new() };
        for id in areas {
            if self.cortical_areas.contains_key(&id) && !unit.areas.contains(&id) && unit.areas.push(id).is_err() {
                break;
            }
        }
        // In the order of the unit, so that the same areas are always written the same
        unit.areas.sort_by_key(|id| self.cortical_areas.get(id).and_then(|(area, _)| area.unit_area).map(|area| area.area()));
        if !unit.areas.is_empty() {
            record.units.push(unit);
        }
    }
}

/// What the answer says, from what of the plan was done. `there` are the areas the genome has now
fn applied(plan: &RegistrationPlan, progress: &Progress, there: &[CorticalIdentifier]) -> AppliedRegistration {
    let areas_of = |wanted: UnitAction| -> Vec<CorticalIdentifier> {
        let units = plan.units.iter().enumerate().filter(|(_, unit)| unit.action == wanted && progress.is_taken_over);
        units
            .flat_map(|(number, unit): (usize, &PlannedUnit)| {
                let made = progress.made.iter().filter(move |(of, _)| *of == number).map(|(_, id)| *id);
                unit.areas.iter().copied().chain(made)
            })
            .collect()
    };
    let unit = |unit: &PlannedUnit| AppliedUnit { kind: unit.kind, asked_group: unit.asked_group, group: unit.group, action: unit.action };
    // Only those that have their new size and number of channels
    let mut resized: Vec<CorticalIdentifier> = plan.units.iter().flat_map(|unit| &unit.resize).map(|resize| resize.id).collect();
    resized.retain(|id| progress.resized.contains(id) || progress.written.contains(id));
    AppliedRegistration {
        units: plan.units.iter().map(unit).collect(),
        made: progress.made.iter().map(|(_, id)| *id).collect(),
        resized,
        taken_over: areas_of(UnitAction::TakenOver),
        completed: areas_of(UnitAction::Completed),
        deleted: plan.delete.iter().copied().filter(|id| !there.contains(id)).collect(),
        forgotten: progress.forgotten.clone(),
        without_driver: progress.without_driver.clone(),
    }
}
