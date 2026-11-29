//! One window: SLUS presentation, then the existing player application after BIOS Exec.
use super::*;
use crate::desktop::presenter::letterbox_size;
use crate::native_loader::{Phase, Picture, Session};

struct Window {
    session: Session,
    game: Option<Box<App>>,
    gfx: Option<Gfx>,
    audio: super::super::audio::Output,
    options: Options,
    cue: PathBuf,
    rule: ClutRule,
    mode: PlayerRender,
    effects: EffectLayer,
    next: Instant,
    loader_frames: u64,
    recording: Option<InputRecording>,
    held: Held,
    smoke: Option<OutputDir>,
    checks: Vec<Json>,
    checked: Vec<&'static str>,
    failure: Option<String>,
    gpu_errors: Arc<Mutex<Vec<String>>>,
}
pub(super) fn run(
    cue: &Path,
    rule: ClutRule,
    mode: PlayerRender,
    effects: EffectLayer,
    smoke: Option<PathBuf>,
    options: Options,
    recording: Option<PathBuf>,
) -> Result<(), DesktopError> {
    let smoke = smoke
        .map(|p| OutputDir::create(&p))
        .transpose()
        .map_err(DesktopError::Capture)?;
    let session =
        Session::new(cue, options.clone(), smoke.is_none()).map_err(DesktopError::Window)?;
    let recording = recording
        .map(|p| InputRecording::new(p, options.start))
        .transpose()
        .map_err(|e| DesktopError::Window(e.to_string()))?;
    let mut app = Window {
        session,
        game: None,
        gfx: None,
        audio: super::super::audio::Output::open(options.audio),
        options,
        cue: cue.to_owned(),
        rule,
        mode,
        effects,
        next: Instant::now(),
        loader_frames: 0,
        recording,
        held: Held::default(),
        smoke,
        checks: Vec::new(),
        checked: Vec::new(),
        failure: None,
        gpu_errors: Arc::new(Mutex::new(Vec::new())),
    };
    let event_loop = EventLoop::new().map_err(|e| DesktopError::Window(e.to_string()))?;
    event_loop
        .run_app(&mut app)
        .map_err(|e| DesktopError::Window(e.to_string()))?;
    if let Some(game) = &mut app.game {
        game.save_input_recording();
    }
    if let Some(recording) = &mut app.recording {
        recording.finish();
        recording
            .save()
            .map_err(|e| DesktopError::Window(e.to_string()))?;
    }
    if let Some(message) = app.failure {
        return Err(DesktopError::Simulation(message));
    }
    if app.smoke.is_some() && !app.checked.contains(&"language") {
        return Err(DesktopError::Simulation(
            "loader smoke closed before the language check".into(),
        ));
    }
    if let Some(mut out) = app.smoke {
        let milestones = app
            .session
            .loader
            .milestones()
            .iter()
            .map(|m| {
                Json::obj([
                    ("pc", format!("{:06X}", m.pc).into()),
                    ("vblank", m.vblank.into()),
                ])
            })
            .collect();
        let report = Json::obj([
            ("schema", "hp2.native.loader-window-smoke/1".into()),
            ("status", "passed".into()),
            ("loader_frames", app.loader_frames.into()),
            ("frames", 2000u32.into()),
            ("milestones", Json::Arr(milestones)),
            ("readbacks", Json::Arr(app.checks)),
        ]);
        out.write("smoke.json", report.to_pretty().as_bytes())
            .map_err(DesktopError::Capture)?;
        eprintln!("hp2-native: loader smoke passed,2000 frames,language active");
    }
    Ok(())
}
impl Window {
    fn fail(&mut self, event_loop: &ActiveEventLoop, e: impl std::fmt::Display) {
        self.failure = Some(e.to_string());
        event_loop.exit();
    }
    fn reset(&mut self) -> Result<(), String> {
        if let Some(mut game) = self.game.take() {
            self.gfx = game.gfx.take();
            self.recording = game.input_recording.take();
            self.audio = game.audio;
        }
        self.audio.clear();
        self.session = Session::new(&self.cue, self.options.clone(), self.smoke.is_none())?;
        self.loader_frames = 0;
        self.held = Held::default();
        self.next = Instant::now();
        if let Some(recording) = &mut self.recording {
            recording.reset();
        }
        Ok(())
    }
    fn upload(gfx: &Gfx, picture: &Picture) -> Result<(), String> {
        match picture {
            Picture::Rgb5(_) => {
                gfx.presenter.upload(&Session::framebuffer(picture)?);
                Ok(())
            }
            Picture::Rgb24(bytes) => gfx.presenter.upload_rgb24(bytes),
        }
    }
    fn check(&mut self, label: &'static str, picture: &Picture) -> Result<(), String> {
        if self.smoke.is_none() || self.checked.contains(&label) {
            return Ok(());
        }
        let gfx = self.gfx.as_mut().ok_or("loader GPU missing")?;
        Self::upload(gfx, picture)?;
        let actual = gfx.presenter.read_back()?;
        if actual != picture.rgba8() {
            return Err(format!("loader {label} GPU/CPU display differs"));
        }
        self.checks.push(Json::obj([
            ("label", label.into()),
            ("width", picture.width().into()),
            ("height", 240u32.into()),
            ("sha256", sha256_hex(&actual).into()),
        ]));
        self.checked.push(label);
        Ok(())
    }
    fn draw(&mut self) -> Result<(), String> {
        let picture = self.session.picture(self.rule)?;
        let phase = self.session.loader.phase();
        if self.session.loader.movie_frame() == 30 {
            self.check("ea-30", &picture)?;
        }
        if phase == Phase::Legal {
            self.check("legal", &picture)?;
        }
        if phase == Phase::Exec {
            self.check("hogwarts", &picture)?;
        }
        let Some(gfx) = &mut self.gfx else {
            return Ok(());
        };
        Self::upload(gfx, &picture)?;
        let surface = match gfx.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                gfx.resize(gfx.window.inner_size());
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("loader surface validation".into());
            }
        };
        let view = surface.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(gfx.info.choice.render_format),
            ..Default::default()
        });
        let mut encoder =
            gfx.presenter
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("SLUS display"),
                });
        if let Some(viewport) =
            letterbox_size(gfx.config.width, gfx.config.height, picture.width(), 240)
        {
            gfx.presenter
                .draw(&mut encoder, &view, gfx.info.choice.render_format, viewport);
        }
        gfx.presenter.queue().submit([encoder.finish()]);
        gfx.window.pre_present_notify();
        gfx.presenter.queue().present(surface);
        Ok(())
    }
    fn handoff(&mut self) -> Result<(), String> {
        let game = self
            .session
            .game
            .take()
            .ok_or("US.GAM root missing at Exec")?;
        let mut app = build_app(
            &self.cue,
            self.rule,
            self.mode,
            self.effects,
            None,
            self.options.clone(),
            None,
            Some((
                game,
                std::mem::replace(
                    &mut self.audio,
                    super::super::audio::Output::open(crate::audio::Mode::Off),
                ),
            )),
        )
        .map_err(|e| e.to_string())?;
        app.gfx = self.gfx.take();
        // Exec replaces the guest program; physical keys and the device stream stay owned.
        app.held = std::mem::take(&mut self.held);
        app.input_recording = self.recording.take();
        app.redraw.request(app.gfx.as_ref(), Instant::now());
        app.next_frame_at = Some(Instant::now() + FRAME);
        self.game = Some(Box::new(app));
        Ok(())
    }
}
impl ApplicationHandler for Window {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(game) = &mut self.game {
            game.resumed(event_loop);
            return;
        }
        if self.gfx.is_none() {
            match create_gfx(
                event_loop,
                "Harry Potter 2 — native SLUS loader",
                &self.gpu_errors,
            ) {
                Ok(gfx) => {
                    gfx.window.request_redraw();
                    self.gfx = Some(gfx);
                }
                Err(e) => self.fail(event_loop, e),
            }
        }
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let WindowEvent::KeyboardInput {
            event: key,
            is_synthetic: false,
            ..
        } = &event
            && key.state == ElementState::Pressed
            && !key.repeat
            && key.physical_key == PhysicalKey::Code(KeyCode::KeyR)
        {
            if let Err(e) = self.reset() {
                self.fail(event_loop, e);
            }
            return;
        }
        if let Some(game) = &mut self.game {
            game.window_event(event_loop, id, event);
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput { event: key, .. } if is_escape(&key) => event_loop.exit(),
            WindowEvent::KeyboardInput { event: key, .. } => {
                if let PhysicalKey::Code(code) = key.physical_key {
                    self.held.set(code, key.state == ElementState::Pressed);
                }
            }
            WindowEvent::Focused(false) => self.held = Held::default(),
            WindowEvent::Resized(size) => {
                if let Some(gfx) = &mut self.gfx {
                    gfx.resize(size);
                    gfx.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.draw() {
                    self.fail(event_loop, e);
                }
            }
            _ => {}
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(game) = &mut self.game {
            game.about_to_wait(event_loop);
            if let Some(e) = &game.halted {
                self.failure = Some(e.clone());
                event_loop.exit();
                return;
            }
            if self.smoke.is_some() && self.loader_frames + game.frames >= 2000 {
                let language = game.scene.world.engine.word(0x7DBB8).ok() == Some(8);
                let picture = game
                    .scene
                    .render(self.rule)
                    .map(|f| Picture::Rgb5(f.words().to_vec()))
                    .map_err(|e| e.to_string());
                self.gfx = game.gfx.take();
                let result = picture.and_then(|picture| self.check("language", &picture));
                if let Err(e) = result {
                    self.fail(event_loop, e);
                }
                if !language {
                    self.fail(event_loop, "loader smoke did not reach language");
                }
                event_loop.exit();
            }
            return;
        }
        if self.gfx.is_none() {
            return;
        }
        let now = Instant::now();
        if now >= self.next {
            let pad = self.held.pad();
            if let Some(recording) = &mut self.recording {
                recording.step(pad);
            }
            match self.session.step(pad, 2) {
                Ok(pcm) => self.audio.push(&pcm),
                Err(e) => {
                    self.fail(event_loop, e);
                    return;
                }
            }
            self.loader_frames += 1;
            if self.session.game.is_some() {
                if let Err(e) = self.handoff() {
                    self.fail(event_loop, e);
                }
                return;
            }
            if let Some(gfx) = &self.gfx {
                gfx.window.request_redraw();
            }
            self.next = now + FRAME;
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next));
    }
}
