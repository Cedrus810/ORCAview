use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct MeshVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

impl MeshVertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<MeshVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
    };
}

/// Generate a unit-radius UV sphere centered at the origin.
pub fn generate_uv_sphere(stacks: u16, slices: u16) -> (Vec<MeshVertex>, Vec<u16>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    for i in 0..=stacks {
        let phi = std::f32::consts::PI * (i as f32) / (stacks as f32);
        let sin_phi = phi.sin();
        let cos_phi = phi.cos();
        for j in 0..=slices {
            let theta = 2.0 * std::f32::consts::PI * (j as f32) / (slices as f32);
            let x = sin_phi * theta.cos();
            let y = cos_phi;
            let z = sin_phi * theta.sin();
            vertices.push(MeshVertex {
                position: [x, y, z],
                normal: [x, y, z],
            });
        }
    }

    let stride = slices + 1;
    for i in 0..stacks {
        for j in 0..slices {
            let a = i * stride + j;
            let b = (i + 1) * stride + j;
            let c = (i + 1) * stride + (j + 1);
            let d = i * stride + (j + 1);
            // Outward CCW winding when viewed from outside the sphere.
            indices.extend_from_slice(&[a, d, b, b, d, c]);
        }
    }

    (vertices, indices)
}

/// Generate a unit-radius cylinder along +Y from y = 0.0 to y = 1.0 (open ends).
pub fn generate_unit_cylinder(segments: u16) -> (Vec<MeshVertex>, Vec<u16>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    for i in 0..=segments {
        let theta = 2.0 * std::f32::consts::PI * (i as f32) / (segments as f32);
        let x = theta.cos();
        let z = theta.sin();
        vertices.push(MeshVertex {
            position: [x, 0.0, z],
            normal: [x, 0.0, z],
        });
        vertices.push(MeshVertex {
            position: [x, 1.0, z],
            normal: [x, 0.0, z],
        });
    }

    for i in 0..segments {
        let base = i * 2;
        // Outward CCW winding when viewed from outside the cylinder.
        indices.extend_from_slice(&[base, base + 1, base + 2, base + 1, base + 3, base + 2]);
    }

    (vertices, indices)
}
