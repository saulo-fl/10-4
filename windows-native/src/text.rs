//! Overlay text with DirectWrite through a Direct2D DC render target (same engine Edge used
//! for the original HTML overlay): sub-pixel glyph positioning and fractional letter spacing.
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::HDC;
use windows::core::*;

pub struct Text {
    dw: IDWriteFactory,
    rt: ID2D1DCRenderTarget,
}

pub struct Run<'a> {
    pub text: &'a str,
    pub family: &'a str,
    pub weight: i32,
    pub size: f32,
    pub rgba: [f32; 4],
    pub spacing: f32,
    pub max_w: f32,
    /// gap after this run
    pub gap: f32,
    /// absolute x (device px) instead of following the previous run
    pub at: Option<f32>,
    /// right-align inside [x, x + max_w]
    pub trailing: bool,
}

impl Text {
    pub fn new() -> Result<Text> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = d2d.CreateDCRenderTarget(&props)?;
            Ok(Text { dw, rt })
        }
    }

    /// Draw runs left to right on one line, vertically centred on `cy` (device pixels).
    pub fn draw_line(&self, hdc: HDC, w: i32, h: i32, x0: f32, cy: f32, runs: &[Run]) -> Result<()> {
        unsafe {
            self.rt.BindDC(
                hdc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                },
            )?;
            self.rt.BeginDraw();
            self.rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let mut x = x0;
            for r in runs {
                if let Some(a) = r.at {
                    x = a;
                }
                let family: Vec<u16> = r.family.encode_utf16().chain(Some(0)).collect();
                let fmt = self.dw.CreateTextFormat(
                    PCWSTR(family.as_ptr()),
                    None,
                    DWRITE_FONT_WEIGHT(r.weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    r.size,
                    w!("es-es"),
                )?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if r.trailing {
                    fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
                }
                let wide: Vec<u16> = r.text.encode_utf16().collect();
                let layout = self.dw.CreateTextLayout(&wide, &fmt, r.max_w, r.size * 3.0)?;
                if r.spacing != 0.0 {
                    let l1: IDWriteTextLayout1 = layout.cast()?;
                    l1.SetCharacterSpacing(
                        0.0,
                        r.spacing,
                        0.0,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: wide.len() as u32,
                        },
                    )?;
                }
                let sign = self.dw.CreateEllipsisTrimmingSign(&fmt)?;
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                layout.SetTrimming(&trim, &sign)?;
                let mut m = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut m)?;
                let brush = self.rt.CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: r.rgba[0],
                        g: r.rgba[1],
                        b: r.rgba[2],
                        a: r.rgba[3],
                    },
                    None,
                )?;
                self.rt.DrawTextLayout(
                    windows_numerics::Vector2 {
                        X: x,
                        Y: cy - m.height / 2.0,
                    },
                    &layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                x += m.widthIncludingTrailingWhitespace.min(r.max_w) + r.gap;
            }
            self.rt.EndDraw(None, None)
        }
    }
}
