use flecs_ecs::core::World;
use flecs_ecs::core::flecs::Singleton;
use flecs_ecs::prelude::Builder;
use glam::UVec2;
use glfw::{Glfw, PWindow, WindowEvent};
use flecs_ecs::addons::Module;
use flecs_ecs::core::{Entity, WorldGet, query_builder::QueryBuilderImpl, utility::traits::IdOperations};
use flecs_ecs::macros::Component;
use flecs_ecs::core::flecs::system::System;

use crate::render::Canvas;
use crate::render::draw_context::DrawContext;
use crate::render::types::GpuColor;
use crate::{
    Render, RenderDepth, RenderOverlay, RenderPostProcess, RenderShadows, RenderTranslucent, Setup, Update, 
    app::{
        helper::{GameLoopCallbacks, game_loop},
        input::{Keyboard, Mouse},
        window::{Events, Window, WindowDescriptor, WindowMode, WindowSize}
    }, 
    error::GameError,
    math::TransformModule,
    plugin::{self, LoadPluginExt, XastPhase},
    render::{
        RenderDevice,
        error::RenderError,
    },
};

pub mod base;
pub mod helper;
pub mod input;
pub mod time;
pub mod window;

pub struct EcsPipelines {
    setup_pipeline: Entity,
    update_pipeline: Entity,
    shadow_pipeline: Entity,
    depth_pipeline: Entity,
    render_pipeline: Entity,
    translucent_pipeline: Entity,
    post_process_pipeline: Entity,
    overlay_pipeline: Entity,
}

impl EcsPipelines {
    pub fn new(world: &World) -> EcsPipelines {
        EcsPipelines {
            setup_pipeline: world.pipeline()
                .with(System)
                .with(Setup)
                .build()
                .id(),
            update_pipeline: world.pipeline()
                .with(System)
                .with(Update)
                .build()
                .id(),
            shadow_pipeline: world.pipeline()
                .with(System)
                .with(RenderShadows)
                .build()
                .id(),
            depth_pipeline: world.pipeline()
                .with(System)
                .with(RenderDepth)
                .build()
                .id(),
            render_pipeline: world.pipeline()
                .with(System)
                .with(Render)
                .build()
                .id(),
            translucent_pipeline: world.pipeline()
                .with(System)
                .with(RenderTranslucent)
                .build()
                .id(),
            post_process_pipeline: world.pipeline()
                .with(System)
                .with(RenderPostProcess)
                .build()
                .id(),
            overlay_pipeline: world.pipeline()
                .with(System)
                .with(RenderOverlay)
                .build()
                .id(),
        }
    }
}

/// Holds the `RenderDevice` _ONLY_ while the Render pipeline is running.
#[derive(Component, Default)]
pub struct RenderSlot {
    render_device: Option<RenderDevice>,
    canvas: Option<Canvas>,
    draw_context: Option<DrawContext>,
}

impl RenderSlot {
    pub fn parts(&self) -> (&RenderDevice, &DrawContext) {
        (
            self.render_device.as_ref().expect("RenderDevice is only available while the Setup or Render pipeline runs"),
            self.draw_context.as_ref().expect("DrawContext is only available while the Render pipeline runs"),
        )
    }

    pub fn parts_mut(&mut self) -> (&mut RenderDevice, &mut DrawContext) {
        (
            self.render_device.as_mut().expect("RenderDevice is only available while the Setup or Render pipeline runs"),
            self.draw_context.as_mut().expect("DrawContext is only available while the Render pipeline runs"),
        )
    }

    pub fn screen_parts_mut(&mut self) -> Option<(&mut RenderDevice, &mut Canvas, &mut DrawContext)> {
        self.acquire_canvas();
        zip3(self.render_device.as_mut(), self.canvas.as_mut(), self.draw_context.as_mut())
    }

    fn acquire_canvas(&mut self) {
        if self.canvas.is_some() {
            return;
        }
        let (Some(device), Some(ctx)) = (self.render_device.as_ref(), self.draw_context.as_mut()) else {
            return;
        };
        ctx.submit(device);
        let _zone = tracy_client::span!("Acquire canvas");
        match device.canvas() {
            Ok(canvas) => self.canvas = Some(canvas),
            Err(e) => log::error!("Cannot acquire canvas: {e}"),
        }
    }

    #[inline]
    pub fn device(&self) -> &RenderDevice {
        self.render_device.as_ref().expect("RenderDevice is only available while the Setup or Render pipeline runs")
    }

    #[inline]
    pub fn device_mut(&mut self) -> &mut RenderDevice {
        self.render_device.as_mut().expect("RenderDevice is only available while the Setup or Render pipeline runs")
    }

    #[inline]
    pub fn draw_ctx(&self) -> &DrawContext {
        self.draw_context.as_ref().expect("DrawContext is only available while the Render pipeline runs")
    }

    #[inline]
    pub fn draw_ctx_mut(&mut self) -> &mut DrawContext {
        self.draw_context.as_mut().expect("DrawContext is only available while the Render pipeline runs")
    }
}

#[derive(Component, Debug, Clone, Copy)]
pub struct ClearColor(pub GpuColor);

impl Default for ClearColor {
    fn default() -> Self {
        ClearColor(GpuColor::BLACK)
    }
}

/// Render-tagged systems report a failed frame here.
/// 
/// Drained by `XastGE::run` after the Render pipeline runs.
#[derive(Component, Default)]
pub struct RenderErrorSlot(pub Option<RenderError>);

pub struct GameState {
    pub world: World,
    pub render_device: Option<RenderDevice>,
    pub pipelines: EcsPipelines,
}

pub struct XastGE {
    world: World,
    render_device: RenderDevice,
    events: Events,
    glfw: Glfw,
    window: PWindow,
    pipelines: EcsPipelines,
}

impl XastGE {
    pub fn new(desc: WindowDescriptor) -> Result<XastGE, GameError> {
        let mut glfw = glfw::init(glfw::fail_on_errors)?;
        glfw.window_hint(glfw::WindowHint::ClientApi(glfw::ClientApiHint::NoApi));

        crate::profile::start();
        let world = World::new();
        let pipelines = EcsPipelines::new(&world);
        world.import::<TransformModule>();

        world.component::<DrawContext>().add_trait::<Singleton>();
        world.component::<Canvas>().add_trait::<Singleton>();

        world.component::<WindowSize>().add_trait::<Singleton>();
        world.set(WindowSize {
            width: desc.width as f32,
            height: desc.height as f32,
            is_changed: false,
        });

        world.component::<Window>().add_trait::<Singleton>();
        world.set(Window::default());

        world.component::<Keyboard>().add_trait::<Singleton>();
        world.set(Keyboard::default());

        world.component::<Mouse>().add_trait::<Singleton>();
        world.set(Mouse::default());

        world.component::<RenderSlot>().add_trait::<Singleton>();
        world.set(RenderSlot::default());

        world.component::<RenderErrorSlot>().add_trait::<Singleton>();
        world.set(RenderErrorSlot::default());

        world.component::<ClearColor>().add_trait::<Singleton>();
        world.set(ClearColor::default());

        let (mut window, events) = glfw.with_primary_monitor(|glfw, m| {
            let desktop = m.as_deref().and_then(|m| m.get_video_mode());
            let (width, height) = match (&desc.mode, desktop) {
                (WindowMode::FullscreenActual, Some(mode)) => {
                    glfw.window_hint(glfw::WindowHint::RefreshRate(Some(mode.refresh_rate)));
                    (mode.width, mode.height)
                }
                _ => (desc.width, desc.height),
            };
            glfw.create_window(
                width,
                height,
                desc.title,
                match desc.mode {
                    WindowMode::Windowed => glfw::WindowMode::Windowed,
                    WindowMode::Fullscreen | WindowMode::FullscreenActual => m.map_or(
                        glfw::WindowMode::Windowed,
                        |m| glfw::WindowMode::FullScreen(m),
                    ),
                },
            ).expect("Cannot create GLFW window")
        });

        let render_device = pollster::block_on(RenderDevice::new(&window))?;

        window.set_all_polling(true);
        window.set_cursor_mode(desc.cursor_mode);

        Ok(XastGE {
            world,
            render_device,
            events,
            glfw,
            window,
            pipelines,
        })
    }

    pub fn import_module<M: Module>(self) -> Self {
        self.world.import::<M>();
        self
    }

    pub fn load_plugin(self, name: &str) -> Result<Self, plugin::LoadPluginError> {
        self.world.load_plugin(name)?;
        Ok(self)
    }

    pub fn run(self) {
        let XastGE { 
            world, 
            render_device, 
            events, 
            glfw, 
            window, 
            pipelines,
        } = self;

        let mut game_state = GameState {
            world,
            render_device: Some(render_device),
            pipelines,
        };

        let device = game_state.render_device.take()
            .expect("RenderDevice is missing outside the Render pipeline");
        game_state.world.set(RenderSlot {
            render_device: Some(device),
            ..Default::default()
        });

        game_state.world.run_pipeline_time(game_state.pipelines.setup_pipeline, 0.0);
        // RenderSlot still holds the device here, same as during the native Setup pipeline.
        plugin::run_phase(&game_state.world, XastPhase::Setup, 0.0);

        let device = game_state.world
            .get::<&mut RenderSlot>(|slot| slot.render_device.take())
            .expect("Setup pipeline must not clear the RenderSlot singleton");
        game_state.render_device = Some(device);

        game_loop(
            glfw,
            events,
            window,
            game_state,
            240, 0.1,
            GameLoopCallbacks {
                update: |g| {
                    let _zone = tracy_client::span!("Update");
                    let dt = g.fixed_time_step() as f32;

                    let window = g.window.take().expect("window is missing outside the Update pipeline");
                    g.game.world.get::<&mut Window>(|w| w.install(window));

                    g.game.world.run_pipeline_time(g.game.pipelines.update_pipeline, dt);
                    plugin::run_phase(&g.game.world, XastPhase::Update, dt);

                    let window = g.game.world.get::<&mut Window>(|w| w.take());
                    g.window = Some(window);

                    // `next_frame` can run several fixed Update ticks per rendered frame;
                    // clear the flags here so each tick only observes once.
                    g.game.world.get::<(&mut Keyboard, &mut Mouse, &mut WindowSize)>(|(kb, mouse, size)| {
                        kb.clear_frame();
                        mouse.clear_frame();
                        size.is_changed = false;
                    });
                },
                render: |g| {
                    let device = g.game.render_device.take()
                        .expect("RenderDevice is missing outside the Render pipeline");

                    let mut draw_ctx = device.draw_ctx();
                    let clear = g.game.world.get::<&ClearColor>(|c| c.0);
                    draw_ctx.clear(device.scene_texture(), device.depth_texture(), clear);
                    draw_ctx.clear(device.velocity_texture(), device.depth_texture(), GpuColor::TRANSPARENT);

                    g.game.world.set(RenderSlot {
                        render_device: Some(device),
                        draw_context:  Some(draw_ctx),
                        canvas:        None,
                    });

                    {
                        let _zone = tracy_client::span!("Shadows");
                        g.game.world.run_pipeline_time(g.game.pipelines.shadow_pipeline, 0.0);
                    }
                    {
                        let _zone = tracy_client::span!("Depth");
                        g.game.world.run_pipeline_time(g.game.pipelines.depth_pipeline, 0.0);
                    }
                    {
                        let _zone = tracy_client::span!("Opaque");
                        g.game.world.run_pipeline_time(g.game.pipelines.render_pipeline, 0.0);
                    }
                    {
                        let _zone = tracy_client::span!("Plugins");
                        plugin::run_phase(&g.game.world, XastPhase::Render, 0.0);
                    }
                    {
                        let _zone = tracy_client::span!("Translucent");
                        g.game.world.run_pipeline_time(g.game.pipelines.translucent_pipeline, 0.0);
                    }
                    {
                        let _zone = tracy_client::span!("Post process");
                        g.game.world.run_pipeline_time(g.game.pipelines.post_process_pipeline, 0.0);
                    }
                    {
                        let _zone = tracy_client::span!("Overlay");
                        g.game.world.run_pipeline_time(g.game.pipelines.overlay_pipeline, 0.0);
                    }

                    let (device, draw_ctx, canvas) = g.game.world
                        .get::<&mut RenderSlot>(|slot| {
                            slot.acquire_canvas();
                            zip3(
                                slot.render_device.take(),
                                slot.draw_context.take(),
                                slot.canvas.take(),
                            )
                        })
                        .expect("Render pipeline must not clear the RenderSlot singleton");

                    draw_ctx.apply(canvas, &device);
                    tracy_client::frame_mark();

                    g.game.render_device = Some(device);

                    if let Some(err) = g.game.world.get::<&mut RenderErrorSlot>(|slot| slot.0.take()) {
                        match err {
                            RenderError::Lost => {
                                log::error!("The underlying surface has changed, and therefore the swap chain must be updated");
                                if let Some(device) = g.game.render_device.as_mut() {
                                    device.resize();
                                }
                            }
                            RenderError::OutOfMemory => {
                                log::error!("LOST surface, drop frame");
                            }
                            e => {
                                panic!("Dropped frame with error: {e}");
                            }
                        }
                    }
                },
                handler: |g, e| {
                    #[allow(clippy::single_match)]
                    match e {
                        WindowEvent::FramebufferSize(w, h) => {
                            if let Some(device) = g.game.render_device.as_mut() {
                                device.resize_with(UVec2::new(*w as u32, *h as u32));
                            }
                            g.game.world.get::<&mut WindowSize>(|wsize| {
                                wsize.width = *w as f32;
                                wsize.height = *h as f32;
                                wsize.is_changed = true;
                            });
                        }
                        // Other events
                        _ => {}
                    }

                    g.game.world.get::<(&mut Keyboard, &mut Mouse)>(|(kb, mouse)| {
                        kb.handle_event(e);
                        mouse.handle_event(e);
                    });

                    #[cfg(feature = "imgui")]
                    g.game.world.try_get::<&mut crate::ui::dev::ImguiLayer>(|layer| layer.handle_event(e));
                },
            },
        );
    }
}

fn zip3<A, B, C>(a: Option<A>, b: Option<B>, c: Option<C>) -> Option<(A, B, C)> {
    Some((a?, b?, c?))
}