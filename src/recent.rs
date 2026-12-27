//! The files that were opened lately with one app, and what the app itself wants
//! in its menu. Windows keeps both in lists, and calls them by a name that can
//! be worked out from the app.

use crate::files::{Item, item_at};
use crate::settings::Pin;
use std::path::Path;
use windows::Win32::Storage::EnhancedStorage::PKEY_Title;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::*;
use windows::Win32::UI::Shell::*;
use windows::core::*;

/// So many at most, together with the folders.
pub const MOST: usize = 5;
const FOLDERS: usize = 3;

/// Something that an app put in its own list.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub title: String,
    exe: String,
    with: String,
    dir: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// For example the projects of an editor.
    pub folders: Vec<Link>,
    pub files: Vec<Item>,
    /// "New private window" of a browser.
    pub private: Option<Link>,
}

/// What the files are called in the menu. Those with the same name also tell
/// their folder.
pub fn words(files: &[Item]) -> Vec<String> {
    let twice = |f: &Item| files.iter().filter(|o| o.name.eq_ignore_ascii_case(&f.name)).count() > 1;
    let folder = |f: &Item| Some(Path::new(&f.path).parent()?.file_name()?.to_string_lossy().into_owned());
    files.iter().map(|f| folder(f).filter(|_| twice(f)).map_or(f.name.clone(), |d| format!("{} in {d}", f.name))).collect()
}

/// The names that Windows may use for an app. One that has not chosen a name
/// goes by its path, in which some folders are written as a number.
fn names(pin: &Pin, folders: &[(String, GUID)]) -> Vec<String> {
    let mut all = Vec::new();
    if !pin.app_id.is_empty() {
        all.push(pin.app_id.clone());
    }
    if !pin.exe.is_empty() {
        let low = pin.exe.to_lowercase();
        for (path, id) in folders {
            if low.strip_prefix(&path.to_lowercase()).is_some_and(|rest| rest.starts_with('\\')) {
                all.push(format!("{{{id:?}}}{}", &pin.exe[path.len()..]));
                break;
            }
        }
        all.push(pin.exe.clone());
    }
    all
}

/// The first that fits counts, so those that lie in others come first.
fn folders() -> Vec<(String, GUID)> {
    let path = |id: GUID| {
        let p = unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None) }.ok().map(crate::apps::take)?;
        (!p.is_empty()).then_some((p, id))
    };
    [FOLDERID_System, FOLDERID_ProgramFilesX64, FOLDERID_ProgramFilesX86, FOLDERID_Windows].into_iter().filter_map(path).collect()
}

/// The newest first, without files that are gone. Takes a moment.
pub fn of(pin: &Pin) -> Found {
    let names = names(pin, &folders());
    let mut found = Found::default();
    let groups = names.iter().find_map(|n| own_list(n).filter(|g| !g.is_empty())).unwrap_or_default();
    for (named, links) in groups {
        if named {
            // Other groups can be anything, like the songs of a player.
            let folders = links.into_iter().filter(|l| l.with.contains("--folder-uri"));
            found.folders.extend(folders.take(FOLDERS - found.folders.len()));
        } else {
            let private = |l: &Link| ["private", "incognito"].iter().any(|w| l.title.to_lowercase().contains(w));
            found.private = links.into_iter().find(private);
        }
    }
    found.files = names.iter().map(|n| ask(n).unwrap_or_default()).find(|f| !f.is_empty()).unwrap_or_default();
    found.files.truncate(MOST - found.folders.len());
    found
}

/// The number that Windows makes of a name.
fn number(name: &str) -> u64 {
    let mut sum = u64::MAX;
    for byte in name.to_uppercase().encode_utf16().flat_map(u16::to_le_bytes) {
        sum ^= byte as u64;
        for _ in 0..8 {
            sum = if sum & 1 == 1 { (sum >> 1) ^ 0x92C6_4265_D321_39A4 } else { sum >> 1 };
        }
    }
    sum
}

/// The list that the app made itself: groups with a name of their own, and
/// those without one.
fn own_list(name: &str) -> Option<Vec<(bool, Vec<Link>)>> {
    let dir = Path::new(&std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Recent\CustomDestinations");
    let bytes = std::fs::read(dir.join(format!("{:x}.customDestinations-ms", number(name)))).ok()?;
    let stream = unsafe { SHCreateMemStream(Some(&bytes)) }?;
    read(&bytes, |at| unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        stream.Seek(at as i64, STREAM_SEEK_SET, None)?;
        link.cast::<IPersistStream>()?.Load(&stream)?;
        let mut end = 0;
        stream.Seek(0, STREAM_SEEK_CUR, Some(&mut end))?;
        let text = |get: &dyn Fn(&mut [u16]) -> Result<()>| {
            let mut buf = [0u16; 2048];
            let _ = get(&mut buf);
            String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)])
        };
        let mut title = crate::apps::text(&link.cast()?, &PKEY_Title).unwrap_or_default();
        if title.starts_with('@') {
            title = text(&|b| SHLoadIndirectString(&HSTRING::from(&title), b, None));
        }
        let exe = text(&|b| link.GetPath(b, std::ptr::null_mut(), 0));
        Ok((Link { title, exe, with: text(&|b| link.GetArguments(b)), dir: text(&|b| link.GetWorkingDirectory(b)) }, end as usize))
    })
}

/// Goes through such a list. `link` reads one entry and tells where it ends.
fn read(bytes: &[u8], mut link: impl FnMut(usize) -> Result<(Link, usize)>) -> Option<Vec<(bool, Vec<Link>)>> {
    const LINK: [u8; 16] = [1, 0x14, 2, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
    let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let (mut at, mut groups) = (12, Vec::new());
    for _ in 0..number(4)?.min(20) {
        let kind = number(at)?;
        at += 4;
        match kind {
            // Its name comes first.
            0 => at += 2 + 2 * u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?) as usize,
            // Only stands for the recent files.
            1 => {
                at += 8;
                continue;
            }
            _ => {}
        }
        let count = number(at)?.min(100);
        at += 4;
        let mut links = Vec::new();
        for _ in 0..count {
            if bytes.get(at..at + 16)? != LINK {
                return Some(groups);
            }
            let (one, end) = link(at + 16).ok()?;
            at = end;
            // Lines between the entries have no name.
            if !one.title.is_empty() && !one.exe.is_empty() {
                links.push(one);
            }
        }
        // A mark at the end of each group.
        at += 4;
        groups.push((kind == 0, links));
    }
    Some(groups)
}

pub fn follow(link: Link) {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        if let Err(e) = crate::apps::start(&link.exe, &link.with, &link.dir) {
            log!("from the menu: {e}");
        }
        CoUninitialize();
    });
}

fn ask(name: &str) -> Result<Vec<Item>> {
    let mut all = Vec::new();
    unsafe {
        let lists: IApplicationDocumentLists = CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)?;
        lists.SetAppID(&HSTRING::from(name))?;
        let list: IObjectArray = lists.GetList(ADLT_RECENT, 40)?;
        for i in 0..list.GetCount()? {
            // Web pages are in there too, and are no files.
            let Ok(path) = list.GetAt::<IShellItem>(i).and_then(|f| f.GetDisplayName(SIGDN_FILESYSPATH)) else { continue };
            let path = crate::apps::take(path);
            // A PC in the network that is off would take very long to answer.
            if !path.starts_with(r"\\") {
                all.extend(item_at(&path));
            }
            if all.len() == MOST {
                break;
            }
        }
    }
    Ok(all)
}

/// Opens a file with this app, not with the one that is usual for it.
pub fn open(pin: &Pin, file: &Item) {
    let program = Path::new(&pin.exe).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    // Folders go to the file manager that is the default.
    if program == "explorer.exe" || program.is_empty() && !pin.app_id.contains('!') {
        return crate::apps::open(&file.path);
    }
    let (pin, path) = (pin.clone(), file.path.clone());
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let opened = if program.is_empty() { in_store_app(&pin.app_id, &path) } else { crate::apps::start(&pin.exe, &format!("\"{path}\""), "") };
        if let Err(e) = opened {
            log!("with its own app: {e}");
            crate::apps::open(&path);
        }
        CoUninitialize();
    });
}

unsafe fn in_store_app(id: &str, path: &str) -> Result<()> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        let items: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item)?;
        let apps: IApplicationActivationManager = CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
        let _ = CoAllowSetForegroundWindow(&apps, None);
        apps.ActivateForFile(&HSTRING::from(id), &items, w!("open")).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_worked_out_like_windows_does_it() {
        let folders = [(r"C:\Windows\System32".to_string(), FOLDERID_System), (r"C:\Windows".into(), FOLDERID_Windows)];
        let of = |exe: &str, id: &str| names(&Pin { exe: exe.into(), app_id: id.into(), ..Default::default() }, &folders);
        assert_eq!(of(r"c:\windows\system32\notepad.exe", "")[0], r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe");
        assert_eq!(of(r"C:\Windows\explorer.exe", "")[0], r"{F38BF404-1D43-42F2-9305-67DE0B28FC23}\explorer.exe");
        assert_eq!(of(r"C:\Windowsill\a.exe", "Its.Name"), ["Its.Name", r"C:\Windowsill\a.exe"]);
        assert!(of("", "").is_empty());
    }

    #[test]
    fn files_with_one_name_tell_their_folder() {
        let file = |path: &str| Item { name: path.rsplit('\\').next().unwrap().into(), path: path.into(), folder: false, size: 0, when: None };
        let files = [r"C:\a\index.html", r"C:\b\Index.html", r"C:\b\one.txt", r"C:\index.html"].map(file);
        assert_eq!(words(&files), ["index.html in a", "Index.html in b", "one.txt", "index.html"]);
    }

    #[test]
    fn numbers_are_those_of_windows() {
        assert_eq!(number(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe"), 0x9b9c_dc69_c1c2_4e2b);
    }

    #[test]
    fn lists_of_apps_are_read() {
        let mut b: Vec<u8> = [2u32, 3, 0, 0].iter().flat_map(|n| n.to_le_bytes()).collect();
        let one = |b: &mut Vec<u8>, n: u8| {
            b.extend([1, 0x14, 2, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
            b.push(n);
        };
        b.extend(3u16.to_le_bytes());
        b.extend("Old".encode_utf16().flat_map(u16::to_le_bytes));
        b.extend(2u32.to_le_bytes());
        one(&mut b, 1);
        one(&mut b, 0);
        b.extend([0xAB, 0xFB, 0xBF, 0xBA]);
        for n in [1u32, 2] {
            b.extend(n.to_le_bytes());
        }
        b.extend([0xAB, 0xFB, 0xBF, 0xBA]);
        for n in [2u32, 1] {
            b.extend(n.to_le_bytes());
        }
        one(&mut b, 7);
        b.extend([0xAB, 0xFB, 0xBF, 0xBA]);
        let link = |b: &[u8], at: usize| {
            let title = if b[at] == 0 { String::new() } else { b[at].to_string() };
            Ok((Link { title, exe: "x".into(), with: String::new(), dir: String::new() }, at + 1))
        };
        let groups = read(&b, |at| link(&b, at)).unwrap();
        let short: Vec<_> = groups.iter().map(|(n, l)| (*n, l.iter().map(|l| l.title.as_str()).collect::<Vec<_>>())).collect();
        assert_eq!(short, [(true, vec!["1"]), (false, vec!["7"])]);
        // Cut off anywhere, it must not fall over.
        for n in 0..b.len() {
            let _ = read(&b[..n], |at| if at < n { link(&b, at) } else { Err(Error::empty()) });
        }
    }

    /// Asks this PC, so only by hand. Says how much was found, not what.
    #[test]
    #[ignore]
    fn on_this_pc() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for exe in [r"C:\Windows\System32\notepad.exe", r"C:\Windows\explorer.exe", r"C:\No\such.exe"] {
            let app_id = if exe.ends_with("explorer.exe") { "Microsoft.Windows.Explorer" } else { "" };
            let start = std::time::Instant::now();
            let found = of(&Pin { exe: exe.into(), app_id: app_id.into(), ..Default::default() });
            println!("{exe}: {} in {} ms", found.files.len(), start.elapsed().as_millis());
            let found = found.files;
            assert!(found.len() <= MOST && found.iter().all(|f| Path::new(&f.path).exists()));
            assert_eq!(found.is_empty(), exe.contains("such"));
        }
    }
}
