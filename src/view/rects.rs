//! The rectangle pipeline: draws solid rectangles (chrome, selections,
//! cursor, underlines) from one batched vertex buffer.

use std::borrow::Cow;

/// A rectangle drawn as two triangles: (x, y, w, h) in screen space, with a color.
#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct RectVertex {
    pub(crate) pos: [f32; 2],
    pub(crate) color: [f32; 4],
}

/// Append a rectangle (as two triangles) to the vertex buffer.
pub(crate) fn push_rect(
    vertices: &mut Vec<RectVertex>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: [f32; 4],
) {
    // Two triangles: (0,0)-(1,0)-(0,1) and (0,1)-(1,0)-(1,1), scaled to (w,h).
    vertices.extend_from_slice(&[
        RectVertex { pos: [x, y], color },
        RectVertex {
            pos: [x + w, y],
            color,
        },
        RectVertex {
            pos: [x, y + h],
            color,
        },
        RectVertex {
            pos: [x, y + h],
            color,
        },
        RectVertex {
            pos: [x + w, y],
            color,
        },
        RectVertex {
            pos: [x + w, y + h],
            color,
        },
    ]);
}

pub(crate) const RECT_SHADER: &str = r#"
struct RectUniforms {
    viewport: vec2<f32>,
    pad: vec2<f32>,
}

@group(0) @binding(0) var<uniform> uniforms: RectUniforms;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
) -> VertexOutput {
    var out: VertexOutput;
    // Map physical pixels -> clip space (y grows downward on screen).
    let clip_x = pos.x / uniforms.viewport.x * 2.0 - 1.0;
    let clip_y = 1.0 - pos.y / uniforms.viewport.y * 2.0;
    out.position = vec4<f32>(clip_x, clip_y, 0.0, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(@location(0) color: vec4<f32>) -> @location(0) vec4<f32> {
    return color;
}
"#;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct RectUniforms {
    pub(crate) viewport: [f32; 2],
    pub(crate) pad: [f32; 2],
}

pub(crate) fn create_rect_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (
    wgpu::RenderPipeline,
    wgpu::BindGroup,
    wgpu::Buffer,
    wgpu::Buffer,
) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rect_shader"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(RECT_SHADER)),
    });

    // Bind group layout: uniform buffer for the viewport size.
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("rect_bind_group_layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("rect_pipeline_layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });

    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rect_uniform_buffer"),
        size: std::mem::size_of::<RectUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rect_bind_group"),
        layout: &bind_group_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform_buffer.as_entire_binding(),
        }],
    });

    // Vertex buffer: dynamic, rewritten each frame with the rect vertices.
    let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rect_vertex_buffer"),
        size: 600 * std::mem::size_of::<RectVertex>() as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("rect_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<RectVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &[
                    wgpu::VertexAttribute {
                        offset: 0,
                        shader_location: 0,
                        format: wgpu::VertexFormat::Float32x2,
                    },
                    wgpu::VertexAttribute {
                        offset: 8,
                        shader_location: 1,
                        format: wgpu::VertexFormat::Float32x4,
                    },
                ],
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    (pipeline, bind_group, uniform_buffer, vertex_buffer)
}
