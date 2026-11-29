//! Window, GPU and audio adapters for the native game.
pub mod audio;
pub mod player_preview;
pub mod presenter;
use crate::{capture::CaptureError, json::Json};
use presenter::{Presenter, READBACK_FORMAT, SOURCE_FORMAT, SurfaceChoice, choose_surface};
use std::{
    fmt,
    sync::{Arc, Mutex},
};
use winit::{
    dpi::{LogicalSize, PhysicalSize},
    event::{ElementState, KeyEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key, KeyCode, NamedKey, PhysicalKey},
    window::Window,
};
/// Pinned presenter backend version.
pub const WGPU_VERSION: &str = "30.0.1";
/// Pinned window adapter version.
pub const WINIT_VERSION: &str = "0.30.13";
const INITIAL_SIZE: LogicalSize<f64> = LogicalSize::new(1024.0, 480.0);
const MIN_SIZE: LogicalSize<f64> = LogicalSize::new(128.0, 60.0);
/// Why the window mode failed.
#[derive(Debug)]
pub enum DesktopError {
    /// Loading or drawing the level preview failed (the first frame before any window).
    Preview(crate::level_preview::PreviewError),
    /// Preparing or writing the smoke outputs failed.
    Capture(CaptureError),
    /// The window system or the GPU could not be used.
    Window(String),
    /// The game simulation reached an unsupported path or another simulation error.
    Simulation(String),
    /// The smoke check ran but did not pass.
    Smoke(String),
}

impl fmt::Display for DesktopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preview(error) => write!(f, "{error}"),
            Self::Capture(error) => write!(f, "{error}"),
            Self::Window(message) => write!(f, "window/GPU: {message}"),
            Self::Simulation(message) => write!(f, "simulation stopped: {message}"),
            Self::Smoke(message) => write!(f, "smoke check failed: {message}"),
        }
    }
}

impl std::error::Error for DesktopError {}

/// What the GPU setup chose, for the log and the smoke manifest.
#[derive(Clone, Debug)]
struct GpuInfo {
    adapter: wgpu::AdapterInfo,
    instance_backends: wgpu::Backends,
    power_preference: wgpu::PowerPreference,
    surface_formats: Vec<wgpu::TextureFormat>,
    surface_color_spaces: wgpu::SurfaceColorSpaces,
    present_modes: Vec<wgpu::PresentMode>,
    alpha_modes: Vec<wgpu::CompositeAlphaMode>,
    choice: SurfaceChoice,
    present_mode: wgpu::PresentMode,
}

/// Window and GPU objects. The surface is declared (and so dropped) before the window.
struct Gfx {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    presenter: Presenter,
    max_dimension: u32,
    info: GpuInfo,
    window: Arc<Window>,
}

impl Gfx {
    /// Reconfigures the surface for `size`; returns false for a zero-sized window.
    fn resize(&mut self, size: PhysicalSize<u32>) -> bool {
        if size.width == 0 || size.height == 0 {
            return false;
        }
        self.config.width = size.width.min(self.max_dimension);
        self.config.height = size.height.min(self.max_dimension);
        self.surface
            .configure(self.presenter.device(), &self.config);
        true
    }
}

/// Creates the window, the surface and the presenter (shared by both scenes).
fn create_gfx(
    event_loop: &ActiveEventLoop,
    window_title: &str,
    gpu_errors: &Arc<Mutex<Vec<String>>>,
) -> Result<Gfx, String> {
    let attributes = Window::default_attributes()
        .with_title(window_title)
        .with_inner_size(INITIAL_SIZE)
        .with_min_inner_size(MIN_SIZE);
    let window = Arc::new(
        event_loop
            .create_window(attributes)
            .map_err(|error| format!("cannot create the window: {error}"))?,
    );
    let power_preference = wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::None);
    let request = |backends: Option<wgpu::Backends>| {
        let mut descriptor = wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(
            event_loop.owned_display_handle(),
        ));
        if let Some(backends) = backends {
            descriptor.backends = backends;
        }
        let instance_backends = descriptor.backends;
        let instance = wgpu::Instance::new(descriptor);
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::from_window_without_display(
                window.clone(),
            ))
            .map_err(|e| format!("cannot create the surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("no GPU adapter for this surface: {e}"))?;
        Ok::<_, String>((surface, adapter, instance_backends))
    };
    #[cfg(windows)]
    let (surface, adapter, instance_backends) =
        request(Some(wgpu::Backends::DX12)).or_else(|_| request(Some(wgpu::Backends::VULKAN)))?;
    #[cfg(not(windows))]
    let (surface, adapter, instance_backends) = request(None)?;
    let adapter_limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("hp2-native"),
        required_limits: wgpu::Limits {
            max_texture_dimension_2d: adapter_limits.max_texture_dimension_2d,
            ..wgpu::Limits::downlevel_webgl2_defaults()
        },
        ..Default::default()
    }))
    .map_err(|error| format!("cannot create the GPU device: {error}"))?;
    let errors = Arc::clone(gpu_errors);
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
        if let Ok(mut errors) = errors.lock() {
            errors.push(error.to_string());
        }
    }));

    let caps = surface.get_capabilities(&adapter);
    let choice = choose_surface(&caps)?;
    let present_mode = wgpu::PresentMode::Fifo;
    let size = window.inner_size();
    let max_dimension = adapter_limits.max_texture_dimension_2d;
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: choice.format,
        color_space: choice.color_space,
        width: size.width.clamp(1, max_dimension),
        height: size.height.clamp(1, max_dimension),
        present_mode,
        desired_maximum_frame_latency: 2,
        alpha_mode: choice.alpha_mode,
        view_formats: choice.view_formats.clone(),
    };
    surface.configure(&device, &config);
    let info = GpuInfo {
        adapter: adapter.get_info(),
        instance_backends,
        power_preference,
        surface_color_spaces: caps.color_spaces(choice.format),
        surface_formats: caps.formats,
        present_modes: caps.present_modes,
        alpha_modes: caps.alpha_modes,
        choice,
        present_mode,
    };
    Ok(Gfx {
        surface,
        config,
        presenter: Presenter::new(device, queue),
        max_dimension,
        info,
        window,
    })
}

/// The GPU part of a smoke manifest.
fn gpu_json(gpu: Option<&GpuInfo>) -> Json {
    let debug = |value: &dyn fmt::Debug| Json::Str(format!("{value:?}"));
    gpu.map_or(Json::Null, |info| {
        let adapter = &info.adapter;
        Json::obj([
            ("wgpu_version", WGPU_VERSION.into()),
            ("winit_version", WINIT_VERSION.into()),
            ("instance_backends", debug(&info.instance_backends)),
            ("power_preference", debug(&info.power_preference)),
            (
                "adapter",
                Json::obj([
                    ("name", adapter.name.as_str().into()),
                    ("backend", debug(&adapter.backend)),
                    ("device_type", debug(&adapter.device_type)),
                    ("vendor", format!("0x{:04X}", adapter.vendor).into()),
                    ("device", format!("0x{:04X}", adapter.device).into()),
                    ("driver", adapter.driver.as_str().into()),
                    ("driver_info", adapter.driver_info.as_str().into()),
                ]),
            ),
            (
                "surface",
                Json::obj([
                    (
                        "offered_formats",
                        Json::Arr(info.surface_formats.iter().map(|f| debug(f)).collect()),
                    ),
                    (
                        "offered_color_spaces_for_format",
                        debug(&info.surface_color_spaces),
                    ),
                    (
                        "offered_present_modes",
                        Json::Arr(info.present_modes.iter().map(|m| debug(m)).collect()),
                    ),
                    (
                        "offered_alpha_modes",
                        Json::Arr(info.alpha_modes.iter().map(|m| debug(m)).collect()),
                    ),
                    ("format", debug(&info.choice.format)),
                    ("render_view_format", debug(&info.choice.render_format)),
                    ("color_space", debug(&info.choice.color_space)),
                    ("alpha_mode", debug(&info.choice.alpha_mode)),
                    ("present_mode", debug(&info.present_mode)),
                    ("conversion", info.choice.conversion.into()),
                ]),
            ),
            ("source_texture_format", debug(&SOURCE_FORMAT)),
            ("readback_format", debug(&READBACK_FORMAT)),
            (
                "shader_policy",
                "textureLoad (nearest), channel v -> (v << 3) | (v >> 2), output c / 255, \
                 alpha 1.0; bit 15 unused"
                    .into(),
            ),
        ])
    })
}

fn is_escape(event: &KeyEvent) -> bool {
    event.state == ElementState::Pressed
        && (event.logical_key == Key::Named(NamedKey::Escape)
            || event.physical_key == PhysicalKey::Code(KeyCode::Escape))
}
