//! Nightjar for LG webOS TVs: a native app (installed in Developer Mode as an .ipk) that finds,
//! pairs with and streams from PCs running Sunshine or another Moonlight host, on the shared
//! `nightjar-core` engine. The TV's SDL2 gives the window and input, NDL DirectMedia decodes.

mod app;
mod extras;
mod gfx;
mod guests;
mod hosts;
mod input;
mod keyboard;
mod log;
mod media;
mod ndl;
mod opus;
mod pads;
mod paths;
mod power;
mod sdl;
mod settings;
mod stream;

/// The app id in `appinfo.json`; webOS also passes it to the process as `APPID`.
pub const APP_ID: &str = "com.butterpollo.nightjar";

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    logf!(
        "Nightjar {} for webOS starting, data in {}{}",
        nightjar_desktop_config::VERSION,
        paths::data_dir().display(),
        if paths::data_dir_persistent() { "" } else { " (lost when the TV restarts)" }
    );
    for refused in paths::data_dir_refused() {
        logf!("data folder not writable: {refused}");
    }
    logf!(
        "HOME={} APPID={}",
        std::env::var("HOME").unwrap_or_default(),
        std::env::var("APPID").unwrap_or_default()
    );
    let sdl = match sdl::Sdl::load() {
        Ok(sdl) => sdl,
        Err(e) => {
            logf!("{e}");
            return 1;
        }
    };
    // SDL-webOS hints: Nightjar handles Back and Exit itself, and the pointer hides after five
    // idle seconds. Keys that open another app stay with webOS (SDL_WEBOS_ACCESS_POLICY_
    // KEYACTION_LAUNCH_APP is left alone), so the remote's settings key shows the TV's settings
    // over a game too; on webOS 26 a controller's View button may then open LG's Gaming Portal.
    for (name, value) in [
        ("SDL_WEBOS_ACCESS_POLICY_KEYS_BACK", "true"),
        ("SDL_WEBOS_ACCESS_POLICY_KEYS_EXIT", "true"),
        ("SDL_WEBOS_CURSOR_SLEEP_TIME", "5000"),
        ("SDL_WEBOS_CURSOR_FREQUENCY", "60"),
        ("SDL_WEBOS_CURSOR_CALIBRATION_DISABLE", "true"),
        ("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1"),
        ("SDL_VIDEO_EGL_ALLOW_TRANSPARENCY", "1"),
    ] {
        sdl.hint(name, value);
    }
    // Each part of the start is logged on its own, so a slow one shows in nightjar.log: SDL-webOS
    // asks TV services for the panel, the app and the pointer and waits for each answer.
    // SAFETY: SDL_Init on the main thread before any other SDL call.
    if unsafe { (sdl.init)(sdl::INIT_VIDEO | sdl::INIT_EVENTS) } != 0 {
        logf!("SDL_Init failed: {}", sdl.error());
        return 1;
    }
    logf!("start: SDL video ready");
    // SAFETY: as above, after SDL_Init.
    if unsafe { (sdl.init_subsystem)(sdl::INIT_JOYSTICK | sdl::INIT_GAMECONTROLLER) } != 0 {
        logf!("controllers could not start: {}", sdl.error());
    }
    logf!("start: SDL controllers ready");
    // NDL starts once SDL's video is up and before the window, in moonlight-tv's order with this
    // same SDL-webOS: NDL drives the video plane through the SDL it links, and started before
    // SDL_Init it refuses every load later ("player is not loaded").
    let multichannel = match ndl::ndl().and_then(|n| {
        logf!("start: NDL library loaded");
        n.init(APP_ID).map(|()| n)
    }) {
        Ok(n) => n.multichannel(),
        Err(e) => {
            logf!("{e}");
            false
        }
    };
    let mut gfx = match gfx::Gfx::new(&sdl) {
        Ok(gfx) => gfx,
        Err(e) => {
            logf!("{e}");
            logf!(
                "On webOS 24 and later a failed window usually means Developer Mode's jail lost its settings after a firmware update: turn Developer Mode off, restart the TV and turn it on again."
            );
            // SAFETY: SDL was initialised above.
            unsafe { (sdl.quit)() };
            return 1;
        }
    };
    let (w, h) = gfx.window_size(&sdl);
    let (dw, dh) = gfx.pointer_area(&sdl);
    logf!("start: window {w}x{h}, drawing {dw}x{dh}");
    let mut app = match app::App::new(&sdl, multichannel, gfx.egui.clone()) {
        Ok(app) => app,
        Err(e) => {
            logf!("the PC list could not open: {e}");
            gfx.destroy(&sdl);
            // SAFETY: as above.
            unsafe { (sdl.quit)() };
            return 1;
        }
    };
    logf!("start: PC list open");
    let mut drawn = false;
    while !app.quit {
        if let Some(event) = sdl.wait(app.wait_ms()) {
            app.sdl_event(&event);
            while let Some(event) = sdl.poll() {
                app.sdl_event(&event);
            }
        }
        app.pump();
        if app.quit {
            break;
        }
        app.set_window(gfx.pointer_area(&sdl));
        if app.needs_frame() {
            let transparent = app.transparent();
            let events = app.take_input();
            let text_field = gfx.frame(&sdl, transparent, events, |ui| app.draw(ui));
            app.after_frame(text_field);
            if !drawn {
                drawn = true;
                logf!("start: first frame drawn");
            }
        }
    }
    logf!("exiting");
    app.shutdown();
    gfx.destroy(&sdl);
    // SAFETY: last SDL call.
    unsafe { (sdl.quit)() };
    0
}
