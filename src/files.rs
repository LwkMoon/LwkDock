//! Folders and files for the launcher: a few places, what was opened lately,
//! and a search in the index that Windows keeps.

// Windows decided on that.
#![allow(clippy::too_many_arguments)]

use crate::apps::take;
use std::ffi::c_void;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub name: String,
    pub path: String,
    pub folder: bool,
    pub size: u64,
    pub when: Option<SystemTime>,
}

impl Item {
    fn new(path: &Path, folder: bool, size: u64, when: Option<SystemTime>) -> Self {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Self { name, path: path.to_string_lossy().into_owned(), folder, size, when }
    }

    /// Files of one kind share one icon. Programs have their own.
    pub fn icon(&self) -> String {
        if self.folder {
            return "folder".into();
        }
        let end = Path::new(&self.name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if matches!(end.as_str(), "exe" | "lnk" | "ico" | "url") { self.path.clone() } else { format!(".{end}") }
    }

    /// What the picture of a photo or a video is known by. It has another one
    /// after it was changed.
    pub fn look(&self) -> Option<String> {
        const SEEN: [&str; 14] =
            ["jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "tif", "tiff", "mp4", "mov", "mkv", "avi", "webm"];
        let end = Path::new(&self.name).extension()?.to_string_lossy().to_lowercase();
        let when = self.when.and_then(|w| w.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        (!self.folder && SEEN.contains(&end.as_str())).then(|| format!("{LOOK}{when}:{}", self.path))
    }

    /// The name of the folder it lies in.
    pub fn parent(&self) -> String {
        let up = Path::new(&self.path).parent();
        up.map(|p| p.file_name().map_or(p.to_string_lossy(), |n| n.to_string_lossy()).into_owned()).unwrap_or_default()
    }
}

/// Before the names from `Item::look`.
pub const LOOK: &str = "look:";

/// Whether a file is only in the cloud: looking into it would download it.
pub fn in_the_cloud(path: &str) -> bool {
    use std::os::windows::fs::MetadataExt;
    const NOT_HERE: u32 = 0x1000 | 0x0004_0000 | 0x0040_0000;
    std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & NOT_HERE != 0)
}

/// The same for the icon, which most files do not have in them.
pub fn away(path: &str) -> bool {
    let own = path.rsplit('.').next().is_some_and(|e| ["exe", "ico", "lnk", "url"].iter().any(|o| e.eq_ignore_ascii_case(o)));
    own && !path.starts_with("shell:") && in_the_cloud(path)
}

/// A file by its path, if it is there.
pub fn item_at(path: &str) -> Option<Item> {
    let m = std::fs::metadata(path).ok()?;
    Some(Item::new(Path::new(path), m.is_dir(), m.len(), m.modified().ok()))
}

/// Where an icon is taken from, for the path of a file with it.
pub fn icon_source(item: &Item) -> String {
    // Folders can have an icon of their own, so this one is asked.
    if item.folder { std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()) } else { item.path.clone() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: &'static str,
    pub symbol: &'static str,
    /// None: what was opened lately.
    pub path: Option<String>,
}

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok().map(take).filter(|p| !p.is_empty()).map(PathBuf::from)
}

pub fn places() -> Vec<Place> {
    let mut list = vec![Place { name: "Recent", symbol: "\u{E823}", path: None }];
    let mut add = |name, symbol, path: Option<PathBuf>| {
        list.extend(path.filter(|p| p.is_dir()).map(|p| Place { name, symbol, path: Some(p.to_string_lossy().into_owned()) }));
    };
    let desktop = known(&FOLDERID_Desktop);
    let projects = [&desktop, &known(&FOLDERID_Documents), &known(&FOLDERID_Profile)];
    let projects = projects.into_iter().flatten().map(|p| p.join("Projects")).find(|p| p.is_dir());
    add("Desktop", "\u{E8FC}", desktop);
    add("Downloads", "\u{E896}", known(&FOLDERID_Downloads));
    add("Documents", "\u{E8A5}", known(&FOLDERID_Documents));
    add("Projects", "\u{E943}", projects);
    add("Pictures", "\u{E91B}", known(&FOLDERID_Pictures));
    add("Videos", "\u{E714}", known(&FOLDERID_Videos));
    add("Music", "\u{E8D6}", known(&FOLDERID_Music));
    list
}

/// What is in a folder. `when` picks the time that counts.
fn read_folder(folder: &str, when: impl Fn(&Metadata) -> Option<SystemTime>) -> Option<Vec<Item>> {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 2 | 4;
    let mut all = Vec::new();
    let entries = std::fs::read_dir(folder).inspect_err(|e| log!("folder: {e}")).ok()?;
    // Reading the details of a file here needs no other look at the disk.
    for e in entries.flatten() {
        if let Ok(m) = e.metadata()
            && m.file_attributes() & HIDDEN == 0
        {
            all.push(Item::new(&e.path(), m.is_dir() || e.path().is_dir(), m.len(), when(&m)));
        }
    }
    Some(all)
}

/// The newest things in a folder, and how many there are in all. None if it
/// cannot be read. What was copied or downloaded can be older than its place
/// here, so both times count.
pub fn newest(folder: &str, most: usize) -> (Option<Vec<Item>>, usize) {
    let Some(mut all) = read_folder(folder, |m| m.modified().ok().max(m.created().ok())) else { return (None, 0) };
    all.retain(|i| !unfinished(&i.name));
    let count = all.len();
    sort(&mut all, true);
    all.truncate(most);
    (Some(all), count)
}

/// A download that is still running, or a note that an app left to itself.
fn unfinished(name: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with("~$") || [".crdownload", ".part", ".partial", ".opdownload", ".tmp"].iter().any(|e| name.ends_with(e))
}

/// What is in a folder. Takes a moment.
pub fn list(folder: &str) -> Vec<Item> {
    let mut all = read_folder(folder, |m| m.modified().ok()).unwrap_or_default();
    let newest = known(&FOLDERID_Downloads).is_some_and(|d| d.as_os_str().eq_ignore_ascii_case(folder));
    sort(&mut all, newest);
    all.truncate(2000);
    all
}

fn sort(all: &mut [Item], newest: bool) {
    if newest {
        all.sort_by_key(|i| std::cmp::Reverse(i.when));
    } else {
        all.sort_by_cached_key(|i| (!i.folder, natural(&i.name)));
    }
}

/// So that "Part 2" comes before "Part 10".
fn natural(name: &str) -> Vec<(u64, String)> {
    let mut parts: Vec<(u64, String)> = Vec::new();
    let mut digits = false;
    for c in name.to_lowercase().chars() {
        if c.is_ascii_digit() {
            if !digits || parts.is_empty() {
                parts.push((0, String::new()));
            }
            let last = parts.last_mut().unwrap();
            last.0 = last.0.saturating_mul(10).saturating_add(c as u64 - '0' as u64);
        } else {
            if digits || parts.is_empty() {
                // Letters come after numbers.
                parts.push((u64::MAX, String::new()));
            }
            parts.last_mut().unwrap().1.push(c);
        }
        digits = c.is_ascii_digit();
    }
    parts
}

/// The files that were opened lately, the newest first.
pub fn recent() -> Vec<Item> {
    let Some(dir) = known(&FOLDERID_Recent) else { return Vec::new() };
    let mut links: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|e| e == "lnk"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    links.sort_by_key(|l| std::cmp::Reverse(l.0));
    let mut all: Vec<Item> = Vec::new();
    for (when, link) in links.into_iter().take(60) {
        let Some(path) = target(&link) else { continue };
        // A PC in the network that is off would take very long to answer.
        if path.starts_with(r"\\") || all.iter().any(|i| i.path.eq_ignore_ascii_case(&path)) {
            continue;
        }
        if let Ok(m) = std::fs::metadata(&path) {
            all.push(Item::new(Path::new(&path), m.is_dir(), m.len(), Some(when)));
        }
        if all.len() == 40 {
            break;
        }
    }
    all
}

fn target(link: &Path) -> Option<String> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        shell.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(link), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        shell.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let path = String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0)?]);
        (!path.is_empty()).then_some(path)
    }
}

/// "3 MB".
pub fn size(bytes: u64) -> String {
    let (mut v, mut unit) = (bytes as f64, 0);
    while v >= 999.5 && unit < 4 {
        (v, unit) = (v / 1024.0, unit + 1);
    }
    let name = ["bytes", "KB", "MB", "GB", "TB"][unit];
    if unit > 1 && v < 9.95 { format!("{v:.1} {name}") } else { format!("{v:.0} {name}") }
}

/// "5 min ago", "yesterday", "12 days ago".
pub fn ago(when: SystemTime) -> String {
    let s = when.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    let some = |n: u64, what: &str| if n == 1 { format!("1 {what} ago") } else { format!("{n} {what}s ago") };
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => some(s / 3600, "hour"),
        86_400..2_592_000 => some(s / 86_400, "day"),
        2_592_000..31_536_000 => some(s / 2_592_000, "month"),
        _ => some(s / 31_536_000, "year"),
    }
}

// ------------------------------------------------------------------ the search

// The index is only reachable through a database driver, and the calls for that
// need another feature of the `windows` crate. These few do.
#[interface("00020400-0000-0000-C000-000000000046")]
unsafe trait Object: IUnknown {
    fn count(&self, n: *mut u32) -> HRESULT;
    fn info(&self, i: u32, language: u32, info: *mut *mut c_void) -> HRESULT;
    fn ids(&self, none: *const GUID, names: *const PCWSTR, n: u32, language: u32, ids: *mut i32) -> HRESULT;
    fn invoke(
        &self,
        id: i32,
        none: *const GUID,
        language: u32,
        kind: u16,
        given: *const Given,
        result: *mut Value,
        problem: *mut c_void,
        wrong: *mut u32,
    ) -> HRESULT;
}

/// A VARIANT.
#[repr(C)]
#[derive(Default)]
struct Value {
    kind: u16,
    unused: [u16; 3],
    data: usize,
    more: usize,
}

#[repr(C)]
struct Given {
    values: *const Value,
    names: *const i32,
    n: u32,
    named: u32,
}

windows_core::link!("oleaut32.dll" "system" fn VariantClear(v: *mut Value) -> HRESULT);

const TEXT: u16 = 8;
const NUMBER: u16 = 3;
const OBJECT: u16 = 9;

impl Value {
    fn text(t: &str) -> Self {
        Self { kind: TEXT, data: BSTR::from(t).into_raw() as usize, ..Default::default() }
    }
    fn number(n: i32) -> Self {
        Self { kind: NUMBER, data: n as u32 as usize, ..Default::default() }
    }
}

impl Drop for Value {
    fn drop(&mut self) {
        unsafe {
            let _ = VariantClear(self);
        }
    }
}

impl Object {
    fn call(&self, name: &str, mut given: Vec<Value>) -> Result<Value> {
        let name = HSTRING::from(name);
        // The last one comes first.
        given.reverse();
        let (mut id, mut result) = (0, Value::default());
        unsafe {
            self.ids(&GUID::zeroed(), &PCWSTR(name.as_ptr()), 1, 0, &mut id).ok()?;
            let given = Given { values: given.as_ptr(), names: std::ptr::null(), n: given.len() as u32, named: 0 };
            // 1: a method.
            self.invoke(id, &GUID::zeroed(), 0, 1, &given, &mut result, std::ptr::null_mut(), std::ptr::null_mut()).ok()?;
        }
        Ok(result)
    }
}

/// An open connection to the index.
pub struct Index(Object);

impl Index {
    /// Takes a second or two.
    pub fn open() -> Result<Self> {
        unsafe {
            let object: Object = CoCreateInstance(&CLSIDFromProgID(w!("ADODB.Connection"))?, None, CLSCTX_INPROC_SERVER)?;
            object.call("Open", vec![Value::text("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")])?;
            Ok(Self(object))
        }
    }

    pub fn find(&self, query: &str) -> Result<Vec<Item>> {
        let Some(sql) = question(query, &std::env::var("USERPROFILE").unwrap_or_default()) else { return Ok(Vec::new()) };
        let mut rows = self.0.call("Execute", vec![Value::text(&sql)])?;
        if rows.kind != OBJECT || rows.data == 0 {
            return Ok(Vec::new());
        }
        // Takes it out of the value, which would free it too.
        rows.kind = 0;
        let rows = unsafe { Object::from_raw(rows.data as *mut c_void) };
        // 2: as text. Fails if there is nothing.
        let given = vec![Value::number(2), Value::number(-1), Value::text("\t"), Value::text("\n"), Value::text("")];
        let Ok(text) = rows.call("GetString", given) else { return Ok(Vec::new()) };
        if text.kind != TEXT || text.data == 0 {
            return Ok(Vec::new());
        }
        let lines = unsafe { PCWSTR(text.data as *const u16).to_string() }.unwrap_or_default();
        Ok(read(&lines, query))
    }
}

/// None if there is no word in it. Only letters and digits get into the
/// question, so nothing that was typed can change what is asked.
fn question(query: &str, home: &str) -> Option<String> {
    let words: Vec<String> =
        query.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| format!("\"{w}*\"")).collect();
    if words.is_empty() || query.trim().chars().count() < 2 || home.is_empty() {
        return None;
    }
    let mut names = words.join(" AND ");
    if words.len() > 1 {
        // "lwk dock" also finds "LwkDock".
        names = format!("({names}) OR \"{}*\"", query.chars().filter(|c| c.is_alphanumeric()).collect::<String>());
    }
    let home = home.replace('\\', "/").replace('\'', "''");
    Some(format!(
        "SELECT TOP 80 System.ItemUrl, System.ItemType FROM SystemIndex WHERE SCOPE='file:{home}' \
         AND NOT SCOPE='file:{home}/AppData' AND CONTAINS(System.FileName,'{names}') ORDER BY System.DateModified DESC"
    ))
}

/// Reads the answer, and puts names that begin with the query first.
fn read(lines: &str, query: &str) -> Vec<Item> {
    const JUNK: [&str; 6] = [r"\node_modules\", r"\target\", r"\.", r"\__pycache__\", r"\venv\", r"\site-packages\"];
    let query = query.trim().to_lowercase();
    let mut all = Vec::new();
    for line in lines.lines() {
        let Some((url, kind)) = line.split_once('\t') else { continue };
        let path = url.strip_prefix("file:").unwrap_or(url).trim_start_matches('/').replace('/', "\\");
        if path.is_empty() || JUNK.iter().any(|j| path.contains(j)) {
            continue;
        }
        all.push(Item::new(Path::new(&path), kind.trim().eq_ignore_ascii_case("directory"), 0, None));
    }
    // Keeps the newest first among equals.
    all.sort_by_key(|i| (!i.name.to_lowercase().starts_with(&query), !i.folder));
    all.truncate(12);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, folder: bool) -> Item {
        Item::new(&Path::new(r"C:\Users\me\Documents").join(name), folder, 0, None)
    }

    #[test]
    fn what_is_typed_cannot_change_the_question() {
        let q = question("it's \"x\" OR 1=1 --', DROP", r"C:\Users\O'Neil").unwrap();
        assert!(q.contains("'file:C:/Users/O''Neil'"));
        assert!(q.contains(r#"'("it*" AND "s*" AND "x*" AND "OR*" AND "1*" AND "1*" AND "DROP*") OR "itsxOR11DROP*"')"#), "{q}");
        assert_eq!(question("--", "C:\\x"), None);
        assert_eq!(question("a", "C:\\x"), None);
    }

    #[test]
    fn the_answer_is_sorted_and_without_junk() {
        let text = "file:C:/Users/me/My port.txt\t.txt\nfile:C:/a/node_modules/port\tDirectory\nfile:C:/a/.git/port\t.x\n\
                    file:C:/a/Portfolio\tDirectory\nfile:C:/a/port.pdf\t.pdf\nrubbish\n";
        let names: Vec<_> = read(text, "Port ").into_iter().map(|i| i.name).collect();
        assert_eq!(names, ["Portfolio", "port.pdf", "My port.txt"]);
        assert_eq!(read(text, "port")[2].path, r"C:\Users\me\My port.txt");
        assert_eq!(read(text, "port")[2].parent(), "me");
    }

    #[test]
    fn folders_first_and_numbers_in_order() {
        let mut all = vec![item("Part 10.txt", false), item("part 2.txt", false), item("Zoo", true), item("9", false), item("a", false)];
        sort(&mut all, false);
        let names: Vec<_> = all.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["Zoo", "9", "a", "Part 2.txt".to_lowercase().as_str(), "Part 10.txt"]);
    }

    #[test]
    fn files_of_a_kind_share_an_icon() {
        assert_eq!(item("a.PDF", false).icon(), ".pdf");
        assert_eq!(item("a.pdf", true).icon(), "folder");
        assert_eq!(item("a.exe", false).icon(), r"C:\Users\me\Documents\a.exe");
    }

    #[test]
    fn the_newest_come_first() {
        let dir = std::env::temp_dir().join(format!("lwkdock-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Folder")).unwrap();
        let back = |s| SystemTime::now() + std::time::Duration::from_secs(s);
        for (name, s) in [("a.txt", 100), ("b.png", 300), ("c.zip.crdownload", 400), ("~$d.docx", 500), ("e.txt", 200)] {
            std::fs::File::create(dir.join(name)).unwrap().set_modified(back(s)).unwrap();
        }
        let path = dir.to_string_lossy().into_owned();
        let (items, count) = newest(&path, 3);
        std::fs::remove_dir_all(&dir).unwrap();
        let items = items.unwrap();
        assert_eq!(items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["b.png", "e.txt", "a.txt"]);
        assert_eq!(count, 4);
        assert!(items[0].look().is_some_and(|l| l.starts_with(LOOK) && l.ends_with("b.png")) && items[1].look().is_none());
        assert_eq!(newest(&path, 3), (None, 0), "it is gone");
    }

    /// Asks this PC, so only by hand. Says how much was found, not what.
    #[test]
    #[ignore]
    fn on_this_pc() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let timed = |what: &str, f: &mut dyn FnMut() -> usize| {
            let start = std::time::Instant::now();
            let n = f();
            println!("{what}: {n} in {} ms", start.elapsed().as_millis());
            n
        };
        let mut index = None;
        timed("open", &mut || {
            index = Some(Index::open().unwrap());
            1
        });
        let index = index.unwrap();
        let there = |q: &str| index.find(q).unwrap().iter().filter(|i| Path::new(&i.path).exists() && i.folder == Path::new(&i.path).is_dir()).count();
        for q in ["port", "readme", "png", "lwk dock"] {
            let all = timed(q, &mut || index.find(q).unwrap().len());
            assert_eq!(there(q), all, "{q}: not all of them are there");
        }
        assert_eq!(timed("nothing", &mut || index.find("qqzzxxqqzz").unwrap().len()), 0);
        assert!(timed("recent", &mut || recent().len()) > 0);
        for p in places() {
            timed(p.name, &mut || p.path.as_deref().map_or(0, |p| list(p).len()));
        }
    }

    #[test]
    fn sizes_and_times_for_people() {
        assert_eq!((size(0), size(1536), size(5_500_000), size(1_048_575)), ("0 bytes".into(), "2 KB".into(), "5.2 MB".into(), "1.0 MB".into()));
        let back = |s| ago(SystemTime::now() - std::time::Duration::from_secs(s));
        assert_eq!((back(5), back(125), back(3700), back(200_000)), ("just now".into(), "2 min ago".into(), "1 hour ago".into(), "2 days ago".into()));
    }
}
