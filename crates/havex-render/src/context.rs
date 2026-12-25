use crate::camera::{Camera64, CameraUniform};
use crate::chunk::MeshVertex;
use crate::error::RenderError;
use crate::line_gpu::{LineDrawStats, LineLayerManager, LineSegment, LineUniform};
use crate::mesh_gpu::{MeshDrawStats, MeshLayerManager};
use crate::point_gpu::{PointDrawStats, PointInstance, PointLayerManager};
use wgpu::util::DeviceExt;

/// Embedded WGSL source for filled TIN meshes (flat `dpdx`/`dpdy`, hypsometric, overdig).
pub const MESH_SHADER_WGSL: &str = include_str!("shaders/mesh.wgsl");

/// Embedded WGSL source for line overlays (wireframe, breaklines, contours, boundaries).
pub const LINE_SHADER_WGSL: &str = include_str!("shaders/line.wgsl");

/// Embedded WGSL source for 16-byte instanced survey point markers.
pub const POINT_SHADER_WGSL: &str = include_str!("shaders/point.wgsl");

/// Standard reverse-Z depth texture format (`Depth32Float`, `DEC-011`).
pub const REVERSE_Z_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Reverse-Z depth clear value (`0.0` = far plane, `DEC-011`).
pub const REVERSE_Z_CLEAR_VALUE: f32 = 0.0;

/// Reverse-Z depth comparison function (`GreaterEqual`: closer objects have larger depth).
pub const REVERSE_Z_COMPARE: wgpu::CompareFunction = wgpu::CompareFunction::GreaterEqual;

/// Configuration for creating a standalone/headless [`RenderContext`].
#[derive(Debug, Clone, Copy)]
pub struct RenderContextConfig {
    pub backends: wgpu::Backends,
    pub color_format: wgpu::TextureFormat,
    pub sample_count: u32,
}

impl Default for RenderContextConfig {
    fn default() -> Self {
        Self {
            backends: wgpu::Backends::DX12 | wgpu::Backends::VULKAN,
            color_format: wgpu::TextureFormat::Bgra8UnormSrgb,
            sample_count: 1,
        }
    }
}

/// Offscreen color + reverse-Z depth target pair (ready for `eframe`/`egui` texture registration in M4.3).
pub struct OffscreenRenderTarget {
    pub width: u32,
    pub height: u32,
    pub color_format: wgpu::TextureFormat,
    pub color_texture: wgpu::Texture,
    pub color_view: wgpu::TextureView,
    pub depth_texture: wgpu::Texture,
    pub depth_view: wgpu::TextureView,
}

impl OffscreenRenderTarget {
    /// Allocate a new color + reverse-Z `Depth32Float` offscreen render target.
    pub fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        color_format: wgpu::TextureFormat,
    ) -> Result<Self, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidViewport { width, height });
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let color_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("havex-offscreen-color"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: color_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let color_view = color_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let (depth_texture, depth_view) = create_reverse_z_depth_texture(device, width, height)?;

        Ok(Self {
            width,
            height,
            color_format,
            color_texture,
            color_view,
            depth_texture,
            depth_view,
        })
    }
}

/// Create a `Depth32Float` reverse-Z depth texture and its default view.
pub fn create_reverse_z_depth_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> Result<(wgpu::Texture, wgpu::TextureView), RenderError> {
    if width == 0 || height == 0 {
        return Err(RenderError::InvalidViewport { width, height });
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("havex-reverse-z-depth"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: REVERSE_Z_DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Ok((texture, view))
}

/// Per-frame rendering telemetry returned by [`RenderPipelines::render_scene`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameRenderStats {
    pub mesh: MeshDrawStats,
    pub lines: LineDrawStats,
    pub points: PointDrawStats,
}

/// Core `wgpu` pipelines and shared uniform layouts for Havex 3D rendering.
///
/// Designed to attach cleanly to an existing `wgpu::Device` + `wgpu::Queue` (such as
/// `eframe`'s `egui_wgpu::RenderState` in M4.3) without pulling `egui` into `havex-render`.
pub struct RenderPipelines {
    pub color_format: wgpu::TextureFormat,
    pub camera_buffer: wgpu::Buffer,
    pub camera_bind_group_layout: wgpu::BindGroupLayout,
    pub camera_bind_group: wgpu::BindGroup,
    pub material_bind_group_layout: wgpu::BindGroupLayout,
    pub line_uniform_buffer: wgpu::Buffer,
    pub line_bind_group_layout: wgpu::BindGroupLayout,
    pub line_bind_group: wgpu::BindGroup,
    pub vertex_uniform_buffer: wgpu::Buffer,
    pub vertex_bind_group: wgpu::BindGroup,
    pub mesh_pipeline: wgpu::RenderPipeline,
    pub line_pipeline: wgpu::RenderPipeline,
    pub point_pipeline: wgpu::RenderPipeline,
}

impl RenderPipelines {
    /// Build all reverse-Z mesh and line pipelines on an existing `wgpu::Device`.
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        let initial_cam = CameraUniform {
            view_proj: glam::Mat4::IDENTITY.to_cols_array_2d(),
            eye_rtc: [0.0, 0.0, 0.0, 1.0],
            light_dir_ambient: [0.45, -0.35, 0.82, 0.28],
        };
        let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("havex-camera-ub"),
            contents: bytemuck::bytes_of(&initial_cam),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let camera_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("havex-camera-bgl"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });

        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("havex-camera-bg"),
            layout: &camera_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });

        let material_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("havex-mesh-mat-bgl"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });

        let line_uniform = LineUniform::default();
        let line_uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("havex-line-ub"),
            contents: bytemuck::bytes_of(&line_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let line_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("havex-line-bgl"),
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

        let line_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("havex-line-bg"),
            layout: &line_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: line_uniform_buffer.as_entire_binding(),
            }],
        });

        let mut vertex_uniform = LineUniform::default();
        vertex_uniform.params[1] = 1.0;
        let vertex_uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("havex-vertex-ub"),
            contents: bytemuck::bytes_of(&vertex_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let vertex_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("havex-vertex-bg"),
            layout: &line_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: vertex_uniform_buffer.as_entire_binding(),
            }],
        });

        let mesh_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("havex-mesh-shader"),
            source: wgpu::ShaderSource::Wgsl(MESH_SHADER_WGSL.into()),
        });

        let mesh_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("havex-mesh-pipeline-layout"),
            bind_group_layouts: &[
                Some(&camera_bind_group_layout),
                Some(&material_bind_group_layout),
            ],
            immediate_size: 0,
        });

        let mesh_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("havex-mesh-pipeline"),
            layout: Some(&mesh_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &mesh_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(MeshVertex::desc())],
            },
            fragment: Some(wgpu::FragmentState {
                module: &mesh_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: REVERSE_Z_DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(REVERSE_Z_COMPARE),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let line_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("havex-line-shader"),
            source: wgpu::ShaderSource::Wgsl(LINE_SHADER_WGSL.into()),
        });

        let line_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("havex-line-pipeline-layout"),
            bind_group_layouts: &[
                Some(&camera_bind_group_layout),
                Some(&line_bind_group_layout),
            ],
            immediate_size: 0,
        });

        let line_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("havex-line-pipeline"),
            layout: Some(&line_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &line_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(LineSegment::desc())],
            },
            fragment: Some(wgpu::FragmentState {
                module: &line_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: REVERSE_Z_DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(REVERSE_Z_COMPARE),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let point_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("havex-point-shader"),
            source: wgpu::ShaderSource::Wgsl(POINT_SHADER_WGSL.into()),
        });

        let point_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("havex-point-pipeline"),
            layout: Some(&line_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &point_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(PointInstance::desc())],
            },
            fragment: Some(wgpu::FragmentState {
                module: &point_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: REVERSE_Z_DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(REVERSE_Z_COMPARE),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        Self {
            color_format,
            camera_buffer,
            camera_bind_group_layout,
            camera_bind_group,
            material_bind_group_layout,
            line_uniform_buffer,
            line_bind_group_layout,
            line_bind_group,
            vertex_uniform_buffer,
            vertex_bind_group,
            mesh_pipeline,
            line_pipeline,
            point_pipeline,
        }
    }

    /// Update the GPU camera uniform from `Camera64` (downcasts to `f32` only here).
    pub fn update_camera(
        &self,
        queue: &wgpu::Queue,
        camera: &Camera64,
        aspect: f64,
    ) -> Result<(), RenderError> {
        let uniform = camera.to_uniform(aspect)?;
        queue.write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&uniform));
        Ok(())
    }

    /// Render filled TIN meshes and line overlays into `(color_view, depth_view)` using reverse-Z.
    #[allow(clippy::too_many_arguments)]
    pub fn render_scene(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        camera: &Camera64,
        viewport_width: u32,
        viewport_height: u32,
        clear_color: wgpu::Color,
        mesh_manager: &MeshLayerManager,
        line_manager: &LineLayerManager,
    ) -> Result<FrameRenderStats, RenderError> {
        self.render_scene_with_points(
            queue,
            encoder,
            color_view,
            depth_view,
            camera,
            viewport_width,
            viewport_height,
            clear_color,
            mesh_manager,
            line_manager,
            None,
        )
    }

    /// Render filled TIN meshes, line overlays, and optional 16-byte instanced point clouds
    /// into `(color_view, depth_view)` using reverse-Z.
    #[allow(clippy::too_many_arguments)]
    pub fn render_scene_with_points(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        camera: &Camera64,
        viewport_width: u32,
        viewport_height: u32,
        clear_color: wgpu::Color,
        mesh_manager: &MeshLayerManager,
        line_manager: &LineLayerManager,
        point_manager: Option<&PointLayerManager>,
    ) -> Result<FrameRenderStats, RenderError> {
        self.render_scene_with_points_and_vertices(
            queue,
            encoder,
            color_view,
            depth_view,
            camera,
            viewport_width,
            viewport_height,
            clear_color,
            mesh_manager,
            line_manager,
            point_manager,
            None,
            false,
        )
    }

    /// Render filled TIN meshes, line overlays, instanced point clouds, and optional highlighted
    /// vertex overlays into `(color_view, depth_view)` using reverse-Z.
    #[allow(clippy::too_many_arguments)]
    pub fn render_scene_with_points_and_vertices(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        camera: &Camera64,
        viewport_width: u32,
        viewport_height: u32,
        clear_color: wgpu::Color,
        mesh_manager: &MeshLayerManager,
        line_manager: &LineLayerManager,
        point_manager: Option<&PointLayerManager>,
        vertex_manager: Option<&PointLayerManager>,
        emphasize_vertices: bool,
    ) -> Result<FrameRenderStats, RenderError> {
        if viewport_width == 0 || viewport_height == 0 {
            return Err(RenderError::InvalidViewport {
                width: viewport_width,
                height: viewport_height,
            });
        }
        let aspect = f64::from(viewport_width) / f64::from(viewport_height);
        self.update_camera(queue, camera, aspect)?;
        let line_uniform =
            LineUniform::with_viewport_and_camera(viewport_width, viewport_height, camera);
        queue.write_buffer(
            &self.line_uniform_buffer,
            0,
            bytemuck::bytes_of(&line_uniform),
        );
        if emphasize_vertices && vertex_manager.is_some() {
            let mut vertex_uniform = line_uniform;
            vertex_uniform.params[1] = 1.0;
            queue.write_buffer(
                &self.vertex_uniform_buffer,
                0,
                bytemuck::bytes_of(&vertex_uniform),
            );
        }
        let frustum = camera.frustum_f64(aspect)?;

        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("havex-3d-main-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(REVERSE_Z_CLEAR_VALUE),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        render_pass.set_pipeline(&self.mesh_pipeline);
        render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
        let mesh_stats = mesh_manager.draw_visible(&mut render_pass, &frustum);

        render_pass.set_pipeline(&self.line_pipeline);
        render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
        render_pass.set_bind_group(1, &self.line_bind_group, &[]);
        let line_stats = line_manager.draw_visible(&mut render_pass, &frustum);

        let mut point_stats = PointDrawStats::default();
        if point_manager.is_some() || (emphasize_vertices && vertex_manager.is_some()) {
            render_pass.set_pipeline(&self.point_pipeline);
            render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
            render_pass.set_bind_group(1, &self.line_bind_group, &[]);
            if let Some(pm) = point_manager {
                let s = pm.draw_visible(&mut render_pass, &frustum, camera);
                point_stats.visible_layers += s.visible_layers;
                point_stats.culled_layers += s.culled_layers;
                point_stats.drawn_points += s.drawn_points;
            }
            if emphasize_vertices {
                if let Some(vm) = vertex_manager {
                    render_pass.set_bind_group(1, &self.vertex_bind_group, &[]);
                    let s = vm.draw_visible(&mut render_pass, &frustum, camera);
                    point_stats.visible_layers += s.visible_layers;
                    point_stats.culled_layers += s.culled_layers;
                    point_stats.drawn_points += s.drawn_points;
                }
            }
        }

        Ok(FrameRenderStats {
            mesh: mesh_stats,
            lines: line_stats,
            points: point_stats,
        })
    }
}

/// Standalone / headless `wgpu` context owning `Device`, `Queue`, and [`RenderPipelines`].
pub struct RenderContext {
    pub adapter_info: wgpu::AdapterInfo,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub pipelines: RenderPipelines,
}

impl RenderContext {
    /// Initialize a headless `wgpu` context (DX12 / Vulkan) without requiring a window.
    pub fn new_headless(config: RenderContextConfig) -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: config.backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|_| RenderError::NoSuitableAdapter)?;

        let adapter_info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("havex-render-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| RenderError::RequestDeviceFailed(e.to_string()))?;

        let pipelines = RenderPipelines::new(&device, config.color_format);

        Ok(Self {
            adapter_info,
            device,
            queue,
            pipelines,
        })
    }

    /// Create an offscreen color + reverse-Z depth target compatible with this context.
    pub fn create_offscreen_target(
        &self,
        width: u32,
        height: u32,
    ) -> Result<OffscreenRenderTarget, RenderError> {
        OffscreenRenderTarget::new(&self.device, width, height, self.pipelines.color_format)
    }
}
