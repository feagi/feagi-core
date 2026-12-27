#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use core::marker::PhantomData;
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisMethod;
#[cfg(feature = "alloc")]
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_layout::{NeuronLayoutParameters, NeuronLayoutOf, CorticalLayoutContextEnum, NeuronLayoutEnum};
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

/// A tag selecting a kind of data held per neuron model and quantization, such as the generator of
/// a cortical area. A tag holds no data itself: the enums [`NMEnum`] and `NM*QuantEnum` hold the
/// data it selects
pub trait NMPayloadTag {
    /// The data held for neuron model `NM`
    type Of<NM: NeuronModel>;
}

/// What an area and its neurons hold beyond what its generator says
#[cfg(feature = "alloc")]
#[derive(Clone, Debug)]
pub struct NeuronModelInternalData<NM: NeuronModel> {
    pub cortical: NM::CorticalDataInternal,
    /// In the order of the neuron layout
    pub neurons: Vec<NM::NeuronDataInternal>,
}

/// Tag selecting only what an area and its neurons hold beyond its generator
#[cfg(feature = "alloc")]
pub struct NMInternalDataTag;

#[cfg(feature = "alloc")]
impl NMPayloadTag for NMInternalDataTag {
    type Of<NM: NeuronModel> = NeuronModelInternalData<NM>;
}

/// Tag selecting the generator of a neuron model's cortical area
pub struct NMNeurogenesisGeneratorTag<FIQ>(PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization> NMPayloadTag for NMNeurogenesisGeneratorTag<FIQ> {
    type Of<NM: NeuronModel> = NM::NeurogenesisByGenerator<FIQ>;
}

impl<FIQ: FeagiIndexQuantization> NMNeurogenesisTagType<FIQ> for NMNeurogenesisGeneratorTag<FIQ> {
    fn get_layout_cortical_context<NM: NeuronModel>(data: &NM::NeurogenesisByGenerator<FIQ>) -> CorticalLayoutContextEnum<FIQ> {
        layout_cortical_context_of::<FIQ, NM, _>(data)
    }

    fn copy_neuron_layout<NM: NeuronModel>(data: &NM::NeurogenesisByGenerator<FIQ>) -> NeuronLayoutEnum<FIQ> {
        data.get_neuron_layout().clone().into_enum()
    }

    #[cfg(feature = "alloc")]
    fn neurogenesis_to_storage_or_generator<NM: NeuronModel>(data: NM::NeurogenesisByGenerator<FIQ>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        NeurogenesisStorageOrGenerator::Generator(data)
    }

    fn copy_as_generator<NM: NeuronModel>(data: &NM::NeurogenesisByGenerator<FIQ>) -> NM::NeurogenesisByGenerator<FIQ> {
        data.clone()
    }
}

/// Tag selecting the stored neuron data of a cortical area
#[cfg(feature = "alloc")]
pub struct NMNeurogenesisStorageTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMPayloadTag for NMNeurogenesisStorageTag<FIQ> {
    type Of<NM: NeuronModel> = NeurogenesisByStorage<FIQ, NM>;
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMNeurogenesisTagType<FIQ> for NMNeurogenesisStorageTag<FIQ> {
    fn get_layout_cortical_context<NM: NeuronModel>(data: &NeurogenesisByStorage<FIQ, NM>) -> CorticalLayoutContextEnum<FIQ> {
        layout_cortical_context_of::<FIQ, NM, _>(data)
    }

    fn copy_neuron_layout<NM: NeuronModel>(data: &NeurogenesisByStorage<FIQ, NM>) -> NeuronLayoutEnum<FIQ> {
        data.get_neuron_layout().clone().into_enum()
    }

    fn neurogenesis_to_storage_or_generator<NM: NeuronModel>(data: NeurogenesisByStorage<FIQ, NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        NeurogenesisStorageOrGenerator::Storage(data)
    }

    fn copy_as_generator<NM: NeuronModel>(data: &NeurogenesisByStorage<FIQ, NM>) -> NM::NeurogenesisByGenerator<FIQ> {
        data.to_generator()
    }
}

/// Tag selecting the stored neuron data or the generator of a cortical area
#[cfg(feature = "alloc")]
pub struct NMNeurogenesisStorageOrGeneratorTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMPayloadTag for NMNeurogenesisStorageOrGeneratorTag<FIQ> {
    type Of<NM: NeuronModel> = NeurogenesisStorageOrGenerator<FIQ, NM>;
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMNeurogenesisTagType<FIQ> for NMNeurogenesisStorageOrGeneratorTag<FIQ> {
    fn get_layout_cortical_context<NM: NeuronModel>(data: &NeurogenesisStorageOrGenerator<FIQ, NM>) -> CorticalLayoutContextEnum<FIQ> {
        match data {
            NeurogenesisStorageOrGenerator::Storage(storage) => layout_cortical_context_of::<FIQ, NM, _>(storage),
            NeurogenesisStorageOrGenerator::Generator(generator) => layout_cortical_context_of::<FIQ, NM, _>(generator),
        }
    }
    
    fn copy_neuron_layout<NM: NeuronModel>(data: &NeurogenesisStorageOrGenerator<FIQ, NM>) -> NeuronLayoutEnum<FIQ> {
        match data {
            NeurogenesisStorageOrGenerator::Storage(s) => {
                s.get_neuron_layout().clone().into_enum()
            }
            NeurogenesisStorageOrGenerator::Generator(g) => {
                g.get_neuron_layout().clone().into_enum()
            }
        }
    }

    fn neurogenesis_to_storage_or_generator<NM: NeuronModel>(data: NeurogenesisStorageOrGenerator<FIQ, NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        data
    }

    fn copy_as_generator<NM: NeuronModel>(data: &NeurogenesisStorageOrGenerator<FIQ, NM>) -> NM::NeurogenesisByGenerator<FIQ> {
        data.copy_as_generator()
    }
}

/// Tag for selecting the cortical level properties of a cortical area that can be edited in place
pub struct NMCorticalPropertiesTag;

impl NMPayloadTag for NMCorticalPropertiesTag {
    type Of<NM: NeuronModel> = NeuronModelEditableCorticalProperties<NM>;
}

/// The cortical level context of the layout of any neurogenesis method, as an enum
fn layout_cortical_context_of<FIQ, NM, Method>(method: &Method) -> CorticalLayoutContextEnum<FIQ>
where
    FIQ: FeagiIndexQuantization,
    NM: NeuronModel,
    Method: NeurogenesisMethod<FIQ, NM>,
{
    let layout = method.get_neuron_layout();
    layout.copy_cortical_layout_context_as_enum()
}