//! Rasterize weather symbols once per theme and physical size. The standard
//! skin uses shaded fills, while code and high contrast use monochrome strokes.
//! An 8x coverage mask supplies edge alpha; solid interiors stay fully opaque.
//! Cache native sizes up to 256 px and scale larger symbols at composition.
use super::*;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Symbol {
    Sun,
    PartlyCloudy,
    Cloud,
    Rain,
    Thunder,
    Snow,
    Sleet,
    Fog,
    Hail,
    Unknown,
    Halo,
}
impl Symbol {
    fn for_description(description: &str) -> Self {
        // Specific combinations precede general conditions: sleet isn't rain,
        // partly cloudy isn't clear, and a thunderstorm isn't just a cloud.
        if description.contains('雷') {
            Self::Thunder
        } else if description.contains("冰雹") {
            Self::Hail
        } else if description.contains('雨') && description.contains('雪') {
            Self::Sleet
        } else if description.contains('雪') {
            Self::Snow
        } else if description.contains('雨') {
            Self::Rain
        } else if description.contains(['雾', '霾', '沙', '尘']) {
            Self::Fog
        } else if description.contains('晴') && description.contains(['云', '阴']) {
            Self::PartlyCloudy
        } else if description.contains('晴') {
            Self::Sun
        } else if description.contains(['云', '阴']) {
            Self::Cloud
        } else {
            Self::Unknown
        }
    }
    fn source(self) -> &'static str {
        match self {
            Self::Sun => include_str!("../../assets/icons/weather/sun.svg"),
            Self::PartlyCloudy => include_str!("../../assets/icons/weather/partly-cloudy.svg"),
            Self::Cloud => include_str!("../../assets/icons/weather/cloud.svg"),
            Self::Rain => include_str!("../../assets/icons/weather/rain.svg"),
            Self::Thunder => include_str!("../../assets/icons/weather/thunder.svg"),
            Self::Snow => include_str!("../../assets/icons/weather/snow.svg"),
            Self::Sleet => include_str!("../../assets/icons/weather/sleet.svg"),
            Self::Fog => include_str!("../../assets/icons/weather/fog.svg"),
            Self::Hail => include_str!("../../assets/icons/weather/hail.svg"),
            Self::Halo => unreachable!("halo has no vector path"),
            Self::Unknown => include_str!("../../assets/icons/weather/unknown.svg"),
        }
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    size: i32,
}
impl Surface {
    unsafe fn new(size: i32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size,
                    biHeight: -size,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                ..std::mem::zeroed()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            std::ptr::write_bytes(bits.cast::<u8>(), 0, (size * size * 4) as usize);
            Some(Self {
                dc,
                bitmap,
                old,
                bits: bits.cast(),
                size,
            })
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    symbol: Symbol,
    size: i32,
    color: u32,
    finish: Finish,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    Outline,
    Day,
    Night,
}
struct Raster {
    key: Key,
    surface: Surface,
}
const CACHE_LIMIT: usize = 64;
thread_local! { static CACHE: RefCell<VecDeque<Raster>> = const { RefCell::new(VecDeque::new()) }; }

// Each filled shape is in a 24-unit square. Use the same precipitation
// strokes as the outline set underneath the cloud, including at small sizes.
unsafe fn paint_fills(high: &Surface, key: Key) {
    unsafe {
        let dark = key.finish == Finish::Night;
        let s = |n: f32| (n * high.size as f32 / 24.).round() as i32;
        let pen = SelectObject(high.dc, GetStockObject(NULL_PEN));
        let ellipse = |x: f32, y: f32, w: f32, h: f32| {
            Ellipse(high.dc, s(x), s(y), s(x + w), s(y + h));
        };
        let brush = CreateSolidBrush(rgb(255, 0, 0));
        let previous = SelectObject(high.dc, brush);
        if key.symbol == Symbol::Sun {
            ellipse(2., 2., 20., 20.);
        } else {
            if key.symbol == Symbol::PartlyCloudy {
                ellipse(10., 1.5, 12.5, 12.5);
            }
            let cloud = CreateSolidBrush(rgb(0, 0, 255));
            SelectObject(high.dc, cloud);
            let (x, y, w, h) = match key.symbol {
                Symbol::Cloud => (1., 4.5, 22., 15.),
                Symbol::PartlyCloudy => (1., 8., 19., 13.5),
                Symbol::Fog => (1., 1., 21., 12.),
                _ => (1., 1.5, 21., 12.8),
            };
            // One continuous lower contour, with a smaller lobe facing the sun.
            let radius = h * 0.62;
            ellipse(x, y + h - radius, radius, radius);
            ellipse(x + w - radius, y + h - radius, radius, radius);
            ellipse(x + w * 0.16, y, h * 0.92, h * 0.92);
            Rectangle(
                high.dc,
                s(x + radius * 0.5),
                s(y + h * 0.4),
                s(x + w - radius * 0.5),
                s(y + h),
            );
            SelectObject(high.dc, brush);
            DeleteObject(cloud);
            if key.symbol == Symbol::Thunder {
                let lightning = [
                    (13., 10.),
                    (7., 18.),
                    (11., 18.),
                    (9., 23.),
                    (17., 14.),
                    (13., 14.),
                ]
                .map(|(x, y)| POINT { x: s(x), y: s(y) });
                SelectObject(high.dc, GetStockObject(WHITE_BRUSH));
                Polygon(high.dc, lightning.as_ptr(), lightning.len() as i32);
            }
        }
        SelectObject(high.dc, previous);
        DeleteObject(brush);
        SelectObject(high.dc, pen);
        GdiFlush();
        // The high resolution mask holds solid red for sun, blue for cloud,
        // and white for precipitation. Shade by scanline before downsampling.
        let (sun, cloud, rain) = if dark {
            (
                (rgb(255, 233, 166), rgb(255, 153, 66)),
                (rgb(252, 253, 255), rgb(150, 177, 222)),
                rgb(93, 200, 254),
            )
        } else {
            (
                (rgb(255, 212, 108), rgb(237, 109, 18)),
                (rgb(186, 208, 241), rgb(79, 106, 165)),
                rgb(28, 115, 202),
            )
        };
        let gradient = |pair: (u32, u32), t: f32| {
            design::blend(pair.0, pair.1, (t.clamp(0., 1.) * 100.) as u32)
        };
        let pixels =
            std::slice::from_raw_parts_mut(high.bits, (high.size * high.size * 4) as usize);
        for (index, row) in pixels.chunks_exact_mut(high.size as usize * 4).enumerate() {
            let y = index as f32 * 24. / high.size as f32;
            let gold = gradient(
                sun,
                (y - 2.) / if key.symbol == Symbol::Sun { 20. } else { 12. },
            );
            let blue = gradient(
                cloud,
                match key.symbol {
                    Symbol::Cloud => (y - 5.) / 15.,
                    Symbol::PartlyCloudy => (y - 8.) / 13.,
                    _ => (y - 2.) / 13.,
                },
            );
            for pixel in row.as_chunks_mut::<4>().0 {
                let color = match (pixel[0], pixel[2]) {
                    (0, 0) => continue,
                    (0, _) => gold,
                    (_, 0) => blue,
                    _ if key.symbol == Symbol::Thunder => sun.1,
                    _ if key.symbol == Symbol::Fog => cloud.1,
                    _ => rain,
                };
                *pixel = [(color >> 16) as u8, (color >> 8) as u8, color as u8, 255];
            }
        }
    }
}

unsafe fn rasterize(key: Key) -> Option<Raster> {
    unsafe {
        if key.symbol == Symbol::Halo {
            let surface = Surface::new(key.size)?;
            let target =
                std::slice::from_raw_parts_mut(surface.bits, (key.size * key.size * 4) as usize);
            let radius = key.size as f32 / 2.;
            for (index, pixel) in target.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = (index as i32 % key.size) as f32 + 0.5 - radius;
                let y = (index as i32 / key.size) as f32 + 0.5 - radius;
                let weight = (1. - (x * x + y * y) / (radius * radius)).max(0.);
                let alpha = (weight * weight * 35.).round() as u32;
                for (channel, shift) in [16, 8, 0].into_iter().enumerate() {
                    pixel[channel] = ((((key.color >> shift) & 255) * alpha + 127) / 255) as u8;
                }
                pixel[3] = alpha as u8;
            }
            return Some(Raster { key, surface });
        }
        const SAMPLES: i32 = 8;
        let high = Surface::new(key.size * SAMPLES)?;
        let output = Surface::new(key.size)?;
        let brush = LOGBRUSH {
            lbStyle: BS_SOLID,
            lbColor: rgb(255, 255, 255),
            lbHatch: 0,
        };
        // Small symbols need a visible stroke core, not a mostly translucent hairline.
        let stroke = (key.size as f64 * 1.8 / 24.).max(1.75);
        let pen = ExtCreatePen(
            (PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND) as u32,
            (stroke * SAMPLES as f64).round() as u32,
            &brush,
            0,
            null(),
        );
        if pen.is_null() {
            return None;
        }
        let old = SelectObject(high.dc, pen);
        if key.finish == Finish::Outline {
            icons::stroke_svg_path(high.dc, key.symbol.source(), high.size as f64 / 24.);
        } else {
            if !matches!(
                key.symbol,
                Symbol::Sun | Symbol::PartlyCloudy | Symbol::Cloud | Symbol::Thunder
            ) {
                icons::stroke_svg_path(high.dc, key.symbol.source(), high.size as f64 / 24.);
                // Only retain marks below the lower edge of the cloud.
                let cutoff = if key.symbol == Symbol::Fog { 14 } else { 15 };
                design::fill(
                    high.dc,
                    design::rect(0, 0, high.size, high.size * cutoff / 24),
                    0,
                );
            }
            paint_fills(&high, key);
        }
        SelectObject(high.dc, old);
        DeleteObject(pen);
        GdiFlush();
        let channel = [
            (key.color >> 16) & 255,
            (key.color >> 8) & 255,
            key.color & 255,
        ];
        let pixels = std::slice::from_raw_parts(high.bits, (high.size * high.size * 4) as usize);
        let target =
            std::slice::from_raw_parts_mut(output.bits, (key.size * key.size * 4) as usize);
        for y in 0..key.size {
            for x in 0..key.size {
                let mut covered = 0u32;
                let mut sum = [0u32; 3];
                for sy in 0..SAMPLES {
                    for sx in 0..SAMPLES {
                        let i = ((y * SAMPLES + sy) * high.size + x * SAMPLES + sx) as usize * 4;
                        if key.finish == Finish::Outline {
                            covered += u32::from(pixels[i] != 0);
                        } else {
                            covered += u32::from(pixels[i + 3] != 0);
                            for c in 0..3 {
                                sum[c] += u32::from(pixels[i + c]);
                            }
                        }
                    }
                }
                let alpha = (covered * 255 + 32) / 64;
                let i = (y * key.size + x) as usize * 4;
                for c in 0..3 {
                    target[i + c] = if key.finish == Finish::Outline {
                        ((channel[c] * alpha + 127) / 255) as u8
                    } else {
                        ((sum[c] + 32) / 64) as u8
                    };
                }
                target[i + 3] = alpha as u8;
            }
        }
        Some(Raster {
            key,
            surface: output,
        })
    }
}
pub(super) fn color(theme: design::Theme, description: &str) -> u32 {
    match Symbol::for_description(description) {
        Symbol::Sun | Symbol::PartlyCloudy => theme.warm(),
        Symbol::Cloud | Symbol::Fog | Symbol::Thunder => theme.accent,
        _ => theme.secondary(),
    }
}

pub(super) unsafe fn halo(dc: HDC, mut bounds: RECT, t: design::Theme, color: u32) {
    if t.high_contrast || interface::style() == config::InterfaceStyle::LiquidGlass {
        return;
    }
    unsafe {
        let inset = (bounds.right - bounds.left) / 4;
        InflateRect(&mut bounds, inset, inset);
        let tint = design::blend(t.surface, color, if interface::code() { 80 } else { 55 });
        draw_symbol(dc, bounds, tint, Symbol::Halo, Finish::Outline);
    }
}

pub(super) unsafe fn draw(dc: HDC, bounds: RECT, color: u32, description: &str) {
    unsafe {
        draw_symbol(
            dc,
            bounds,
            color,
            Symbol::for_description(description),
            Finish::Outline,
        )
    }
}

pub(super) unsafe fn condition(dc: HDC, bounds: RECT, t: design::Theme, description: &str) {
    let symbol = Symbol::for_description(description);
    let finish = if t.high_contrast || interface::code() || symbol == Symbol::Unknown {
        Finish::Outline
    } else if t.text & 255 > t.bg & 255 {
        Finish::Night
    } else {
        Finish::Day
    };
    unsafe {
        draw_symbol(dc, bounds, color(t, description), symbol, finish);
    }
}

unsafe fn draw_symbol(dc: HDC, bounds: RECT, color: u32, symbol: Symbol, finish: Finish) {
    let size = (bounds.right - bounds.left).min(bounds.bottom - bounds.top);
    if size < 8 {
        return;
    }
    let key = Key {
        symbol,
        size: size.min(256),
        color,
        finish,
    };
    CACHE.with(|cache| unsafe {
        let mut cache = cache.borrow_mut();
        let index = if let Some(index) = cache.iter().position(|r| r.key == key) {
            index
        } else {
            let Some(raster) = rasterize(key) else {
                return;
            };
            if cache.len() == CACHE_LIMIT {
                cache.pop_front();
            }
            cache.push_back(raster);
            cache.len() - 1
        };
        let source = &cache[index].surface;
        AlphaBlend(
            dc,
            bounds.left + (bounds.right - bounds.left - size) / 2,
            bounds.top + (bounds.bottom - bounds.top - size) / 2,
            size,
            size,
            source.dc,
            0,
            0,
            source.size,
            source.size,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filled_weather_icons_preserve_alpha_and_precipitation() {
        unsafe {
            for size in [20, 22, 28, 70, 105, 140] {
                for finish in [Finish::Day, Finish::Night] {
                    for symbol in [
                        Symbol::Sun,
                        Symbol::PartlyCloudy,
                        Symbol::Cloud,
                        Symbol::Rain,
                        Symbol::Thunder,
                        Symbol::Snow,
                        Symbol::Sleet,
                        Symbol::Fog,
                        Symbol::Hail,
                    ] {
                        let raster = rasterize(Key {
                            symbol,
                            size,
                            color: 0,
                            finish,
                        })
                        .unwrap();
                        let pixels = std::slice::from_raw_parts(
                            raster.surface.bits,
                            (size * size * 4) as usize,
                        )
                        .as_chunks::<4>()
                        .0;
                        assert!(pixels.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])));
                        assert!(pixels.iter().any(|p| (1..255).contains(&p[3])));
                        assert!(pixels.iter().filter(|p| p[3] == 255).count() > pixels.len() / 5);
                        if !matches!(symbol, Symbol::Sun | Symbol::Cloud | Symbol::PartlyCloudy) {
                            assert!(
                                pixels[pixels.len() * 2 / 3..].iter().any(|p| p[3] > 200),
                                "{symbol:?} at {size}px"
                            );
                        }
                    }
                }
            }
            let surface = Surface::new(300).unwrap();
            draw_symbol(
                surface.dc,
                design::rect(0, 0, 300, 300),
                0,
                Symbol::Sun,
                Finish::Day,
            );
            GdiFlush();
            assert!(*surface.bits.add((150 * 300 + 150) * 4 + 2) > 200);
        }
    }

    #[test]
    fn weather_conditions_choose_distinct_symbols_and_cache_is_bounded() {
        for (text, expected) in [
            ("晴", Symbol::Sun),
            ("晴间多云", Symbol::PartlyCloudy),
            ("阴", Symbol::Cloud),
            ("小雨", Symbol::Rain),
            ("雷雨伴冰雹", Symbol::Thunder),
            ("雨夹雪", Symbol::Sleet),
            ("小雪", Symbol::Snow),
            ("雾", Symbol::Fog),
            ("冰雹", Symbol::Hail),
            ("天气未知", Symbol::Unknown),
        ] {
            assert_eq!(Symbol::for_description(text), expected);
        }
        unsafe {
            let target = Surface::new(32).unwrap();
            for color in 0..80 {
                draw(target.dc, design::rect(0, 0, 22, 22), color, "晴");
            }
            CACHE.with(|cache| {
                assert_eq!(cache.borrow().len(), CACHE_LIMIT);
                let bitmap = cache.borrow().back().unwrap().surface.bitmap;
                draw(target.dc, design::rect(0, 0, 22, 22), 79, "晴");
                assert_eq!(cache.borrow().back().unwrap().surface.bitmap, bitmap);
            });
        }
    }
}
