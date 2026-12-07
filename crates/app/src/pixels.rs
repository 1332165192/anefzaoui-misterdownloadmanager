//! The theme API's renderer half (docs/themes.md, "The same pixels from every renderer"): the
//! drawn chrome composed on the processor, then handed to egui as quads of one opaque colour on
//! whole pixels.
//!
//! Direct3D, OpenGL and Mesa's llvmpipe each blend, interpolate, filter textures and anti-alias in
//! their own way and at their own precision: the same translucent tint, feathered edge, vertex
//! gradient or scaled picture comes out a level apart from one renderer to the next. A [`Canvas`]
//! leaves them nothing to do:
//!
//! - every rectangle is whole pixels at the window's scale (each edge rounded to the nearest);
//! - a gradient is one colour per pixel row ([`Canvas::rows`]), worked out here;
//! - a picture (a theme's caption glyph, the window's icon) is put in pixel for pixel, resampled
//!   here when its size isn't the box's ([`Canvas::picture`]);
//! - every colour is laid over what is under it here ([`over`]), so each pixel ends opaque.
//!
//! [`Canvas::shape`] then hands egui runs of equal pixels, each one quad of one colour, which
//! every renderer copies as is (egui's untextured quads sample its font atlas's white pixel).
//! Only a pixel the canvas leaves transparent or translucent (outside a corner painted round,
//! where the window itself is transparent) reaches the renderer's blending.
//!
//! The flat looks' title bars are painted with it (winui::caption); the others' painters move to
//! it one by one (docs/themes.md).

use std::sync::Arc;

use egui::{Color32, ColorImage, Pos2, Rect, pos2, vec2};

/// A box of whole pixels in a canvas: left, top, right, bottom (right and bottom excluded).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Px {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Px {
    pub fn width(self) -> i32 {
        (self.x1 - self.x0).max(0)
    }

    pub fn height(self) -> i32 {
        (self.y1 - self.y0).max(0)
    }
}

/// A part of the window composed on the processor: its pixels, premultiplied as egui's colours
/// are, transparent until painted.
pub struct Canvas {
    /// Its top left corner in points, on a whole pixel.
    origin: Pos2,
    ppp: f32,
    w: i32,
    h: i32,
    px: Vec<Color32>,
}

impl Canvas {
    /// A canvas over `rect` (points) at `ppp` pixels a point, its edges on the nearest whole
    /// pixels.
    pub fn new(rect: Rect, ppp: f32) -> Canvas {
        let ppp = ppp.max(0.1);
        let edge = |v: f32| (v * ppp).round();
        let (x0, y0) = (edge(rect.min.x), edge(rect.min.y));
        let w = (edge(rect.max.x) - x0).max(0.0) as i32;
        let h = (edge(rect.max.y) - y0).max(0.0) as i32;
        Canvas {
            origin: pos2(x0 / ppp, y0 / ppp),
            ppp,
            w,
            h,
            px: vec![Color32::TRANSPARENT; (w * h) as usize],
        }
    }

    pub fn ppp(&self) -> f32 {
        self.ppp
    }

    /// Its size in pixels.
    #[cfg(test)]
    pub fn size(&self) -> (i32, i32) {
        (self.w, self.h)
    }

    /// `rc` (points) in the canvas's pixels, each edge on the nearest whole pixel (so two
    /// boxes that share an edge in points share it in pixels).
    pub fn to_px(&self, rc: Rect) -> Px {
        let edge = |v: f32, o: f32| ((v * self.ppp).round() - (o * self.ppp).round()) as i32;
        Px {
            x0: edge(rc.min.x, self.origin.x),
            y0: edge(rc.min.y, self.origin.y),
            x1: edge(rc.max.x, self.origin.x),
            y1: edge(rc.max.y, self.origin.y),
        }
    }

    fn clipped(&self, b: Px) -> Px {
        Px {
            x0: b.x0.clamp(0, self.w),
            y0: b.y0.clamp(0, self.h),
            x1: b.x1.clamp(0, self.w),
            y1: b.y1.clamp(0, self.h),
        }
    }

    /// The pixel at `x`, `y` (transparent outside the canvas).
    #[cfg(test)]
    pub fn get(&self, x: i32, y: i32) -> Color32 {
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            self.px[(y * self.w + x) as usize]
        } else {
            Color32::TRANSPARENT
        }
    }

    fn lay(&mut self, x: i32, y: i32, c: Color32) {
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            let i = (y * self.w + x) as usize;
            self.px[i] = over(self.px[i], c);
        }
    }

    /// `c` laid over `rc` (points, on whole pixels).
    pub fn fill(&mut self, rc: Rect, c: Color32) {
        self.fill_px(self.to_px(rc), c);
    }

    /// `c` laid over the pixels `b`.
    pub fn fill_px(&mut self, b: Px, c: Color32) {
        let b = self.clipped(b);
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                self.lay(x, y, c);
            }
        }
    }

    /// A gradient down the pixels `b`: each row one colour, `colour` of the place of the row's
    /// middle in the box's height (0 at its top edge, 1 at its bottom edge). No renderer
    /// interpolates it. (The era looks' shaded bars and buttons, as their painters move here.)
    #[allow(dead_code)]
    pub fn rows(&mut self, b: Px, colour: impl Fn(f32) -> Color32) {
        let h = b.height().max(1) as f32;
        let c = self.clipped(b);
        for y in c.y0..c.y1 {
            let row = colour(((y - b.y0) as f32 + 0.5) / h);
            for x in c.x0..c.x1 {
                self.lay(x, y, row);
            }
        }
    }

    /// The picture `img` (premultiplied, as egui's) in the pixels `at`, each of its pixels
    /// multiplied by `tint` as egui's shaders do, laid over what is there. A picture of the
    /// box's size goes in pixel for pixel; another is resampled to it as a renderer's bilinear
    /// filter would draw it ([`resampled`]), once here instead of differently by each renderer.
    pub fn picture(&mut self, at: Px, img: &ColorImage, tint: Color32) {
        let (w, h) = (at.width() as usize, at.height() as usize);
        if w == 0 || h == 0 || img.size[0] == 0 || img.size[1] == 0 {
            return;
        }
        let scaled;
        let src = if img.size == [w, h] {
            img
        } else {
            scaled = resampled(img, [w, h]);
            &scaled
        };
        for y in 0..h {
            for x in 0..w {
                let c = tinted(src.pixels[y * w + x], tint);
                if c != Color32::TRANSPARENT {
                    self.lay(at.x0 + x as i32, at.y0 + y as i32, c);
                }
            }
        }
    }

    /// The text `galley` at `pos` (points), as egui's tessellator would draw it: placed on a
    /// whole pixel, each glyph's pixels from the font atlas multiplied by its colour (`ink`
    /// where the galley left it to the painter), laid over the canvas here rather than blended
    /// by the renderer. The atlas is read once per text, font, ink and scale ([`text_pixels`]).
    pub fn text(&mut self, ctx: &egui::Context, galley: &egui::Galley, pos: Pos2, ink: Color32) {
        let at = |v: f32, o: f32| (v * self.ppp).round() as i32 - (o * self.ppp).round() as i32;
        let (x0, y0) = (at(pos.x, self.origin.x), at(pos.y, self.origin.y));
        for &(x, y, c) in text_pixels(ctx, galley, ink, self.ppp).iter() {
            self.lay(x0 + x, y0 + y, c);
        }
    }

    /// The canvas as egui shapes: each run of equal pixels in a row one quad of their colour on
    /// whole pixels, runs repeated row after row one taller quad. Transparent pixels are left
    /// out.
    pub fn shape(&self) -> egui::Shape {
        let mut mesh = egui::Mesh::default();
        let quad = |mesh: &mut egui::Mesh, (x0, x1, c): (i32, i32, Color32), y0: i32, y1: i32| {
            let at = |x: i32, y: i32| self.origin + vec2(x as f32, y as f32) / self.ppp;
            mesh.add_colored_rect(Rect::from_min_max(at(x0, y0), at(x1, y1)), c);
        };
        let mut open: Vec<(i32, i32, Color32)> = Vec::new();
        let mut since = 0;
        for y in 0..=self.h {
            let runs = if y < self.h { self.runs(y) } else { Vec::new() };
            if y == self.h || runs != open {
                for r in open.drain(..) {
                    quad(&mut mesh, r, since, y);
                }
                open = runs;
                since = y;
            }
        }
        egui::Shape::mesh(mesh)
    }

    /// Row `y`'s runs of equal pixels that aren't transparent: (left, right excluded, colour).
    fn runs(&self, y: i32) -> Vec<(i32, i32, Color32)> {
        let row = &self.px[(y * self.w) as usize..((y + 1) * self.w) as usize];
        let mut out = Vec::new();
        let mut x = 0;
        while x < row.len() {
            let c = row[x];
            let mut end = x + 1;
            while end < row.len() && row[end] == c {
                end += 1;
            }
            if c != Color32::TRANSPARENT {
                out.push((x as i32, end as i32, c));
            }
            x = end;
        }
        out
    }
}

/// The pixels of `galley`'s glyphs (x, y from the galley's own whole-pixel corner, and the
/// colour to lay there), as egui's tessellator and shaders make them: each glyph a quad on whole
/// pixels whose atlas texels are 1:1 with them, multiplied by its vertex colour. Remembered per
/// text, font, ink and scale (a title bar's text rarely changes), so the font atlas, copied out
/// of egui's fonts, is read only for a new one.
fn text_pixels(
    ctx: &egui::Context,
    galley: &egui::Galley,
    ink: Color32,
    ppp: f32,
) -> Arc<Vec<(i32, i32, Color32)>> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    type Pixels = Arc<Vec<(i32, i32, Color32)>>;
    type Key = (String, Vec<(u32, egui::FontFamily)>, [u8; 4], u32);
    thread_local! {
        static MADE: RefCell<HashMap<Key, Pixels>> = RefCell::default();
    }
    let fonts = galley
        .job
        .sections
        .iter()
        .map(|s| {
            (
                s.format.font_id.size.to_bits(),
                s.format.font_id.family.clone(),
            )
        })
        .collect();
    let key = (
        galley.job.text.clone(),
        fonts,
        ink.to_array(),
        ppp.to_bits(),
    );
    if let Some(made) = MADE.with(|m| m.borrow().get(&key).cloned()) {
        return made;
    }
    let atlas = ctx.fonts(|f| f.image());
    let texel = |x: i32, y: i32| -> Color32 {
        let [w, h] = atlas.size;
        if (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
            atlas.pixels[y as usize * w + x as usize]
        } else {
            Color32::TRANSPARENT
        }
    };
    let mut out = Vec::new();
    for row in &galley.rows {
        for quad in row.visuals.mesh.vertices.as_chunks::<4>().0 {
            let (mut lo, mut hi) = (quad[0].pos, quad[0].pos);
            let (mut ulo, mut uhi) = (quad[0].uv, quad[0].uv);
            for v in quad {
                lo = lo.min(v.pos);
                hi = hi.max(v.pos);
                ulo = ulo.min(v.uv);
                uhi = uhi.max(v.uv);
            }
            let colour = match quad[0].color {
                Color32::PLACEHOLDER => ink,
                c => c,
            };
            let px = |v: f32| (v * ppp).round() as i32;
            let (x0, y0) = (px(row.pos.x + lo.x), px(row.pos.y + lo.y));
            let (x1, y1) = (px(row.pos.x + hi.x), px(row.pos.y + hi.y));
            let (uw, uh) = (uhi.x - ulo.x, uhi.y - ulo.y);
            for y in y0..y1 {
                for x in x0..x1 {
                    // The texel under the pixel's centre: 1:1 for a glyph; a solid rect (an
                    // underline) samples the atlas's white corner, as egui's WHITE_UV does.
                    let tx = ulo.x + ((x - x0) as f32 + 0.5) * uw / (x1 - x0).max(1) as f32;
                    let ty = ulo.y + ((y - y0) as f32 + 0.5) * uh / (y1 - y0).max(1) as f32;
                    let c = tinted(texel(tx.floor() as i32, ty.floor() as i32), colour);
                    if c != Color32::TRANSPARENT {
                        out.push((x, y, c));
                    }
                }
            }
        }
    }
    let made = Arc::new(out);
    MADE.with(|m| {
        let mut m = m.borrow_mut();
        // A bound: titles come and go (a dialog's, a file's name).
        if m.len() > 64 {
            m.clear();
        }
        m.insert(key, made.clone());
    });
    made
}

/// `top` laid over `under` (both premultiplied, as egui's colours are), in whole numbers: what a
/// renderer's blending gives (`top + under × (1 − top's alpha)`), rounded the same way on every
/// system. Over an opaque `under`, opaque.
pub fn over(under: Color32, top: Color32) -> Color32 {
    let k = 255 - u32::from(top.a());
    if k == 0 {
        return top;
    }
    let m = |t: u8, u: u8| (u32::from(t) + (u32::from(u) * k + 127) / 255).min(255) as u8;
    Color32::from_rgba_premultiplied(
        m(top.r(), under.r()),
        m(top.g(), under.g()),
        m(top.b(), under.b()),
        m(top.a(), under.a()),
    )
}

/// A picture's pixel `c` multiplied by `tint` (both premultiplied), as egui's shaders multiply a
/// texture by its vertex colour.
pub fn tinted(c: Color32, tint: Color32) -> Color32 {
    if tint == Color32::WHITE {
        return c;
    }
    let m = |a: u8, b: u8| ((u32::from(a) * u32::from(b) + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(
        m(c.r(), tint.r()),
        m(c.g(), tint.g()),
        m(c.b(), tint.b()),
        m(c.a(), tint.a()),
    )
}

/// `img` resampled to `size` as a renderer draws a texture without mipmaps into a box of another
/// size: each pixel's centre sampled bilinearly from the four nearest texels, edges clamped, on
/// the premultiplied values as they are (as egui's textures are filtered: measured against the
/// GPU's own drawing of the title bar's icon).
pub fn resampled(img: &ColorImage, size: [usize; 2]) -> ColorImage {
    let [sw, sh] = img.size;
    let [w, h] = size;
    let texel = |x: isize, y: isize| -> [f32; 4] {
        let x = x.clamp(0, sw as isize - 1) as usize;
        let y = y.clamp(0, sh as isize - 1) as usize;
        let c = img.pixels[y * sw + x];
        c.to_array().map(f32::from)
    };
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32 * sh as f32 - 0.5;
        let (ty, fy) = (v.floor(), v - v.floor());
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32 * sw as f32 - 0.5;
            let (tx, fx) = (u.floor(), u - u.floor());
            let (tx, ty) = (tx as isize, ty as isize);
            let (a, b) = (texel(tx, ty), texel(tx + 1, ty));
            let (c, d) = (texel(tx, ty + 1), texel(tx + 1, ty + 1));
            let mut out = [0.0f32; 4];
            for i in 0..4 {
                let top = a[i] + (b[i] - a[i]) * fx;
                let bottom = c[i] + (d[i] - c[i]) * fx;
                out[i] = top + (bottom - top) * fy;
            }
            let [r, g, b, a] = out.map(|v| v.round().clamp(0.0, 255.0) as u8);
            pixels.push(Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    ColorImage::new(size, pixels)
}

/// The picture `src` as egui's image loaders make it for a box `px` pixels wide and high (an
/// SVG drawn at that size, its aspect kept or not as `keep_aspect` says, as the widget that drew
/// it asked; a PNG at its own), for a [`Canvas`]: the same pixels its texture would hold. None
/// until it is loaded (the caller draws it next frame) or where it can't be.
pub fn load(
    ctx: &egui::Context,
    src: &egui::ImageSource<'_>,
    px: [u32; 2],
    keep_aspect: bool,
) -> Option<Arc<ColorImage>> {
    use egui::load::{ImagePoll, SizeHint};
    let uri = match src {
        egui::ImageSource::Bytes { uri, bytes } => {
            ctx.include_bytes(uri.clone(), bytes.clone());
            uri.as_ref()
        }
        egui::ImageSource::Uri(uri) => uri.as_ref(),
        egui::ImageSource::Texture(_) => return None,
    };
    let hint = SizeHint::Size {
        width: px[0],
        height: px[1],
        maintain_aspect_ratio: keep_aspect,
    };
    match ctx.try_load_image(uri, hint) {
        Ok(ImagePoll::Ready { image }) => Some(image),
        Ok(ImagePoll::Pending { .. }) => {
            ctx.request_repaint();
            None
        }
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(r: u8, g: u8, b: u8) -> Color32 {
        Color32::from_rgb(r, g, b)
    }

    /// A translucent colour over an opaque one is opaque, and the sum a renderer's blending
    /// makes; an opaque one replaces what is under it.
    #[test]
    fn colours_are_laid_over_to_opaque() {
        let bar = rgb(0x26, 0x72, 0xec);
        let hover = Color32::from_rgba_premultiplied(15, 15, 15, 15);
        let c = over(bar, hover);
        assert_eq!(c.a(), 255);
        // 15 + round(0x26 × 240 / 255), and so on.
        assert_eq!([c.r(), c.g(), c.b()], [51, 122, 237]);
        assert_eq!(over(bar, rgb(1, 2, 3)), rgb(1, 2, 3));
        assert_eq!(over(bar, Color32::TRANSPARENT), bar);
    }

    /// Edges on whole pixels at 125 %: two boxes that share an edge in points share it in
    /// pixels, and the canvas's own corner is a whole pixel.
    #[test]
    fn boxes_land_on_whole_pixels() {
        let c = Canvas::new(Rect::from_min_size(pos2(0.3, 0.0), vec2(200.0, 32.0)), 1.25);
        assert_eq!(c.size(), (250, 40));
        let a = c.to_px(Rect::from_min_max(pos2(10.0, 0.0), pos2(56.0, 32.0)));
        let b = c.to_px(Rect::from_min_max(pos2(56.0, 0.0), pos2(102.0, 32.0)));
        assert_eq!(a.x1, b.x0);
        assert_eq!((a.y0, a.y1), (0, 40));
    }

    /// A gradient is one colour per row, from each row's middle; nothing is left to a renderer
    /// to interpolate.
    #[test]
    fn a_gradient_is_one_colour_a_row() {
        let mut c = Canvas::new(Rect::from_min_size(Pos2::ZERO, vec2(4.0, 4.0)), 1.0);
        c.rows(
            Px {
                x0: 0,
                y0: 0,
                x1: 4,
                y1: 4,
            },
            |t| rgb((t * 100.0) as u8, 0, 0),
        );
        for (y, red) in [12, 37, 62, 87].into_iter().enumerate() {
            for x in 0..4 {
                assert_eq!(c.get(x, y as i32), rgb(red, 0, 0));
            }
        }
    }

    /// The shape: a run per colour per row, equal rows one quad, transparent pixels none; every
    /// vertex on a whole pixel and every quad opaque.
    #[test]
    fn the_shape_is_whole_pixel_opaque_quads() {
        let ppp = 1.25;
        let mut c = Canvas::new(Rect::from_min_size(Pos2::ZERO, vec2(40.0, 8.0)), ppp);
        c.fill(
            Rect::from_min_size(Pos2::ZERO, vec2(40.0, 8.0)),
            rgb(9, 9, 9),
        );
        c.fill(
            Rect::from_min_max(pos2(8.0, 0.0), pos2(16.0, 4.0)),
            Color32::from_rgba_premultiplied(40, 0, 0, 40),
        );
        let egui::Shape::Mesh(mesh) = c.shape() else {
            panic!("a mesh")
        };
        // Rows 0..5: three runs; rows 5..10: one.
        assert_eq!(mesh.vertices.len(), 4 * 4);
        for v in &mesh.vertices {
            assert_eq!(v.color.a(), 255);
            for p in [v.pos.x * ppp, v.pos.y * ppp] {
                assert!((p - p.round()).abs() < 1e-4, "{p} isn't a whole pixel");
            }
        }
    }

    /// A picture of the box's size goes in pixel for pixel, tinted; a picture twice the size is
    /// averaged two by two, as a renderer's filter samples it.
    #[test]
    fn pictures_go_in_pixel_for_pixel_or_resampled() {
        let mut c = Canvas::new(Rect::from_min_size(Pos2::ZERO, vec2(2.0, 1.0)), 1.0);
        c.fill(
            Rect::from_min_size(Pos2::ZERO, vec2(2.0, 1.0)),
            rgb(0, 0, 0),
        );
        let img = ColorImage::new(
            [2, 1],
            vec![
                Color32::WHITE,
                Color32::from_rgba_premultiplied(128, 128, 128, 128),
            ],
        );
        c.picture(
            Px {
                x0: 0,
                y0: 0,
                x1: 2,
                y1: 1,
            },
            &img,
            rgb(255, 0, 0),
        );
        assert_eq!(c.get(0, 0), rgb(255, 0, 0));
        assert_eq!(c.get(1, 0), rgb(128, 0, 0));
        let big = ColorImage::new(
            [2, 2],
            vec![
                Color32::WHITE,
                Color32::BLACK,
                Color32::WHITE,
                Color32::BLACK,
            ],
        );
        let small = resampled(&big, [1, 1]);
        // Half white, half black, on the values as they are: 127.5, rounded up.
        assert_eq!(small.pixels[0], rgb(128, 128, 128));
    }
}
