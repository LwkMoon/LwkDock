//! `lwkdock --shot out.png [theme] [cursor 0..1 | settings | settings2 | bar | rest] [key=value ...]`
//! draws the dock into a picture, without showing anything on the screen.

use crate::app::{Screen, icon_size};
use crate::dock::{Dock, Kind, Metrics};
use crate::gfx::*;
use crate::settings::{self, Settings, Size};
use crate::status::{Network, Status};
use crate::{apps, bar, picture, prefs, theme};
use std::collections::HashMap;
use windows::Win32::Foundation::{E_INVALIDARG, RECT};
use windows::core::Result;

pub fn take(args: &[String]) -> Result<()> {
    let out = args.first().ok_or(E_INVALIDARG)?;
    let mut s: Settings = settings::load();
    let pins = s.pins.take().unwrap_or_else(apps::taskbar_pins);
    if let Some(id) = args.get(1) {
        s.theme = id.clone();
    }
    for a in args.iter().skip(3) {
        match a.split_once('=') {
            Some(("size", "small")) => s.size = Size::Small,
            Some(("size", "large")) => s.size = Size::Large,
            Some(("glass", v)) => s.glass = v.parse().unwrap_or(s.glass),
            Some(("tiles", v)) => s.tiles = v == "1",
            _ => {}
        }
    }
    let what = args.get(2).map(String::as_str).unwrap_or("rest");
    let gfx = Gfx::new()?;
    let screen = Screen::main();
    if what.starts_with("settings") {
        let to = Surface::memory(&gfx, (prefs::WIDTH * screen.scale) as u32, (prefs::HEIGHT * screen.scale) as u32)?;
        let state = prefs::State::on((what == "settings2") as usize);
        prefs::paint(&gfx, &to, screen.scale, &s, &state)?;
        return picture::save_png(&to.read(&gfx)?, out);
    }

    if what == "bar" {
        // Made up, so the picture tells nothing about this PC.
        let shown = bar::Shown {
            app: "Notepad".into(),
            title: "Ideas for the weekend.txt".into(),
            status: Status { network: Network::Wifi(70), battery: Some((82, false)) },
            volume: Some(0.5),
            clock: "Sun 27 Dec   21:04".into(),
            tray: true,
        };
        let strip = RECT { bottom: screen.all.top + (34.0 * screen.scale) as i32, ..screen.all };
        let back = picture::wallpaper(screen.all, strip);
        let to = Surface::memory(&gfx, back.sharp.width, back.sharp.height)?;
        let scene = gfx.scene(&back.sharp, &back.soft)?;
        bar::sample(&gfx, &to, screen.scale, &shown, (&scene, picture::bright(&back.soft)), theme::get(&s.theme), s.glass)?;
        return picture::save_png(&to.read(&gfx)?, out);
    }

    let width = picture::wide(&screen.work);
    let m = Metrics::new(&s, screen.scale, width as f32);
    let to = Surface::memory(&gfx, width as u32, m.height as u32)?;
    let mut dock = Dock::new(m);
    dock.gain = s.magnification;
    dock.show_bin = s.bin;
    dock.slide.jump(0.0);
    // Only pinned apps: what else is open is nobody's business.
    let mut open = apps::windows(&mut HashMap::new());
    open.retain(|w| pins.iter().any(|p| apps::belongs(p, &w.id)));
    for pin in dock.sync(&pins, &open) {
        let image = picture::icon(&pin.path, icon_size(&m, &s));
        if let Some(item) = dock.items.iter_mut().find(|i| i.kind == Kind::App && i.pin.path == pin.path) {
            item.bitmap = image.and_then(|i| to.bitmap(&i).ok());
            if item.pin.name.is_empty() {
                item.pin.name = apps::name_of(&pin);
            }
        }
    }
    dock.layout();
    if let Ok(at) = what.parse::<f32>() {
        dock.cursor.jump(dock.bar.x + dock.bar.w * at);
        dock.hover.jump(1.0);
    }
    (0..90).for_each(|_| dock.step(1.0 / 60.0));

    let r = screen.work;
    let strip = RECT { top: r.bottom - m.height as i32, ..r };
    let back = picture::wallpaper(screen.all, strip);
    let scene = gfx.scene(&back.sharp, &back.soft)?;
    dock.draw(&gfx, &to, &scene, theme::get(&s.theme), &s)?;
    let mut all = back.sharp;
    picture::over(&mut all, &to.read(&gfx)?, 0, 0);
    picture::save_png(&all, out)
}
