//! The TV app's state: which screen shows, what has focus, the running stream, and what the
//! worker threads reported. SDL events and worker [`Event`]s change it on the main thread; `draw`
//! paints it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use egui::{Rect, pos2, vec2};
use nightjar_core::session::Interrupt;
use nightjar_policy::http::{App as HostApp, ServerInfo};

use crate::hosts::{Hosts, Pc};
use crate::input::{self, Nav, Pads};
use crate::sdl::{self, Event as SdlEvent, Sdl};
use crate::settings::{self, Codec, Settings};
use crate::stream::{self, Running};
use crate::ui::{self, DialogView, Icon, Row, Tile};
use crate::logf;

/// What worker threads report to the main thread.
pub enum Event {
    HostsChanged,
    Added { result: Result<String, String> },
    Paired { uuid: String, result: Result<(), String> },
    Apps { uuid: String, result: Result<(Vec<HostApp>, ServerInfo), String> },
    Cover { uuid: String, app_id: i32, image: egui::ColorImage },
    Quit { uuid: String, result: Result<(), String> },
    Woke { result: Result<(), String> },
    Stage(String),
    StreamStarted(Box<Running>),
    StreamFailed(String),
    StreamEnded { message: String },
    Rumble { controller: u16, low: u16, high: u16 },
    ConnectionPoor(bool),
}

#[derive(Clone)]
enum Action {
    Close,
    Pair(String),
    Wake(String),
    Refresh(String),
    Remove(String),
    Launch(String, HostApp),
    QuitGame(String),
    CancelPairing,
    ExitApp,
    StreamDisconnect,
    StreamQuit,
    ToggleStats,
    SendEscape,
}

struct Dialog {
    title: String,
    body: String,
    big: Option<String>,
    buttons: Vec<(String, Action)>,
    focus: usize,
    /// What Back does.
    back: Action,
}

impl Dialog {
    fn message(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            big: None,
            buttons: vec![("OK".into(), Action::Close)],
            focus: 0,
            back: Action::Close,
        }
    }
}

/// What the pointer is over: a tile, a keypad key, a settings row or a dialog button.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Item(usize),
    Button(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Pcs,
    AddPc,
    Apps,
    Settings,
    Connecting,
    Streaming,
}

enum AppsState {
    Loading,
    Ready,
    Failed(String),
}

const KEYS: [&str; 14] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", ".", "0", "Delete", "Cancel", "Add PC",
];
const KEY_COLUMNS: usize = 3;
const PC_COLUMNS: usize = 4;
/// Game covers stand upright, six to a row.
const APP_COLUMNS: usize = 6;
const PC_TILE_RATIO: f32 = 0.66;
const COVER_RATIO: f32 = 4.0 / 3.0;
const SETTING_ROWS: usize = 7;

struct StatsSample {
    at: Instant,
    received: u64,
    decoded: u64,
}

pub struct App<'a> {
    sdl: &'a Sdl,
    hosts: Hosts,
    settings: Settings,
    multichannel: bool,
    pads: Pads,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    screen: Screen,
    pcs: Vec<Pc>,
    pc_focus: usize,
    address: String,
    key_focus: usize,
    apps_uuid: String,
    apps_name: String,
    apps: Vec<HostApp>,
    apps_state: AppsState,
    app_focus: usize,
    running_game: i32,
    settings_focus: usize,
    connecting_title: String,
    stage: String,
    interrupt: Option<Interrupt>,
    running: Option<Running>,
    poor: bool,
    stats_lines: Vec<String>,
    stats_sample: Option<StatsSample>,
    dialog: Option<Dialog>,
    toast: Option<(String, Instant)>,
    pairing_uuid: Option<String>,
    window: (i32, i32),
    /// Input events logged so far (the first ones show how the remote's keys arrive).
    events_logged: u32,
    /// The game covers loaded so far, by PC and app id.
    covers: HashMap<(String, i32), egui::TextureHandle>,
    egui: egui::Context,
    /// What the last frame drew where, for the Magic Remote's pointer (canvas coordinates).
    hits: RefCell<Vec<(Rect, Hit)>>,
    pub quit: bool,
    dirty: bool,
    last_overlay_draw: Instant,
}

impl<'a> App<'a> {
    pub fn new(sdl: &'a Sdl, multichannel: bool, egui: egui::Context) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let hosts = Hosts::open(tx.clone())?;
        let mut settings = Settings::load();
        if settings.surround && !multichannel {
            settings.surround = false;
        }
        let pcs = hosts.pcs();
        Ok(Self {
            sdl,
            hosts,
            settings,
            multichannel,
            pads: Pads::default(),
            tx,
            rx,
            screen: Screen::Pcs,
            pcs,
            pc_focus: 0,
            address: String::new(),
            key_focus: 0,
            apps_uuid: String::new(),
            apps_name: String::new(),
            apps: Vec::new(),
            apps_state: AppsState::Loading,
            app_focus: 0,
            running_game: 0,
            settings_focus: 0,
            connecting_title: String::new(),
            stage: String::new(),
            interrupt: None,
            running: None,
            poor: false,
            stats_lines: Vec::new(),
            stats_sample: None,
            dialog: None,
            toast: None,
            pairing_uuid: None,
            window: (1920, 1080),
            events_logged: 0,
            covers: HashMap::new(),
            egui,
            hits: RefCell::new(Vec::new()),
            quit: false,
            dirty: true,
            last_overlay_draw: Instant::now(),
        })
    }

    /// The window's size, for the pointer's position on the PC's screen.
    pub fn set_window(&mut self, size: (i32, i32)) {
        self.window = size;
    }

    fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
        self.dirty = true;
    }

    fn streaming_input(&self) -> bool {
        self.screen == Screen::Streaming && self.dialog.is_none() && self.running.is_some()
    }

    // ---------------------------------------------------------------- SDL input

    /// Records an input event in the log (the first 300), to see how the TV delivers its keys.
    fn trace(&mut self, text: String) {
        if self.events_logged < 300 {
            self.events_logged += 1;
            logf!("input: {text}");
        }
    }

    fn trace_event(&mut self, e: &SdlEvent) {
        let kind = e.kind();
        let text = match kind {
            // Pointer and stick motion would drown everything else.
            sdl::MOUSEMOTION | sdl::CONTROLLERAXISMOTION | 0x600 | 0x7F00 => return,
            sdl::KEYDOWN | sdl::KEYUP => {
                let k = e.key();
                format!(
                    "key {} sc={} kc=0x{:x}",
                    if kind == sdl::KEYDOWN { "down" } else { "up" },
                    k.scancode,
                    k.keycode
                )
            }
            sdl::MOUSEBUTTONDOWN => {
                let (b, x, y) = e.mouse_button();
                format!("click b{b} at {x},{y}")
            }
            sdl::MOUSEBUTTONUP => return,
            sdl::CONTROLLERBUTTONDOWN => format!("pad button {}", e.controller_button()),
            sdl::CONTROLLERBUTTONUP => return,
            sdl::WINDOWEVENT => format!("window {}", e.window_event()),
            other => format!("event 0x{other:x}"),
        };
        self.trace(text);
    }

    /// The window position of a pointer event on Nightjar's 1920×1080 canvas.
    fn canvas_point(&self, x: i32, y: i32) -> egui::Pos2 {
        let scale = crate::gfx::CANVAS_HEIGHT / self.window.1.max(1) as f32;
        pos2(x as f32 * scale, y as f32 * scale)
    }

    fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        let at = self.canvas_point(x, y);
        let hits = self.hits.borrow();
        let wanted_button = self.dialog.is_some();
        hits.iter()
            .rev()
            .find(|(rect, hit)| rect.contains(at) && matches!(hit, Hit::Button(_)) == wanted_button)
            .map(|(_, hit)| *hit)
    }

    /// Moves the focus to what the pointer is over.
    fn focus_hit(&mut self, hit: Hit) {
        match hit {
            Hit::Button(i) => {
                if let Some(d) = self.dialog.as_mut() {
                    d.focus = i;
                }
            }
            Hit::Item(i) => match self.screen {
                Screen::Pcs => self.pc_focus = i,
                Screen::Apps => self.app_focus = i,
                Screen::AddPc => self.key_focus = i,
                Screen::Settings => self.settings_focus = i,
                _ => {}
            },
        }
        self.dirty = true;
    }

    pub fn sdl_event(&mut self, e: &SdlEvent) {
        self.trace_event(e);
        match e.kind() {
            sdl::QUIT | sdl::APP_TERMINATING => self.quit = true,
            sdl::APP_WILL_ENTER_BACKGROUND => self.went_to_background(),
            sdl::APP_DID_ENTER_FOREGROUND => {
                self.dirty = true;
                for pc in &self.pcs {
                    self.hosts.refresh(&pc.uuid);
                }
            }
            sdl::WINDOWEVENT => match e.window_event() {
                sdl::WINDOWEVENT_HIDDEN | sdl::WINDOWEVENT_MINIMIZED => self.went_to_background(),
                sdl::WINDOWEVENT_CLOSE => self.quit = true,
                sdl::WINDOWEVENT_SIZE_CHANGED => {
                    let (w, h) = e.window_size();
                    if w > 0 && h > 0 {
                        self.window = (w, h);
                    }
                    self.dirty = true;
                }
                _ => self.dirty = true,
            },
            sdl::KEYDOWN | sdl::KEYUP => self.key(e.kind() == sdl::KEYDOWN, e.key()),
            sdl::MOUSEMOTION => {
                let (x, y, _, _) = e.motion();
                if self.streaming_input() {
                    let (w, h) = self.window;
                    self.with_input(|q| {
                        let _ = q.send_mouse_position(x as i16, y as i16, w as i16, h as i16);
                    });
                } else if let Some(hit) = self.hit_at(x, y) {
                    self.focus_hit(hit);
                }
            }
            sdl::MOUSEBUTTONDOWN | sdl::MOUSEBUTTONUP => {
                let down = e.kind() == sdl::MOUSEBUTTONDOWN;
                let (b, x, y) = e.mouse_button();
                if self.streaming_input() {
                    let (w, h) = self.window;
                    if let Some(button) = input::mouse_button_for(b) {
                        self.with_input(|q| {
                            let _ = q.send_mouse_position(x as i16, y as i16, w as i16, h as i16);
                            let _ = q.send_mouse_button(button, down);
                        });
                    }
                } else if down && b == 1 {
                    // The Magic Remote's OK while its pointer shows: act on what it points at.
                    if let Some(hit) = self.hit_at(x, y) {
                        self.focus_hit(hit);
                        self.nav(Nav::Ok);
                    }
                }
            }
            sdl::MOUSEWHEEL => {
                let (_, y) = e.wheel();
                if self.streaming_input() {
                    self.with_input(|q| {
                        let _ = q.send_scroll(y.clamp(-127, 127) as i8);
                    });
                } else if y > 0 {
                    self.nav(Nav::Up);
                } else if y < 0 {
                    self.nav(Nav::Down);
                }
            }
            sdl::CONTROLLERDEVICEADDED => {
                if let Some((name, instance_id)) = self.pads.added(self.sdl, e.controller_which()) {
                    self.toast(format!("Controller connected: {name}"));
                    if let Some(running) = &self.running {
                        let pads = &mut self.pads;
                        running.session.input(|q| pads.announce(q, instance_id));
                    }
                }
            }
            sdl::CONTROLLERDEVICEREMOVED => {
                if let Some(number) = self.pads.removed(self.sdl, e.controller_which()) {
                    self.toast("Controller disconnected");
                    if let Some(running) = &self.running {
                        let pads = &self.pads;
                        running.session.input(|q| pads.send_removed(q, number));
                    }
                }
            }
            sdl::CONTROLLERBUTTONDOWN | sdl::CONTROLLERBUTTONUP => {
                let down = e.kind() == sdl::CONTROLLERBUTTONDOWN;
                let which = e.controller_which();
                let button = e.controller_button();
                if self.streaming_input() {
                    let mut menu = false;
                    if let Some(running) = &self.running {
                        let pads = &mut self.pads;
                        menu = running.session.input(|q| pads.button(q, which, button, down));
                    }
                    if menu {
                        self.open_stream_menu();
                    }
                } else if down && let Some(nav) = input::nav_for_button(button) {
                    self.nav(nav);
                }
            }
            sdl::CONTROLLERAXISMOTION => {
                let which = e.controller_which();
                let (axis, value) = e.controller_axis();
                if self.streaming_input() {
                    if let Some(running) = &self.running {
                        let pads = &mut self.pads;
                        running.session.input(|q| pads.axis(q, which, axis, value));
                    }
                } else if let Some(nav) = self.pads.stick_nav(which, axis, value) {
                    self.nav(nav);
                }
            }
            _ => {}
        }
    }

    fn with_input(&self, f: impl FnOnce(&mut nightjar_core::input::InputQueue)) {
        if let Some(running) = &self.running {
            running.session.input(f);
        }
    }

    fn key(&mut self, down: bool, key: sdl::Key) {
        if self.streaming_input() {
            if input::is_back_key(&key) || input::is_exit_key(&key) {
                // A held Back repeats; only its first press opens the menu.
                if down && !key.repeat {
                    self.open_stream_menu();
                }
                return;
            }
            if let Some(vk) = input::virtual_key_for(&key) {
                let modifiers = input::modifiers(key.modifiers);
                self.with_input(|q| {
                    let _ = q.send_keyboard(0x8000 | vk, down, modifiers, 0);
                });
            }
            return;
        }
        // Held arrows repeat to move on; a held Back must not close what its first press opened.
        if !down || (key.repeat && (input::is_back_key(&key) || input::is_exit_key(&key))) {
            return;
        }
        if self.screen == Screen::AddPc && self.dialog.is_none() {
            let k = key.keycode;
            let typed = match k {
                0x61..=0x7A => Some((k as u8) as char),
                0x2D => Some('-'),
                _ => None,
            };
            if let Some(c) = typed {
                if self.address.len() < 64 {
                    self.address.push(c);
                    self.dirty = true;
                }
                return;
            }
        }
        match input::nav_for_key(&key) {
            Some(nav) => {
                if matches!(nav, Nav::Up | Nav::Down | Nav::Left | Nav::Right) {
                    self.sdl.hide_pointer();
                }
                self.nav(nav);
            }
            None => {}
        }
    }

    // ---------------------------------------------------------------- navigation

    fn nav(&mut self, nav: Nav) {
        self.dirty = true;
        if let Some(dialog) = self.dialog.as_mut() {
            match nav {
                Nav::Left | Nav::Up => dialog.focus = dialog.focus.saturating_sub(1),
                Nav::Right | Nav::Down => {
                    dialog.focus = (dialog.focus + 1).min(dialog.buttons.len().saturating_sub(1));
                }
                Nav::Ok => {
                    let action = dialog
                        .buttons
                        .get(dialog.focus)
                        .map_or(Action::Close, |(_, a)| a.clone());
                    self.dialog = None;
                    self.act(action);
                }
                Nav::Back => {
                    let action = dialog.back.clone();
                    self.dialog = None;
                    self.act(action);
                }
                _ => {}
            }
            return;
        }
        match self.screen {
            Screen::Pcs => self.nav_pcs(nav),
            Screen::AddPc => self.nav_add(nav),
            Screen::Apps => self.nav_apps(nav),
            Screen::Settings => self.nav_settings(nav),
            Screen::Connecting => {
                if nav == Nav::Back {
                    if let Some(interrupt) = self.interrupt.take() {
                        interrupt.interrupt();
                    }
                    self.screen = Screen::Apps;
                    self.toast("Cancelled.");
                }
            }
            Screen::Streaming => {
                if nav == Nav::Back || nav == Nav::Menu {
                    self.open_stream_menu();
                }
            }
        }
    }

    fn grid_move(focus: usize, len: usize, columns: usize, nav: Nav) -> usize {
        if len == 0 {
            return 0;
        }
        let f = match nav {
            Nav::Left => focus.saturating_sub(1),
            Nav::Right => focus + 1,
            Nav::Up => focus.saturating_sub(columns),
            Nav::Down => {
                if focus + columns < len {
                    focus + columns
                } else if focus / columns < (len - 1) / columns {
                    len - 1
                } else {
                    focus
                }
            }
            _ => focus,
        };
        f.min(len - 1)
    }

    fn nav_pcs(&mut self, nav: Nav) {
        let len = self.pcs.len() + 2;
        match nav {
            Nav::Ok => {
                if self.pc_focus < self.pcs.len() {
                    let pc = self.pcs[self.pc_focus].clone();
                    self.open_pc(&pc);
                } else if self.pc_focus == self.pcs.len() {
                    self.address.clear();
                    self.key_focus = 0;
                    self.screen = Screen::AddPc;
                } else {
                    self.settings_focus = 0;
                    self.screen = Screen::Settings;
                }
            }
            Nav::Menu => {
                if let Some(pc) = self.pcs.get(self.pc_focus).cloned() {
                    self.pc_menu(&pc);
                }
            }
            Nav::Back => {
                self.dialog = Some(Dialog {
                    title: "Exit Nightjar?".into(),
                    body: String::new(),
                    big: None,
                    buttons: vec![
                        ("Exit".into(), Action::ExitApp),
                        ("Cancel".into(), Action::Close),
                    ],
                    focus: 1,
                    back: Action::Close,
                });
            }
            _ => self.pc_focus = Self::grid_move(self.pc_focus, len, PC_COLUMNS, nav),
        }
    }

    fn open_pc(&mut self, pc: &Pc) {
        if pc.online == Some(false) {
            self.pc_menu(pc);
            return;
        }
        if !pc.paired {
            let pin = nightjar_core::hosts::pairing::random_pin();
            self.pairing_uuid = Some(pc.uuid.clone());
            self.hosts.pair(&pc.uuid, pin.clone());
            self.dialog = Some(Dialog {
                title: format!("Pair with {}", pc.name),
                body: format!(
                    "On the PC, open the host's web page (for Sunshine: https://{}:47990, then PIN) and enter this PIN.",
                    pc.address
                ),
                big: Some(pin),
                buttons: vec![("Cancel".into(), Action::CancelPairing)],
                focus: 0,
                back: Action::CancelPairing,
            });
            return;
        }
        self.open_apps(pc);
    }

    fn pc_menu(&mut self, pc: &Pc) {
        let mut buttons = Vec::new();
        if pc.online == Some(false) && pc.can_wake {
            buttons.push(("Wake PC".to_owned(), Action::Wake(pc.uuid.clone())));
        }
        if pc.online != Some(false) && !pc.paired {
            buttons.push(("Pair".to_owned(), Action::Pair(pc.uuid.clone())));
        }
        buttons.push(("Check again".into(), Action::Refresh(pc.uuid.clone())));
        buttons.push(("Remove".into(), Action::Remove(pc.uuid.clone())));
        buttons.push(("Close".into(), Action::Close));
        let body = match pc.online {
            Some(false) => format!(
                "Nightjar can't reach this PC at {}. Make sure it is on and its host (Sunshine or another Moonlight host) runs.",
                pc.address
            ),
            _ => format!("Address: {}", pc.address),
        };
        self.dialog = Some(Dialog {
            title: pc.name.clone(),
            body,
            big: None,
            buttons,
            focus: 0,
            back: Action::Close,
        });
    }

    fn open_apps(&mut self, pc: &Pc) {
        self.apps_uuid = pc.uuid.clone();
        self.apps_name = pc.name.clone();
        self.apps.clear();
        self.app_focus = 0;
        self.running_game = pc.running_game;
        self.apps_state = AppsState::Loading;
        self.screen = Screen::Apps;
        self.hosts.load_apps(&pc.uuid);
    }

    fn reload_apps(&mut self) {
        if !self.apps_uuid.is_empty() {
            self.apps_state = AppsState::Loading;
            self.hosts.load_apps(&self.apps_uuid.clone());
        }
    }

    fn nav_add(&mut self, nav: Nav) {
        match nav {
            Nav::Digit(d) => self.type_char(char::from(b'0' + d)),
            Nav::Dot => self.type_char('.'),
            Nav::Delete => {
                self.address.pop();
            }
            Nav::Back => self.screen = Screen::Pcs,
            Nav::Ok => match KEYS[self.key_focus] {
                "Delete" => {
                    self.address.pop();
                }
                "Cancel" => self.screen = Screen::Pcs,
                "Add PC" => {
                    let address = self.address.trim().to_owned();
                    if address.is_empty() {
                        self.toast("Type the PC's address first.");
                    } else {
                        self.hosts.add_manual(address.clone());
                        self.screen = Screen::Pcs;
                        self.toast(format!("Looking for a PC at {address}…"));
                    }
                }
                key => {
                    if let Some(c) = key.chars().next() {
                        self.type_char(c);
                    }
                }
            },
            Nav::Menu => {}
            _ => self.key_focus = Self::grid_move(self.key_focus, KEYS.len(), KEY_COLUMNS, nav),
        }
    }

    fn type_char(&mut self, c: char) {
        if self.address.len() < 64 {
            self.address.push(c);
        }
    }

    fn nav_apps(&mut self, nav: Nav) {
        match nav {
            Nav::Back => {
                self.screen = Screen::Pcs;
                self.apps_uuid.clear();
            }
            Nav::Ok => {
                if let AppsState::Failed(_) = self.apps_state {
                    self.reload_apps();
                    return;
                }
                let Some(app) = self.apps.get(self.app_focus).cloned() else {
                    return;
                };
                let uuid = self.apps_uuid.clone();
                if self.running_game != 0 && self.running_game != app.id {
                    let running = self
                        .apps
                        .iter()
                        .find(|a| a.id == self.running_game)
                        .map_or_else(|| "the running game".to_owned(), |a| a.name.clone());
                    self.dialog = Some(Dialog {
                        title: format!("Start {}?", app.name),
                        body: format!("{running} is running on the PC. Starting {} closes it; unsaved progress is lost.", app.name),
                        big: None,
                        buttons: vec![
                            ("Quit and start".into(), Action::Launch(uuid, app)),
                            ("Cancel".into(), Action::Close),
                        ],
                        focus: 1,
                        back: Action::Close,
                    });
                } else {
                    self.launch(uuid, app);
                }
            }
            Nav::Menu => {
                let Some(app) = self.apps.get(self.app_focus).cloned() else {
                    return;
                };
                let uuid = self.apps_uuid.clone();
                let running = app.id == self.running_game;
                let mut buttons = vec![(
                    if running { "Resume" } else { "Start" }.to_owned(),
                    Action::Launch(uuid.clone(), app.clone()),
                )];
                if self.running_game != 0 {
                    buttons.push(("Quit running game".into(), Action::QuitGame(uuid)));
                }
                buttons.push(("Close".into(), Action::Close));
                self.dialog = Some(Dialog {
                    title: app.name.clone(),
                    body: if running {
                        "Running on the PC.".into()
                    } else {
                        String::new()
                    },
                    big: None,
                    buttons,
                    focus: 0,
                    back: Action::Close,
                });
            }
            _ => self.app_focus = Self::grid_move(self.app_focus, self.apps.len(), APP_COLUMNS, nav),
        }
    }

    fn nav_settings(&mut self, nav: Nav) {
        let step = match nav {
            Nav::Left => -1,
            Nav::Right | Nav::Ok => 1,
            Nav::Up => {
                self.settings_focus = self.settings_focus.saturating_sub(1);
                return;
            }
            Nav::Down => {
                self.settings_focus = (self.settings_focus + 1).min(SETTING_ROWS - 1);
                return;
            }
            Nav::Back => {
                self.settings.save();
                self.screen = Screen::Pcs;
                return;
            }
            _ => return,
        };
        let s = &mut self.settings;
        match self.settings_focus {
            0 => s.height = settings::cycle(&settings::HEIGHTS, s.height, step),
            1 => s.fps = settings::cycle(&settings::RATES, s.fps, step),
            2 => s.bitrate_kbps = settings::cycle(&settings::BITRATES_KBPS, s.bitrate_kbps, step),
            3 => {
                let all = [Codec::Auto, Codec::Hevc, Codec::H264];
                let at = all.iter().position(|c| *c == s.codec).unwrap_or(0) as i32;
                s.codec = all[(at + step).rem_euclid(3) as usize];
            }
            4 => s.hdr = !s.hdr,
            5 => {
                if self.multichannel {
                    s.surround = !s.surround;
                } else {
                    self.toast("This TV's NDL output plays stereo only.");
                }
            }
            6 => s.statistics = !s.statistics,
            _ => {}
        }
    }

    // ---------------------------------------------------------------- actions

    fn act(&mut self, action: Action) {
        self.dirty = true;
        match action {
            Action::Close => {}
            Action::Pair(uuid) => {
                if let Some(pc) = self.pcs.iter().find(|p| p.uuid == uuid).cloned() {
                    self.open_pc(&Pc {
                        online: Some(true),
                        ..pc
                    });
                }
            }
            Action::Wake(uuid) => {
                self.hosts.wake(&uuid);
                self.toast("Wake-on-LAN sent. The PC can take a minute to come online.");
            }
            Action::Refresh(uuid) => {
                self.hosts.refresh(&uuid);
                self.toast("Checking the PC…");
            }
            Action::Remove(uuid) => {
                self.hosts.remove(&uuid);
                self.pc_focus = 0;
            }
            Action::Launch(uuid, app) => self.launch(uuid, app),
            Action::QuitGame(uuid) => {
                self.hosts.quit_app(&uuid);
                self.toast("Closing the game on the PC…");
            }
            Action::CancelPairing => self.pairing_uuid = None,
            Action::ExitApp => self.quit = true,
            Action::StreamDisconnect => self.end_stream(false, None),
            Action::StreamQuit => self.end_stream(true, None),
            Action::ToggleStats => {
                self.settings.statistics = !self.settings.statistics;
                self.settings.save();
            }
            Action::SendEscape => self.with_input(|q| {
                let _ = q.send_keyboard(0x801B, true, 0, 0);
                let _ = q.send_keyboard(0x801B, false, 0, 0);
            }),
        }
    }

    fn launch(&mut self, uuid: String, app: HostApp) {
        let Some(address) = self.hosts.address(&uuid) else {
            self.dialog = Some(Dialog::message("Can't start", "This PC is no longer known."));
            return;
        };
        let interrupt = Interrupt::default();
        self.interrupt = Some(interrupt.clone());
        self.connecting_title = format!("Starting {}", app.name);
        self.stage = "Contacting the PC…".into();
        self.screen = Screen::Connecting;
        let mut settings = self.settings.clone();
        settings.surround &= self.multichannel;
        let request = stream::Request {
            uuid: uuid.clone(),
            address,
            app,
            settings,
            gamepad_mask: self.pads.mask().max(1),
        };
        stream::start(self.hosts.client(&uuid), request, self.tx.clone(), interrupt);
    }

    fn open_stream_menu(&mut self) {
        if self.running.is_none() {
            return;
        }
        let stats = if self.settings.statistics {
            "Hide statistics"
        } else {
            "Show statistics"
        };
        self.dialog = Some(Dialog {
            title: self
                .running
                .as_ref()
                .map_or_else(String::new, |r| r.app_name.clone()),
            body: "The game keeps running on the PC when you disconnect.".into(),
            big: None,
            buttons: vec![
                ("Back to game".into(), Action::Close),
                ("Disconnect".into(), Action::StreamDisconnect),
                ("Quit game".into(), Action::StreamQuit),
                (stats.into(), Action::ToggleStats),
                ("Send Esc".into(), Action::SendEscape),
            ],
            focus: 0,
            back: Action::Close,
        });
        self.dirty = true;
    }

    /// Ends the stream; `quit` also closes the game. `message` explains why, if it wasn't asked.
    fn end_stream(&mut self, quit: bool, message: Option<String>) {
        let Some(running) = self.running.take() else {
            return;
        };
        let client = if quit {
            self.hosts.client(&running.uuid).ok()
        } else {
            None
        };
        stream::stop(running, client);
        self.poor = false;
        self.stats_sample = None;
        self.screen = Screen::Apps;
        if let Some(message) = message {
            self.dialog = Some(Dialog::message("Stream ended", message));
        }
        // Give the PC a moment to see the session end before asking what runs.
        self.reload_apps();
    }

    fn went_to_background(&mut self) {
        if self.running.is_some() {
            logf!("went to the background: stopping the stream, the game keeps running");
            self.end_stream(
                false,
                Some("The stream stopped when Nightjar went to the background. The game is still running on the PC: choose it to continue.".into()),
            );
        }
        if let Some(interrupt) = self.interrupt.take() {
            interrupt.interrupt();
            if self.screen == Screen::Connecting {
                self.screen = Screen::Apps;
            }
        }
    }

    // ---------------------------------------------------------------- worker events

    pub fn pump(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            self.dirty = true;
            self.on_event(event);
        }
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(4))
        {
            self.toast = None;
            self.dirty = true;
        }
        if self.running.is_some() && self.settings.statistics {
            self.update_stats();
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::HostsChanged => {
                self.pcs = self.hosts.pcs();
                self.pc_focus = self.pc_focus.min(self.pcs.len() + 1);
                if self.screen == Screen::Apps
                    && let Some(pc) = self.pcs.iter().find(|p| p.uuid == self.apps_uuid)
                {
                    self.running_game = pc.running_game;
                }
            }
            Event::Added { result } => match result {
                Ok(name) => self.toast(format!("Added {name}.")),
                Err(e) => self.dialog = Some(Dialog::message("PC not found", e)),
            },
            Event::Paired { uuid, result } => {
                if self.pairing_uuid.as_deref() != Some(uuid.as_str()) {
                    return;
                }
                self.pairing_uuid = None;
                self.dialog = None;
                match result {
                    Ok(()) => {
                        self.pcs = self.hosts.pcs();
                        if let Some(pc) = self.pcs.iter().find(|p| p.uuid == uuid).cloned() {
                            self.toast(format!("Paired with {}.", pc.name));
                            self.open_apps(&Pc {
                                paired: true,
                                ..pc
                            });
                        }
                    }
                    Err(e) => self.dialog = Some(Dialog::message("Pairing failed", e)),
                }
            }
            Event::Apps { uuid, result } => {
                if uuid != self.apps_uuid {
                    return;
                }
                match result {
                    Ok((apps, info)) => {
                        self.running_game = info.current_game;
                        self.apps = apps;
                        self.app_focus = self
                            .apps
                            .iter()
                            .position(|a| a.id == self.running_game && self.running_game != 0)
                            .unwrap_or(self.app_focus)
                            .min(self.apps.len().saturating_sub(1));
                        self.apps_state = AppsState::Ready;
                        let have: HashSet<i32> = self
                            .covers
                            .keys()
                            .filter(|(pc, _)| *pc == uuid)
                            .map(|(_, id)| *id)
                            .collect();
                        self.hosts.load_covers(&uuid, self.apps.clone(), have);
                    }
                    Err(e) => self.apps_state = AppsState::Failed(e),
                }
            }
            Event::Cover { uuid, app_id, image } => {
                let texture = self.egui.load_texture(
                    format!("cover-{uuid}-{app_id}"),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                self.covers.insert((uuid, app_id), texture);
            }
            Event::Quit { uuid, result } => {
                if let Err(e) = result {
                    self.dialog = Some(Dialog::message("The game was not closed", e));
                }
                if uuid == self.apps_uuid {
                    self.reload_apps();
                }
            }
            Event::Woke { result } => {
                if let Err(e) = result {
                    self.dialog = Some(Dialog::message("Wake-on-LAN failed", e));
                }
            }
            Event::Stage(stage) => self.stage = stage,
            Event::StreamStarted(running) => {
                if self.screen != Screen::Connecting {
                    stream::stop(*running, None);
                    return;
                }
                self.interrupt = None;
                logf!("stream started: {} ({})", running.app_name, running.codec);
                let pads = &mut self.pads;
                running.session.input(|q| pads.announce_all(q));
                self.running = Some(*running);
                self.screen = Screen::Streaming;
                self.running_game = -1;
                if self.pads.count() == 0 {
                    self.toast("Press BACK on the remote for the stream menu.");
                } else {
                    self.toast("BACK on the remote, or Start + Back + LB + RB, opens the stream menu.");
                }
            }
            Event::StreamFailed(message) => {
                self.interrupt = None;
                if self.screen == Screen::Connecting {
                    self.screen = Screen::Apps;
                    self.dialog = Some(Dialog::message("The stream could not start", message));
                    self.reload_apps();
                }
            }
            Event::StreamEnded { message } => {
                if self.running.is_some() {
                    let graceful = message == stream::termination_text(0);
                    self.end_stream(false, (!graceful).then_some(message));
                    if graceful {
                        self.toast("The stream ended.");
                    }
                }
            }
            Event::Rumble {
                controller,
                low,
                high,
            } => self.pads.rumble(self.sdl, controller, low, high),
            Event::ConnectionPoor(poor) => self.poor = poor,
        }
    }

    fn update_stats(&mut self) {
        let Some(running) = &self.running else {
            return;
        };
        let now = Instant::now();
        if self
            .stats_sample
            .as_ref()
            .is_some_and(|s| now.duration_since(s.at) < Duration::from_secs(1))
        {
            return;
        }
        let stats = running.session.stats();
        let decoded = running.media.frames.load(std::sync::atomic::Ordering::Relaxed);
        let received = stats.video.frames_completed;
        let (rx_fps, dec_fps) = match &self.stats_sample {
            Some(s) => {
                let dt = now.duration_since(s.at).as_secs_f64().max(0.001);
                (
                    (received.saturating_sub(s.received)) as f64 / dt,
                    (decoded.saturating_sub(s.decoded)) as f64 / dt,
                )
            }
            None => (0.0, 0.0),
        };
        self.stats_sample = Some(StatsSample {
            at: now,
            received,
            decoded,
        });
        let rtt = stats.rtt.map_or_else(
            || "–".to_owned(),
            |(rtt, var)| format!("{} ms ± {} ms", rtt.as_millis(), var.as_millis()),
        );
        self.stats_lines = vec![
            format!(
                "{}×{} @ {} · {}{}",
                running.width,
                running.height,
                running.fps,
                running.codec,
                if running.media.hdr_active() { " HDR" } else { "" }
            ),
            format!("Received {rx_fps:.1} fps · to decoder {dec_fps:.1} fps"),
            format!("Network round trip {rtt}"),
            format!(
                "Frames lost {} · packets recovered {}",
                stats.video.frame_drops, stats.video.packets_recovered
            ),
            format!(
                "Decoder refusals {} · requested {} Mbps",
                running.media.video_errors.load(std::sync::atomic::Ordering::Relaxed),
                self.settings.stream_kbps() / 1000
            ),
        ];
        self.dirty = true;
    }

    // ---------------------------------------------------------------- drawing

    /// How long the main loop may wait for an SDL event.
    pub fn wait_ms(&self) -> i32 {
        if self.screen == Screen::Streaming { 4 } else { 8 }
    }

    /// Whether to draw this round: always on Nightjar's screens (vsync paces them), and over a
    /// stream only when the overlay changed, at most ten times a second.
    pub fn needs_frame(&mut self) -> bool {
        if self.screen != Screen::Streaming {
            return true;
        }
        let overlay = self.dialog.is_some() || self.toast.is_some() || self.settings.statistics || self.poor;
        let due = overlay && self.last_overlay_draw.elapsed() > Duration::from_millis(100);
        if self.dirty || due {
            self.dirty = false;
            self.last_overlay_draw = Instant::now();
            return true;
        }
        false
    }

    pub fn transparent(&self) -> bool {
        self.screen == Screen::Streaming
    }

    pub fn draw(&self, ui: &mut egui::Ui) {
        let screen = ui.max_rect();
        let p = ui.painter();
        let mut hits = self.hits.borrow_mut();
        hits.clear();
        let items = |list: Vec<(usize, Rect)>| list.into_iter().map(|(i, r)| (r, Hit::Item(i)));
        let time = ui.input(|i| i.time);
        let content = Rect::from_min_max(pos2(96.0, 220.0), pos2(screen.right() - 96.0, screen.bottom() - 130.0));
        match self.screen {
            Screen::Streaming => {
                if self.settings.statistics && !self.stats_lines.is_empty() {
                    ui::stats(p, &self.stats_lines);
                }
                if self.poor {
                    ui::poor_connection(p, screen);
                }
            }
            Screen::Pcs => {
                ui::background(p, screen);
                ui::header(p, "Nightjar", "Choose a PC to play from");
                let mut tiles: Vec<Tile> = self
                    .pcs
                    .iter()
                    .map(|pc| Tile {
                        title: pc.name.clone(),
                        subtitle: pc.address.clone(),
                        icon: Icon::Pc,
                        badge: ui::online_badge(pc.online, pc.paired),
                        image: None,
                    })
                    .collect();
                tiles.push(Tile {
                    title: "Add PC".into(),
                    subtitle: "By address".into(),
                    icon: Icon::Add,
                    badge: None,
                    image: None,
                });
                tiles.push(Tile {
                    title: "Settings".into(),
                    subtitle: "Picture and sound".into(),
                    icon: Icon::Settings,
                    badge: None,
                    image: None,
                });
                hits.extend(items(ui::tile_grid(p, content, &tiles, self.pc_focus, PC_COLUMNS, PC_TILE_RATIO, time)));
                if self.pcs.is_empty() {
                    ui::centered_note(
                        p,
                        Rect::from_min_max(pos2(96.0, screen.bottom() - 330.0), pos2(screen.right() - 96.0, screen.bottom() - 150.0)),
                        "Looking for PCs on your network… PCs running Sunshine or another Moonlight host appear here. If yours doesn't, add it by its address.",
                    );
                }
                ui::hints(p, screen, &[("OK", "Open"), ("RED / Y", "Options"), ("BACK", "Exit")]);
            }
            Screen::AddPc => {
                ui::background(p, screen);
                ui::header(p, "Add a PC", "Type the PC's IP address with the remote's number keys or the keypad");
                let area = Rect::from_min_size(pos2(screen.center().x - 420.0, 230.0), vec2(840.0, 700.0));
                hits.extend(items(ui::keypad(p, area, &KEYS, KEY_COLUMNS, self.key_focus, &self.address)));
                ui::hints(p, screen, &[("OK", "Press key"), ("BACK", "Cancel")]);
            }
            Screen::Apps => {
                ui::background(p, screen);
                ui::header(p, &self.apps_name, "Choose a game");
                match &self.apps_state {
                    AppsState::Loading if self.apps.is_empty() => {
                        ui::busy(p, screen, "Loading games…", "", time);
                    }
                    AppsState::Failed(e) => ui::centered_note(
                        p,
                        content,
                        &format!("The games could not be loaded: {e}\n\nPress OK to try again."),
                    ),
                    _ => {
                        let tiles: Vec<Tile> = self
                            .apps
                            .iter()
                            .map(|a| Tile {
                                title: a.name.clone(),
                                subtitle: String::new(),
                                icon: Icon::Game,
                                badge: (a.id == self.running_game).then(ui::running_badge),
                                image: self
                                    .covers
                                    .get(&(self.apps_uuid.clone(), a.id))
                                    .map(|t| (t.id(), t.size_vec2())),
                            })
                            .collect();
                        // Two rows of upright covers fit between the title and the hints.
                        let shelf = Rect::from_min_max(
                            pos2(96.0, 196.0),
                            pos2(screen.right() - 96.0, screen.bottom() - 116.0),
                        );
                        if tiles.is_empty() {
                            ui::centered_note(p, content, "This PC lists no games.");
                        } else {
                            hits.extend(items(ui::tile_grid(
                                p,
                                shelf,
                                &tiles,
                                self.app_focus,
                                APP_COLUMNS,
                                COVER_RATIO,
                                time,
                            )));
                        }
                    }
                }
                ui::hints(p, screen, &[("OK", "Play"), ("RED / Y", "Options"), ("BACK", "PCs")]);
            }
            Screen::Settings => {
                ui::background(p, screen);
                ui::header(p, "Settings", "Left and right change a setting");
                let s = &self.settings;
                let on = |b: bool| if b { "On" } else { "Off" }.to_owned();
                let rows = [
                    Row { label: "Resolution".into(), value: s.resolution_label() },
                    Row { label: "Frame rate".into(), value: format!("{} fps", s.fps) },
                    Row { label: "Bitrate".into(), value: s.bitrate_label() },
                    Row { label: "Video codec".into(), value: s.codec_label().into() },
                    Row { label: "HDR".into(), value: on(s.hdr) },
                    Row {
                        label: "Surround sound".into(),
                        value: if self.multichannel { on(s.surround) } else { "Stereo only on this TV".into() },
                    },
                    Row { label: "Statistics".into(), value: on(s.statistics) },
                ];
                let help = match self.settings_focus {
                    0 => "Higher is sharper but asks more of the PC and the network. Lower it when the stream stutters.",
                    1 => "More frames feel smoother and need a higher bitrate. Use 120 only with a PC that reaches it on a wired network.",
                    2 => "More bitrate gives a cleaner picture and needs a faster network. Lower it when the picture freezes or blocks up.",
                    3 => "HEVC looks better at the same bitrate; H.264 works with every PC. Pick H.264 if streams fail to start.",
                    4 => "Plays HDR games in HDR10 when the PC's display is in HDR. Turn it off if colours look washed out.",
                    5 => "Sends 5.1 sound to the TV or a soundbar. Leave it off for TV speakers and stereo headphones.",
                    _ => "Shows the stream's size, frame rates and network figures over the game. Turn it on to see why a stream stutters.",
                };
                let area = Rect::from_min_size(pos2(96.0, 220.0), vec2(1100.0, 760.0));
                hits.extend(items(ui::list(p, area, &rows, self.settings_focus, help)));
                ui::hints(p, screen, &[("LEFT / RIGHT", "Change"), ("BACK", "Save")]);
                let dir = crate::paths::data_dir();
                let note = if crate::paths::data_dir_persistent() {
                    format!("Log and pairing data: {}", dir.display())
                } else {
                    format!("Log and pairing data: {} (lost when the TV restarts)", dir.display())
                };
                ui::footnote(p, screen, &note);
            }
            Screen::Connecting => {
                ui::background(p, screen);
                ui::busy(p, screen, &self.connecting_title, &self.stage, time);
                ui::hints(p, screen, &[("BACK", "Cancel")]);
            }
        }
        if let Some(d) = &self.dialog {
            let buttons = ui::dialog(
                p,
                screen,
                &DialogView {
                    title: &d.title,
                    body: &d.body,
                    buttons: d.buttons.iter().map(|(l, _)| l.as_str()).collect(),
                    focus: d.focus,
                    big: d.big.as_deref(),
                },
            );
            hits.extend(buttons.into_iter().map(|(i, r)| (r, Hit::Button(i))));
        }
        if let Some((text, _)) = &self.toast {
            ui::toast(p, screen, text);
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(running) = self.running.take() {
            running.session.stop();
            running.media.unload();
        }
        if let Some(interrupt) = self.interrupt.take() {
            interrupt.interrupt();
        }
        self.pads.close_all(self.sdl);
        self.settings.save();
        self.hosts.shutdown();
    }
}
