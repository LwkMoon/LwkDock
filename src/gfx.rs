//! Drawing. Direct3D draws the glass, Direct2D everything that lies on it, and
//! DirectComposition puts the result on the screen, transparent where nothing
//! was drawn. All sizes are in pixels.

use crate::picture::Image;
use crate::theme::Color;
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::*;
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn grow(&self, by: f32) -> Self {
        Self::new(self.x - by, self.y - by, self.w + 2.0 * by, self.h + 2.0 * by)
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    Normal,
    Bold,
    Symbols,
}

impl From<bool> for Face {
    fn from(bold: bool) -> Self {
        if bold { Face::Bold } else { Face::Normal }
    }
}

/// The constants of glass.hlsl, in the same order.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Glass {
    pub view: [f32; 2],
    pub scale: f32,
    pub radius: f32,
    pub slab: [f32; 4],
    pub tint: Color,
    pub rim: Color,
    pub halo: Color,
    pub cursor: [f32; 4],
    pub opacity: f32,
    pub shadow: f32,
    pub bend: f32,
    pub tail: f32,
}

/// What lies behind the glass, on the graphics card.
pub struct Scene([Option<ID3D11ShaderResourceView>; 2]);

impl Scene {
    pub fn of(sharp: &Target, soft: &Target) -> Self {
        Self([Some(sharp.view.clone()), Some(soft.view.clone())])
    }
}

/// A picture on the graphics card that can be drawn on, and looked at.
pub struct Target {
    pub texture: ID3D11Texture2D,
    size: (f32, f32),
    view: ID3D11ShaderResourceView,
    to: ID3D11RenderTargetView,
}

pub struct Gfx {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    dxgi: IDXGIFactory2,
    d2d_device: ID2D1Device,
    composition: IDCompositionDevice,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    soften: ID3D11PixelShader,
    constants: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    write: IDWriteFactory,
    font: HSTRING,
    formats: RefCell<HashMap<(u32, Face, Align), IDWriteTextFormat>>,
    moon: ID2D1PathGeometry,
}

const PIXELS: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

impl Gfx {
    pub fn new() -> Result<Self> {
        unsafe {
            let (mut device, mut context) = (None, None);
            // The graphics card, or the processor if there is none that works.
            for kind in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
                let made = D3D11CreateDevice(
                    None,
                    kind,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                );
                if made.is_ok() {
                    break;
                }
            }
            let device: ID3D11Device = device.ok_or(E_FAIL)?;
            let context = context.ok_or(E_FAIL)?;
            let dxgi_device: IDXGIDevice1 = device.cast()?;
            let _ = dxgi_device.SetMaximumFrameLatency(1);
            let dxgi: IDXGIFactory2 = dxgi_device.GetAdapter()?.GetParent()?;

            let (mut vertex, mut pixel, mut soften) = (None, None, None);
            let (mut constants, mut sampler) = (None, None);
            device.CreateVertexShader(include_bytes!(concat!(env!("OUT_DIR"), "/glass_vs.cso")), None, Some(&mut vertex))?;
            device.CreatePixelShader(include_bytes!(concat!(env!("OUT_DIR"), "/glass_ps.cso")), None, Some(&mut pixel))?;
            device.CreatePixelShader(include_bytes!(concat!(env!("OUT_DIR"), "/soften_ps.cso")), None, Some(&mut soften))?;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Glass>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            device.CreateBuffer(&desc, None, Some(&mut constants))?;
            let desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            device.CreateSamplerState(&desc, Some(&mut sampler))?;

            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self {
                d2d_device: d2d.CreateDevice(&dxgi_device)?,
                composition: DCompositionCreateDevice(&dxgi_device)?,
                vertex: vertex.ok_or(E_FAIL)?,
                pixel: pixel.ok_or(E_FAIL)?,
                soften: soften.ok_or(E_FAIL)?,
                constants: constants.ok_or(E_FAIL)?,
                sampler: sampler.ok_or(E_FAIL)?,
                font: pick_font(&write),
                formats: RefCell::default(),
                moon: moon(&d2d)?,
                device,
                context,
                dxgi,
                write,
            })
        }
    }

    fn texture(&self, img: &Image) -> Result<ID3D11ShaderResourceView> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: img.width,
            Height: img.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA { pSysMem: img.pixels.as_ptr() as _, SysMemPitch: img.width * 4, SysMemSlicePitch: 0 };
        let (mut texture, mut view) = (None, None);
        unsafe {
            self.device.CreateTexture2D(&desc, Some(&data), Some(&mut texture))?;
            self.device.CreateShaderResourceView(&texture.ok_or(E_FAIL)?, None, Some(&mut view))?;
        }
        view.ok_or(E_FAIL.into())
    }

    pub fn scene(&self, sharp: &Image, soft: &Image) -> Result<Scene> {
        Ok(Scene([Some(self.texture(sharp)?), Some(self.texture(soft)?)]))
    }

    pub fn target(&self, width: u32, height: u32) -> Result<Target> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let (mut texture, mut view, mut to) = (None, None, None);
        unsafe {
            self.device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture = texture.ok_or(E_FAIL)?;
            self.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            self.device.CreateRenderTargetView(&texture, None, Some(&mut to))?;
            Ok(Target { texture, size: (width as f32, height as f32), view: view.ok_or(E_FAIL)?, to: to.ok_or(E_FAIL)? })
        }
    }

    /// Fetches a picture from the graphics card.
    pub fn read(&self, texture: &ID3D11Texture2D) -> Result<Image> {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            let (width, height) = (desc.Width, desc.Height);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut copy = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut copy))?;
            let copy = copy.ok_or(E_FAIL)?;
            self.context.CopyResource(&copy, texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let row = width as usize * 4;
            let mut pixels = Vec::with_capacity(row * height as usize);
            for y in 0..height as usize {
                pixels.extend_from_slice(std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize), row));
            }
            self.context.Unmap(&copy, 0);
            Ok(Image { width, height, pixels })
        }
    }

    /// Blurs from left to right while it gets smaller, or from top to bottom.
    pub fn soften(&self, from: &Target, to: &Target, down: bool) {
        let (w, h) = to.size;
        let slab = if down { [0.0, 1.0 / h, 0.0, 0.0] } else { [1.0 / w, 0.0, 0.0, 0.25 / h] };
        self.cover(&to.to, &self.soften, &Glass { view: [w, h], slab, ..Default::default() }, &[Some(from.view.clone())]);
    }

    /// Runs a shader for every pixel.
    fn cover(&self, to: &ID3D11RenderTargetView, shader: &ID3D11PixelShader, values: &Glass, from: &[Option<ID3D11ShaderResourceView>]) {
        unsafe {
            let c = &self.context;
            c.UpdateSubresource(&self.constants, 0, None, values as *const _ as _, 0, 0);
            c.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            let port = D3D11_VIEWPORT { Width: values.view[0], Height: values.view[1], MaxDepth: 1.0, ..Default::default() };
            c.RSSetViewports(Some(&[port]));
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.IASetInputLayout(None);
            c.VSSetShader(&self.vertex, None);
            c.PSSetShader(shader, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.PSSetShaderResources(0, Some(from));
            c.Draw(3, 0);
            c.OMSetRenderTargets(None, None);
            // What was drawn on may be looked at next, and the other way round.
            c.PSSetShaderResources(0, Some(&[None, None]));
        }
    }

    fn format(&self, size: f32, face: Face, align: Align) -> Result<IDWriteTextFormat> {
        let key = ((size * 10.0) as u32, face, align);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        unsafe {
            // In Windows 10 and 11.
            let symbols = HSTRING::from("Segoe MDL2 Assets");
            let weight = if face == Face::Bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let f = self.write.CreateTextFormat(
                if face == Face::Symbols { &symbols } else { &self.font },
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            // Long names end in "…".
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            f.SetTrimming(&trim, &self.write.CreateEllipsisTrimmingSign(&f)?)?;
            self.formats.borrow_mut().insert(key, f.clone());
            Ok(f)
        }
    }

    pub fn text_width(&self, text: &str, size: f32, bold: bool) -> f32 {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let measure = || unsafe {
            let layout = self.write.CreateTextLayout(&wide, &self.format(size, bold.into(), Align::Left)?, 10_000.0, 100.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            Result::Ok(m.widthIncludingTrailingWhitespace)
        };
        measure().unwrap_or(0.0)
    }
}

fn pick_font(write: &IDWriteFactory) -> HSTRING {
    let known = |name: &HSTRING| unsafe {
        let mut fonts = None;
        write.GetSystemFontCollection(&mut fonts, false).ok()?;
        let (mut index, mut exists) = (0, BOOL(0));
        fonts?.FindFamilyName(name, &mut index, &mut exists).ok()?;
        exists.as_bool().then_some(())
    };
    let new = HSTRING::from("Segoe UI Variable Text");
    if known(&new).is_some() { new } else { HSTRING::from("Segoe UI") }
}

/// A crescent in a circle of radius 1: one disc without another.
fn moon(d2d: &ID2D1Factory1) -> Result<ID2D1PathGeometry> {
    unsafe {
        let disc = |x, y, r| d2d.CreateEllipseGeometry(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: r, radiusY: r });
        let path: ID2D1PathGeometry = d2d.CreatePathGeometry()?.cast()?;
        let sink = path.Open()?;
        disc(0.0, 0.0, 1.0)?.CombineWithGeometry(&disc(0.46, -0.30, 0.86)?, D2D1_COMBINE_MODE_EXCLUDE, None, 0.002, &sink)?;
        sink.Close()?;
        Ok(path)
    }
}

/// Something to draw on: a window, or a picture in memory.
pub struct Surface {
    pub width: u32,
    pub height: u32,
    swap: Option<IDXGISwapChain1>,
    texture: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
    context: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    target: Option<(IDCompositionTarget, IDCompositionVisual)>,
}

impl Surface {
    /// For a window made with WS_EX_NOREDIRECTIONBITMAP. A window can have one
    /// surface at a time: drop the old one first.
    pub fn window(gfx: &Gfx, window: HWND, width: u32, height: u32) -> Result<Self> {
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = gfx.dxgi.CreateSwapChainForComposition(&gfx.device, &desc, None)?;
            let target = gfx.composition.CreateTargetForHwnd(window, true)?;
            let visual = gfx.composition.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            gfx.composition.Commit()?;
            let texture = swap.GetBuffer(0)?;
            Self::new(gfx, texture, width, height, Some(swap), Some((target, visual)))
        }
    }

    pub fn memory(gfx: &Gfx, width: u32, height: u32) -> Result<Self> {
        Self::new(gfx, gfx.target(width, height)?.texture, width, height, None, None)
    }

    fn new(
        gfx: &Gfx,
        texture: ID3D11Texture2D,
        width: u32,
        height: u32,
        swap: Option<IDXGISwapChain1>,
        target: Option<(IDCompositionTarget, IDCompositionVisual)>,
    ) -> Result<Self> {
        unsafe {
            let mut view = None;
            gfx.device.CreateRenderTargetView(&texture, None, Some(&mut view))?;
            let context = gfx.d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: PIXELS,
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            };
            let bitmap = context.CreateBitmapFromDxgiSurface(&texture.cast::<IDXGISurface>()?, Some(&props))?;
            context.SetTarget(&bitmap);
            // ClearType needs an opaque background.
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = context.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            Ok(Self { width, height, swap, texture, view: view.ok_or(E_FAIL)?, context, brush, target })
        }
    }

    pub fn clear(&self, gfx: &Gfx, color: Color) {
        unsafe { gfx.context.ClearRenderTargetView(&self.view, &color) };
    }

    pub fn glass(&self, gfx: &Gfx, glass: &Glass, scene: &Scene) {
        gfx.cover(&self.view, &gfx.pixel, glass, &scene.0);
    }

    /// Everything that Direct2D draws, in one go.
    pub fn draw(&self, gfx: &Gfx, f: impl FnOnce(&Canvas)) -> Result<()> {
        unsafe {
            self.context.BeginDraw();
            f(&Canvas { gfx, surface: self });
            self.context.EndDraw(None, None)
        }
    }

    /// Shows the frame, at the next refresh of the screen.
    pub fn present(&self) -> Result<()> {
        match &self.swap {
            Some(s) => unsafe { s.Present(1, DXGI_PRESENT(0)).ok() },
            None => Ok(()),
        }
    }

    /// Scales the whole window around a point, and fades it.
    pub fn pose(&self, gfx: &Gfx, scale: f32, (x, y): (f32, f32), opacity: f32) -> Result<()> {
        let Some((_, visual)) = &self.target else { return Ok(()) };
        unsafe {
            let still = 1.0 - scale;
            visual.SetTransform2(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: x * still, M32: y * still })?;
            let effect = gfx.composition.CreateEffectGroup()?;
            effect.SetOpacity2(opacity)?;
            visual.SetEffect(&effect)?;
            gfx.composition.Commit()
        }
    }

    pub fn read(&self, gfx: &Gfx) -> Result<Image> {
        gfx.read(&self.texture)
    }

    pub fn bitmap(&self, img: &Image) -> Result<ID2D1Bitmap1> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: PIXELS,
            dpiX: 96.0,
            dpiY: 96.0,
            colorContext: ManuallyDrop::new(None),
            ..Default::default()
        };
        let size = D2D_SIZE_U { width: img.width, height: img.height };
        unsafe { self.context.CreateBitmap(size, Some(img.pixels.as_ptr() as _), img.width * 4, &props) }
    }
}

pub struct Canvas<'a> {
    pub gfx: &'a Gfx,
    surface: &'a Surface,
}

impl Canvas<'_> {
    fn brush(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.surface.brush.SetColor(&D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] }) };
        &self.surface.brush
    }

    fn gradient(&self, from: Vector2, to: Vector2, a: Color, b: Color) -> Result<ID2D1LinearGradientBrush> {
        let stop = |position, c: Color| D2D1_GRADIENT_STOP { position, color: D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] } };
        unsafe {
            let target: &ID2D1RenderTarget = &self.surface.context;
            let stops = target.CreateGradientStopCollection(&[stop(0.0, a), stop(1.0, b)], D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            target.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: from, endPoint: to }, None, &stops)
        }
    }

    pub fn fill(&self, r: Rect, radius: f32, c: Color) {
        let shape = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.surface.context.FillRoundedRectangle(&shape, self.brush(c)) };
    }

    /// From the top to the bottom.
    pub fn fill_gradient(&self, r: Rect, radius: f32, top: Color, bottom: Color) {
        let shape = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        if let Ok(b) = self.gradient(Vector2 { X: 0.0, Y: r.y }, Vector2 { X: 0.0, Y: r.bottom() }, top, bottom) {
            unsafe { self.surface.context.FillRoundedRectangle(&shape, &b) };
        }
    }

    /// The line lies inside the rectangle.
    pub fn outline(&self, r: Rect, radius: f32, width: f32, c: Color) {
        let r = r.grow(-width / 2.0);
        let radius = (radius - width / 2.0).max(0.0);
        let shape = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.surface.context.DrawRoundedRectangle(&shape, self.brush(c), width, None) };
    }

    pub fn dot(&self, x: f32, y: f32, r: f32, c: Color) {
        unsafe { self.surface.context.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: r, radiusY: r }, self.brush(c)) };
    }

    pub fn text(&self, text: &str, r: Rect, size: f32, bold: bool, align: Align, c: Color) {
        self.write(text, r, size, bold.into(), align, c);
    }

    /// A character of the symbol font, in the middle.
    pub fn symbol(&self, text: &str, r: Rect, size: f32, c: Color) {
        self.write(text, r, size, Face::Symbols, Align::Center, c);
    }

    fn write(&self, text: &str, r: Rect, size: f32, face: Face, align: Align, c: Color) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let Ok(format) = self.gfx.format(size, face, align) else { return };
        unsafe {
            let target: &ID2D1RenderTarget = &self.surface.context;
            target.DrawText(&wide, &format, &r.d2d(), self.brush(c), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    pub fn image(&self, bitmap: &ID2D1Bitmap1, r: Rect, opacity: f32) {
        unsafe { self.surface.context.DrawBitmap(bitmap, Some(&r.d2d()), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
    }

    /// Draws only inside of `r`.
    pub fn clip(&self, r: Rect, f: impl FnOnce()) {
        unsafe {
            self.surface.context.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            f();
            self.surface.context.PopAxisAlignedClip();
        }
    }

    /// Makes a part see-through again.
    pub fn hole(&self, r: Rect) {
        unsafe {
            let c = &self.surface.context;
            c.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            c.Clear(None);
            c.PopAxisAlignedClip();
        }
    }

    pub fn moon(&self, x: f32, y: f32, r: f32, light: Color, deep: Color) {
        let Ok(b) = self.gradient(Vector2 { X: -0.7, Y: -0.9 }, Vector2 { X: 0.6, Y: 1.0 }, light, deep) else { return };
        unsafe {
            let c = &self.surface.context;
            c.SetTransform(&Matrix3x2 { M11: r, M12: 0.0, M21: 0.0, M22: r, M31: x, M32: y });
            c.FillGeometry(&self.gfx.moon, &b, None);
            c.SetTransform(&Matrix3x2::identity());
        }
    }
}
