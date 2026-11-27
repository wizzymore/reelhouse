//! Menu bar / system tray icon for the background server.
//!
//! - macOS / Windows: tray-icon on a `tao` event loop on the main thread (no
//!   Dock icon on macOS).
//! - Linux: tray-icon's KSNI backend (StatusNotifierItem over D-Bus): no GTK,
//!   no event loop.
//!
//! The server runs on its own thread; `server_running` turns false when it
//! stops for any reason, and the tray then exits too.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
    quit: MenuItem,
    cfg: TrayConfig,
}

impl Tray {
    fn build(cfg: TrayConfig) -> Result<Self> {
        let title = MenuItem::new(format!("Reelhouse: {}", cfg.server_name), false, None);
        let open = MenuItem::new("Open Reelhouse", true, None);
        let login = CheckMenuItem::new("Start at Login", true, autostart::is_enabled(), None);
        let quit = MenuItem::new("Quit Reelhouse", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &title,
            &PredefinedMenuItem::separator(),
            &open,
            &login,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;

        let builder = TrayIconBuilder::new()
            .with_tooltip(format!("Reelhouse: {}", cfg.server_name))
            .with_menu(Box::new(menu));
        // macOS tints a template icon to match light/dark menu bars.
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon(true));
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon(false));
        let icon = builder.build()?;
        Ok(Self {
            _icon: icon,
            open,
            login,
            quit,
            cfg,
        })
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
        } else if event.id == self.quit.id() {
            tracing::info!("quit from the tray");
            shutdown.cancel();
            return false;
        }
        true
    }
}

/// Show the tray until Quit is chosen or the server stops. Must be called on
/// the main thread. Returns an error if no tray is available (e.g. a Linux
/// server without a desktop session); the caller then runs without one.
#[cfg(any(target_os = "macos", windows))]
pub fn run(
    cfg: TrayConfig,
    shutdown: CancellationToken,
    server_running: Arc<AtomicBool>,
) -> Result<()> {
    use std::time::Instant;
    use tao::event::{Event, StartCause};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::platform::run_return::EventLoopExtRunReturn;

    let mut event_loop = EventLoopBuilder::new().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        // Menu bar only: no Dock icon, no app switcher entry.
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }

    let mut cfg = Some(cfg);
    let mut tray: Option<Tray> = None;
    let mut error = None;
    event_loop.run_return(|event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(250));
        // macOS: the icon must be created once the loop is running.
        if let Event::NewEvents(StartCause::Init) = event {
            match Tray::build(cfg.take().expect("built once")) {
                Ok(t) => tray = Some(t),
                Err(e) => {
                    error = Some(e);
                    *control_flow = ControlFlow::Exit;
                    return;
                }
            }
        }
        if let Some(t) = &tray {
            while let Ok(ev) = MenuEvent::receiver().try_recv() {
                if !t.handle(&ev, &shutdown) {
                    *control_flow = ControlFlow::Exit;
                }
            }
        }
        if !server_running.load(Ordering::Relaxed) {
            *control_flow = ControlFlow::Exit;
        }
    });
    match error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn run(
    cfg: TrayConfig,
    shutdown: CancellationToken,
    server_running: Arc<AtomicBool>,
) -> Result<()> {
    let tray = Tray::build(cfg)?;
    while server_running.load(Ordering::Relaxed) {
        if let Ok(ev) = MenuEvent::receiver().recv_timeout(Duration::from_millis(500)) {
            if !tray.handle(&ev, &shutdown) {
                break;
            }
        }
    }
    Ok(())
}

/// The app icon (rounded square with a play triangle), drawn in code so no
/// image decoder is needed. `template`: black on transparent with the
/// triangle cut out (macOS tints it); otherwise amber with a dark triangle.
fn icon(template: bool) -> Icon {
    const N: u32 = 64;
    let (bg, fg): ([u8; 4], [u8; 4]) = if template {
        ([0, 0, 0, 255], [0, 0, 0, 0])
    } else {
        ([0xF2, 0xA9, 0x3B, 255], [0x1A, 0x13, 0x06, 255])
    };
    let inside_rounded = |x: f32, y: f32| {
        let (lo, hi, r) = (4.0, N as f32 - 4.0, 14.0);
        if x < lo || x >= hi || y < lo || y >= hi {
            return false;
        }
        let cx = x.clamp(lo + r, hi - r);
        let cy = y.clamp(lo + r, hi - r);
        (x - cx).powi(2) + (y - cy).powi(2) <= r * r
    };
    // Play triangle.
    let (a, b, c) = ((25.0, 18.0), (25.0, 46.0), (48.0, 32.0));
    let side = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| {
        (p.0 - r.0) * (q.1 - r.1) - (q.0 - r.0) * (p.1 - r.1)
    };
    let inside_tri = |x: f32, y: f32| {
        let p = (x, y);
        let (d1, d2, d3) = (side(p, a, b), side(p, b, c), side(p, c, a));
        !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
    };
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let px = if !inside_rounded(fx, fy) {
                [0, 0, 0, 0]
            } else if inside_tri(fx, fy) {
                fg
            } else {
                bg
            };
            rgba.extend_from_slice(&px);
        }
    }
    Icon::from_rgba(rgba, N, N).expect("valid icon")
}
