//! Compiles the glass shader, and embeds the icon, version info and manifest.

use std::ffi::{CString, c_char, c_void};
use std::{env, fs, path::Path, ptr};

#[link(name = "d3dcompiler")]
unsafe extern "system" {
    fn D3DCompile(
        src: *const u8,
        len: usize,
        name: *const c_char,
        defines: *const c_void,
        include: *mut c_void,
        entry: *const c_char,
        target: *const c_char,
        flags: u32,
        effect_flags: u32,
        code: *mut *mut c_void,
        errors: *mut *mut c_void,
    ) -> i32;
}

/// Reads an ID3DBlob: after the three IUnknown methods come pointer and size.
unsafe fn blob(p: *mut c_void) -> Vec<u8> {
    if p.is_null() {
        return Vec::new();
    }
    unsafe {
        let table = *(p as *const *const *const c_void);
        let data: extern "system" fn(*mut c_void) -> *const u8 = std::mem::transmute(*table.add(3));
        let size: extern "system" fn(*mut c_void) -> usize = std::mem::transmute(*table.add(4));
        std::slice::from_raw_parts(data(p), size(p)).to_vec()
    }
}

fn shader(src: &[u8], entry: &str, target: &str) -> Vec<u8> {
    const OPTIMIZE_MOST: u32 = 1 << 15;
    let (e, t) = (CString::new(entry).unwrap(), CString::new(target).unwrap());
    let (mut code, mut errors) = (ptr::null_mut(), ptr::null_mut());
    unsafe {
        let hr = D3DCompile(
            src.as_ptr(),
            src.len(),
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            e.as_ptr(),
            t.as_ptr(),
            OPTIMIZE_MOST,
            0,
            &mut code,
            &mut errors,
        );
        assert!(hr >= 0, "glass.hlsl: {}", String::from_utf8_lossy(&blob(errors)));
        blob(code)
    }
}

fn main() {
    for f in ["src/glass.hlsl", "assets/lwkdock.rc", "assets/lwkdock.ico", "assets/lwkdock.manifest"] {
        println!("cargo:rerun-if-changed={f}");
    }
    let out = env::var("OUT_DIR").unwrap();
    let out = Path::new(&out);
    let src = fs::read("src/glass.hlsl").unwrap();
    fs::write(out.join("glass_vs.cso"), shader(&src, "cover", "vs_4_0")).unwrap();
    fs::write(out.join("glass_ps.cso"), shader(&src, "glass", "ps_4_0")).unwrap();
    fs::write(out.join("soften_ps.cso"), shader(&src, "soften", "ps_4_0")).unwrap();

    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let comma = format!("{},0", version.replace('.', ","));
    let assets = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets").to_string_lossy().replace('\\', "/");
    let rc = fs::read_to_string("assets/lwkdock.rc").unwrap();
    let rc = rc.replace("@ASSETS@", &assets).replace("@VERSION_COMMA@", &comma).replace("@VERSION@", &version);
    fs::write(out.join("lwkdock.rc"), rc).unwrap();
    embed_resource::compile(out.join("lwkdock.rc"), embed_resource::NONE).manifest_required().unwrap();
}
