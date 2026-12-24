//! Font loading (Inter, embedded), glyph atlas packing and text measuring.
use std::collections::HashMap;

/// One embedded font. Outlines are read from the file when a glyph is first drawn: parsing the
/// ~3000 glyphs of all eight fonts up front took 85 MB of RAM.
pub struct Font {
    face: ttf_parser::Face<'static>,
    /// 1 / units per em
    em: f32,
}

/// Feeds an outline (font units, y up) to the rasterizer (pixels, y down).
struct Pen {
    r: ab_glyph_rasterizer::Rasterizer,
    k: f32,
    x: f32,
    /// top of the bitmap in pixels above the baseline
    top: f32,
    at: ab_glyph_rasterizer::Point,
    start: ab_glyph_rasterizer::Point,
}

impl Pen {
    fn p(&self, x: f32, y: f32) -> ab_glyph_rasterizer::Point {
        ab_glyph_rasterizer::point(x * self.k - self.x, self.top - y * self.k)
    }
}

impl ttf_parser::OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = self.p(x, y);
        self.start = self.at;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.r.draw_line(self.at, p);
        self.at = p;
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, p) = (self.p(x1, y1), self.p(x, y));
        self.r.draw_quad(self.at, a, p);
        self.at = p;
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, p) = (self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        self.r.draw_cubic(self.at, a, b, p);
        self.at = p;
    }
    fn close(&mut self) {
        self.r.draw_line(self.at, self.start);
        self.at = self.start;
    }
}

/// Coverage bitmap of a glyph and where it goes: left edge and bottom edge (y up) in pixels.
struct Bitmap {
    w: u32,
    h: u32,
    xmin: f32,
    ymin: f32,
    data: Vec<u8>,
}

impl Font {
    fn new(data: &'static [u8]) -> Font {
        let face = ttf_parser::Face::parse(data, 0).expect("fuente embebida rota");
        let em = 1.0 / face.units_per_em() as f32;
        Font { face, em }
    }
    /// Glyph of a character; 0 (the "missing" box) when the font has none.
    pub fn index(&self, c: char) -> u16 {
        self.face.glyph_index(c).map(|g| g.0).unwrap_or(0)
    }
    pub fn advance(&self, gi: u16, px: f32) -> f32 {
        self.face.glyph_hor_advance(ttf_parser::GlyphId(gi)).unwrap_or(0) as f32 * self.em * px
    }
    fn rasterize(&self, gi: u16, px: f32) -> Option<Bitmap> {
        let id = ttf_parser::GlyphId(gi);
        let b = self.face.glyph_bounding_box(id)?;
        let k = self.em * px;
        let (x0, y0) = ((b.x_min as f32 * k).floor(), (b.y_min as f32 * k).floor());
        let (x1, y1) = ((b.x_max as f32 * k).ceil(), (b.y_max as f32 * k).ceil());
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        if w == 0 || h == 0 {
            return None;
        }
        let o = ab_glyph_rasterizer::point(0.0, 0.0);
        let mut pen = Pen { r: ab_glyph_rasterizer::Rasterizer::new(w, h), k, x: x0, top: y1, at: o, start: o };
        self.face.outline_glyph(id, &mut pen)?;
        let mut data = vec![0u8; w * h];
        pen.r.for_each_pixel(|i, a| data[i] = (a.min(1.0) * 255.0) as u8);
        Some(Bitmap { w: w as u32, h: h as u32, xmin: x0, ymin: y0, data })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum W {
    Light,
    Regular,
    Medium,
    Semibold,
    Bold,
}

static FONT_DATA: [&[u8]; 8] = [
    include_bytes!("../fonts/Inter-Regular.ttf"),
    include_bytes!("../fonts/Inter-Medium.ttf"),
    include_bytes!("../fonts/Inter-SemiBold.ttf"),
    include_bytes!("../fonts/Inter-Bold.ttf"),
    include_bytes!("../fonts/InterDisplay-Light.ttf"),
    include_bytes!("../fonts/InterDisplay-Regular.ttf"),
    include_bytes!("../fonts/InterDisplay-Medium.ttf"),
    include_bytes!("../fonts/InterDisplay-SemiBold.ttf"),
];

pub const ATLAS: u32 = 2048;

#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub uv: [f32; 4],
    pub w: f32,
    pub h: f32,
    pub xmin: f32,
    pub ymin: f32,
}

pub struct Upload {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

pub struct TextSys {
    pub fonts: std::rc::Rc<Vec<Font>>,
    cache: HashMap<(u8, u16, u32), Option<Glyph>>,
    sx: u32,
    sy: u32,
    sh: u32,
    pub uploads: Vec<Upload>,
    pub overflow: bool,
}

impl TextSys {
    pub fn new() -> Self {
        let fonts: Vec<Font> = FONT_DATA.iter().map(|d| Font::new(d)).collect();
        let fonts = std::rc::Rc::new(fonts);
        TextSys { fonts, cache: HashMap::new(), sx: 1, sy: 1, sh: 0, uploads: Vec::new(), overflow: false }
    }

    /// A second TextSys sharing the fonts (for measuring while the main one is in use).
    pub fn measurer(&self) -> TextSys {
        TextSys { fonts: self.fonts.clone(), cache: HashMap::new(), sx: 1, sy: 1, sh: 0, uploads: Vec::new(), overflow: false }
    }

    /// Font index for a weight at a logical size (Display cut for big text, like SF Pro Display).
    pub fn pick(w: W, size: f32) -> usize {
        let display = size >= 20.0;
        match (w, display) {
            (W::Light, true) => 4,
            (W::Regular, true) => 5,
            (W::Medium, true) => 6,
            (W::Semibold, true) | (W::Bold, true) => 7,
            (W::Light, false) | (W::Regular, false) => 0,
            (W::Medium, false) => 1,
            (W::Semibold, false) => 2,
            (W::Bold, false) => 3,
        }
    }

    pub fn reset_if_needed(&mut self) {
        if self.overflow {
            self.cache.clear();
            self.sx = 1;
            self.sy = 1;
            self.sh = 0;
            self.overflow = false;
        }
    }

    /// Rasterizes (or fetches) a glyph at physical pixel size `px`.
    pub fn glyph(&mut self, font: usize, gi: u16, px: f32) -> Option<Glyph> {
        let key = (font as u8, gi, (px * 4.0).round() as u32);
        if let Some(g) = self.cache.get(&key) {
            return *g;
        }
        let size = key.2 as f32 / 4.0;
        let Some(m) = self.fonts[font].rasterize(gi, size) else {
            self.cache.insert(key, None);
            return None;
        };
        let (w, h) = (m.w, m.h);
        if self.sx + w + 1 >= ATLAS {
            self.sx = 1;
            self.sy += self.sh + 1;
            self.sh = 0;
        }
        if self.sy + h + 1 >= ATLAS {
            self.overflow = true;
            return None;
        }
        let (x, y) = (self.sx, self.sy);
        self.sx += w + 1;
        self.sh = self.sh.max(h);
        self.uploads.push(Upload { x, y, w, h, data: m.data });
        let a = ATLAS as f32;
        let g = Glyph {
            uv: [x as f32 / a, y as f32 / a, (x + w) as f32 / a, (y + h) as f32 / a],
            w: w as f32,
            h: h as f32,
            xmin: m.xmin,
            ymin: m.ymin,
        };
        self.cache.insert(key, Some(g));
        Some(g)
    }

    /// Width of a string in logical units at logical `size`.
    pub fn measure(&self, s: &str, size: f32, w: W) -> f32 {
        self.measure_t(s, size, w, 0.0)
    }

    pub fn measure_t(&self, s: &str, size: f32, w: W, tracking: f32) -> f32 {
        let f = &self.fonts[Self::pick(w, size)];
        let mut x = 0.0;
        for ch in s.chars() {
            x += f.advance(f.index(ch), size) + tracking;
        }
        if !s.is_empty() {
            x -= tracking;
        }
        x
    }

    /// Ascent (positive) of a font at a logical size.
    pub fn ascent(&self, size: f32, w: W) -> f32 {
        let f = &self.fonts[Self::pick(w, size)];
        f.face.ascender() as f32 * f.em * size
    }

    /// Height of capital letters at a size (Inter cap height = 0.727 em).
    pub fn cap_height(size: f32) -> f32 {
        size * 0.727
    }

    /// Truncates with an ellipsis so the text fits in `max_w`.
    pub fn fit(&self, s: &str, size: f32, w: W, max_w: f32) -> String {
        if self.measure(s, size, w) <= max_w {
            return s.to_string();
        }
        let chars: Vec<char> = s.chars().collect();
        let mut n = chars.len();
        while n > 0 {
            n -= 1;
            let cand: String = chars[..n].iter().collect::<String>().trim_end().to_string() + "…";
            if self.measure(&cand, size, w) <= max_w {
                return cand;
            }
        }
        "…".to_string()
    }

    /// Word-wraps text into at most `max_lines` lines (an ellipsis marks cut text).
    pub fn wrap(&self, s: &str, size: f32, w: W, max_w: f32, max_lines: usize) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut cut = false;
        'outer: for para in s.split('\n') {
            if lines.len() >= max_lines {
                cut = true;
                break;
            }
            let mut cur = String::new();
            for word in para.split_whitespace() {
                let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if cur.is_empty() || self.measure(&cand, size, w) <= max_w {
                    cur = cand;
                } else {
                    lines.push(std::mem::take(&mut cur));
                    cur = word.to_string();
                    if lines.len() >= max_lines {
                        cut = true;
                        break 'outer;
                    }
                }
            }
            lines.push(cur);
        }
        if cut {
            if let Some(last) = lines.last_mut() {
                let l = format!("{last}…");
                *last = l;
            }
        }
        for l in lines.iter_mut() {
            if self.measure(l, size, w) > max_w {
                *l = self.fit(l.trim_end_matches('…'), size, w, max_w);
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Same metrics and (nearly) the same pixels as fontdue, which was used before.
    #[test]
    fn glyphs_match_reference() {
        let t = TextSys::new();
        for (fi, d) in FONT_DATA.iter().enumerate() {
            let r = fontdue::Font::from_bytes(*d, fontdue::FontSettings { scale: 64.0, ..Default::default() }).unwrap();
            for px in [10.0f32, 16.5, 21.0, 96.0] {
                for ch in "AgQ%8ñÁé·—€жΩ ".chars() {
                    let gi = t.fonts[fi].index(ch);
                    assert_eq!(gi, r.lookup_glyph_index(ch));
                    let (m, bmp) = r.rasterize_indexed(gi, px);
                    assert!((t.fonts[fi].advance(gi, px) - m.advance_width).abs() < 0.01);
                    let Some(b) = t.fonts[fi].rasterize(gi, px) else {
                        assert_eq!(m.width * m.height, 0);
                        continue;
                    };
                    assert_eq!((b.w as usize, b.h as usize, b.xmin as i32, b.ymin as i32), (m.width, m.height, m.xmin, m.ymin), "{ch} {px}");
                    // fontdue flattens curves coarsely: straight stems match, round edges vary a little
                    let mean = b.data.iter().zip(&bmp).map(|(a, b)| a.abs_diff(*b) as f32).sum::<f32>() / bmp.len() as f32;
                    let max = b.data.iter().zip(&bmp).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                    assert!(mean < 16.0 && max < 80, "{ch} {px}: {mean} {max}");
                }
            }
        }
    }
}
