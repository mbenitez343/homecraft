//! A small batched GLES 2 renderer. Every primitive (rounded rectangle, soft
//! shadow, glyph, image) goes through the same shader and the same vertex
//! buffer, and the frame is flushed in one draw call. Coordinates are logical
//! 1920×1080 pixels; `begin` maps them onto whatever the drawable really is.
//!
//! Two textures stay bound for the whole frame: the glyph atlas and the image
//! atlas (app icons). Both are fixed-size RGBA so the same code runs on desktop
//! GL 3.2 core and on the TV's GLES 2.

use gl::types::{GLchar, GLenum, GLint, GLsizei, GLsizeiptr, GLuint};
use std::ffi::CString;
use std::ptr;

pub const GLYPH_ATLAS: i32 = 1024;
pub const IMAGE_ATLAS: i32 = 2048;
/// Each app icon gets one square slot in the image atlas.
pub const IMAGE_SLOT: i32 = 128;
/// One large picture at a time (a screenshot), in the top of a square texture.
pub const PICTURE_W: i32 = 1024;
pub const PICTURE_H: i32 = 576;
pub const IMAGE_SLOTS: usize = ((IMAGE_ATLAS / IMAGE_SLOT) * (IMAGE_ATLAS / IMAGE_SLOT)) as usize;

/// Vertex attributes and their widths in floats, as `push_quad` writes them.
const ATTRIBS: [(&str, GLint); 6] = [
    ("a_pos", 2),
    ("a_uv", 2),
    ("a_color", 4),
    ("a_local", 2),
    ("a_half", 2),
    ("a_params", 3),
];
const FLOATS: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color(pub f32, pub f32, pub f32, pub f32);

impl Color {
    pub const fn hex(rgb: u32) -> Self {
        Color(
            ((rgb >> 16) & 0xff) as f32 / 255.0,
            ((rgb >> 8) & 0xff) as f32 / 255.0,
            (rgb & 0xff) as f32 / 255.0,
            1.0,
        )
    }

    pub const fn alpha(self, a: f32) -> Self {
        Color(self.0, self.1, self.2, self.3 * a)
    }

    pub fn mix(self, other: Color, t: f32) -> Self {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Color(
            l(self.0, other.0),
            l(self.1, other.1),
            l(self.2, other.2),
            l(self.3, other.3),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// The part of it inside `o`, if any.
    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let w = (self.x + self.w).min(o.x + o.w) - x;
        let h = (self.y + self.h).min(o.y + o.h) - y;
        (w > 0.0 && h > 0.0).then(|| Rect::new(x, y, w, h))
    }

    /// Grow (or shrink, with a negative `d`) around the centre.
    pub fn inflate(&self, d: f32) -> Rect {
        Rect::new(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d)
    }

    pub fn lerp(&self, o: &Rect, t: f32) -> Rect {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Rect::new(
            l(self.x, o.x),
            l(self.y, o.y),
            l(self.w, o.w),
            l(self.h, o.h),
        )
    }
}

pub struct Gfx {
    program: GLuint,
    vbo: GLuint,
    vao: GLuint,
    u_screen: GLint,
    u_aa: GLint,
    /// Location and width of each vertex attribute, in `push_quad` order.
    attribs: Vec<(GLint, GLint)>,
    glyph_tex: GLuint,
    image_tex: GLuint,
    picture_tex: GLuint,
    /// The picture that fills the screen, only while it is up: it is big.
    large_tex: Option<GLuint>,
    offscreen: Option<(GLuint, GLuint)>,
    verts: Vec<f32>,
    gles: bool,
    /// Physical pixels per logical pixel for the current frame.
    pub scale: f32,
    /// Logical clip, applied on the CPU (scissor would split the batch).
    clip: Option<Rect>,
    /// Bottom left corner of the picture in the window, in pixels.
    pub origin: (i32, i32),
    pub draw_calls: u32,
}

impl Gfx {
    /// Needs a current GL context with function pointers loaded.
    pub fn new(gles: bool) -> Result<Self, String> {
        let (vs, fs) = if gles {
            (
                "#version 100\nprecision highp float;\n",
                "#version 100\nprecision mediump float;\n",
            )
        } else {
            (
                "#version 150\n#define attribute in\n#define varying out\n",
                "#version 150\n#define varying in\n#define texture2D texture\nout vec4 frag_color;\n#define gl_FragColor frag_color\n",
            )
        };
        let vert = format!("{vs}{}", include_str!("../shaders/paint.vert"));
        let frag = format!("{fs}{}", include_str!("../shaders/paint.frag"));
        // SAFETY: plain GL calls on the current context; every pointer passed lives for the call.
        unsafe {
            let program = link(&vert, &frag)?;
            let mut vao = 0;
            if !gles {
                // Core profile refuses to draw without a vertex array object.
                gl::GenVertexArrays(1, &mut vao);
                gl::BindVertexArray(vao);
            }
            let mut vbo = 0;
            gl::GenBuffers(1, &mut vbo);
            let attribs = ATTRIBS
                .iter()
                .map(|&(name, size)| {
                    let c = CString::new(name).unwrap();
                    (gl::GetAttribLocation(program, c.as_ptr()), size)
                })
                .collect();
            let gfx = Gfx {
                attribs,
                u_screen: uniform(program, "u_screen"),
                u_aa: uniform(program, "u_aa"),
                glyph_tex: texture(GLYPH_ATLAS, GLYPH_ATLAS),
                image_tex: texture(IMAGE_ATLAS, IMAGE_ATLAS),
                picture_tex: texture(PICTURE_W, PICTURE_W),
                large_tex: None,
                program,
                vbo,
                vao,
                offscreen: None,
                verts: Vec::with_capacity(FLOATS * 6 * 4096),
                gles,
                scale: 1.0,
                clip: None,
                origin: (0, 0),
                draw_calls: 0,
            };
            gl::UseProgram(program);
            gl::Uniform1i(uniform(program, "u_glyphs"), 0);
            gl::Uniform1i(uniform(program, "u_images"), 1);
            gl::Uniform1i(uniform(program, "u_pictures"), 2);
            Ok(gfx)
        }
    }

    /// Render into a texture of `w`×`h` instead of the window (screenshots).
    pub fn use_offscreen(&mut self, w: i32, h: i32) {
        // SAFETY: as above.
        unsafe {
            let tex = texture(w.max(h), w.max(h));
            let mut fbo = 0;
            gl::GenFramebuffers(1, &mut fbo);
            gl::BindFramebuffer(gl::FRAMEBUFFER, fbo);
            gl::FramebufferTexture2D(
                gl::FRAMEBUFFER,
                gl::COLOR_ATTACHMENT0,
                gl::TEXTURE_2D,
                tex,
                0,
            );
            self.offscreen = Some((fbo, tex));
        }
    }

    /// Start a frame on a `px_w`×`px_h` drawable showing `logical_w` logical pixels across.
    pub fn begin(&mut self, px_w: i32, px_h: i32, logical_w: f32, logical_h: f32, clear: Color) {
        self.scale = px_w as f32 / logical_w;
        self.verts.clear();
        self.draw_calls = 0;
        // SAFETY: as above.
        unsafe {
            if let Some((fbo, _)) = self.offscreen {
                gl::BindFramebuffer(gl::FRAMEBUFFER, fbo);
            }
            let (x, y) = self.origin;
            gl::Viewport(x, y, px_w, px_h);
            gl::ClearColor(clear.0, clear.1, clear.2, 1.0);
            gl::Clear(gl::COLOR_BUFFER_BIT);
            gl::Enable(gl::BLEND);
            gl::BlendFunc(gl::ONE, gl::ONE_MINUS_SRC_ALPHA);
            gl::UseProgram(self.program);
            gl::Uniform2f(self.u_screen, logical_w, logical_h);
            gl::Uniform1f(self.u_aa, 1.0 / self.scale);
        }
    }

    pub fn set_clip(&mut self, clip: Option<Rect>) {
        self.clip = clip;
    }

    pub fn rect(&mut self, r: Rect, radius: f32, color: Color) {
        self.quad(r, radius, 0.0, 0.0, [0.0; 4], color, color);
    }

    pub fn gradient(&mut self, r: Rect, radius: f32, top: Color, bottom: Color) {
        self.quad(r, radius, 0.0, 0.0, [0.0; 4], top, bottom);
    }

    /// A blurred rounded rectangle, for drop shadows and glows. Coverage fades
    /// from 1 at `blur` inside the edge of `r` to 0 at `blur` outside it, and
    /// the geometry stops exactly there, so no hard edge is left.
    pub fn shadow(&mut self, r: Rect, radius: f32, blur: f32, color: Color) {
        self.shape(
            r.inflate(blur),
            r,
            radius,
            blur * 2.0,
            0.0,
            [0.0; 4],
            color,
            color,
        );
    }

    /// A ring of `width` round a filled middle. The middle may be see-through:
    /// the ring is drawn as an outline, not over a filled shape.
    pub fn ring(&mut self, r: Rect, radius: f32, width: f32, color: Color, inner: Color) {
        self.rect(r.inflate(-width), (radius - width).max(0.0), inner);
        self.outline(r, radius, width, color);
    }

    /// Only the edge of a rounded rectangle, `width` wide inside it.
    pub fn outline(&mut self, r: Rect, radius: f32, width: f32, color: Color) {
        // The width rides in the texture coordinates, the same at every corner
        // so clipping cannot change it.
        self.quad(r, radius, 0.0, 3.0, [width; 4], color, color);
    }

    pub(crate) fn glyph(&mut self, r: Rect, uv: [f32; 4], color: Color) {
        self.quad(r, 0.0, 0.0, 1.0, uv, color, color);
    }

    /// Draw image atlas slot `slot`, clipped to a rounded rectangle.
    pub fn image(&mut self, r: Rect, radius: f32, slot: usize, opacity: f32) {
        let per_row = (IMAGE_ATLAS / IMAGE_SLOT) as usize;
        let s = IMAGE_SLOT as f32 / IMAGE_ATLAS as f32;
        let (u, v) = ((slot % per_row) as f32 * s, (slot / per_row) as f32 * s);
        // Half a texel in, so linear filtering never reads the neighbouring slot.
        let e = 0.5 / IMAGE_ATLAS as f32;
        let c = Color(1.0, 1.0, 1.0, opacity);
        self.quad(
            r,
            radius,
            0.0,
            2.0,
            [u + e, v + e, u + s - e, v + s - e],
            c,
            c,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn quad(
        &mut self,
        r: Rect,
        radius: f32,
        soft: f32,
        kind: f32,
        uv: [f32; 4],
        top: Color,
        bottom: Color,
    ) {
        self.shape(r, r, radius, soft, kind, uv, top, bottom);
    }

    /// Emit `geom` (what gets rasterised) for the rounded rectangle `shape`
    /// (what the SDF measures against). They differ only for shadows.
    #[allow(clippy::too_many_arguments)]
    fn shape(
        &mut self,
        geom: Rect,
        shape: Rect,
        radius: f32,
        soft: f32,
        kind: f32,
        uv: [f32; 4],
        top: Color,
        bottom: Color,
    ) {
        let centre = (
            shape.x + shape.w / 2.0,
            shape.y + shape.h / 2.0,
            shape.w / 2.0,
            shape.h / 2.0,
        );
        let r = geom;
        if let Some(c) = self.clip {
            // Clip the geometry and the texture coordinates together. The local SDF
            // coordinates keep referring to the unclipped shape, so rounded corners stay put.
            let (x0, y0) = (r.x.max(c.x), r.y.max(c.y));
            let (x1, y1) = ((r.x + r.w).min(c.x + c.w), (r.y + r.h).min(c.y + c.h));
            if x1 <= x0 || y1 <= y0 {
                return;
            }
            let fu = |x: f32| uv[0] + (uv[2] - uv[0]) * (x - r.x) / r.w;
            let fv = |y: f32| uv[1] + (uv[3] - uv[1]) * (y - r.y) / r.h;
            let clipped = [fu(x0), fv(y0), fu(x1), fv(y1)];
            let tc = |y: f32| top.mix(bottom, (y - r.y) / r.h);
            let (t0, t1) = (tc(y0), tc(y1));
            self.push_quad(
                Rect::new(x0, y0, x1 - x0, y1 - y0),
                centre,
                radius,
                soft,
                kind,
                clipped,
                t0,
                t1,
            );
            return;
        }
        self.push_quad(r, centre, radius, soft, kind, uv, top, bottom);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_quad(
        &mut self,
        r: Rect,
        (cx, cy, hw, hh): (f32, f32, f32, f32),
        radius: f32,
        soft: f32,
        kind: f32,
        uv: [f32; 4],
        top: Color,
        bottom: Color,
    ) {
        let radius = radius.min(hw).min(hh).max(0.0);
        let corners = [
            (r.x, r.y, uv[0], uv[1], top),
            (r.x + r.w, r.y, uv[2], uv[1], top),
            (r.x, r.y + r.h, uv[0], uv[3], bottom),
            (r.x + r.w, r.y + r.h, uv[2], uv[3], bottom),
        ];
        for i in [0, 1, 2, 2, 1, 3] {
            let (x, y, u, v, c) = corners[i];
            self.verts.extend_from_slice(&[
                x,
                y,
                u,
                v,
                c.0,
                c.1,
                c.2,
                c.3,
                x - cx,
                y - cy,
                hw,
                hh,
                radius,
                soft,
                kind,
            ]);
        }
    }

    pub fn flush(&mut self) {
        if self.verts.is_empty() {
            return;
        }
        // SAFETY: the buffer pointer and length come from `self.verts`; attribute
        // offsets match the FLOATS-wide vertex layout written by `push_quad`.
        unsafe {
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindTexture(gl::TEXTURE_2D, self.glyph_tex);
            gl::ActiveTexture(gl::TEXTURE1);
            gl::BindTexture(gl::TEXTURE_2D, self.image_tex);
            gl::ActiveTexture(gl::TEXTURE2);
            gl::BindTexture(gl::TEXTURE_2D, self.picture_tex);
            gl::ActiveTexture(gl::TEXTURE1);
            if !self.gles {
                gl::BindVertexArray(self.vao);
            }
            gl::BindBuffer(gl::ARRAY_BUFFER, self.vbo);
            gl::BufferData(
                gl::ARRAY_BUFFER,
                (self.verts.len() * 4) as GLsizeiptr,
                self.verts.as_ptr().cast(),
                gl::STREAM_DRAW,
            );
            let stride = (FLOATS * 4) as GLsizei;
            let mut offset = 0;
            for &(loc, size) in &self.attribs {
                if loc >= 0 {
                    gl::EnableVertexAttribArray(loc as GLuint);
                    gl::VertexAttribPointer(
                        loc as GLuint,
                        size,
                        gl::FLOAT,
                        gl::FALSE,
                        stride,
                        (offset * 4) as *const _,
                    );
                }
                offset += size as usize;
            }
            gl::DrawArrays(gl::TRIANGLES, 0, (self.verts.len() / FLOATS) as GLsizei);
        }
        self.draw_calls += 1;
        self.verts.clear();
    }

    /// Write a glyph's coverage into the glyph atlas at pixel position (x, y).
    pub(crate) fn upload_glyph(&mut self, x: i32, y: i32, w: i32, h: i32, coverage: &[u8]) {
        let rgba: Vec<u8> = coverage.iter().flat_map(|&a| [255, 255, 255, a]).collect();
        self.upload(self.glyph_tex, x, y, w, h, &rgba);
    }

    pub(crate) fn clear_glyphs(&mut self) {
        let zero = vec![0u8; (GLYPH_ATLAS * GLYPH_ATLAS * 4) as usize];
        self.upload(self.glyph_tex, 0, 0, GLYPH_ATLAS, GLYPH_ATLAS, &zero);
    }

    /// Upload a straight-alpha RGBA image of IMAGE_SLOT² pixels into `slot`.
    pub fn upload_image(&mut self, slot: usize, rgba: &[u8]) {
        assert_eq!(rgba.len(), (IMAGE_SLOT * IMAGE_SLOT * 4) as usize);
        let per_row = (IMAGE_ATLAS / IMAGE_SLOT) as usize;
        let premultiplied: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = p[3] as u16;
                [
                    (p[0] as u16 * a / 255) as u8,
                    (p[1] as u16 * a / 255) as u8,
                    (p[2] as u16 * a / 255) as u8,
                    p[3],
                ]
            })
            .collect();
        let (x, y) = (
            (slot % per_row) as i32 * IMAGE_SLOT,
            (slot / per_row) as i32 * IMAGE_SLOT,
        );
        self.upload(self.image_tex, x, y, IMAGE_SLOT, IMAGE_SLOT, &premultiplied);
    }

    /// Replace the picture: PICTURE_W × PICTURE_H, straight (not premultiplied) RGBA.
    pub fn upload_picture(&mut self, rgba: &[u8]) {
        assert_eq!(rgba.len(), (PICTURE_W * PICTURE_H * 4) as usize);
        let premultiplied: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = p[3] as u16;
                [
                    (p[0] as u16 * a / 255) as u8,
                    (p[1] as u16 * a / 255) as u8,
                    (p[2] as u16 * a / 255) as u8,
                    p[3],
                ]
            })
            .collect();
        self.upload(self.picture_tex, 0, 0, PICTURE_W, PICTURE_H, &premultiplied);
    }

    /// Draw the picture into `r`, rounded and faded by `opacity`.
    pub fn picture(&mut self, r: Rect, radius: f32, opacity: f32) {
        let v = PICTURE_H as f32 / PICTURE_W as f32;
        self.quad(
            r,
            radius,
            0.0,
            4.0,
            [0.0, 0.0, 1.0, v],
            Color(1.0, 1.0, 1.0, opacity),
            Color(1.0, 1.0, 1.0, opacity),
        );
    }

    /// Put an opaque RGBA image of `w` × `h` where `large` draws it from.
    pub fn upload_large(&mut self, w: i32, h: i32, rgba: &[u8]) {
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        self.drop_large();
        // SAFETY: a current context, as for everything here.
        let tex = unsafe { texture(w, h) };
        self.upload(tex, 0, 0, w, h, rgba);
        self.large_tex = Some(tex);
    }

    pub fn drop_large(&mut self) {
        if let Some(tex) = self.large_tex.take() {
            // SAFETY: the texture is ours, and nothing pending samples it:
            // `large` leaves nothing behind.
            unsafe { gl::DeleteTextures(1, &tex) };
        }
    }

    /// Draw the large picture into `r`. A batch of its own: it takes the place
    /// of the small one for it.
    pub fn large(&mut self, r: Rect, radius: f32, opacity: f32) {
        let Some(tex) = self.large_tex else { return };
        self.flush();
        let small = std::mem::replace(&mut self.picture_tex, tex);
        let c = Color(1.0, 1.0, 1.0, opacity);
        self.quad(r, radius, 0.0, 4.0, [0.0, 0.0, 1.0, 1.0], c, c);
        self.flush();
        self.picture_tex = small;
    }

    fn upload(&mut self, tex: GLuint, x: i32, y: i32, w: i32, h: i32, rgba: &[u8]) {
        if w == 0 || h == 0 {
            return;
        }
        // A pending batch samples the texture as it is now; draw it before changing it.
        self.flush();
        // SAFETY: `rgba` holds w*h*4 bytes.
        unsafe {
            gl::BindTexture(gl::TEXTURE_2D, tex);
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
            gl::TexSubImage2D(
                gl::TEXTURE_2D,
                0,
                x,
                y,
                w,
                h,
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                rgba.as_ptr().cast(),
            );
        }
    }

    /// Read back the current target, top row first, as RGBA.
    pub fn read_pixels(&self, w: i32, h: i32) -> Vec<u8> {
        let mut px = vec![0u8; (w * h * 4) as usize];
        // SAFETY: `px` is w*h*4 bytes.
        unsafe {
            gl::PixelStorei(gl::PACK_ALIGNMENT, 1);
            gl::ReadPixels(
                0,
                0,
                w,
                h,
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                px.as_mut_ptr().cast(),
            );
        }
        let row = (w * 4) as usize;
        px.chunks_exact(row).rev().flatten().copied().collect()
    }
}

unsafe fn texture(w: i32, h: i32) -> GLuint {
    let mut tex = 0;
    // SAFETY: called with a current context; a null data pointer allocates storage.
    unsafe {
        gl::GenTextures(1, &mut tex);
        gl::BindTexture(gl::TEXTURE_2D, tex);
        gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR as GLint);
        gl::TexParameteri(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::LINEAR as GLint);
        gl::TexParameteri(
            gl::TEXTURE_2D,
            gl::TEXTURE_WRAP_S,
            gl::CLAMP_TO_EDGE as GLint,
        );
        gl::TexParameteri(
            gl::TEXTURE_2D,
            gl::TEXTURE_WRAP_T,
            gl::CLAMP_TO_EDGE as GLint,
        );
        let zero = vec![0u8; (w * h * 4) as usize];
        gl::TexImage2D(
            gl::TEXTURE_2D,
            0,
            gl::RGBA as GLint,
            w,
            h,
            0,
            gl::RGBA,
            gl::UNSIGNED_BYTE,
            zero.as_ptr().cast(),
        );
    }
    tex
}

unsafe fn uniform(program: GLuint, name: &str) -> GLint {
    let c = CString::new(name).unwrap();
    // SAFETY: `c` outlives the call.
    unsafe { gl::GetUniformLocation(program, c.as_ptr()) }
}

unsafe fn link(vert: &str, frag: &str) -> Result<GLuint, String> {
    // SAFETY: shader sources are NUL-terminated CStrings that outlive each call.
    unsafe {
        let vs = compile(gl::VERTEX_SHADER, vert)?;
        let fs = compile(gl::FRAGMENT_SHADER, frag)?;
        let p = gl::CreateProgram();
        gl::AttachShader(p, vs);
        gl::AttachShader(p, fs);
        gl::LinkProgram(p);
        gl::DeleteShader(vs);
        gl::DeleteShader(fs);
        let mut ok = 0;
        gl::GetProgramiv(p, gl::LINK_STATUS, &mut ok);
        if ok == 0 {
            return Err(format!("link: {}", log(p, true)));
        }
        Ok(p)
    }
}

unsafe fn compile(kind: GLenum, src: &str) -> Result<GLuint, String> {
    // SAFETY: as in `link`.
    unsafe {
        let s = gl::CreateShader(kind);
        let c = CString::new(src).unwrap();
        gl::ShaderSource(s, 1, &c.as_ptr(), ptr::null());
        gl::CompileShader(s);
        let mut ok = 0;
        gl::GetShaderiv(s, gl::COMPILE_STATUS, &mut ok);
        if ok == 0 {
            return Err(format!("compile: {}", log(s, false)));
        }
        Ok(s)
    }
}

unsafe fn log(id: GLuint, program: bool) -> String {
    let mut buf = vec![0u8; 4096];
    let mut len = 0;
    // SAFETY: `buf` is large enough for the length passed.
    unsafe {
        if program {
            gl::GetProgramInfoLog(
                id,
                buf.len() as GLsizei,
                &mut len,
                buf.as_mut_ptr() as *mut GLchar,
            );
        } else {
            gl::GetShaderInfoLog(
                id,
                buf.len() as GLsizei,
                &mut len,
                buf.as_mut_ptr() as *mut GLchar,
            );
        }
    }
    String::from_utf8_lossy(&buf[..len.max(0) as usize]).into_owned()
}
