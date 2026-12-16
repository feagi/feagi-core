use burst_basis::connectome_editing::{ConnectomeAllocator, ConnectomeEditCorticalAreaProperties, ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditNothing, ConnectomeEditResultantNothing, ConnectomeEditStep};

use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
#[cfg(feature = "allow-reshape-edits")]
use crate::parallel_burst_engines::rayon_engine::connectome::{LayoutCorticalIndex, RayonDataCorticalModelElement, RayonTableCorticalElement};

pub struct RayonConnectomeAllocator<FIQ: FeagiIndexQuantization> {
    phase_2_unit_free_slots: Vec<(EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, EngineNeuronIndex<FIQ::NeuronIndexCountQuant>)>,
    cortical_areas: Vec<Option<CorticalAreaDetails<FIQ>>>
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    
    pub fn get_cortical_details_mut(&mut self, index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<&mut CorticalAreaDetails<FIQ>> {
        let u = index.quant_to_usize();
        
        if let Some(maybe_area) = self.cortical_areas.get_mut(index.quant_to_usize()) {
            return maybe_area.as_mut()
        }
        None
    }
}

impl<FIQ: FeagiIndexQuantization> Default for RayonConnectomeAllocator<FIQ> {
    fn default() -> Self {
        Self {
            phase_2_unit_free_slots: vec![],
            cortical_areas: Vec::default()
        }
    }
}

//region SubStructs

struct CorticalAreaDetails<FIQ: FeagiIndexQuantization> {
    pub cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>


    // TODO add other info like ranges of where data is stored
}


//endregion

impl<FIQ: FeagiIndexQuantization> ConnectomeAllocator<FIQ, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {

}


impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditNothing, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(&mut self, _edit: ConnectomeEditNothing, data: &mut RayonConnectome<FIQ>) -> Result<<ConnectomeEditNothing as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantNothing)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditCorticalAreaProperties<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_edit(&mut self, edit: ConnectomeEditCorticalAreaProperties<FIQ>, data: &mut RayonConnectome<FIQ>)
        -> Result<<ConnectomeEditCorticalAreaProperties<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        if let Some(cortical_areas) = self.get_cortical_details_mut(&edit.engine_cortical_index) {
            todo!()
        } else {
            Err(ConnectomeEditError::InvalidCorticalAreaIndex(edit.engine_cortical_index))
        }
    }
}


//region Resizing

#[cfg(feature = "allow-reshape-edits")]
use burst_basis::connectome_reshaping::{ConnectomeReshapeResultantCorticalAreaAdd, ConnectomeReshapeStep, ConnectomeReshapeError, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepCorticalMappingAdd, ConnectomeReshapeStepHandler, ConnectomeReshapingAllocator};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_layout::{CorticalLayoutContextEnum, NeuronLayoutRestrictor};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_layout::linear::{NeuronLayoutRestrictorSingleSteppedDynamicUnbound, NeuronLayoutSingleSteppedDynamic};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_layout::voxel::{NeuronLayoutRestrictorVoxelUnbound, NeuronLayoutVoxel};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::neuron_models::FlatNeuronModelQuantEnum;
#[cfg(feature = "allow-reshape-edits")]
use feagi_basis::neurons::CorticalAreaNeuronCount;
#[cfg(feature = "allow-reshape-edits")]
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::model_basis::NeuronModel;
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::neuron_models::NMEnum;
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
#[cfg(feature = "allow-reshape-edits")]
use crate::parallel_burst_engines::rayon_engine::connectome::RayonDataNeuronModelElement;

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapingAllocator<FIQ, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {}


#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalAreaAdd<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_reshape(&mut self, step: ConnectomeReshapeStepCorticalAreaAdd<FIQ>, data: &mut RayonConnectome<FIQ>) -> Result<<ConnectomeReshapeStepCorticalAreaAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {

        let new_cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant> = EngineCorticalIndex::quant_from_usize_unchecked(self.cortical_areas.len()); // TODO Check for unused
        let cortical_layout_context = step.cortical_area_neurogenesis.get_layout_cortical_context().clone();

        let (layout_index, neuron_count) = match cortical_layout_context {
            CorticalLayoutContextEnum::SingleSteppedDynamic(neuron_count) => {
                // TODO better inertion
                let layout_index: LayoutCorticalIndex<FIQ::CorticalAreaIndexCountQuant> = LayoutCorticalIndex::quant_from_usize_unchecked(data.cortical_layouts.single_step_dynamic.len());
                // TODO run check correctly

                let layout = NeuronLayoutRestrictorSingleSteppedDynamicUnbound::validate_and_create_neuron_layout(neuron_count).unwrap();
                data.cortical_layouts.single_step_dynamic.push(layout);

                (layout_index, neuron_count)

            }
            CorticalLayoutContextEnum::Voxel(voxel_dims) => {
                let neuron_count: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant> = CorticalAreaNeuronCount::quant_from_usize_unchecked(voxel_dims.spatial_element_count());
                let layout_index: LayoutCorticalIndex<FIQ::CorticalAreaIndexCountQuant> = LayoutCorticalIndex::quant_from_usize_unchecked(data.cortical_layouts.voxel.len());
                let layout = NeuronLayoutRestrictorVoxelUnbound::validate_and_create_neuron_layout(voxel_dims).unwrap();
                data.cortical_layouts.voxel.push(layout);

                (layout_index, neuron_count)
            }
        };



        let new_table = RayonTableCorticalElement { // TODO
            model_neuron_quant_start: Default::default(),
            local_neuron_start: Default::default(),
            model_cortical_quant_start: Default::default(),
            layout_cortical_index: layout_index,
            neuron_model_quant_identifier: FlatNeuronModelQuantEnum::ExclusivePowerQuantFloat32,
            cortical_flags: Default::default(),
        };

        data.table_cortical.cortical_lookups.push(new_table);

        data.phase_2_neuron_dynamics.neuron_indexes_dynamics.append(
            EngineNeuronIndex::from(neuron_count.deref()),
            new_cortical_index
        );

        // TEST: only Exclusive Power Float32 generators are supported for now
        let generator = match step.cortical_area_neurogenesis {
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))) => generator,
            _ => todo!("Only Exclusive Power Float32 generators can be added so far"),
        };
        let layout = data.cortical_layouts.voxel.get(layout_index).unwrap(); // Exclusive Power uses the voxel layout
        let cortical_variance = generator.get_model_cortical_variance().clone();

        // Neuron level data. Done before the cortical data, which consumes the generator
        let neuron_elements = (0..neuron_count.quant_to_usize()).map(|neuron| {
            let local_index = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron);
            let (internal, scratch) = generator.spawn_neuron_data_at(layout, &local_index);
            let variance = NMExclusivePowerQuantFloat32::generate_neuron_variance::<FIQ>(&local_index, layout, &cortical_variance);
            RayonDataNeuronModelElement { internal, scratch, variance }
        });
        let _model_neuron_quant_range = data.neuron_model_data.exclusive_power_float_32.extend(neuron_elements)
            .map_err(|_| ConnectomeReshapeError::ExceedsIndexQuantization)?;

        // Every neuron starts at rest
        data.neuron_potentials.exclusive_power_float_32.extend(
            core::iter::repeat_n(CorticalAreaNeuronPotential::QUANT_ZERO, neuron_count.quant_to_usize())
        ).map_err(|_| ConnectomeReshapeError::ExceedsIndexQuantization)?;

        // Cortical level data
        let (properties, internal) = generator.into_model_cortical_data();
        let scratch = NMExclusivePowerQuantFloat32::generate_cortical_scratch::<FIQ>(layout, &properties, &internal);
        let _model_cortical_quant_index = data.cortical_model_data.exclusive_power_float_32.push(RayonDataCorticalModelElement {
            properties,
            internal,
            scratch,
            variance: cortical_variance,
        }).map_err(|_| ConnectomeReshapeError::ExceedsIndexQuantization)?;

        Ok(ConnectomeReshapeResultantCorticalAreaAdd {
            new_cortical_index,
            visualization_start_index: Default::default(), // TODO
        })
    }
}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalMappingAdd<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_reshape(&mut self, step: ConnectomeReshapeStepCorticalMappingAdd<FIQ>, data: &mut RayonConnectome<FIQ>) -> Result<<ConnectomeReshapeStepCorticalMappingAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        todo!()
    }
}

//endregion

//endregion