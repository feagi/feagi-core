use alloc::vec::Vec;
use core::mem::size_of;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::{NeurogenesisByGenerator, NeurogenesisOtherDataForStorageOf};
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisMethod;
use crate::connectome_basis::neuron_layout::{CorticalLayoutContextOf, NeuronLayoutParameters, NeuronLayoutOf};
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::validation::NeurogenesisValidationError;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;



/// The saved neuron data of a cortical area, spawning it as it was. Taken from a running area or a
/// file, never from defaults. The size is checked during validation
#[derive(Clone, Debug, ::serde::Serialize, ::serde::Deserialize)]
// Every field is serializable through the traits of FIQ and NM, not the bounds serde infers
#[serde(bound = "")]
pub struct NeurogenesisByStorage<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel,
{
    neuron_layout: NeuronLayoutOf<FIQ, NM>,
    cortical_universal_properties: NeuronModelUniversalCorticalProperties<NM>,
    cortical_properties: NM::CorticalDataProperties,
    cortical_internal: NM::CorticalDataInternal,
    cortical_variance: NM::CorticalDataVariance,
    #[serde(with = "crate::connectome_basis::zero_size_list_serde")]
    neuron_internal: Vec<NM::NeuronDataInternal>, // TODO dont use vec!
    /// The start data of the generator this was made from
    generator_start: NeurogenesisOtherDataForStorageOf<FIQ, NM>,
}

impl<FIQ, NM> NeurogenesisByStorage<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel,
{
    pub fn new(
        neuron_layout: NeuronLayoutOf<FIQ, NM>,
        cortical_universal_properties: NeuronModelUniversalCorticalProperties<NM>,
        cortical_properties: NM::CorticalDataProperties,
        cortical_internal: NM::CorticalDataInternal,
        cortical_variance: NM::CorticalDataVariance,
        neuron_internal: Vec<NM::NeuronDataInternal>,
        generator_start: NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> Self {
        Self {
            neuron_layout,
            cortical_universal_properties,
            cortical_properties,
            cortical_internal,
            cortical_variance,
            neuron_internal,
            generator_start,
        }
    }

    /// Replaces everything that can be edited at the cortical level. The neurons stay as saved
    pub fn set_editable_cortical_properties(&mut self, properties: NeuronModelEditableCorticalProperties<NM>) {
        self.cortical_universal_properties = properties.universal_properties;
        self.cortical_properties = properties.cortical_properties;
        self.cortical_variance = properties.cortical_variance;
    }

    /// Replaces the start data of the generator this gives back. The neurons stay as saved
    pub fn set_generator_start(&mut self, start: NeurogenesisOtherDataForStorageOf<FIQ, NM>) {
        self.generator_start = start;
    }

    /// The area of `generator` holding this data instead of its start data. One value per neuron of the layout, or an error
    pub fn from_generator(
        generator: &NM::NeurogenesisByGenerator<FIQ>,
        cortical_internal: NM::CorticalDataInternal,
        neuron_internal: Vec<NM::NeuronDataInternal>,
    ) -> Result<Self, NeurogenesisValidationError> {
        let storage = Self::new(
            generator.get_neuron_layout().clone(),
            *generator.get_universal_cortical_properties(),
            generator.get_model_cortical_properties().clone(),
            cortical_internal,
            generator.get_model_cortical_variance().clone(),
            neuron_internal,
            <NM::NeurogenesisByGenerator<FIQ> as NeurogenesisByGenerator<FIQ, NM>>::start_data(generator),
        );
        storage.check_against_layout(&storage.neuron_layout)?;
        Ok(storage)
    }

    /// The generator this storage was made from
    pub fn to_generator(&self) -> NM::NeurogenesisByGenerator<FIQ> {
        <NM::NeurogenesisByGenerator<FIQ> as NeurogenesisByGenerator<FIQ, NM>>::new_from_storage(self, self.generator_start.clone())
    }
}

impl<FIQ, NM> NeurogenesisMethod<FIQ, NM> for NeurogenesisByStorage<FIQ, NM>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel,
{
    fn get_neuron_layout(&self) -> &NeuronLayoutOf<FIQ, NM> {
        &self.neuron_layout
    }

    fn get_universal_cortical_properties(&self) -> &NeuronModelUniversalCorticalProperties<NM> {
        &self.cortical_universal_properties
    }

    fn get_model_cortical_properties(&self) -> &NM::CorticalDataProperties {
        &self.cortical_properties
    }

    fn get_model_cortical_internal(&self) -> &NM::CorticalDataInternal {
        &self.cortical_internal
    }

    fn get_model_cortical_variance(&self) -> &NM::CorticalDataVariance {
        &self.cortical_variance
    }

    fn into_model_cortical_data(self) -> (NM::CorticalDataProperties, NM::CorticalDataInternal) {
        (self.cortical_properties, self.cortical_internal)
    }

    fn check_against_layout(&self, layout: &NeuronLayoutOf<FIQ, NM>) -> Result<(), NeurogenesisValidationError> {
        let (neurons, held) = (layout.get_number_neurons_to_allocate_for().quant_to_usize(), self.neuron_internal.len());
        // Items without bytes are all alike, and a loaded list holds one of them for all neurons
        if held != neurons && !(size_of::<NM::NeuronDataInternal>() == 0 && held == neurons.min(1)) {
            return Err(NeurogenesisValidationError::StorageSizeMismatch);
        }
        Ok(())
    }

    fn spawn_neuron_data_at(
        &self,
        layout: &NeuronLayoutOf<FIQ, NM>,
        index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    ) -> (NM::NeuronDataInternal, NM::NeuronDataScratch) {
        let at = if size_of::<NM::NeuronDataInternal>() == 0 { 0 } else { index.quant_to_usize() };
        let internal = self.neuron_internal[at].clone();
        let scratch = NM::generate_neuron_scratch(index, layout, &internal);
        (internal, scratch)
    }
}



//region Tests

#[cfg(all(test, feature = "alloc"))]
mod tests {
    use super::*;
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32 as Model;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
        NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
    };
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard as Fiq;
    use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
    use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};

    #[test]
    fn keeps_learned_forms_neuron_data_must_have_one_value_per_neuron() {
        let generator = NeurogenesisGeneratorUniformDefault::<Fiq, Model> {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: false,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([3, 1, 1, 1])),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        };
        let data = |count: u32| (0..count).map(|_| NMExclusivePowerDataNeuronInternal::new()).collect();
        let from = |count| NeurogenesisByStorage::<Fiq, Model>::from_generator(&generator, NMExclusivePowerDataCorticalInternal::new(), data(count));
        assert!(matches!(from(2), Err(NeurogenesisValidationError::StorageSizeMismatch)));
        assert_eq!(from(3).unwrap().to_generator().neuron_layout.get_number_neurons_to_allocate_for().quant_to_usize(), 3);
    }
}

//endregion
