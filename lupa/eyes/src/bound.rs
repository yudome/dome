use ort::memory::{AllocationDevice, Allocator, AllocatorType, MemoryInfo, MemoryType};
use ort::session::{IoBinding, Session, SessionOutputs};
use ort::value::{DynTensor, TensorElementType};

use crate::error::{EyesError, Result};

struct BoundInput {
    tensor: DynTensor,
}

pub(crate) struct BoundSession {
    binding: IoBinding,
    inputs: Vec<BoundInput>,
    _allocators: Vec<Allocator>,
    session: Session,
}

impl BoundSession {
    pub(crate) fn new(
        session: Session,
        pinned: bool,
        inputs: &[(&str, TensorElementType, &[usize])],
        outputs: &[(&str, TensorElementType, &[usize])],
    ) -> Result<Self> {
        let (input_alloc, output_alloc) = if pinned {
            let input_info = MemoryInfo::new(
                AllocationDevice::CUDA_PINNED,
                0,
                AllocatorType::Device,
                MemoryType::CPUInput,
            )?;
            (
                Allocator::new(&session, input_info)?,
                Allocator::default(),
            )
        } else {
            (Allocator::default(), Allocator::default())
        };
        let mut binding = session.create_binding()?;
        let mut bound_inputs = Vec::with_capacity(inputs.len());
        for (name, dtype, shape) in inputs {
            let tensor = DynTensor::new(&input_alloc, *dtype, *shape)?;
            binding.bind_input(*name, &tensor)?;
            bound_inputs.push(BoundInput { tensor });
        }
        for (name, dtype, shape) in outputs {
            let tensor = DynTensor::new(&output_alloc, *dtype, *shape)?;
            binding.bind_output(*name, tensor)?;
        }
        let allocators = if pinned {
            vec![input_alloc]
        } else {
            Vec::new()
        };
        Ok(Self {
            binding,
            inputs: bound_inputs,
            _allocators: allocators,
            session,
        })
    }

    pub(crate) fn input_f32_mut(&mut self, index: usize) -> Result<&mut [f32]> {
        let input = self
            .inputs
            .get_mut(index)
            .ok_or_else(|| EyesError::Model(format!("missing input {index}")))?;
        let (_, data) = input
            .tensor
            .try_extract_tensor_mut::<f32>()
            .map_err(|error| EyesError::Model(error.to_string()))?;
        Ok(data)
    }

    pub(crate) fn input_i64_mut(&mut self, index: usize) -> Result<&mut [i64]> {
        let input = self
            .inputs
            .get_mut(index)
            .ok_or_else(|| EyesError::Model(format!("missing input {index}")))?;
        let (_, data) = input
            .tensor
            .try_extract_tensor_mut::<i64>()
            .map_err(|error| EyesError::Model(error.to_string()))?;
        Ok(data)
    }

    pub(crate) fn run(&mut self) -> Result<SessionOutputs<'_>> {
        let Self {
            binding, session, ..
        } = self;
        session
            .run_binding(binding)
            .map_err(|error| EyesError::Model(error.to_string()))
    }
}
