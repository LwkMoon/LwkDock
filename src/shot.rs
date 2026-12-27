//! `lwkdock --shot out.png [theme] [cursor 0..1 | settings | settings2 | bar | launcher | search | files | center | fan | menu | rest] [key=value ...]`
//! draws the dock into a picture, without showing anything on the screen.

use crate::app::{Screen, icon_size};
use crate::dock::{Dock, Kind, Metrics};
use crate::gfx::*;
use crate::settings::{self, Settings, Size};
use crate::status::{Network, Status};
use crate::{apps, bar, center, fan, files, find, launch, menu, picture, prefs, recent, system, theme, tray};
use std::collections::HashMap;
use windows::Win32::Foundation::{E_INVALIDARG, RECT};
use windows::core::Result;

/// A file that is made up: which ones there really are is nobody's business.
fn file(name: &str, days: u64) -> files::Item {
    files::Item {
        name: name.into(),
        path: format!(r"C:\Users\me\Documents\{name}"),
        folder: !name.contains('.'),
        size: 0,
        when: Some(std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400 + 60)),
    }
}

/// Icons for files that are made up.
fn file_icons(items: &[files::Item], shelf: &mut launch::Shelf, to: &Surface, size: i32) {
    for (i, from) in items.iter().map(|i| (i, if i.folder { files::icon_source(i) } else { i.name.clone() })) {
        let empty = std::env::temp_dir().join(&from);
        let made = !i.folder && !empty.exists() && std::fs::write(&empty, "").is_ok();
        let image = picture::icon(if i.folder { &from } else { empty.to_str().unwrap_or_default() }, size);
        if made {
            let _ = std::fs::remove_file(&empty);
        }
        shelf.icons.insert(i.icon(), image.and_then(|i| to.bitmap(&i).ok()));
    }
}

pub fn take(args: &[String]) -> Result<()> {
    let out = args.first().ok_or(E_INVALIDARG)?;
    let mut s: Settings = settings::load();
    let pins = s.pins.take().unwrap_or_else(apps::taskbar_pins);
    if let Some(id) = args.get(1) {
        s.theme = id.clone();
    }
    let (mut numbers, mut news) = (false, Vec::new());
    for a in args.iter().skip(3) {
        match a.split_once('=') {
            Some(("size", "small")) => s.size = Size::Small,
            Some(("size", "large")) => s.size = Size::Large,
            Some(("glass", v)) => s.glass = v.parse().unwrap_or(s.glass),
            Some(("tiles", v)) => s.tiles = v == "1",
            Some(("numbers", v)) => numbers = v == "1",
            // `news=2:3`: the second app has three.
            Some(("news", v)) => news.extend(v.split_once(':').and_then(|(i, n)| Some((i.parse::<usize>().ok()?, n.parse::<u32>().ok()?)))),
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
            open: false,
        };
        let strip = RECT { bottom: screen.all.top + (34.0 * screen.scale) as i32, ..screen.all };
        let back = picture::wallpaper(screen.all, strip);
        let to = Surface::memory(&gfx, back.sharp.width, back.sharp.height)?;
        let scene = gfx.scene(&back.sharp, &back.soft)?;
        bar::sample(&gfx, &to, screen.scale, &shown, (&scene, picture::bright(&back.soft)), theme::get(&s.theme), s.glass)?;
        return picture::save_png(&to.read(&gfx)?, out);
    }

    if what == "center" {
        let at = center::place(screen.all.right - 210, screen.all.top + (34.0 * screen.scale) as i32, screen.all, screen.scale);
        let to = Surface::memory(&gfx, picture::wide(&at) as u32, picture::high(&at) as u32)?;
        // Made up, except with `real=1`: then only for whoever builds this.
        let real = args.iter().any(|a| a == "real=1");
        let icons = if real { tray::read(true) } else { Vec::new() };
        let mut tiles = center::tiles(&icons, |i| to.bitmap(i).ok());
        for (name, from) in [("Paint", "mspaint"), ("Notepad", "notepad"), ("Character Map", "charmap"), ("Volume", "SndVol"), ("Calculator", "calc")] {
            let image = picture::icon(&format!(r"C:\Windows\System32\{from}.exe"), (18.0 * screen.scale) as i32);
            if !real && let Some(bitmap) = image.and_then(|i| to.bitmap(&i).ok()) {
                tiles.push(center::Tile { name: name.into(), bitmap: Some(bitmap), wide: 18.0 * screen.scale });
            }
        }
        let playing = Some(system::Playing { title: "Moonlight Sonata".into(), artist: "Beethoven".into(), on: true });
        let system = system::State { wifi: Some(true), bluetooth: Some(false), brightness: Some(70), playing, dark: true };
        let shown = center::Shown { system, volume: Some(0.45), battery: Some((82, false)), awake: false, tray: tiles };
        let state = center::State::new(shown, 260.0);
        let back = picture::wallpaper(screen.all, at);
        let scene = gfx.scene(&back.sharp, &back.soft)?;
        center::paint(&gfx, &to, screen.scale, &scene, (theme::get(&s.theme), s.glass), &state)?;
        let mut all = back.sharp;
        picture::over(&mut all, &to.read(&gfx)?, 0, 0);
        return picture::save_png(&all, out);
    }

    if what == "menu" {
        use menu::{Do, entry};
        let files: Vec<_> = ["To do.txt", "Budget.txt", "Guitar chords.txt", "Letter to the moon.txt", "Recipes.txt"].map(|n| file(n, 1)).into();
        let mut groups = vec![
            vec![entry("To do.txt - Notepad", Do::Show(0))],
            files.iter().map(|f| entry(&f.name, Do::File(f.clone()))).collect(),
            vec![entry("New window", Do::Open), entry("Remove from dock", Do::Keep), entry("Close", Do::CloseAll)],
        ];
        // `real=2` is the third pin. Only for whoever builds this.
        let real = args.iter().find_map(|a| a.strip_prefix("real=")?.parse::<usize>().ok());
        let mut all = files.clone();
        if let Some(pin) = real.and_then(|i| pins.get(i)) {
            let found = recent::of(pin);
            all = found.files.clone();
            groups[0][0].words = "A window".into();
            groups[1] = found.folders.into_iter().map(|l| entry(&l.title.clone(), Do::Folder(l))).collect();
            groups[1].extend(recent::words(&found.files).iter().zip(found.files).map(|(w, f)| entry(w, Do::File(f))));
            groups[2].splice(1..1, found.private.map(|l| entry("New private window", Do::Private(l))));
        }
        let place = menu::Place { x: (screen.all.left + screen.all.right) / 2, bottom: screen.work.bottom - 60, work: screen.work, s: screen.scale };
        let (mut state, at) = menu::State::new(groups, &place, |t| gfx.text_width(t, 13.0 * place.s, false) / place.s);
        state.marked = Some(2);
        let to = Surface::memory(&gfx, picture::wide(&at) as u32, picture::high(&at) as u32)?;
        let mut shelf = launch::Shelf::default();
        file_icons(&all, &mut shelf, &to, (launch::ICON * screen.scale) as i32);
        let back = picture::wallpaper(screen.all, at);
        let scene = gfx.scene(&back.sharp, &back.soft)?;
        menu::paint(&gfx, &to, screen.scale, &scene, (theme::get(&s.theme), s.glass), &state, &shelf)?;
        let mut all = back.sharp;
        picture::over(&mut all, &to.read(&gfx)?, 0, 0);
        return picture::save_png(&all, out);
    }

    if what == "fan" {
        let some = ["To do.txt", "Moon.png", "Recipes", "Budget.txt", "Holiday by the sea, the best ones.jpg", "Guitar chords.txt", "Song.mp3", "Letters"];
        let items: Vec<_> = some.iter().map(|n| file(n, 1)).collect();
        // `items=0`, for a picture of an empty folder.
        let items = if args.iter().any(|a| a == "items=0") { Vec::new() } else { items };
        let place = fan::Place { x: (screen.all.left + screen.all.right) / 2, bottom: screen.work.bottom - 60, work: screen.work, s: screen.scale };
        let news = fan::News { folder: String::new(), count: if items.is_empty() { 0 } else { items.len() + 34 }, items: Some(items.clone()) };
        let (mut state, at) = fan::State::new(&gfx, &place, &news);
        state.settle(Some(1));
        let to = Surface::memory(&gfx, picture::wide(&at) as u32, picture::high(&at) as u32)?;
        let mut shelf = launch::Shelf::default();
        file_icons(&items, &mut shelf, &to, (launch::ICON * screen.scale) as i32);
        fan::paint(&gfx, &to, screen.scale, theme::get(&s.theme), &state, &shelf)?;
        let mut all = picture::wallpaper(screen.all, at).sharp;
        picture::over(&mut all, &to.read(&gfx)?, 0, 0);
        return picture::save_png(&all, out);
    }

    if matches!(what, "launcher" | "search" | "files") {
        // Only apps that come with Windows: what else is installed is nobody's
        // business.
        const KNOWN: &str = "Alarms & Clock,Calculator,Calendar,Camera,Character Map,Command Prompt,Control Panel,File Explorer,Mail,Maps,\
            Microsoft Edge,Microsoft Store,Movies & TV,Notepad,Paint,Photos,Remote Desktop Connection,Settings,Snipping Tool,Sticky Notes,\
            Task Manager,Voice Recorder,Weather,Windows PowerShell,Windows Security,WordPad,Magnifier,Run,Resource Monitor,Disk Cleanup";
        let mut shelf = launch::Shelf { read: Some(std::time::Instant::now()), ..Default::default() };
        shelf.list = find::installed();
        shelf.places = files::places();
        shelf.list.retain(|e| KNOWN.split(',').any(|k| k.trim() == e.name));
        let (w, h) = launch::outside(launch::HEIGHT);
        let size = |v: f32| (v * screen.scale).ceil() as i32;
        let left = (screen.all.left + screen.all.right - size(w)) / 2;
        let at = RECT { left, right: left + size(w), top: screen.work.bottom - 60 - size(h), bottom: screen.work.bottom - 60 };
        let to = Surface::memory(&gfx, size(w) as u32, size(h) as u32)?;
        for e in &shelf.list {
            let mut image = picture::icon(&e.path(), size(launch::ICON));
            image.iter_mut().for_each(picture::round);
            shelf.icons.insert(e.id.clone(), image.and_then(|i| to.bitmap(&i).ok()));
        }
        let mut state = launch::State::new(launch::HEIGHT, 120.0);
        state.fill(&shelf, &["Notepad", "Photos", "Calculator", "Paint", "Settings", "Microsoft Edge"].map(String::from));
        let some = ["Camping", "Letters", "Recipes", "Budget.txt", "Calendar 2027.pdf", "Guitar chords.txt", "Holiday.jpg", "Moon.png", "To do.txt"];
        let items: Vec<_> = some.iter().zip([2, 40, 9, 1, 3, 75, 130, 5, 0]).map(|(n, d)| file(n, d)).collect();
        file_icons(&items, &mut shelf, &to, size(launch::ICON));
        if what == "search" {
            state.ask("ca".into(), &shelf);
            state.take_found("ca", &[file("Camping", 0), file("Calendar 2027.pdf", 0)], &shelf);
        }
        if what == "files" {
            let documents = shelf.places.iter().find(|p| p.name == "Documents").and_then(|p| p.path.clone());
            state.go(documents.clone(), &shelf);
            state.fill_folder(&documents, &items);
        }
        let back = picture::wallpaper(screen.all, at);
        let scene = gfx.scene(&back.sharp, &back.soft)?;
        launch::paint(&gfx, &to, screen.scale, &scene, (theme::get(&s.theme), s.glass), &state, &shelf)?;
        let mut all = back.sharp;
        picture::over(&mut all, &to.read(&gfx)?, 0, 0);
        return picture::save_png(&all, out);
    }

    let width = picture::wide(&screen.work);
    let m = Metrics::new(&s, screen.scale, width as f32);
    let to = Surface::memory(&gfx, width as u32, m.height as u32)?;
    let mut dock = Dock::new(m);
    dock.gain = s.magnification;
    dock.show_bin = s.bin;
    dock.slide.jump(0.0);
    dock.numbers.to = numbers as i32 as f32;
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
    for (i, n) in news {
        if let Some(item) = dock.items.get_mut(i) {
            (item.call.to, item.news) = (1.0, n);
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
