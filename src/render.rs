//! 위젯 그리기: DirectWrite 글자 → Direct2D(소프트웨어) → 32비트 DIB → `UpdateLayeredWindow`(픽셀별 투명도).
//!
//! 모양 (맥 Stats 처럼):  CPU  RAM  SSD          작은 이름 위, 큰 % 아래
//!                        35%  56%  62%   62°    온도는 크게 한 줄
//! 색: 60% 미만 파랑, 60~80% 주황, 80% 이상 빨강 (온도는 70°/85° 기준). 작업 표시줄 밝기에 맞춘 색.
//! 배경은 거의 투명(알파 1/255)으로 채워 글자 사이를 눌러도 이 창이 받게 한다 (알파 0 은 클릭이 통과).

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_LINE_METRICS,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};
use windows_numerics::Vector2;

pub const LABELS: [&str; 3] = ["CPU", "RAM", "SSD"];

/// 그릴 내용 (표시되는 정수 값 기준으로 비교 → 바뀔 때만 다시 그림)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub values: [Option<i32>; 3],
    pub temp: Option<i32>,
    pub hover: bool,
    pub light: bool,
}

#[derive(Clone, Copy)]
struct Palette {
    label: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    blue: D2D1_COLOR_F,
    orange: D2D1_COLOR_F,
    red: D2D1_COLOR_F,
    hover: D2D1_COLOR_F,
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}

impl Palette {
    fn new(light: bool) -> Self {
        if light {
            Self {
                label: rgba(0, 0, 0, 0.62),
                text: rgba(26, 26, 26, 1.0),
                blue: rgba(0, 95, 204, 1.0),
                orange: rgba(196, 89, 0, 1.0),
                red: rgba(196, 30, 30, 1.0),
                hover: rgba(255, 255, 255, 0.55),
            }
        } else {
            Self {
                label: rgba(255, 255, 255, 0.72),
                text: rgba(255, 255, 255, 1.0),
                blue: rgba(76, 166, 255, 1.0),
                orange: rgba(255, 159, 10, 1.0),
                red: rgba(255, 90, 80, 1.0),
                hover: rgba(255, 255, 255, 0.09),
            }
        }
    }

    fn level(&self, pct: i32) -> D2D1_COLOR_F {
        if pct >= 80 {
            self.red
        } else if pct >= 60 {
            self.orange
        } else {
            self.blue
        }
    }

    fn temp(&self, t: i32) -> D2D1_COLOR_F {
        if t >= 85 {
            self.red
        } else if t >= 70 {
            self.orange
        } else {
            self.text
        }
    }
}

/// 글자 모양 하나: 서식 + 기준선 위치(서식 맨 위에서)
struct Font {
    fmt: IDWriteTextFormat,
    baseline: f32,
    size: f32,
}

/// 크기별로 계산해 둔 배치
struct Layout {
    label: Font,
    value: Font,
    temp: Font,
    pad: f32,
    gap: f32,
    block: f32,
    temp_w: f32,
}

struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub struct Renderer {
    dw: IDWriteFactory,
    rt: ID2D1DCRenderTarget,
    family: PCWSTR,
    scale: f32,
    layout: Layout,
    dib: Option<Dib>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// 윈도우 11 이면 작업 표시줄 시계와 같은 Segoe UI Variable, 아니면 Segoe UI
fn pick_family(dw: &IDWriteFactory) -> PCWSTR {
    unsafe {
        let mut coll: Option<IDWriteFontCollection> = None;
        if dw.GetSystemFontCollection(&mut coll, false).is_ok() {
            if let Some(c) = coll {
                let mut idx = 0u32;
                let mut exists = windows::core::BOOL(0);
                if c.FindFamilyName(w!("Segoe UI Variable Display"), &mut idx, &mut exists).is_ok() && exists.as_bool() {
                    return w!("Segoe UI Variable Display");
                }
            }
        }
        w!("Segoe UI")
    }
}

impl Renderer {
    pub fn new(scale: f32) -> Result<Self> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = d2d.CreateDCRenderTarget(&props)?;
            let family = pick_family(&dw);
            let layout = Self::make_layout(&dw, family, scale)?;
            Ok(Self { dw, rt, family, scale, layout, dib: None })
        }
    }

    pub fn family(&self) -> String {
        unsafe { self.family.to_string().unwrap_or_default() }
    }

    pub fn set_scale(&mut self, scale: f32) -> Result<()> {
        if (scale - self.scale).abs() > 0.001 {
            self.layout = Self::make_layout(&self.dw, self.family, scale)?;
            self.scale = scale;
        }
        Ok(())
    }

    fn font(dw: &IDWriteFactory, family: PCWSTR, weight: DWRITE_FONT_WEIGHT, size: f32) -> Result<Font> {
        unsafe {
            let fmt = dw.CreateTextFormat(family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("ko-kr"))?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let l = dw.CreateTextLayout(&wide("0"), &fmt, 1000.0, 1000.0)?;
            let mut lm = [DWRITE_LINE_METRICS::default(); 1];
            let mut n = 0u32;
            l.GetLineMetrics(Some(&mut lm), &mut n)?;
            Ok(Font { fmt, baseline: lm[0].baseline, size })
        }
    }

    fn text_width(dw: &IDWriteFactory, f: &Font, s: &str) -> Result<f32> {
        unsafe {
            let l = dw.CreateTextLayout(&wide(s), &f.fmt, 1000.0, 1000.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m)?;
            Ok(m.widthIncludingTrailingWhitespace)
        }
    }

    fn make_layout(dw: &IDWriteFactory, family: PCWSTR, s: f32) -> Result<Layout> {
        let label = Self::font(dw, family, DWRITE_FONT_WEIGHT_SEMI_BOLD, 10.5 * s)?;
        let value = Self::font(dw, family, DWRITE_FONT_WEIGHT_SEMI_BOLD, 18.0 * s)?;
        let temp = Self::font(dw, family, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0 * s)?;
        let mut block = Self::text_width(dw, &value, "100%")?;
        for l in LABELS {
            block = block.max(Self::text_width(dw, &label, l)?);
        }
        let temp_w = Self::text_width(dw, &temp, "99°")?;
        Ok(Layout { label, value, temp, pad: 7.0 * s, gap: 12.0 * s, block: block.ceil(), temp_w: temp_w.ceil() })
    }

    /// 위젯 너비 (px)
    pub fn width(&self, has_temp: bool) -> i32 {
        let l = &self.layout;
        let mut w = l.pad * 2.0 + l.block * 3.0 + l.gap * 2.0;
        if has_temp {
            w += l.gap + l.temp_w;
        }
        w.ceil() as i32
    }

    fn ensure_dib(&mut self, w: i32, h: i32) -> Result<()> {
        if self.dib.as_ref().is_some_and(|d| d.w == w && d.h == h) {
            return Ok(());
        }
        self.dib = None;
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp = match CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) => b,
                Err(e) => {
                    let _ = DeleteDC(dc);
                    return Err(e);
                }
            };
            let old = SelectObject(dc, bmp.into());
            self.dib = Some(Dib { dc, bmp, old, w, h });
        }
        Ok(())
    }

    fn layout_text(&self, f: &Font, s: &str) -> Result<IDWriteTextLayout> {
        unsafe { self.dw.CreateTextLayout(&wide(s), &f.fmt, 1000.0, 1000.0) }
    }

    /// 그리고 창에 올리기 (위치·크기도 같이 바뀜). ox = 내용을 오른쪽으로 미는 양 (창이 내용보다 넓을 때 가운데 맞춤)
    pub fn draw(&mut self, hwnd: HWND, x: i32, y: i32, w: i32, h: i32, ox: f32, v: &View) -> Result<()> {
        self.ensure_dib(w, h)?;
        let p = Palette::new(v.light);
        let s = self.scale;
        let l = &self.layout;
        let hf = h as f32;
        // 이름(작은 글자)과 값(큰 글자)을 한 덩어리로 세로 가운데. 대문자·숫자 높이 ≈ 글자 크기 × 0.7
        let cap = |f: &Font| f.size * 0.70;
        let between = 3.5 * s;
        let stack = cap(&l.label) + between + cap(&l.value);
        let label_base = ((hf - stack) / 2.0 + cap(&l.label)).round();
        let value_base = (label_base + between + cap(&l.value)).round();
        let temp_base = ((hf + cap(&l.temp)) / 2.0).round();
        unsafe {
            let dib = self.dib.as_ref().unwrap();
            self.rt.BindDC(dib.dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            self.rt.BeginDraw();
            self.rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 / 255.0 }));
            if v.hover {
                let b = self.rt.CreateSolidColorBrush(&p.hover, None)?;
                let r = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: 1.0, top: 4.0 * s, right: w as f32 - 1.0, bottom: hf - 4.0 * s },
                    radiusX: 4.0 * s,
                    radiusY: 4.0 * s,
                };
                self.rt.FillRoundedRectangle(&r, &b);
            }
            let label_brush = self.rt.CreateSolidColorBrush(&p.label, None)?;
            let mut x0 = ox + l.pad;
            for (i, name) in LABELS.iter().enumerate() {
                let lt = self.layout_text(&l.label, name)?;
                self.rt.DrawTextLayout(Vector2 { X: x0, Y: label_base - l.label.baseline }, &lt, &label_brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                let (txt, color) = match v.values[i] {
                    Some(pct) => (format!("{pct}%"), p.level(pct)),
                    None => ("--".to_string(), p.label),
                };
                let vt = self.layout_text(&l.value, &txt)?;
                let vb = self.rt.CreateSolidColorBrush(&color, None)?;
                self.rt.DrawTextLayout(Vector2 { X: x0, Y: value_base - l.value.baseline }, &vt, &vb, D2D1_DRAW_TEXT_OPTIONS_NONE);
                x0 += l.block + l.gap;
            }
            if let Some(t) = v.temp {
                let tt = self.layout_text(&l.temp, &format!("{t}°"))?;
                let tb = self.rt.CreateSolidColorBrush(&p.temp(t), None)?;
                self.rt.DrawTextLayout(Vector2 { X: x0, Y: temp_base - l.temp.baseline }, &tt, &tb, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            self.rt.EndDraw(None, None)?;
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: w, cy: h }),
                Some(dib.dc),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
        }
        Ok(())
    }
}
