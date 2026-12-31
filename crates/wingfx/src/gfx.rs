use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use windows::core::{Interface, Result, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
pub const fn r(x: f32, y: f32, w: f32, h: f32) -> R { R { x, y, w, h } }
impl R {
    pub fn has(&self, x: f32, y: f32) -> bool { x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h }
    pub fn right(&self) -> f32 { self.x + self.w }
    pub fn bottom(&self) -> f32 { self.y + self.h }
    pub fn inset(&self, dx: f32, dy: f32) -> R { r(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0)) }
    pub fn intersect(&self, o: &R) -> R {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        r(x, y, (self.right().min(o.right()) - x).max(0.0), (self.bottom().min(o.bottom()) - y).max(0.0))
    }
    fn d(&self) -> D2D_RECT_F { D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() } }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fam { Ui, Var, Icon, Mono }
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Al { L, C, R }
/// Шрифт: семейство, размер в десятых долях пикселя, насыщенность.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Font { pub fam: Fam, pub sz: u16, pub wt: u16 }
pub const fn ui(sz: f32) -> Font { Font { fam: Fam::Ui, sz: (sz * 10.0) as u16, wt: 400 } }
pub const fn var(sz: f32) -> Font { Font { fam: Fam::Var, sz: (sz * 10.0) as u16, wt: 400 } }
pub const fn icon(sz: f32) -> Font { Font { fam: Fam::Icon, sz: (sz * 10.0) as u16, wt: 400 } }
pub const fn mono(sz: f32) -> Font { Font { fam: Fam::Mono, sz: (sz * 10.0) as u16, wt: 400 } }
impl Font { pub const fn w(self, wt: u16) -> Font { Font { wt, ..self } } }

fn col(c: u32) -> D2D1_COLOR_F {
    let f = |s: u32| ((c >> s) & 255) as f32 / 255.0;
    D2D1_COLOR_F { r: f(16), g: f(8), b: f(0), a: f(24) }
}

struct Target { swap: IDXGISwapChain1, _dcomp: IDCompositionDevice, _tgt: IDCompositionTarget, _vis: IDCompositionVisual, bmp: Option<ID2D1Bitmap1> }

/// Устройство Direct3D/2D: одно на все окна потока, живёт, пока открыто хотя бы одно.
struct Dev { d3d: ID3D11Device, dxgi: IDXGIDevice1, d2d: ID2D1Factory1, d2dev: ID2D1Device, dw: IDWriteFactory, id: u32 }
thread_local!(static DEV: std::cell::RefCell<std::rc::Weak<Dev>> = const { std::cell::RefCell::new(std::rc::Weak::new()) });
impl Dev {
    fn get() -> Result<std::rc::Rc<Dev>> {
        if let Some(d) = DEV.with(|d| d.borrow().upgrade()) {
            if unsafe { d.d3d.GetDeviceRemovedReason() }.is_ok() { return Ok(d); }
        }
        unsafe {
            let mut dev: Option<ID3D11Device> = None;
            for ty in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
                let r = D3D11CreateDevice(None, ty, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED,
                    Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0]), D3D11_SDK_VERSION, Some(&mut dev), None, None);
                if r.is_ok() { break; }
            }
            let d3d = dev.ok_or_else(|| windows::core::Error::from_hresult(DXGI_ERROR_UNSUPPORTED))?;
            let dxgi: IDXGIDevice1 = d3d.cast()?;
            let _ = dxgi.SetMaximumFrameLatency(2);
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2dev = d2d.CreateDevice(&dxgi)?;
            let dw = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
            let d = std::rc::Rc::new(Dev { d3d, dxgi, d2d, d2dev, dw, id: N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) });
            DEV.with(|w| *w.borrow_mut() = std::rc::Rc::downgrade(&d));
            Ok(d)
        }
    }
}

pub struct Gfx {
    pub dc: ID2D1DeviceContext,
    d2d: ID2D1Factory1,
    tgt: Target,
    dw: IDWriteFactory,
    brush: ID2D1SolidColorBrush,
    dash: ID2D1StrokeStyle1,
    round: ID2D1StrokeStyle1,
    fmts: HashMap<(Font, Al, bool), IDWriteTextFormat>,
    layouts: HashMap<u64, (IDWriteTextLayout, u32)>,
    clips: Vec<R>,
    /// Переходы цвета: каждый занимает текстуру, поэтому создаются один раз.
    stops: std::cell::RefCell<HashMap<Vec<(u32, u32)>, ID2D1GradientStopCollection>>,
    /// Чем закрывать очередной слой: `true` — простая обрезка вместо слоя.
    plain: std::cell::RefCell<Vec<bool>>,
    frame: u32,
    /// Размер окна в DIP и масштаб экрана.
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    px: (u32, u32),
    _dev: std::rc::Rc<Dev>,
    /// Меняется при пересоздании устройства: растры прежнего недействительны.
    pub id: u32,
}

impl Gfx {
    pub fn new(hwnd: HWND, pw: u32, ph: u32, scale: f32) -> Result<Gfx> {
        unsafe {
            let dv = Dev::get()?;
            let (dev, dxgi) = (&dv.d3d, &dv.dxgi);
            let d2d = dv.d2d.clone();
            let dc = dv.d2dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let fac: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: pw.max(1), Height: ph.max(1), Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 3, Scaling: DXGI_SCALING_STRETCH, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, ..Default::default()
            };
            let swap = fac.CreateSwapChainForComposition(dev, &desc, None)?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(dxgi)?;
            let t = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let v = dcomp.CreateVisual()?;
            v.SetContent(&swap)?;
            t.SetRoot(&v)?;
            dcomp.Commit()?;
            let dw = dv.dw.clone();
            let brush = dc.CreateSolidColorBrush(&col(!0), None)?;
            let mut sp = D2D1_STROKE_STYLE_PROPERTIES1 { dashStyle: D2D1_DASH_STYLE_CUSTOM, ..Default::default() };
            let dash = d2d.CreateStrokeStyle(&sp, Some(&[3.0, 2.0]))?;
            sp.dashStyle = D2D1_DASH_STYLE_SOLID;
            sp.startCap = D2D1_CAP_STYLE_ROUND;
            sp.endCap = D2D1_CAP_STYLE_ROUND;
            sp.lineJoin = D2D1_LINE_JOIN_ROUND;
            let round = d2d.CreateStrokeStyle(&sp, None)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let mut g = Gfx { dc, d2d, tgt: Target { swap, _dcomp: dcomp, _tgt: t, _vis: v, bmp: None }, dw, brush, dash, round,
                fmts: HashMap::new(), layouts: HashMap::new(), clips: vec![], stops: Default::default(), plain: Default::default(), frame: 0, id: dv.id, _dev: dv, w: 0.0, h: 0.0, scale, px: (0, 0) };
            g.resize(pw, ph, scale)?;
            Ok(g)
        }
    }
    pub fn resize(&mut self, pw: u32, ph: u32, scale: f32) -> Result<()> {
        let (pw, ph) = (pw.max(1), ph.max(1));
        if (pw, ph) == self.px && scale == self.scale && self.tgt.bmp.is_some() { return Ok(()); }
        unsafe {
            self.dc.SetTarget(None);
            self.tgt.bmp = None;
            self.tgt.swap.ResizeBuffers(0, pw, ph, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            let s: IDXGISurface = self.tgt.swap.GetBuffer(0)?;
            let p = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * scale, dpiY: 96.0 * scale, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let b = self.dc.CreateBitmapFromDxgiSurface(&s, Some(&p))?;
            self.dc.SetTarget(&b);
            self.tgt.bmp = Some(b);
            self.dc.SetDpi(96.0 * scale, 96.0 * scale);
        }
        if scale != self.scale { self.layouts.clear(); }
        self.px = (pw, ph);
        self.scale = scale;
        self.w = pw as f32 / scale;
        self.h = ph as f32 / scale;
        Ok(())
    }
    pub fn begin(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        unsafe {
            self.dc.BeginDraw();
            self.dc.Clear(Some(&col(0)));
        }
    }
    pub fn end(&mut self) -> Result<()> {
        debug_assert!(self.clips.is_empty());
        unsafe {
            self.dc.EndDraw(None, None)?;
            self.tgt.swap.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        // Разметка строк, которых нет на экране, живёт ещё 4 кадра.
        if self.layouts.len() > 600 || self.frame % 64 == 0 {
            let f = self.frame;
            self.layouts.retain(|_, v| f.wrapping_sub(v.1) < 4);
        }
        Ok(())
    }
    /// Отдаёт видеопамять драйверу, пока окно свёрнуто.
    pub fn trim(&mut self) {
        self.layouts.clear();
        self.stops.borrow_mut().clear();
        unsafe {
            if let Ok(d) = self.dc.GetDevice() { d.ClearResources(0); }
        }
    }
    fn b(&self, c: u32) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&col(c)) };
        &self.brush
    }
    /// Привязка координаты к физическому пикселю.
    pub fn snap(&self, v: f32) -> f32 { (v * self.scale).round() / self.scale }
    pub fn px1(&self) -> f32 { 1.0 / self.scale }

    pub fn fill(&self, a: R, c: u32) {
        if c >> 24 == 0 || a.w <= 0.0 || a.h <= 0.0 { return; }
        let (x, y) = (self.snap(a.x), self.snap(a.y));
        let q = r(x, y, self.snap(a.right()) - x, self.snap(a.bottom()) - y);
        unsafe { self.dc.FillRectangle(&q.d(), self.b(c)) }
    }
    pub fn round(&self, a: R, rad: f32, c: u32) {
        if c >> 24 == 0 { return; }
        unsafe { self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: a.d(), radiusX: rad, radiusY: rad }, self.b(c)) }
    }
    pub fn stroke(&self, a: R, rad: f32, c: u32, t: f32) {
        let q = a.inset(t / 2.0, t / 2.0);
        unsafe { self.dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d(), radiusX: rad, radiusY: rad }, self.b(c), t, None) }
    }
    pub fn circle(&self, x: f32, y: f32, rad: f32, c: u32) {
        unsafe { self.dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: rad, radiusY: rad }, self.b(c)) }
    }
    pub fn hline(&self, x: f32, y: f32, w: f32, c: u32) { self.fill_px(x, y, w, self.px1(), c) }
    pub fn vline(&self, x: f32, y: f32, h: f32, c: u32) { self.fill_px(x, y, self.px1(), h, c) }
    fn fill_px(&self, x: f32, y: f32, w: f32, h: f32, c: u32) {
        let q = r(self.snap(x), self.snap(y), w, h);
        unsafe { self.dc.FillRectangle(&q.d(), self.b(c)) }
    }
    pub fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, c: u32, t: f32) {
        unsafe { self.dc.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, self.b(c), t, &self.round) }
    }
    /// Дуга окружности (углы в градусах, по часовой от «трёх часов»).
    pub fn arc(&self, x: f32, y: f32, rad: f32, from: f32, to: f32, c: u32, t: f32) {
        let n = ((to - from).abs() / 6.0).ceil().max(2.0) as usize;
        let p: Vec<(f32, f32)> = (0..=n).map(|i| { let a = (from + (to - from) * i as f32 / n as f32).to_radians(); (x + rad * a.cos(), y + rad * a.sin()) }).collect();
        self.poly(&p, c, t, None, false);
    }
    /// Ломаная и, если задан `base`, заливка под ней до этой высоты.
    pub fn poly(&self, pts: &[(f32, f32)], line: u32, t: f32, fill: Option<(f32, u32)>, dash: bool) {
        if pts.len() < 2 { return; }
        let v: Vec<Vector2> = pts.iter().map(|p| Vector2 { X: p.0, Y: p.1 }).collect();
        unsafe {
            let make = |close: Option<f32>| -> Result<ID2D1PathGeometry1> {
                let g = self.d2d.CreatePathGeometry()?;
                let s = g.Open()?;
                match close {
                    Some(b) => {
                        s.BeginFigure(Vector2 { X: v[0].X, Y: b }, D2D1_FIGURE_BEGIN_FILLED);
                        s.AddLines(&v);
                        s.AddLine(Vector2 { X: v[v.len() - 1].X, Y: b });
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                    None => {
                        s.BeginFigure(v[0], D2D1_FIGURE_BEGIN_HOLLOW);
                        s.AddLines(&v[1..]);
                        s.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                }
                s.Close()?;
                Ok(g)
            };
            if let Some((b, c)) = fill {
                if let Ok(g) = make(Some(b)) { self.dc.FillGeometry(&g, self.b(c), None); }
            }
            if let Ok(g) = make(None) {
                self.dc.DrawGeometry(&g, self.b(line), t, if dash { &self.dash } else { &self.round });
            }
        }
    }
    pub fn clip(&mut self, a: R) {
        let q = self.clips.last().map_or(a, |c| c.intersect(&a));
        self.clips.push(q);
        unsafe { self.dc.PushAxisAlignedClip(&q.d(), D2D1_ANTIALIAS_MODE_ALIASED) }
    }
    pub fn unclip(&mut self) {
        self.clips.pop();
        unsafe { self.dc.PopAxisAlignedClip() }
    }
    fn fmt(&mut self, f: Font, al: Al, wrap: bool) -> Result<IDWriteTextFormat> {
        if let Some(x) = self.fmts.get(&(f, al, wrap)) { return Ok(x.clone()); }
        let fam = match f.fam {
            Fam::Ui => "Segoe UI", Fam::Icon => "Segoe Fluent Icons", Fam::Mono => "Cascadia Mono",
            Fam::Var => if f.sz >= 280 { "Segoe UI Variable Display" } else if f.sz <= 120 { "Segoe UI Variable Small" } else { "Segoe UI Variable Text" },
        };
        unsafe {
            let x = self.dw.CreateTextFormat(PCWSTR(crate::w(fam).as_ptr()), None, DWRITE_FONT_WEIGHT(f.wt as i32), DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL, f.sz as f32 / 10.0, windows::core::w!("ru-RU"))?;
            x.SetTextAlignment(match al { Al::L => DWRITE_TEXT_ALIGNMENT_LEADING, Al::C => DWRITE_TEXT_ALIGNMENT_CENTER, Al::R => DWRITE_TEXT_ALIGNMENT_TRAILING })?;
            if !wrap {
                x.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if f.fam != Fam::Icon {
                    let sign = self.dw.CreateEllipsisTrimmingSign(&x)?;
                    x.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
                }
                x.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            }
            self.fmts.insert((f, al, wrap), x.clone());
            Ok(x)
        }
    }
    fn layout(&mut self, s: &str, f: Font, al: Al, wrap: bool, w: f32, h: f32) -> Option<IDWriteTextLayout> {
        let mut hs = std::collections::hash_map::DefaultHasher::new();
        (s, f, al, wrap, w.to_bits(), h.to_bits()).hash(&mut hs);
        let k = hs.finish();
        let fr = self.frame;
        if let Some(l) = self.layouts.get_mut(&k) { l.1 = fr; return Some(l.0.clone()); }
        let tf = self.fmt(f, al, wrap).ok()?;
        let u: Vec<u16> = s.encode_utf16().collect();
        let l = unsafe { self.dw.CreateTextLayout(&u, &tf, w.max(0.0), h.max(0.0)).ok()? };
        self.layouts.insert(k, (l.clone(), fr));
        Some(l)
    }
    /// Одна строка с многоточием, по центру высоты.
    pub fn text(&mut self, s: &str, a: R, f: Font, al: Al, c: u32) {
        if s.is_empty() || a.w <= 0.0 { return; }
        if let Some(cl) = self.clips.last() { if a.intersect(cl).h <= 0.0 { return; } }
        if let Some(l) = self.layout(s, f, al, false, a.w, a.h) {
            unsafe { self.dc.DrawTextLayout(Vector2 { X: a.x, Y: a.y }, &l, self.b(c), D2D1_DRAW_TEXT_OPTIONS_CLIP) }
        }
    }
    /// Абзац с переносом; возвращает высоту.
    pub fn para(&mut self, s: &str, x: f32, y: f32, w: f32, f: Font, c: u32) -> f32 {
        let Some(l) = self.layout(s, f, Al::L, true, w, 10000.0) else { return 0.0 };
        unsafe {
            self.dc.DrawTextLayout(Vector2 { X: x, Y: y }, &l, self.b(c), D2D1_DRAW_TEXT_OPTIONS_NONE);
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            m.height
        }
    }
    /// Подпись под значком: по центру, перенос по словам, не выше `a.h` (дальше многоточие).
    pub fn label(&mut self, s: &str, a: R, f: Font, lines: u32, c: u32) -> f32 {
        let Some(l) = self.layout(s, f, Al::C, true, a.w, a.h) else { return 0.0 };
        unsafe {
            if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(&l) {
                let _ = l.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign);
            }
            let _ = l.SetWordWrapping(if lines == 1 { DWRITE_WORD_WRAPPING_NO_WRAP } else { DWRITE_WORD_WRAPPING_EMERGENCY_BREAK });
            self.dc.DrawTextLayout(Vector2 { X: a.x, Y: a.y }, &l, self.b(c), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            m.height
        }
    }
    pub fn para_h(&mut self, s: &str, w: f32, f: Font) -> f32 {
        let Some(l) = self.layout(s, f, Al::L, true, w, 10000.0) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { let _ = l.GetMetrics(&mut m); }
        m.height
    }
    pub fn tw(&mut self, s: &str, f: Font) -> f32 {
        let Some(l) = self.layout(s, f, Al::L, false, 10000.0, 40.0) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { let _ = l.GetMetrics(&mut m); }
        m.widthIncludingTrailingWhitespace
    }
    pub fn glyph(&mut self, ch: u32, a: R, sz: f32, c: u32) {
        let mut b = [0u8; 4];
        let s = char::from_u32(ch).unwrap_or(' ').encode_utf8(&mut b).to_owned();
        self.text(&s, a, icon(sz), Al::C, c);
    }
    /// Растр BGRA с предумноженной альфой.
    pub fn bitmap(&self, w: u32, h: u32, px: &[u8]) -> Option<ID2D1Bitmap> {
        let p = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
        unsafe {
            let rt: ID2D1RenderTarget = self.dc.cast().ok()?;
            rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr() as _), w * 4, &p).ok()
        }
    }
    pub fn image(&self, b: &ID2D1Bitmap, a: R, op: f32) {
        let q = r(self.snap(a.x), self.snap(a.y), a.w, a.h);
        unsafe { self.dc.DrawBitmap(b, Some(&q.d()), op, D2D1_INTERPOLATION_MODE_LINEAR, None, None) }
    }
    pub fn rotate(&self, deg: f32, x: f32, y: f32) {
        let (s, c) = deg.to_radians().sin_cos();
        let m = Matrix3x2 { M11: c, M12: s, M21: -s, M22: c, M31: x - x * c + y * s, M32: y - x * s - y * c };
        unsafe { self.dc.SetTransform(&m) }
    }
    pub fn unrotate(&self) { unsafe { self.dc.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 }) } }
    /// Своя кисть для рисования готовых разметок DirectWrite.
    pub fn brush(&self, c: u32) -> &ID2D1SolidColorBrush { self.b(c) }
    pub fn dwrite(&self) -> &IDWriteFactory { &self.dw }
    /// Масштаб вокруг точки (для «пружинящих» кнопок); снимается `unrotate`.
    pub fn zoom(&self, k: f32, x: f32, y: f32) { unsafe { self.dc.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x - x * k, M32: y - y * k }) } }
    /// Скруглённый прямоугольник с переходом цвета от точки `p` к точке `q`.
    pub fn grad(&self, a: R, rad: f32, p: (f32, f32), q: (f32, f32), c: &[(f32, u32)]) {
        // Цвета берутся с шагом, незаметным глазу: тогда и на ходу хватает готовых переходов.
        let st: Vec<(u32, u32)> = c.iter().map(|x| (x.0.to_bits(), if x.1 >> 24 == 0xFF { x.1 & 0xFFFCFCFC | x.1 >> 6 & 0x030303 } else { x.1 })).collect();
        unsafe {
            let Some(sc) = self.stops(st) else { return };
            let pr = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: p.0, Y: p.1 }, endPoint: Vector2 { X: q.0, Y: q.1 } };
            if let Ok(b) = self.rt().and_then(|t| t.CreateLinearGradientBrush(&pr, None, &sc)) { self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: a.d(), radiusX: rad, radiusY: rad }, &b); }
        }
    }
    fn rt(&self) -> Result<ID2D1RenderTarget> { self.dc.cast() }
    fn stops(&self, k: Vec<(u32, u32)>) -> Option<ID2D1GradientStopCollection> {
        let mut m = self.stops.borrow_mut();
        if let Some(s) = m.get(&k) { return Some(s.clone()); }
        if m.len() >= 400 { m.clear(); }
        let v: Vec<D2D1_GRADIENT_STOP> = k.iter().map(|x| D2D1_GRADIENT_STOP { position: f32::from_bits(x.0), color: col(x.1) }).collect();
        let s = unsafe { self.rt().ok()?.CreateGradientStopCollection(&v, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()? };
        m.insert(k, s.clone());
        Some(s)
    }
    /// Мягкое круглое свечение.
    pub fn glow(&self, x: f32, y: f32, rx: f32, ry: f32, c: u32) {
        let o = (c >> 24) as f32 / 255.0; if o <= 0.0 { return; }
        let st = [(0.0, 1.0), (0.25, 0.72), (0.5, 0.36), (0.75, 0.1), (1.0, 0.0)].iter().map(|k: &(f32, f32)| (k.0.to_bits(), crate::alpha(c & 0xFCFCFC | 0xFF000000, k.1))).collect();
        unsafe {
            let Some(sc) = self.stops(st) else { return };
            let pr = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: Vector2 { X: x, Y: y }, gradientOriginOffset: Vector2::default(), radiusX: rx, radiusY: ry };
            if let Ok(b) = self.rt().and_then(|t| t.CreateRadialGradientBrush(&pr, None, &sc)) { b.SetOpacity(o); self.dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: rx, radiusY: ry }, &b); }
        }
    }
    /// Тень под скруглённой карточкой: слои с убывающей плотностью.
    pub fn shadow(&self, a: R, rad: f32, size: f32, dy: f32, op: f32) {
        let n = (size / 1.5).ceil().max(1.0);
        for i in 0..n as i32 {
            let k = i as f32 / n;
            let d = size * (1.0 - k);
            self.round(r(a.x - d, a.y - d + dy, a.w + 2.0 * d, a.h + 2.0 * d), rad + d, alpha_black(op * (0.25 + k) * 1.6 / n));
        }
    }
    /// Всё нарисованное до `end_layer` получает общую прозрачность и обрезается по скруглённой рамке.
    pub fn layer(&self, a: R, rad: f32, op: f32) {
        // Прямая рамка без прозрачности — это обычная обрезка, она почти бесплатна.
        let plain = rad <= 0.0 && op > 0.999;
        self.plain.borrow_mut().push(plain);
        if plain { unsafe { self.dc.PushAxisAlignedClip(&a.d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) }; return; }
        unsafe {
            let g = self.d2d.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: a.d(), radiusX: rad, radiusY: rad }).ok().and_then(|g| g.cast::<ID2D1Geometry>().ok());
            let p = D2D1_LAYER_PARAMETERS1 { contentBounds: a.d(), geometricMask: std::mem::ManuallyDrop::new(g), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 }, opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
            self.dc.PushLayer(&p, None);
            drop(std::mem::ManuallyDrop::into_inner(p.geometricMask));
        }
    }
    pub fn end_layer(&self) { let plain = self.plain.borrow_mut().pop() == Some(true); unsafe { if plain { self.dc.PopAxisAlignedClip() } else { self.dc.PopLayer() } } }
    /// Картинка в высоком качестве; `src` — её часть в точках растра.
    pub fn photo(&self, b: &ID2D1Bitmap, a: R, src: Option<R>, sharp: bool) {
        unsafe { self.dc.DrawBitmap(b, Some(&a.d()), 1.0, if sharp { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC }, src.map(|s| s.d()).as_ref().map(|s| s as *const _), None) }
    }
}
fn alpha_black(a: f32) -> u32 { ((a.clamp(0.0, 1.0) * 255.0).round() as u32) << 24 }
