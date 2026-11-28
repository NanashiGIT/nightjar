//! The PCs the TV knows, on the engine's shared [`HostManager`] (the same `hosts.json`, polling
//! and pairing Android uses), with mDNS discovery and the slow requests (pairing, app lists,
//! quitting, waking) on worker threads that report back as [`Event`]s.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use nightjar_core::hosts::manager::{HostManager, HostSnapshot};
use nightjar_core::hosts::pairing::{PairSecret, execute_pair_checked};
use nightjar_core::hosts::HostEntry;
use nightjar_core::http::HostClient;
use nightjar_policy::hosts::pairing::PairFailureKind;
use nightjar_policy::hosts::{DEFAULT_HTTP_PORT, HostReachState};
use nightjar_policy::http::{App, ServerInfo};

use crate::app::Event;
use crate::logf;

const MDNS_SERVICE: &str = "_nvstream._tcp.local.";

/// A PC as the screens show it.
#[derive(Clone, Debug)]
pub struct Pc {
    pub uuid: String,
    pub name: String,
    pub address: String,
    pub online: Option<bool>,
    pub paired: bool,
    pub running_game: i32,
    pub can_wake: bool,
}

impl Pc {
    fn from_snapshot(s: &HostSnapshot) -> Self {
        let shared = &s.entry.shared;
        let name = s
            .alias
            .clone()
            .or_else(|| shared.alias.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                if shared.name.is_empty() {
                    shared.address.clone()
                } else {
                    shared.name.clone()
                }
            });
        Self {
            uuid: shared.unique_id.clone(),
            name,
            address: s
                .active_endpoint
                .as_ref()
                .map_or_else(|| shared.address.clone(), |e| e.address.clone()),
            online: match s.state {
                HostReachState::Online => Some(true),
                HostReachState::Offline => Some(false),
                HostReachState::Unknown => None,
            },
            paired: s.paired,
            running_game: s.running_game_id,
            can_wake: shared.can_wake(),
        }
    }
}

/// Where and how to reach a PC for one request.
struct Reach {
    address: String,
    http_port: u16,
    https_port: u16,
    cert_der: Option<Vec<u8>>,
}

pub struct Hosts {
    manager: HostManager,
    events: Sender<Event>,
    _mdns: Option<mdns_sd::ServiceDaemon>,
    adding: Arc<Mutex<HashSet<String>>>,
}

impl Hosts {
    pub fn open(events: Sender<Event>) -> Result<Self, String> {
        let dir = crate::paths::data_dir();
        let manager = HostManager::open(&dir, None).map_err(|e| e.to_string())?;
        manager.pool().set_device_name("LG TV (Nightjar)");
        let tx = events.clone();
        manager.set_listener(Some(Arc::new(move |_snapshot: &HostSnapshot| {
            let _ = tx.send(Event::HostsChanged);
        })));
        manager.start_polling();
        let mut hosts = Self {
            manager,
            events,
            _mdns: None,
            adding: Arc::new(Mutex::new(HashSet::new())),
        };
        hosts._mdns = hosts.start_discovery();
        Ok(hosts)
    }

    pub fn pcs(&self) -> Vec<Pc> {
        let mut pcs: Vec<Pc> = self
            .manager
            .snapshots()
            .iter()
            .filter(|s| !s.entry.shared.unique_id.is_empty())
            .map(Pc::from_snapshot)
            .collect();
        pcs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        pcs
    }

    fn reach(&self, uuid: &str) -> Option<Reach> {
        let s = self.manager.get_snapshot(uuid)?;
        let shared = &s.entry.shared;
        let (address, http_port) = match &s.active_endpoint {
            Some(e) => (e.address.clone(), e.port),
            None => (shared.address.clone(), shared.http_port),
        };
        let https_port = s
            .server_info
            .as_ref()
            .map_or(shared.https_port, |i| i.https_port);
        Some(Reach {
            address,
            http_port: if http_port == 0 {
                DEFAULT_HTTP_PORT
            } else {
                http_port
            },
            https_port,
            cert_der: s.entry.server_certificate_der(),
        })
    }

    /// A client for one request to `uuid`, pinned to its certificate once paired.
    pub fn client(&self, uuid: &str) -> Result<HostClient, String> {
        let reach = self.reach(uuid).ok_or("This PC is no longer known.")?;
        let (client, _) = self
            .manager
            .pool()
            .take(
                &reach.address,
                reach.http_port,
                reach.https_port,
                reach.cert_der.as_deref(),
            )
            .map_err(|e| e.to_string())?;
        Ok(client)
    }

    pub fn address(&self, uuid: &str) -> Option<String> {
        self.reach(uuid).map(|r| r.address)
    }

    pub fn refresh(&self, uuid: &str) {
        self.manager.poll_host(uuid, true);
    }

    fn start_discovery(&self) -> Option<mdns_sd::ServiceDaemon> {
        let daemon = mdns_sd::ServiceDaemon::new()
            .map_err(|e| logf!("mdns: {e}"))
            .ok()?;
        let receiver = daemon
            .browse(MDNS_SERVICE)
            .map_err(|e| logf!("mdns browse: {e}"))
            .ok()?;
        let manager = self.manager.clone();
        let adding = self.adding.clone();
        let events = self.events.clone();
        std::thread::Builder::new()
            .name("mdns".into())
            .spawn(move || {
                while let Ok(event) = receiver.recv() {
                    let mdns_sd::ServiceEvent::ServiceResolved(service) = event else {
                        continue;
                    };
                    let mut addresses: Vec<IpAddr> = service
                        .addresses
                        .iter()
                        .map(|a| a.to_ip_addr())
                        .filter(|a| !a.is_loopback())
                        .collect();
                    addresses.sort_by_key(|a| !a.is_ipv4());
                    let Some(address) = addresses.first().map(ToString::to_string) else {
                        continue;
                    };
                    let known = manager.snapshots().iter().any(|s| {
                        s.entry.shared.address == address
                            || s.entry.shared.other_addresses.contains(&address)
                    });
                    if known {
                        continue;
                    }
                    let port = service.port;
                    add_in_background(&manager, &adding, &events, address, port, false);
                }
            })
            .ok()?;
        Some(daemon)
    }

    /// Adds a PC by the address the person typed.
    pub fn add_manual(&self, address: String) {
        let (address, port) = split_port(&address);
        add_in_background(
            &self.manager,
            &self.adding,
            &self.events,
            address,
            port,
            true,
        );
    }

    pub fn remove(&self, uuid: &str) {
        if let Err(e) = self.manager.remove_computer(uuid) {
            logf!("remove {uuid}: {e}");
        }
        let _ = self.events.send(Event::HostsChanged);
    }

    /// Pairs with `pin`, which the person types into the PC (Sunshine's PIN page).
    pub fn pair(&self, uuid: &str, pin: String) {
        let manager = self.manager.clone();
        let events = self.events.clone();
        let uuid = uuid.to_owned();
        let reach = self.reach(&uuid);
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let reach = reach.ok_or("This PC is no longer known.")?;
                let (client, _) = manager
                    .pool()
                    .take(&reach.address, reach.http_port, reach.https_port, None)
                    .map_err(|e| e.to_string())?;
                let der = execute_pair_checked(&client, &PairSecret::Pin(pin), false, false, &[])
                    .map_err(pair_failure_text)?;
                let mut entry = HostEntry::default();
                entry.set_server_certificate_der(Some(&der));
                manager
                    .set_server_certificate_pem(&uuid, entry.shared.server_certificate.as_deref())
                    .map_err(|e| e.to_string())?;
                manager.poll_host(&uuid, true);
                Ok(())
            })();
            if let Err(e) = &result {
                logf!("pairing failed: {e}");
            }
            let _ = events.send(Event::Paired { uuid, result });
        });
    }

    pub fn load_apps(&self, uuid: &str) {
        let events = self.events.clone();
        let uuid = uuid.to_owned();
        let client = self.client(&uuid);
        std::thread::spawn(move || {
            let result = (|| -> Result<(Vec<App>, ServerInfo), String> {
                let client = client?;
                let info = client.server_info_https().map_err(|e| e.to_string())?;
                if !info.paired {
                    return Err("This TV is no longer paired with the PC. Pair it again.".into());
                }
                let mut apps = client
                    .app_list(&info.capabilities)
                    .map_err(|e| e.to_string())?;
                apps.retain(|a| a.id > 0 || !a.uuid.is_empty());
                Ok((apps, info))
            })();
            let _ = events.send(Event::Apps { uuid, result });
        });
    }

    /// Fetches the covers of `apps` that `have` lacks, one at a time, from the cache in the data
    /// folder or from the PC; each arrives as `Event::Cover`. A cover is cached shrunk to tile size
    /// under its app's art version, and a PC's placeholder (no cover of its own) as an empty file.
    pub fn load_covers(&self, uuid: &str, apps: Vec<App>, have: HashSet<i32>) {
        let events = self.events.clone();
        let uuid = uuid.to_owned();
        let client = self.client(&uuid);
        let dir = crate::paths::data_dir().join("covers").join(safe_name(&uuid));
        std::thread::Builder::new()
            .name("covers".into())
            .spawn(move || {
                let _ = std::fs::create_dir_all(&dir);
                for app in apps.into_iter().filter(|a| a.id > 0 && !have.contains(&a.id)) {
                    let file = dir.join(format!("{}-{}.png", app.id, safe_name(&app.art_version)));
                    let cover = match std::fs::read(&file) {
                        // An empty file: the PC has no cover of its own for this app.
                        Ok(cached) if cached.is_empty() => continue,
                        Ok(cached) => image::load_from_memory(&cached).ok().map(|i| i.to_rgba8()),
                        Err(_) => {
                            let Ok(client) = client.as_ref() else {
                                return;
                            };
                            let bytes = match client.box_art(app.id) {
                                Ok(bytes) => bytes,
                                Err(e) => {
                                    logf!("cover of {}: {e}", app.name);
                                    continue;
                                }
                            };
                            if nightjar_core::http::is_placeholder_box_art(&bytes) {
                                let _ = std::fs::write(&file, b"");
                                continue;
                            }
                            let thumb = thumbnail(&bytes);
                            if let Some(thumb) = &thumb
                                && let Err(e) = thumb.save_with_format(&file, image::ImageFormat::Png)
                            {
                                logf!("cover of {} not cached: {e}", app.name);
                            }
                            thumb
                        }
                    };
                    let Some(cover) = cover else {
                        logf!("cover of {} could not be decoded", app.name);
                        continue;
                    };
                    let size = [cover.width() as usize, cover.height() as usize];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, cover.as_raw());
                    let sent = events.send(Event::Cover {
                        uuid: uuid.clone(),
                        app_id: app.id,
                        image,
                    });
                    if sent.is_err() {
                        return;
                    }
                }
            })
            .ok();
    }

    pub fn quit_app(&self, uuid: &str) {
        let events = self.events.clone();
        let uuid = uuid.to_owned();
        let client = self.client(&uuid);
        std::thread::spawn(move || {
            let result = client.and_then(|c| match c.cancel() {
                Ok(true) => Ok(()),
                Ok(false) => Err("The PC did not close the game.".to_owned()),
                Err(e) => Err(e.to_string()),
            });
            let _ = events.send(Event::Quit { uuid, result });
        });
    }

    pub fn wake(&self, uuid: &str) {
        let Some(s) = self.manager.get_snapshot(uuid) else {
            return;
        };
        let shared = s.entry.shared.clone();
        let events = self.events.clone();
        std::thread::spawn(move || {
            let endpoints = vec![(shared.address.clone(), shared.http_port)];
            let host = nightjar_core::wol::WakeHost {
                mac: shared.mac.as_deref(),
                endpoints: &endpoints,
                wake_macs: &shared.wake_macs,
                wake_broadcasts: &shared.wake_broadcasts,
                own_wake_macs: &shared.own_wake_macs,
                fallback_http_port: DEFAULT_HTTP_PORT,
            };
            let links = nightjar_core::wol::Links {
                broadcasts: local_broadcasts(),
                ..Default::default()
            };
            let result = nightjar_core::wol::plan(&host, &links)
                .and_then(|plan| nightjar_core::wol::send_udp(&plan));
            let _ = events.send(Event::Woke { result });
        });
    }

    pub fn shutdown(&self) {
        self.manager.shutdown();
    }
}

fn add_in_background(
    manager: &HostManager,
    adding: &Arc<Mutex<HashSet<String>>>,
    events: &Sender<Event>,
    address: String,
    port: u16,
    manual: bool,
) {
    if !adding
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(address.clone())
    {
        return;
    }
    let manager = manager.clone();
    let adding = adding.clone();
    let events = events.clone();
    std::thread::spawn(move || {
        let mut entry = HostEntry::default();
        entry.shared.address = address.clone();
        entry.shared.http_port = if port == 0 { DEFAULT_HTTP_PORT } else { port };
        entry.shared.manual = manual;
        let added = manager.add_computer_blocking(entry);
        adding
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&address);
        logf!(
            "add {address}: {}",
            if added.is_some() { "found" } else { "no answer" }
        );
        if manual {
            let result = added
                .map(|s| s.entry.shared.name)
                .ok_or_else(|| {
                    format!("No PC answered at {address}. Check that Sunshine (or another Moonlight host) runs on it and that the address is right.")
                });
            let _ = events.send(Event::Added { result });
        }
        let _ = events.send(Event::HostsChanged);
    });
}

/// A cover from the PC (PNG or JPEG) at a little over the size a tile draws it.
fn thumbnail(bytes: &[u8]) -> Option<image::RgbaImage> {
    Some(image::load_from_memory(bytes).ok()?.thumbnail(360, 480).to_rgba8())
}

/// A file name from a PC's id or an art version.
fn safe_name(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect()
}

/// "192.168.1.5:48989" → (address, port); IPv6 literals keep their colons.
fn split_port(text: &str) -> (String, u16) {
    let text = text.trim();
    if text.matches(':').count() == 1
        && let Some((host, port)) = text.rsplit_once(':')
        && let Ok(port) = port.parse()
    {
        return (host.to_owned(), port);
    }
    (text.to_owned(), DEFAULT_HTTP_PORT)
}

fn pair_failure_text(kind: PairFailureKind) -> String {
    match kind {
        PairFailureKind::PinWrong | PairFailureKind::OneTimePinWrong | PairFailureKind::LinkPinWrong => {
            "The PIN did not match. Start pairing again and type the PIN shown on the TV.".into()
        }
        PairFailureKind::AlreadyInProgress => {
            "The PC is pairing with another device. Try again in a moment.".into()
        }
        PairFailureKind::InGame => "The PC is streaming a game. Quit it on the PC, then pair.".into(),
        PairFailureKind::Network => "The PC could not be reached while pairing.".into(),
        PairFailureKind::ServerUnverified => "The PC's answer could not be verified.".into(),
        PairFailureKind::Declined | PairFailureKind::Refused => {
            "The PC refused to pair. Allow new devices in the host's settings, then try again.".into()
        }
        PairFailureKind::LinkCertMismatch | PairFailureKind::Failed => {
            "Pairing failed. Try again; if it keeps failing, restart the host on the PC.".into()
        }
    }
}

/// Each IPv4 adapter's broadcast address, for Wake-on-LAN.
fn local_broadcasts() -> std::collections::BTreeSet<Ipv4Addr> {
    let mut out = std::collections::BTreeSet::new();
    // SAFETY: getifaddrs fills a list freed with freeifaddrs; each entry is read before that.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return out;
        }
        let mut at = list;
        while !at.is_null() {
            let ifa = &*at;
            if !ifa.ifa_addr.is_null()
                && i32::from((*ifa.ifa_addr).sa_family) == libc::AF_INET
                && ifa.ifa_flags & libc::IFF_BROADCAST as u32 != 0
                && ifa.ifa_flags & libc::IFF_LOOPBACK as u32 == 0
            {
                let broad = ifa.ifa_ifu;
                if !broad.is_null() {
                    let sin = &*(broad as *const libc::sockaddr_in);
                    out.insert(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
                }
            }
            at = ifa.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    out
}
