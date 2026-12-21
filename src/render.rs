//! Spectral intensities stay on the GPU. Only four uniforms change on pan or rescale.
use eframe::{
    egui,
    egui_wgpu::{self, RenderState},
    wgpu::*,
};
use lru::LruCache;
use sigmund_core::analysis::{HEIGHT, Tile, WIDTH};

pub struct Spectrogram {
    state: RenderState,
    pipeline: RenderPipeline,
    tiles: LruCache<Tile, (BindGroup, Buffer)>,
}

impl Spectrogram {
    pub fn new(state: &RenderState) -> Self {
        let shader = state
            .device
            .create_shader_module(include_wgsl!("spectrum.wgsl"));
        let pipeline = state
            .device
            .create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("Sigmund waterfall"),
                layout: None,
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: &shader,
                    entry_point: Some("fragment"),
                    targets: &[Some(state.target_format.into())],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        Self {
            state: state.clone(),
            pipeline,
            tiles: LruCache::new(512.try_into().unwrap()),
        }
    }

    pub fn clear(&mut self) {
        self.tiles.clear();
    }

    pub fn insert(&mut self, key: Tile, data: &[u8]) {
        let device = &self.state.device;
        let size = Extent3d {
            width: WIDTH as u32,
            height: HEIGHT as u32,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("Spectrum tile"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::R8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.state.queue.write_texture(
            texture.as_image_copy(),
            data,
            TexelCopyBufferLayout {
                bytes_per_row: Some(size.width),
                ..Default::default()
            },
            size,
        );
        let params = device.create_buffer(&BufferDescriptor {
            label: None,
            size: 16,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        self.tiles.put(key, (bind, params));
    }

    pub fn paint(
        &mut self,
        painter: &egui::Painter,
        key: Tile,
        rect: egui::Rect,
        params: [f32; 4],
    ) -> bool {
        let Some((bind, buffer)) = self.tiles.get(&key) else {
            return false;
        };
        self.state
            .queue
            .write_buffer(buffer, 0, params.map(f32::to_le_bytes).as_flattened());
        painter.add(egui_wgpu::Callback::new_paint_callback(
            rect,
            Draw(self.pipeline.clone(), bind.clone()),
        ));
        true
    }
}
struct Draw(RenderPipeline, BindGroup);

impl egui_wgpu::CallbackTrait for Draw {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
        pass.set_pipeline(&self.0);
        pass.set_bind_group(0, &self.1, &[]);
        pass.draw(0..3, 0..1);
    }
}
