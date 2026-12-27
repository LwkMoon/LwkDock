//! What the launcher can find: installed apps, Windows settings, and sums.

use crate::apps::take;
use crate::settings;
use std::cmp::Reverse;
use std::collections::HashMap;
use windows::Win32::UI::Shell::*;
use windows::core::*;

/// An app in the Start menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    /// The id Windows starts it by.
    pub id: String,
    /// An uninstaller, a manual, a link: only shown when searched for.
    pub dull: bool,
}

impl Entry {
    fn new(name: String, id: String) -> Self {
        let dull = dull(&name, &id);
        Self { name, id, dull }
    }

    /// For `apps::open`, and to get its icon.
    pub fn path(&self) -> String {
        format!("shell:AppsFolder\\{}", self.id)
    }
}

/// Everything in the Start menu, by name. Takes a moment.
pub fn installed() -> Vec<Entry> {
    let mut list = Vec::new();
    let mut read = || unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let all: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut item = [None];
            if all.Next(&mut item, None).is_err() {
                break;
            }
            let [Some(item)] = item else { break };
            let text = |kind| item.GetDisplayName(kind).map(take).unwrap_or_default();
            let entry = Entry::new(text(SIGDN_NORMALDISPLAY).trim().into(), text(SIGDN_PARENTRELATIVEPARSING));
            if !entry.name.is_empty() && !entry.id.is_empty() {
                list.push(entry);
            }
        }
        Result::Ok(())
    };
    if let Err(e) = read() {
        log!("list of apps: {e}");
    }
    list.sort_by_cached_key(|e| e.name.to_lowercase());
    list
}

fn dull(name: &str, id: &str) -> bool {
    const WORDS: [&str; 13] = [
        "uninstall",
        "readme",
        "help",
        "manual",
        "manuals",
        "documentation",
        "docs",
        "website",
        "license",
        "changelog",
        "faq",
        "faqs",
        "deinstall",
    ];
    let (name, id) = (name.to_lowercase(), id.to_lowercase());
    let link = [".url", ".txt", ".chm", ".html", ".htm", ".pdf", ".rtf"].iter().any(|e| id.ends_with(e));
    link || id.starts_with("http")
        || words(&name).any(|w| WORDS.contains(&w))
        || name.contains("release notes")
        || name.contains("read me")
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

/// How well a name fits, 0 is best. Both in small letters.
fn fit(name: &str, query: &str) -> Option<u32> {
    if name.starts_with(query) {
        return Some(0);
    }
    if words(name).any(|w| w.starts_with(query)) {
        return Some(1);
    }
    // "vis code" for Visual Studio Code.
    if words(query).count() > 1 && words(query).all(|q| words(name).any(|w| w.starts_with(q))) {
        return Some(1);
    }
    // "vsc" for the same.
    if query.chars().count() > 1 && words(name).filter_map(|w| w.chars().next()).collect::<String>().starts_with(query) {
        return Some(2);
    }
    name.contains(query).then_some(3)
}

/// How often each app was started from the launcher.
#[derive(Default)]
pub struct Used(HashMap<String, u32>);

impl Used {
    fn file() -> std::path::PathBuf {
        settings::dir().join("launcher.json")
    }

    pub fn load() -> Self {
        let text = std::fs::read_to_string(Self::file()).unwrap_or_default();
        Self(serde_json::from_str(&text).unwrap_or_default())
    }

    pub fn count(&mut self, id: &str) {
        let n = self.0.entry(id.into()).or_default();
        *n = n.saturating_add(1);
        if let Ok(text) = serde_json::to_string(&self.0) {
            let _ = std::fs::create_dir_all(settings::dir());
            let _ = std::fs::write(Self::file(), text);
        }
    }

    fn of(&self, id: &str) -> u32 {
        self.0.get(id).copied().unwrap_or(0)
    }
}

/// The apps for the first row: those used most, and until there are enough of
/// them, those with one of these names.
pub fn favourites(list: &[Entry], used: &Used, names: &[String], most: usize) -> Vec<usize> {
    let mut top: Vec<usize> = (0..list.len()).filter(|i| used.of(&list[*i].id) > 0).collect();
    top.sort_by_key(|i| Reverse(used.of(&list[*i].id)));
    for n in names {
        if let Some(i) = list.iter().position(|e| e.name.eq_ignore_ascii_case(n))
            && !top.contains(&i)
        {
            top.push(i);
        }
    }
    top.truncate(most);
    top
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    App(usize),
    /// A page of the Windows settings.
    Page(&'static Page),
    /// What a sum comes to.
    Sum(String),
    File(crate::files::Item),
}

pub fn search(list: &[Entry], used: &Used, query: &str, most: usize) -> Vec<Hit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (i, e) in list.iter().enumerate() {
        if let Some(fit) = fit(&e.name.to_lowercase(), &q) {
            let fit = fit * 2 + if e.dull { 20 } else { 0 };
            found.push(((fit, Reverse(used.of(&e.id)), e.name.len()), Hit::App(i)));
        }
    }
    for p in &PAGES {
        let fits = fit(&p.name.to_lowercase(), &q).into_iter().chain(words(p.also).any(|w| w.starts_with(&q)).then_some(2));
        if let Some(fit) = fits.min() {
            // After an app that fits as well.
            found.push(((fit * 2 + 1, Reverse(0), p.name.len()), Hit::Page(p)));
        }
    }
    found.sort_by_key(|f| f.0);
    sum(&q).map(Hit::Sum).into_iter().chain(found.into_iter().map(|f| f.1)).take(most).collect()
}

#[derive(Debug, PartialEq)]
pub struct Page {
    pub name: &'static str,
    /// Other words people look for.
    also: &'static str,
    pub open: &'static str,
}

const fn page(name: &'static str, also: &'static str, open: &'static str) -> Page {
    Page { name, also, open }
}

static PAGES: [Page; 30] = [
    page("Windows settings", "options preferences", "ms-settings:"),
    page("Display", "screen resolution brightness scale monitor", "ms-settings:display"),
    page("Night light", "blue evening", "ms-settings:nightlight"),
    page("Sound", "volume speaker microphone audio", "ms-settings:sound"),
    page("Notifications", "focus quiet", "ms-settings:notifications"),
    page("Power and sleep", "battery screen off", "ms-settings:powersleep"),
    page("Battery saver", "power energy", "ms-settings:batterysaver"),
    page("Storage", "disk space free drive", "ms-settings:storagesense"),
    page("About this PC", "system version memory ram processor", "ms-settings:about"),
    page("Bluetooth and devices", "headphones pair", "ms-settings:bluetooth"),
    page("Printers and scanners", "print", "ms-settings:printers"),
    page("Mouse", "pointer cursor speed", "ms-settings:mousetouchpad"),
    page("Touchpad", "gestures", "ms-settings:devices-touchpad"),
    page("Typing", "keyboard autocorrect", "ms-settings:typing"),
    page("Wi-Fi", "wifi wireless internet network", "ms-settings:network-wifi"),
    page("Network", "internet ethernet connection", "ms-settings:network"),
    page("VPN", "private network", "ms-settings:network-vpn"),
    page("Mobile hotspot", "share internet tethering", "ms-settings:network-mobilehotspot"),
    page("Airplane mode", "flight radio", "ms-settings:network-airplanemode"),
    page("Background", "wallpaper desktop picture", "ms-settings:personalization-background"),
    page("Colors", "dark mode light accent theme", "ms-settings:colors"),
    page("Lock screen", "picture", "ms-settings:lockscreen"),
    page("Apps and features", "uninstall remove programs", "ms-settings:appsfeatures"),
    page("Default apps", "browser open with", "ms-settings:defaultapps"),
    page("Startup apps", "autostart boot", "ms-settings:startupapps"),
    page("Accounts", "user sign in password", "ms-settings:yourinfo"),
    page("Date and time", "clock timezone", "ms-settings:dateandtime"),
    page("Language and region", "country keyboard", "ms-settings:regionlanguage"),
    page("Windows Update", "check updates", "ms-settings:windowsupdate"),
    page("Control Panel", "old classic", "control.exe"),
];

/// Works out something like "12*(3+4)". None if it is not a sum.
pub fn sum(text: &str) -> Option<String> {
    let text: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).map(|c| if matches!(c, 'x' | '×') { '*' } else { c }).collect();
    if !text.iter().any(char::is_ascii_digit) || !text.iter().skip(1).any(|c| "+-*/^%÷".contains(*c)) {
        return None;
    }
    let mut p = Sum { text: &text, at: 0, deep: 0 };
    let v = p.add()?;
    if p.at != text.len() || !v.is_finite() {
        return None;
    }
    // Enough digits for people, without 0.30000000000000004.
    let shown = if v != 0.0 && (v.abs() >= 1e15 || v.abs() < 1e-6) { format!("{v:e}") } else { format!("{v:.8}") };
    if shown.contains('e') {
        return Some(shown);
    }
    let short = shown.trim_end_matches('0').trim_end_matches('.');
    Some(if short == "-0" { "0" } else { short }.into())
}

struct Sum<'a> {
    text: &'a [char],
    at: usize,
    deep: u32,
}

impl Sum<'_> {
    fn next(&mut self, wanted: &str) -> Option<char> {
        let c = *self.text.get(self.at)?;
        wanted.contains(c).then(|| {
            self.at += 1;
            c
        })
    }

    fn add(&mut self) -> Option<f64> {
        let mut v = self.times()?;
        while let Some(c) = self.next("+-") {
            let w = self.times()?;
            v = if c == '+' { v + w } else { v - w };
        }
        Some(v)
    }

    fn times(&mut self) -> Option<f64> {
        let mut v = self.sign()?;
        while let Some(c) = self.next("*/÷") {
            let w = self.sign()?;
            v = if c == '*' { v * w } else { v / w };
        }
        Some(v)
    }

    fn sign(&mut self) -> Option<f64> {
        // Someone could type a thousand brackets.
        self.deep += 1;
        if self.deep > 100 {
            return None;
        }
        let v = if self.next("-").is_some() { -self.sign()? } else { self.power()? };
        self.deep -= 1;
        Some(v)
    }

    fn power(&mut self) -> Option<f64> {
        let mut v = if self.next("(").is_some() {
            let v = self.add()?;
            self.next(")")?;
            v
        } else {
            let from = self.at;
            while self.next("0123456789.").is_some() {}
            self.text[from..self.at].iter().collect::<String>().parse().ok()?
        };
        while self.next("%").is_some() {
            v /= 100.0;
        }
        Some(if self.next("^").is_some() { v.powf(self.sign()?) } else { v })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str]) -> Vec<Entry> {
        names.iter().map(|n| Entry::new((*n).into(), format!("id.{n}"))).collect()
    }
    fn names(l: &[Entry], hits: &[Hit]) -> Vec<String> {
        hits.iter()
            .map(|h| match h {
                Hit::App(i) => l[*i].name.clone(),
                Hit::Page(p) => format!("[{}]", p.name),
                Hit::Sum(s) => format!("={s}"),
                Hit::File(f) => f.name.clone(),
            })
            .collect()
    }

    #[test]
    fn the_best_fit_comes_first() {
        let l = list(&["Decode It", "Uninstall Code", "Visual Studio Code", "Codec Pack"]);
        let mut used = Used::default();
        assert_eq!(names(&l, &search(&l, &used, "code", 9)), ["Codec Pack", "Visual Studio Code", "Decode It", "Uninstall Code"]);
        assert_eq!(names(&l, &search(&l, &used, "VSC", 9)), ["Visual Studio Code"]);
        assert_eq!(names(&l, &search(&l, &used, "vis code", 9)), ["Visual Studio Code"]);
        // Among equals, the one used more.
        let l = list(&["Note One", "Notepad"]);
        used.0.insert("id.Note One".into(), 1);
        assert_eq!(names(&l, &search(&l, &used, "note", 9)), ["Note One", "Notepad"]);
        used.0.insert("id.Notepad".into(), 5);
        assert_eq!(names(&l, &search(&l, &used, "note", 9)), ["Notepad", "Note One"]);
        assert!(search(&l, &used, "  ", 9).is_empty());
    }

    #[test]
    fn settings_are_found_by_other_words_too() {
        let (l, used) = (list(&["Wallpaper Engine"]), Used::default());
        assert_eq!(names(&l, &search(&l, &used, "wallpaper", 9)), ["Wallpaper Engine", "[Background]"]);
        assert_eq!(names(&l, &search(&l, &used, "dark", 9)), ["[Colors]"]);
    }

    #[test]
    fn sums() {
        for (text, is) in [
            ("2+3*4", "14"),
            ("12 x (3 + 4)", "84"),
            ("0.1+0.2", "0.3"),
            ("-2^2", "-4"),
            ("2^3^2", "512"),
            ("200*15%", "30"),
            ("10/4", "2.5"),
            ("5-5", "0"),
            ("2*-3", "-6"),
        ] {
            assert_eq!(sum(text).as_deref(), Some(is), "{text}");
        }
        for text in ["7", "notepad++", "c++", "1/0", "2+", "(2+3", "-5", "3 apps", "", "2..5+1", "x"] {
            assert_eq!(sum(text), None, "{text}");
        }
        assert_eq!(sum(&("(".repeat(500) + "1+1")), None);
        assert_eq!(sum(&("1+".to_string() + &"-".repeat(500) + "1")), None);
    }

    #[test]
    fn uninstallers_and_links_are_dull() {
        for (n, id) in [("Uninstall X", "x"), ("X Help", "x"), ("X on the web", "https://x"), ("X", r"C:\x\readme.txt"), ("X Release Notes", "x")] {
            assert!(dull(n, id), "{n}");
        }
        for n in ["Notepad", "Helper Tool", "Docsify", "Manually"] {
            assert!(!dull(n, "x"), "{n}");
        }
    }

    #[test]
    fn the_first_row_fills_up_with_what_is_in_the_dock() {
        let l = list(&["A", "B", "C", "D"]);
        let mut used = Used::default();
        used.0.insert("id.C".into(), 3);
        let dock = ["d".to_string(), "C".into(), "Gone".into(), "A".into()];
        assert_eq!(favourites(&l, &used, &dock, 6), [2, 3, 0]);
        assert_eq!(favourites(&l, &used, &dock, 2), [2, 3]);
    }
}
