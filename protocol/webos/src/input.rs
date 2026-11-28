//! Turns the TV's input into what the PC gets: keys (by SDL scancode, so the layout is the PC's)
//! become Windows virtual keys, SDL game controllers become Moonlight controller packets, and the
//! Magic Remote's pointer becomes an absolute mouse. Outside a stream the same events move the
//! focus of Nightjar's own screens ([`Nav`]).

use std::collections::BTreeMap;

use nightjar_core::input::InputQueue;
use nightjar_core::input::packets::{button, capability, modifier, mouse_button};

use crate::sdl::{self, Controller, Key, Sdl, pad};

/// The remote's keys as LG's SDL reports them (SDL_SCANCODE_WEBOS_*), and SDL's own AC Back.
const SCANCODE_WEBOS_BACK: i32 = 482;
/// Exit (a long press of Back on the Magic Remote).
pub const SCANCODE_WEBOS_EXIT: i32 = 505;
const SCANCODE_AC_BACK: i32 = 270;
const SCANCODE_WEBOS_RED: i32 = 486;
const SCANCODE_WEBOS_GREEN: i32 = 487;
const SCANCODE_WEBOS_YELLOW: i32 = 488;
const SCANCODE_WEBOS_BLUE: i32 = 489;

/// What a key, button or stick means on Nightjar's own screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
    /// A screen's options (gamepad Y or Start, the remote's red key).
    Menu,
    Digit(u8),
    Dot,
    Delete,
}

const SCANCODE_MASK: i32 = 0x4000_0000;

/// The key's SDL scancode as its keycode gives it. LG's own SDL reports the remote's keys
/// reliably by keycode, not always by scancode (moonlight-tv navigates by keycode too); a
/// keycode without a scancode equivalent falls back to the event's scancode.
fn keycode_position(key: &Key) -> i32 {
    let k = key.keycode;
    if k & SCANCODE_MASK != 0 {
        return k & !SCANCODE_MASK;
    }
    match k {
        0x0D => 40,
        0x1B => 41,
        0x08 => 42,
        0x09 => 43,
        0x20 => 44,
        0x7F => 76,
        0x30 => 39,
        0x31..=0x39 => 30 + (k - 0x31),
        0x61..=0x7A => 4 + (k - 0x61),
        0x2D => 45,
        0x3D => 46,
        0x5B => 47,
        0x5D => 48,
        0x5C => 49,
        0x3B => 51,
        0x27 => 52,
        0x60 => 53,
        0x2C => 54,
        0x2E => 55,
        0x2F => 56,
        _ => key.scancode,
    }
}

fn is_back_position(position: i32) -> bool {
    matches!(position, SCANCODE_WEBOS_BACK | SCANCODE_AC_BACK)
}

pub fn is_back_key(key: &Key) -> bool {
    is_back_position(keycode_position(key)) || is_back_position(key.scancode)
}

pub fn is_exit_key(key: &Key) -> bool {
    keycode_position(key) == SCANCODE_WEBOS_EXIT || key.scancode == SCANCODE_WEBOS_EXIT
}

fn nav_for_position(position: i32) -> Option<Nav> {
    Some(match position {
        SCANCODE_WEBOS_BACK | SCANCODE_AC_BACK | SCANCODE_WEBOS_EXIT | 41 => Nav::Back,
        82 => Nav::Up,
        81 => Nav::Down,
        80 => Nav::Left,
        79 => Nav::Right,
        40 | 88 | 44 => Nav::Ok,
        SCANCODE_WEBOS_RED | SCANCODE_WEBOS_GREEN | SCANCODE_WEBOS_YELLOW | SCANCODE_WEBOS_BLUE => {
            Nav::Menu
        }
        58 | 101 => Nav::Menu,
        42 | 76 => Nav::Delete,
        55 | 99 => Nav::Dot,
        30..=38 => Nav::Digit((position - 29) as u8),
        39 => Nav::Digit(0),
        89..=97 => Nav::Digit((position - 88) as u8),
        98 => Nav::Digit(0),
        _ => return None,
    })
}

pub fn nav_for_key(key: &Key) -> Option<Nav> {
    nav_for_position(keycode_position(key)).or_else(|| nav_for_position(key.scancode))
}

/// The Windows virtual key for a key pressed during a stream: printable keys by scancode, so the
/// PC's own layout applies; everything else by keycode, as LG's SDL reports it.
pub fn virtual_key_for(key: &Key) -> Option<u16> {
    if key.keycode & SCANCODE_MASK != 0 {
        return virtual_key(key.keycode & !SCANCODE_MASK).or_else(|| virtual_key(key.scancode));
    }
    virtual_key(key.scancode).or_else(|| virtual_key(keycode_position(key)))
}

pub fn nav_for_button(button: u8) -> Option<Nav> {
    Some(match button {
        pad::A => Nav::Ok,
        pad::B | pad::BACK => Nav::Back,
        pad::Y | pad::START => Nav::Menu,
        pad::DPAD_UP => Nav::Up,
        pad::DPAD_DOWN => Nav::Down,
        pad::DPAD_LEFT => Nav::Left,
        pad::DPAD_RIGHT => Nav::Right,
        _ => return None,
    })
}

/// A Windows virtual key for an SDL scancode, as moonlight-qt maps them.
fn virtual_key(scancode: i32) -> Option<u16> {
    Some(match scancode {
        4..=29 => 0x41 + (scancode - 4) as u16,
        30..=38 => 0x31 + (scancode - 30) as u16,
        39 => 0x30,
        40 => 0x0D,
        41 => 0x1B,
        42 => 0x08,
        43 => 0x09,
        44 => 0x20,
        45 => 0xBD,
        46 => 0xBB,
        47 => 0xDB,
        48 => 0xDD,
        49 => 0xDC,
        51 => 0xBA,
        52 => 0xDE,
        53 => 0xC0,
        54 => 0xBC,
        55 => 0xBE,
        56 => 0xBF,
        57 => 0x14,
        58..=69 => 0x70 + (scancode - 58) as u16,
        70 => 0x2C,
        71 => 0x91,
        72 => 0x13,
        73 => 0x2D,
        74 => 0x24,
        75 => 0x21,
        76 => 0x2E,
        77 => 0x23,
        78 => 0x22,
        79 => 0x27,
        80 => 0x25,
        81 => 0x28,
        82 => 0x26,
        83 => 0x90,
        84 => 0x6F,
        85 => 0x6A,
        86 => 0x6D,
        87 => 0x6B,
        88 => 0x0D,
        89..=97 => 0x61 + (scancode - 89) as u16,
        98 => 0x60,
        99 => 0x6E,
        100 => 0xE2,
        101 => 0x5D,
        127 => 0xAD,
        128 => 0xAF,
        129 => 0xAE,
        224 => 0xA2,
        225 => 0xA0,
        226 => 0xA4,
        227 => 0x5B,
        228 => 0xA3,
        229 => 0xA1,
        230 => 0xA5,
        231 => 0x5C,
        258 => 0xB0,
        259 => 0xB1,
        260 => 0xB2,
        261 => 0xB3,
        262 => 0xAD,
        _ => return None,
    })
}

pub fn modifiers(sdl_mods: u16) -> u8 {
    let mut m = 0;
    if sdl_mods & sdl::KMOD_SHIFT != 0 {
        m |= modifier::SHIFT;
    }
    if sdl_mods & sdl::KMOD_CTRL != 0 {
        m |= modifier::CTRL;
    }
    if sdl_mods & sdl::KMOD_ALT != 0 {
        m |= modifier::ALT;
    }
    if sdl_mods & sdl::KMOD_GUI != 0 {
        m |= modifier::META;
    }
    m
}

pub fn mouse_button_for(sdl_button: u8) -> Option<u8> {
    Some(match sdl_button {
        1 => mouse_button::LEFT,
        2 => mouse_button::MIDDLE,
        3 => mouse_button::RIGHT,
        4 => mouse_button::X1,
        5 => mouse_button::X2,
        _ => return None,
    })
}

const SUPPORTED_BUTTONS: u32 = button::A
    | button::B
    | button::X
    | button::Y
    | button::UP
    | button::DOWN
    | button::LEFT
    | button::RIGHT
    | button::LB
    | button::RB
    | button::PLAY
    | button::BACK
    | button::LS_CLK
    | button::RS_CLK
    | button::SPECIAL;

/// Moonlight's controller types (`LI_CTYPE_*`).
fn controller_kind(sdl_type: i32) -> u8 {
    match sdl_type {
        pad::TYPE_XBOX360 | pad::TYPE_XBOXONE => 1,
        pad::TYPE_PS3 | pad::TYPE_PS4 | pad::TYPE_PS5 => 2,
        pad::TYPE_NINTENDO_SWITCH_PRO => 3,
        _ => 0,
    }
}

#[derive(Default, Clone, Copy)]
struct PadState {
    buttons: u32,
    left_trigger: u8,
    right_trigger: u8,
    left_stick: (i16, i16),
    right_stick: (i16, i16),
}

struct Pad {
    controller: Controller,
    number: u8,
    state: PadState,
    /// For menu navigation with the stick: the last direction it was held in.
    stick_nav: Option<Nav>,
}

/// The game controllers plugged into the TV, each in a player slot.
#[derive(Default)]
pub struct Pads {
    pads: BTreeMap<i32, Pad>,
    /// The Control Center's controller mouse: the controllers move and click the PC's pointer
    /// instead of playing, as the desktop's does (A left click, B right click, the left stick
    /// moves, the right stick and the D-pad scroll).
    mouse: bool,
    mouse_buttons: u32,
    last_mouse_tick: Option<std::time::Instant>,
}

/// A stick's pointer motion per 50 ms tick, faster the further it leans (the desktop's curve).
fn mouse_motion(stick: (i16, i16)) -> (i16, i16) {
    let (x, y) = (f32::from(stick.0) * 4.0 / 32766.0, f32::from(stick.1) * 4.0 / 32766.0);
    let speed = x * x + y * y;
    ((x * speed) as i16, (y * speed) as i16)
}

fn flip(v: i16) -> i16 {
    (-(i32::from(v))).clamp(-32768, 32767) as i16
}

fn sdl_button_bit(b: u8) -> u32 {
    match b {
        pad::A => button::A,
        pad::B => button::B,
        pad::X => button::X,
        pad::Y => button::Y,
        pad::BACK => button::BACK,
        pad::GUIDE => button::SPECIAL,
        pad::START => button::PLAY,
        pad::LEFTSTICK => button::LS_CLK,
        pad::RIGHTSTICK => button::RS_CLK,
        pad::LEFTSHOULDER => button::LB,
        pad::RIGHTSHOULDER => button::RB,
        pad::DPAD_UP => button::UP,
        pad::DPAD_DOWN => button::DOWN,
        pad::DPAD_LEFT => button::LEFT,
        pad::DPAD_RIGHT => button::RIGHT,
        pad::MISC1 => button::MISC,
        pad::PADDLE1 => button::PADDLE1,
        pad::PADDLE2 => button::PADDLE2,
        pad::PADDLE3 => button::PADDLE3,
        pad::PADDLE4 => button::PADDLE4,
        pad::TOUCHPAD => button::TOUCHPAD,
        _ => 0,
    }
}

/// Start + Back + both shoulders: leaves the stream for Nightjar's menu, as Moonlight does.
const MENU_COMBO: u32 = button::PLAY | button::BACK | button::LB | button::RB;

impl Pads {
    /// Opens a plugged-in controller; returns its name and instance id.
    pub fn added(&mut self, sdl: &Sdl, device_index: i32) -> Option<(String, i32)> {
        let controller = Controller::open(sdl, device_index)?;
        if self.pads.contains_key(&controller.instance_id) {
            controller.close(sdl);
            return None;
        }
        let used: u16 = self.mask();
        let number = (0..16u8).find(|n| used & (1 << n) == 0)?;
        let name = controller.name.clone();
        let instance_id = controller.instance_id;
        crate::logf!(
            "controller {number}: {name} ({:04x}:{:04x}, type {})",
            controller.vendor,
            controller.product,
            controller.kind
        );
        self.pads.insert(
            controller.instance_id,
            Pad {
                controller,
                number,
                state: PadState::default(),
                stick_nav: None,
            },
        );
        Some((name, instance_id))
    }

    /// Forgets a removed controller; returns its slot.
    pub fn removed(&mut self, sdl: &Sdl, instance_id: i32) -> Option<u8> {
        let pad = self.pads.remove(&instance_id)?;
        pad.controller.close(sdl);
        Some(pad.number)
    }

    pub fn close_all(&mut self, sdl: &Sdl) {
        for pad in self.pads.values() {
            pad.controller.close(sdl);
        }
        self.pads.clear();
    }

    /// The player slots in use (`gamepad_mask`).
    pub fn mask(&self) -> u16 {
        self.pads.values().fold(0, |m, p| m | (1 << p.number))
    }

    pub fn count(&self) -> usize {
        self.pads.len()
    }

    /// Announces every controller to a stream that just started.
    pub fn announce_all(&mut self, queue: &mut InputQueue) {
        let mask = self.mask();
        for pad in self.pads.values_mut() {
            pad.state = PadState::default();
            announce(queue, pad, mask);
        }
    }

    pub fn announce(&mut self, queue: &mut InputQueue, instance_id: i32) {
        let mask = self.mask();
        if let Some(pad) = self.pads.get_mut(&instance_id) {
            announce(queue, pad, mask);
        }
    }

    pub fn send_removed(&self, queue: &mut InputQueue, number: u8) {
        let _ = queue.send_controller(u16::from(number), self.mask(), 0, 0, 0, (0, 0), (0, 0));
    }

    /// A button press or release in a stream; true when the menu combination is now held.
    pub fn button(&mut self, queue: &mut InputQueue, instance_id: i32, b: u8, down: bool) -> bool {
        let mask = self.mask();
        let Some(pad) = self.pads.get_mut(&instance_id) else {
            return false;
        };
        let bit = sdl_button_bit(b);
        if down {
            pad.state.buttons |= bit;
        } else {
            pad.state.buttons &= !bit;
        }
        if down && pad.state.buttons & MENU_COMBO == MENU_COMBO {
            // Let go of everything on the PC before the menu takes the controller.
            pad.state = PadState::default();
            if !self.mouse {
                send(queue, pad, mask);
            }
            return true;
        }
        if self.mouse {
            for (flag, mouse) in [(button::A, mouse_button::LEFT), (button::B, mouse_button::RIGHT)] {
                if bit == flag && (self.mouse_buttons & flag != 0) != down {
                    let _ = queue.send_mouse_button(mouse, down);
                    if down {
                        self.mouse_buttons |= flag;
                    } else {
                        self.mouse_buttons &= !flag;
                    }
                }
            }
            if down {
                match bit {
                    b if b == button::UP => drop(queue.send_scroll(1)),
                    b if b == button::DOWN => drop(queue.send_scroll(-1)),
                    b if b == button::LEFT => drop(queue.send_hscroll(-1)),
                    b if b == button::RIGHT => drop(queue.send_hscroll(1)),
                    _ => {}
                }
            }
            return false;
        }
        send(queue, pad, mask);
        false
    }

    pub fn mouse_active(&self) -> bool {
        self.mouse
    }

    /// Turns the controller mouse on or off: the PC sees the controllers let go first, or the
    /// mouse buttons let go before they play again.
    pub fn set_mouse(&mut self, queue: &mut InputQueue, on: bool) {
        if on == self.mouse {
            return;
        }
        let mask = self.mask();
        if on {
            for pad in self.pads.values_mut() {
                pad.state = PadState::default();
                send(queue, pad, mask);
            }
        } else {
            for (flag, mouse) in [(button::A, mouse_button::LEFT), (button::B, mouse_button::RIGHT)] {
                if self.mouse_buttons & flag != 0 {
                    let _ = queue.send_mouse_button(mouse, false);
                }
            }
            for pad in self.pads.values_mut() {
                pad.state = PadState::default();
                send(queue, pad, mask);
            }
        }
        self.mouse = on;
        self.mouse_buttons = 0;
        self.last_mouse_tick = None;
    }

    /// Every 50 ms while the controller mouse is on: the left stick moves the pointer, the right
    /// one scrolls.
    pub fn mouse_tick(&mut self, queue: &mut InputQueue, now: std::time::Instant) {
        if !self.mouse
            || self
                .last_mouse_tick
                .is_some_and(|at| now.duration_since(at) < std::time::Duration::from_millis(50))
        {
            return;
        }
        self.last_mouse_tick = Some(now);
        for pad in self.pads.values() {
            let (x, y) = mouse_motion(pad.state.left_stick);
            if x != 0 || y != 0 {
                let _ = queue.send_mouse_move(x, -y);
            }
            let (sx, sy) = mouse_motion(pad.state.right_stick);
            if sx != 0 {
                let _ = queue.send_high_res_hscroll(sx);
            }
            if sy != 0 {
                let _ = queue.send_high_res_scroll(sy);
            }
        }
    }

    pub fn axis(&mut self, queue: &mut InputQueue, instance_id: i32, axis: u8, value: i16) {
        let mask = self.mask();
        let Some(pad) = self.pads.get_mut(&instance_id) else {
            return;
        };
        let trigger = |v: i16| (i32::from(v.max(0)) >> 7) as u8;
        match axis {
            pad::AXIS_LEFTX => pad.state.left_stick.0 = value,
            pad::AXIS_LEFTY => pad.state.left_stick.1 = flip(value),
            pad::AXIS_RIGHTX => pad.state.right_stick.0 = value,
            pad::AXIS_RIGHTY => pad.state.right_stick.1 = flip(value),
            pad::AXIS_TRIGGERLEFT => pad.state.left_trigger = trigger(value),
            pad::AXIS_TRIGGERRIGHT => pad.state.right_trigger = trigger(value),
            _ => return,
        }
        if !self.mouse {
            send(queue, pad, mask);
        }
    }

    /// The left stick as menu navigation: a direction once when it is pushed past half way.
    pub fn stick_nav(&mut self, instance_id: i32, axis: u8, value: i16) -> Option<Nav> {
        let pad = self.pads.get_mut(&instance_id)?;
        let held = |v: i16, neg: Nav, pos: Nav| {
            if v < -16_000 {
                Some(neg)
            } else if v > 16_000 {
                Some(pos)
            } else {
                None
            }
        };
        let dir = match axis {
            pad::AXIS_LEFTX => held(value, Nav::Left, Nav::Right),
            pad::AXIS_LEFTY => held(value, Nav::Up, Nav::Down),
            _ => return None,
        };
        let horizontal = axis == pad::AXIS_LEFTX;
        let was = pad.stick_nav;
        let same_axis = matches!(
            (was, horizontal),
            (Some(Nav::Left | Nav::Right), true) | (Some(Nav::Up | Nav::Down), false)
        );
        if dir.is_none() {
            if same_axis {
                pad.stick_nav = None;
            }
            return None;
        }
        if dir == was {
            return None;
        }
        pad.stick_nav = dir;
        dir
    }

    /// Rumble the host asked for on player slot `number`.
    pub fn rumble(&self, sdl: &Sdl, number: u16, low: u16, high: u16) {
        if let Some(pad) = self
            .pads
            .values()
            .find(|p| u16::from(p.number) == number && p.controller.rumble)
        {
            pad.controller.rumble(sdl, low, high);
        }
    }
}

fn announce(queue: &mut InputQueue, pad: &Pad, mask: u16) {
    let mut caps = capability::ANALOG_TRIGGERS;
    if pad.controller.rumble {
        caps |= capability::RUMBLE;
    }
    if pad.controller.vendor != 0 {
        let _ = queue.send_controller_identity(
            pad.number,
            pad.controller.vendor,
            pad.controller.product,
        );
    }
    let _ = queue.send_controller_arrival(
        pad.number,
        mask,
        controller_kind(pad.controller.kind),
        SUPPORTED_BUTTONS,
        caps,
    );
}

fn send(queue: &mut InputQueue, pad: &Pad, mask: u16) {
    let s = pad.state;
    let _ = queue.send_controller(
        u16::from(pad.number),
        mask,
        s.buttons,
        s.left_trigger,
        s.right_trigger,
        s.left_stick,
        s.right_stick,
    );
}
