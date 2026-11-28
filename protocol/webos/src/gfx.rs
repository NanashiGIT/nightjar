//! The window: an OpenGL ES 2 surface from LG's SDL, egui painted with egui_glow. The TV's
//! hardware video plane sits under the window, so a stream shows through wherever the window is
//! cleared to transparent.

use std::ffi::{CString, c_int};
use std::sync::Arc;
use std::time::Instant;

use egui::{Pos2, Rect, Vec2, ViewportId, ViewportInfo};

use crate::sdl::{self, GlContext, Sdl, Window};

/// Nightjar's screens are laid out on a 1920×1080 canvas, scaled to the window.
pub const CANVAS_HEIGHT: f32 = 1080.0;

pub struct Gfx {
    window: *mut Window,
    context: *mut GlContext,
    painter: egui_glow::Painter,
    pub egui: egui::Context,
    start: Instant,
}

impl Gfx {
    pub fn new(sdl: &Sdl) -> Result<Self, String> {
        // SAFETY: SDL calls on the main thread with valid arguments; returned handles are checked.
        unsafe {
            (sdl.gl_set_attribute)(sdl::GL_CONTEXT_PROFILE_MASK, sdl::GL_CONTEXT_PROFILE_ES);
            (sdl.gl_set_attribute)(sdl::GL_CONTEXT_MAJOR_VERSION, 2);
            (sdl.gl_set_attribute)(sdl::GL_CONTEXT_MINOR_VERSION, 0);
            (sdl.gl_set_attribute)(sdl::GL_RED_SIZE, 8);
            (sdl.gl_set_attribute)(sdl::GL_GREEN_SIZE, 8);
            (sdl.gl_set_attribute)(sdl::GL_BLUE_SIZE, 8);
            (sdl.gl_set_attribute)(sdl::GL_ALPHA_SIZE, 8);
            (sdl.gl_set_attribute)(sdl::GL_DOUBLEBUFFER, 1);
            let title = CString::new("Nightjar").unwrap_or_default();
            let window = (sdl.create_window)(
                title.as_ptr(),
                0,
                0,
                1920,
                1080,
                sdl::WINDOW_OPENGL | sdl::WINDOW_SHOWN | sdl::WINDOW_FULLSCREEN_DESKTOP,
            );
            if window.is_null() {
                return Err(format!("The window could not be created: {}", sdl.error()));
            }
            let context = (sdl.gl_create_context)(window);
            if context.is_null() {
                let e = sdl.error();
                (sdl.destroy_window)(window);
                return Err(format!("OpenGL ES could not start: {e}"));
            }
            (sdl.gl_make_current)(window, context);
            (sdl.gl_set_swap_interval)(1);
            let get = sdl.gl_get_proc_address;
            let gl = glow::Context::from_loader_function(|name| {
                let name = CString::new(name).unwrap_or_default();
                get(name.as_ptr()).cast_const()
            });
            let gl = Arc::new(gl);
            let painter = egui_glow::Painter::new(gl, "", None, false)
                .map_err(|e| format!("The interface could not start: {e}"))?;
            let egui = egui::Context::default();
            crate::ui::style(&egui);
            Ok(Self {
                window,
                context,
                painter,
                egui,
                start: Instant::now(),
            })
        }
    }

    fn drawable_size(&self, sdl: &Sdl) -> (u32, u32) {
        let (mut w, mut h): (c_int, c_int) = (0, 0);
        // SAFETY: a live window and two writable ints.
        unsafe { (sdl.gl_get_drawable_size)(self.window, &mut w, &mut h) };
        (w.max(1) as u32, h.max(1) as u32)
    }

    /// The window's size in the coordinates of SDL's pointer events.
    pub fn window_size(&self, sdl: &Sdl) -> (i32, i32) {
        let (mut w, mut h): (c_int, c_int) = (0, 0);
        // SAFETY: a live window and two writable ints.
        unsafe { (sdl.get_window_size)(self.window, &mut w, &mut h) };
        (w.max(1), h.max(1))
    }

    /// Draws one frame. `transparent` clears the window so the video plane shows through.
    pub fn frame(&mut self, sdl: &Sdl, transparent: bool, mut draw: impl FnMut(&mut egui::Ui)) {
        let (w, h) = self.drawable_size(sdl);
        let ppp = h as f32 / CANVAS_HEIGHT;
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(w as f32 / ppp, h as f32 / ppp),
            )),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: true,
            ..Default::default()
        };
        raw.viewports.insert(
            ViewportId::ROOT,
            ViewportInfo {
                native_pixels_per_point: Some(ppp),
                ..Default::default()
            },
        );
        let mut output = self.egui.run_ui(raw, |ui| draw(ui));
        let primitives = self
            .egui
            .tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
        let clear = if transparent {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            let c = crate::ui::BACKGROUND;
            [
                f32::from(c.r()) / 255.0,
                f32::from(c.g()) / 255.0,
                f32::from(c.b()) / 255.0,
                1.0,
            ]
        };
        self.painter.clear([w, h], clear);
        self.painter.paint_and_update_textures(
            [w, h],
            output.pixels_per_point,
            &primitives,
            &mut output.textures_delta,
        );
        // SAFETY: the window owns the current context.
        unsafe { (sdl.gl_swap_window)(self.window) };
    }

    pub fn destroy(&mut self, sdl: &Sdl) {
        self.painter.destroy();
        // SAFETY: handles created in `new`, released once at exit.
        unsafe {
            (sdl.gl_delete_context)(self.context);
            (sdl.destroy_window)(self.window);
        }
    }
}
