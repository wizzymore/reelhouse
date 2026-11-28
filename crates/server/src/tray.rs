//! Menu bar / system tray icon for the background server.
//!
//! - macOS / Windows: tray-icon on a `tao` event loop on the main thread (no
//!   Dock icon on macOS).
//! - Linux: tray-icon's KSNI backend (StatusNotifierItem over D-Bus): no GTK,
//!   no event loop.
//!
//! The server runs on its own thread; when it stops for any reason it sends
//! on `server_stopped`, and the tray then exits too.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use anyhow::Result;
use tokio_util::sync::CancellationToken;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::autostart;

pub struct TrayConfig {
    pub server_name: String,
    pub port: u16,
    /// Server options for the login item.
    pub server_args: Vec<String>,
}

struct Tray {
    _icon: TrayIcon,
    open: MenuItem,
    login: CheckMenuItem,
    update: MenuItem,
    update_label: std::cell::RefCell<String>,
    quit: MenuItem,
    cfg: TrayConfig,
}

impl Tray {
    fn build(cfg: TrayConfig) -> Result<Self> {
        let title = MenuItem::new(format!("Reelhouse: {}", cfg.server_name), false, None);
        let open = MenuItem::new("Open Reelhouse", true, None);
        let login = CheckMenuItem::new("Start at Login", true, autostart::is_enabled(), None);
        let update = MenuItem::new("Check for Updates…", crate::update::enabled(), None);
        let quit = MenuItem::new("Quit Reelhouse", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &title,
            &PredefinedMenuItem::separator(),
            &open,
            &login,
            &update,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;

        let builder = TrayIconBuilder::new()
            .with_tooltip(format!("Reelhouse: {}", cfg.server_name))
            .with_menu(Box::new(menu));
        // macOS tints a template icon to match light/dark menu bars.
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon()?);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon()?);
        let icon = builder.build()?;
        Ok(Self {
            _icon: icon,
            open,
            login,
            update,
            update_label: Default::default(),
            quit,
            cfg,
        })
    }

    /// Keep the update item in step with the update state.
    fn refresh(&self) {
        let st = crate::update::status();
        let (label, enabled) = if !st.enabled {
            ("Check for Updates…".to_string(), false)
        } else if st.installing {
            ("Installing Update…".to_string(), false)
        } else if let Some(u) = &st.available {
            (format!("Install Update {}…", u.version), true)
        } else {
            ("Check for Updates…".to_string(), true)
        };
        if *self.update_label.borrow() != label {
            self.update.set_text(&label);
            *self.update_label.borrow_mut() = label;
        }
        self.update.set_enabled(enabled);
    }

    /// Handle one menu event; returns false when the user chose Quit.
    fn handle(&self, event: &MenuEvent, shutdown: &CancellationToken) -> bool {
        if event.id == self.open.id() {
            let url = format!("http://localhost:{}", self.cfg.port);
            if let Err(e) = open::that_detached(&url) {
                tracing::warn!("opening {url}: {e}");
            }
        } else if event.id == self.login.id() {
            // The item already toggled itself; apply the new state.
            let want = self.login.is_checked();
            match autostart::set(want, &self.cfg.server_args) {
                Ok(()) => tracing::info!("start at login: {}", if want { "on" } else { "off" }),
                Err(e) => {
                    tracing::warn!("changing start at login: {e:#}");
                    self.login.set_checked(autostart::is_enabled());
                }
            }
        } else if event.id == self.update.id() {
            // Through the local API, off the UI thread: the server does the
            // work (and restarts into the new version after installing).
            let port = self.cfg.port;
            match crate::update::status().available {
                Some(u) => {
                    std::thread::spawn(move || {
                        if let Err(e) = crate::instance::update_install(port, &u.version) {
                            tracing::warn!("update: {e:#}");
                        }
                    });
                }
                None => {
                    std::thread::spawn(move || {
                        if let Err(e) = crate::instance::update_check(port) {
                            tracing::warn!("update check: {e:#}");
                        }
                    });
                }
            }
        } else if event.id == self.quit.id() {
            tracing::info!("quit from the tray");
            shutdown.cancel();
            return false;
        }
        true
    }
}

/// Show the tray until Quit is chosen or the server stops (a message on
/// `server_stopped`). Must be called on the main thread. Returns an error if
/// no tray is available (e.g. a Linux server without a desktop session); the
/// caller then runs without one.
#[cfg(any(target_os = "macos", windows))]
pub fn run(
    cfg: TrayConfig,
    shutdown: CancellationToken,
    server_stopped: Receiver<()>,
) -> Result<()> {
    use std::time::Instant;
    use tao::event::{Event, StartCause};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::platform::run_return::EventLoopExtRunReturn;

    enum Wake {
        Menu(MenuEvent),
        ServerStopped,
    }

    let mut event_loop = EventLoopBuilder::<Wake>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        // Menu bar only: no Dock icon, no app switcher entry.
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }

    // Wake the loop directly for menu clicks and for the server stopping,
    // rather than polling: timers of a background app can be delayed by
    // seconds (macOS App Nap), which made Quit/stop feel stuck.
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        let _ = proxy.send_event(Wake::Menu(e));
    })));
    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        let _ = server_stopped.recv();
        let _ = proxy.send_event(Wake::ServerStopped);
    });

    let mut cfg = Some(cfg);
    let mut tray: Option<Tray> = None;
    let mut error = None;
    event_loop.run_return(|event, _, control_flow| {
        // Occasionally refresh the update item; everything else is event-driven.
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(2));
        match event {
            // macOS: the icon must be created once the loop is running.
            Event::NewEvents(StartCause::Init) => {
                match Tray::build(cfg.take().expect("built once")) {
                    Ok(t) => tray = Some(t),
                    Err(e) => {
                        error = Some(e);
                        *control_flow = ControlFlow::Exit;
                        return;
                    }
                }
            }
            Event::UserEvent(Wake::ServerStopped) => {
                *control_flow = ControlFlow::Exit;
                return;
            }
            Event::UserEvent(Wake::Menu(ev)) => {
                if let Some(t) = &tray
                    && !t.handle(&ev, &shutdown)
                {
                    *control_flow = ControlFlow::Exit;
                    return;
                }
            }
            _ => {}
        }
        if let Some(t) = &tray {
            t.refresh();
        }
    });
    MenuEvent::set_event_handler(None);
    match error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn run(
    cfg: TrayConfig,
    shutdown: CancellationToken,
    server_stopped: Receiver<()>,
) -> Result<()> {
    let tray = Tray::build(cfg)?;
    while server_stopped.try_recv().is_err() {
        tray.refresh();
        if let Ok(ev) = MenuEvent::receiver().recv_timeout(Duration::from_millis(500))
            && !tray.handle(&ev, &shutdown)
        {
            break;
        }
    }
    Ok(())
}

/// Full-colour tray icons by pixel size, smallest first: the app icon
/// (client/app-icon.png) rendered by scripts/tray-icons.py. Run that script
/// again after changing the app icon.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const COLOUR: &[(u32, &[u8])] = &[
    (
        16,
        include_bytes!("../../../client/src-tauri/icons/tray/tray-16.png"),
    ),
    (
        20,
        include_bytes!("../../../client/src-tauri/icons/tray/tray-20.png"),
    ),
    (
        24,
        include_bytes!("../../../client/src-tauri/icons/tray/tray-24.png"),
    ),
    (
        28,
        include_bytes!("../../../client/src-tauri/icons/tray/tray-28.png"),
    ),
    (
        32,
        include_bytes!("../../../client/src-tauri/icons/tray/tray-32.png"),
    ),
    (
        36,
        include_bytes!("../../../client/src-tauri/icons/tray/tray-36.png"),
    ),
    (
        40,
        include_bytes!("../../../client/src-tauri/icons/tray/tray-40.png"),
    ),
    (
        48,
        include_bytes!("../../../client/src-tauri/icons/tray/tray-48.png"),
    ),
    (
        64,
        include_bytes!("../../../client/src-tauri/icons/tray/tray-64.png"),
    ),
];

/// macOS menu bar template (black, play triangle cut out; macOS tints it),
/// 32x32 pixels drawn at 16x16 points.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const TEMPLATE: &[u8] = include_bytes!("../../../client/src-tauri/icons/tray/tray-template@2x.png");

/// The tray icon for this platform.
#[cfg(target_os = "macos")]
fn icon() -> Result<Icon> {
    let (rgba, w, h) = decode(TEMPLATE)?;
    Ok(Icon::from_rgba_with_scale(rgba, w, h, 2.0)?)
}

/// Windows: the size the taskbar draws small icons at for the current display
/// scaling (16 at 100%, 20 at 125%, 24 at 150%, ...), so Windows doesn't
/// have to rescale it. Must be called once the process is DPI aware (inside
/// the event loop).
#[cfg(windows)]
fn icon() -> Result<Icon> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
    let want = u32::try_from(unsafe { GetSystemMetrics(SM_CXSMICON) }).unwrap_or(16);
    let (rgba, w, h) = decode(pick(want))?;
    Ok(Icon::from_rgba(rgba, w, h)?)
}

/// Linux (StatusNotifierItem): the panel scales the icon to fit, so send the
/// largest.
#[cfg(not(any(target_os = "macos", windows)))]
fn icon() -> Result<Icon> {
    let (rgba, w, h) = decode(COLOUR[COLOUR.len() - 1].1)?;
    Ok(Icon::from_rgba(rgba, w, h)?)
}

/// The smallest colour icon at least `want` pixels wide, else the largest.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn pick(want: u32) -> &'static [u8] {
    COLOUR
        .iter()
        .find(|(n, _)| *n >= want)
        .unwrap_or(&COLOUR[COLOUR.len() - 1])
        .1
}

/// Decode one of the bundled PNGs (8-bit RGBA) to `(rgba, width, height)`.
fn decode(png_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32)> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png_bytes)).read_info()?;
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let frame = reader.next_frame(&mut buf)?;
    anyhow::ensure!(
        frame.color_type == png::ColorType::Rgba && frame.bit_depth == png::BitDepth::Eight,
        "tray icon is not 8-bit RGBA"
    );
    buf.truncate(frame.buffer_size());
    Ok((buf, frame.width, frame.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_icons_decode_at_their_sizes() {
        for (n, bytes) in COLOUR {
            let (rgba, w, h) = decode(bytes).unwrap();
            assert_eq!((w, h), (*n, *n));
            assert_eq!(rgba.len(), (n * n * 4) as usize);
        }
        let (_, w, h) = decode(TEMPLATE).unwrap();
        assert_eq!((w, h), (32, 32));
    }

    #[test]
    fn picks_the_nearest_size_up() {
        let size = |want| decode(pick(want)).unwrap().1;
        assert_eq!(size(16), 16);
        assert_eq!(size(18), 20);
        assert_eq!(size(30), 32);
        assert_eq!(size(200), 64);
    }
}
