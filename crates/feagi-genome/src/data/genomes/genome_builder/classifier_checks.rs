//! Whether a classifier record fits the genome being built

use super::*;
use crate::data::genomes::classifier::{Classifier, ClassifierError};

impl<FIQ: FeagiIndexQuantization> GenomeBuilder<FIQ> {
    /// Checks that everything `classifier` names exists and is of the right kind, and that it shares
    /// no ID, circuit region or owned area with `others`. The record is not added to the genome
    pub fn check_classifier<'a>(&self, classifier: &Classifier, others: impl IntoIterator<Item = &'a Classifier>) -> Result<(), ClassifierError> {
        use ClassifierError as Error;
        if !self.inner_regions.contains_key(&classifier.circuit_region) {
            return Err(Error::CircuitRegionNotInnerRegion(classifier.circuit_region));
        }

        let named = classifier.owned_areas().chain(
            [classifier.answer_feedback_area, classifier.learn_area, classifier.confidence_area]
                .into_iter()
                .flatten(),
        );
        for area in named {
            if !self.cortical_areas.contains_key(&area) {
                return Err(Error::CorticalAreaNotFound(area));
            }
        }
        for memory in [classifier.sample_memory, classifier.class_memory] {
            if !CSTProcessingMemory::owns_cortical_identifier(&memory) {
                return Err(Error::NotMemory(memory));
            }
        }
        for answer in [classifier.error_area, classifier.correct_area].into_iter().flatten() {
            let is_one_voxel = match self.cortical_areas[&answer].neurogenesis.get_layout_cortical_context::<FIQ>() {
                CorticalLayoutContextEnum::Voxel(dimensions) => dimensions.as_slice().iter().all(|side| side.quant_to_usize() == 1),
                CorticalLayoutContextEnum::Linear(_) => false,
            };
            if !is_one_voxel || !CSTProcessingInterconnect::owns_cortical_identifier(&answer) {
                return Err(Error::NotAnswerArea(answer));
            }
        }

        let mut owned = HashSet::new();
        for area in classifier.owned_areas() {
            if !owned.insert(area) {
                return Err(Error::OwnedAreaTaken(area));
            }
        }
        for other in others {
            if other.id == classifier.id {
                return Err(Error::IdTaken(classifier.id));
            }
            if other.circuit_region == classifier.circuit_region {
                return Err(Error::CircuitRegionTaken(classifier.circuit_region));
            }
            if let Some(area) = other.owned_areas().find(|area| owned.contains(area)) {
                return Err(Error::OwnedAreaTaken(area));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{add_interconnect, add_memory_area, builder_with_region, id_of, memory_generator, Fiq};
    use super::*;
    use crate::data::containers::GenomeObjectCoordinate3D;
    use crate::data::genomes::classifier::ClassifierID;

    /// A builder with every area of one classifier, and its record
    fn with_classifier() -> (GenomeBuilder<Fiq>, Classifier) {
        let (mut builder, region) = builder_with_region();
        let sample_memory = add_memory_area(&mut builder, region, 1, memory_generator(10)).unwrap();
        let class_memory = add_memory_area(&mut builder, region, 2, memory_generator(10)).unwrap();
        let error = add_interconnect(&mut builder, region, "error", 3, [1, 1, 1], [0, 2, 0]);
        let correct = add_interconnect(&mut builder, region, "correct", 4, [1, 1, 1], [0, 4, 0]);
        let classifier = Classifier {
            id: ClassifierID::new_random(),
            name: "Classifier".to_string(),
            circuit_region: region,
            position_3d: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
            sample_memory,
            class_memory,
            error_area: Some(error),
            correct_area: Some(correct),
            answer_feedback_area: None,
            answer_latency_bursts: 0,
            learn_area: None,
            confidence_area: None,
        };
        (builder, classifier)
    }

    fn check(builder: &GenomeBuilder<Fiq>, classifier: &Classifier) -> Result<(), ClassifierError> {
        builder.check_classifier(classifier, [])
    }

    #[test]
    fn a_complete_record_passes_with_and_without_answer_areas() {
        let (builder, mut classifier) = with_classifier();
        check(&builder, &classifier).unwrap();
        (classifier.error_area, classifier.correct_area) = (None, None);
        check(&builder, &classifier).unwrap();
    }

    #[test]
    fn a_record_naming_a_missing_area_is_refused() {
        let (builder, classifier) = with_classifier();
        let missing = id_of::<CSTProcessingInterconnect>(99);
        let changes: [fn(&mut Classifier, CorticalIdentifier); 7] = [
            |c, id| c.sample_memory = id,
            |c, id| c.class_memory = id,
            |c, id| c.error_area = Some(id),
            |c, id| c.correct_area = Some(id),
            |c, id| c.answer_feedback_area = Some(id),
            |c, id| c.learn_area = Some(id),
            |c, id| c.confidence_area = Some(id),
        ];
        for change in changes {
            let mut changed = classifier.clone();
            change(&mut changed, missing);
            assert_eq!(check(&builder, &changed), Err(ClassifierError::CorticalAreaNotFound(missing)));
        }
    }

    #[test]
    fn areas_and_regions_of_the_wrong_kind_are_refused() {
        let (mut builder, classifier) = with_classifier();
        let wide = add_interconnect(&mut builder, classifier.circuit_region, "wide", 5, [2, 1, 1], [0, 6, 0]);

        let mut changed = classifier.clone();
        changed.sample_memory = wide;
        assert_eq!(check(&builder, &changed), Err(ClassifierError::NotMemory(wide)));

        for answer in [wide, classifier.sample_memory] {
            let mut changed = classifier.clone();
            changed.error_area = Some(answer);
            assert_eq!(check(&builder, &changed), Err(ClassifierError::NotAnswerArea(answer)));
        }

        let mut changed = classifier.clone();
        changed.circuit_region = *builder.get_root_region_id();
        assert_eq!(
            check(&builder, &changed),
            Err(ClassifierError::CircuitRegionNotInnerRegion(changed.circuit_region))
        );
    }

    #[test]
    fn nothing_is_used_twice() {
        let (mut builder, classifier) = with_classifier();
        let mut changed = classifier.clone();
        changed.class_memory = classifier.sample_memory;
        assert_eq!(check(&builder, &changed), Err(ClassifierError::OwnedAreaTaken(classifier.sample_memory)));

        assert_eq!(
            builder.check_classifier(&classifier, [&classifier]),
            Err(ClassifierError::IdTaken(classifier.id))
        );

        let mut other = classifier.clone();
        other.id = ClassifierID::new_random();
        assert_eq!(
            builder.check_classifier(&other, [&classifier]),
            Err(ClassifierError::CircuitRegionTaken(classifier.circuit_region))
        );

        other.circuit_region = builder
            .add_brain_region(
                super::super::tests::meta("Second"),
                Default::default(),
                *builder.get_root_region_id(),
                BrainRegionIDBuilder::default(),
            )
            .unwrap();
        assert_eq!(
            builder.check_classifier(&other, [&classifier]),
            Err(ClassifierError::OwnedAreaTaken(classifier.sample_memory))
        );
    }
}
