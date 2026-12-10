//! The UI canvas: every gump is laid out and drawn at the original 640x480
//! resolution, then pixel-doubled onto the window.
//!
//! The 1997 game drew its gumps into a 640x480 DirectDraw surface, so a
//! glyph's one-pixel stroke and a bevel's two-pixel edge grow with the
//! window as whole blocks. Laying the UI out at the window's resolution
//! instead (a `UiScale` of 2) rasterises the fonts at twice the size, which
//! keeps their strokes one window pixel thin. Here the UI camera renders
//! into an image exactly `SCREEN_H` (480) rows tall and as wide as the
//! window's aspect allows, and a second camera stretches that image over
//! the window with nearest sampling.

use bevy::asset::{embedded_asset, embedded_path, AssetPath};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ImageRenderTarget, RenderTarget};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, TextureFormat};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d, Material2dPlugin};
use bevy::window::PrimaryWindow;

use crate::gump::SCREEN_H;

/// The layer only the compositing camera sees.
const OVERLAY_LAYER: usize = 30;
/// A layer nothing is on, so the UI camera draws no sprites.
const UI_LAYER: usize = 29;

pub struct CanvasPlugin;

impl Plugin for CanvasPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/canvas.wgsl");
        app.add_plugins(Material2dPlugin::<CanvasMaterial>::default())
            .add_systems(Startup, setup)
            .add_systems(PostUpdate, fit);
    }
}

/// Draws the premultiplied canvas over the window (see `canvas.wgsl`).
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct CanvasMaterial {
    #[texture(0)]
    #[sampler(1)]
    canvas: Handle<Image>,
}

impl Material2d for CanvasMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(AssetPath::from_path_buf(embedded_path!("shaders/canvas.wgsl")).with_source("embedded"))
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

/// The canvas image and the quad that shows it.
#[derive(Resource)]
pub struct Canvas {
    pub image: Handle<Image>,
    quad: Entity,
    size: UVec2,
    window: Vec2,
}

fn canvas_width(win: &Window) -> u32 {
    let scale = (win.height() / SCREEN_H).max(0.25);
    ((win.width() / scale).round() as u32).max(1)
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<CanvasMaterial>>,
    window: Query<&Window, With<PrimaryWindow>>,
) {
    let (w, win_size) = match window.single() {
        Ok(win) => (canvas_width(win), win.size()),
        Err(_) => (640, Vec2::new(1280.0, 960.0)),
    };
    let size = UVec2::new(w, SCREEN_H as u32);
    let image = images.add(Image::new_target_texture(size.x, size.y, TextureFormat::Bgra8UnormSrgb, None));
    commands.spawn((
        Camera2d,
        Camera { order: 1, clear_color: ClearColorConfig::Custom(Color::NONE), ..default() },
        RenderTarget::Image(ImageRenderTarget { handle: image.clone(), scale_factor: 1.0 }),
        Msaa::Off,
        IsDefaultUiCamera,
        RenderLayers::layer(UI_LAYER),
    ));
    commands.spawn((
        Camera2d,
        Camera { order: 2, clear_color: ClearColorConfig::None, ..default() },
        RenderLayers::layer(OVERLAY_LAYER),
    ));
    let quad = commands
        .spawn((
            Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
            MeshMaterial2d(materials.add(CanvasMaterial { canvas: image.clone() })),
            Transform::from_scale(win_size.extend(1.0)),
            RenderLayers::layer(OVERLAY_LAYER),
        ))
        .id();
    commands.insert_resource(Canvas { image, quad, size, window: win_size });
}

/// Keeps the canvas 480 rows tall and the quad covering the window.
fn fit(
    mut canvas: ResMut<Canvas>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<CanvasMaterial>>,
    mut targets: Query<&mut RenderTarget>,
    quads: Query<&MeshMaterial2d<CanvasMaterial>>,
    mut transforms: Query<&mut Transform>,
    window: Query<&Window, With<PrimaryWindow>>,
) {
    let Ok(win) = window.single() else { return };
    let size = UVec2::new(canvas_width(win), SCREEN_H as u32);
    if size != canvas.size {
        canvas.size = size;
        // A render target cannot be resized in place: the camera and the
        // material would keep drawing to and sampling the old texture, and
        // the screen would stay on the last frame drawn into it. Make a new
        // image and point both at it.
        let old = canvas.image.clone();
        let image = images.add(Image::new_target_texture(size.x, size.y, TextureFormat::Bgra8UnormSrgb, None));
        for mut target in &mut targets {
            if let RenderTarget::Image(t) = &mut *target {
                if t.handle == old {
                    t.handle = image.clone();
                }
            }
        }
        if let Ok(m) = quads.get(canvas.quad) {
            if let Some(mut material) = materials.get_mut(&m.0) {
                material.canvas = image.clone();
            }
        }
        images.remove(&old);
        canvas.image = image;
    }
    if win.size() != canvas.window {
        canvas.window = win.size();
        if let Ok(mut t) = transforms.get_mut(canvas.quad) {
            t.scale = win.size().extend(1.0);
        }
    }
}
