//! Drawing for an HDR screen: everything is composed in linear light into a
//! half-float picture, which one more pass turns into what the monitor (or a
//! screenshot) gets. Nothing here exists while HDR is off.

use super::{
    color::Source,
    shaders::{self, decode_uniforms},
};
use crate::render::shaders::Shaders;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, Offscreen,
            damage::{Error as DamageError, OutputDamageTracker},
            element::{Element, Id, Kind, RenderElement},
            gles::{GlesError, GlesFrame, GlesRenderer, GlesTexProgram, GlesTexture, Uniform},
            utils::{CommitCounter, DamageSet, OpaqueRegions},
        },
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform},
};

/// Half floats hold linear light up to 10 000 nits finely enough.
pub const FORMAT: Fourcc = Fourcc::Abgr16161616f;

#[derive(Debug, Clone)]
pub struct Programs {
    /// Window corners, shadows and rings.
    pub ui: Shaders,
    plain: GlesTexProgram,
    encode: GlesTexProgram,
    tone_map: GlesTexProgram,
}

impl Programs {
    pub fn compile(renderer: &mut GlesRenderer) -> Result<Self, GlesError> {
        Ok(Self {
            ui: Shaders::compile(renderer, true)?,
            plain: shaders::plain(renderer)?,
            encode: shaders::encode(renderer)?,
            tone_map: shaders::tone_map(renderer)?,
        })
    }
}

/// Whether this renderer can draw into a half-float picture.
pub fn can_float(renderer: &mut GlesRenderer) -> bool {
    Offscreen::<GlesTexture>::create_buffer(renderer, FORMAT, (4, 4).into())
        .and_then(|mut t| renderer.bind(&mut t).map(drop))
        .is_ok()
}

/// An element drawn into linear light: its textures are decoded on the way.
struct Linear<'a, E> {
    inner: &'a E,
    program: &'a GlesTexProgram,
    uniforms: [Uniform<'static>; 4],
}

impl<E: Element> Element for Linear<'_, E> {
    fn id(&self) -> &Id {
        self.inner.id()
    }
    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }
    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.inner.location(scale)
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }
    fn transform(&self) -> Transform {
        self.inner.transform()
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }
    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner.opaque_regions(scale)
    }
    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }
    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl<E: RenderElement<GlesRenderer>> RenderElement<GlesRenderer> for Linear<'_, E> {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        // Clipped window contents put their own program in its place.
        frame.override_default_tex_program(self.program.clone(), self.uniforms.to_vec());
        let result = self.inner.draw(frame, src, dst, damage, opaque_regions);
        frame.clear_tex_program_override();
        result
    }
}

/// The half-float picture of one screen.
pub struct Canvas {
    texture: GlesTexture,
    size: Size<i32, Physical>,
    damage: OutputDamageTracker,
    scale: f64,
    transform: Transform,
    drawn: bool,
    opaque: bool,
    id: Id,
    commit: CommitCounter,
    grey: Option<[f32; 3]>,
}

/// How to compose a canvas.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub size: Size<i32, Physical>,
    pub scale: f64,
    pub transform: Transform,
    /// The nits of SDR white.
    pub sdr: f32,
    /// What shows where nothing is drawn, in sRGB.
    pub clear: Color32F,
    /// Show it grey, tinted to this white (sRGB). Never for a capture.
    pub grey: Option<[f32; 3]>,
}

impl Canvas {
    pub fn new(renderer: &mut GlesRenderer, look: &Look) -> Result<Self, GlesError> {
        let texture = renderer.create_buffer(FORMAT, (look.size.w, look.size.h).into())?;
        Ok(Self {
            texture,
            size: look.size,
            scale: look.scale,
            transform: look.transform,
            damage: OutputDamageTracker::new(look.size, look.scale, look.transform),
            drawn: false,
            opaque: look.clear.a() >= 1.0,
            id: Id::new(),
            commit: CommitCounter::default(),
            grey: look.grey,
        })
    }

    fn fits(&self, look: &Look) -> bool {
        self.size == look.size && self.scale == look.scale && self.transform == look.transform
    }

    /// Make `canvas` show `elements`, drawing only what changed. `source` says
    /// what an element's pixels mean.
    pub fn compose<'a, E: RenderElement<GlesRenderer>>(
        canvas: &'a mut Option<Self>,
        renderer: &mut GlesRenderer,
        programs: &Programs,
        look: &Look,
        elements: &[E],
        source: impl Fn(&Id) -> Source,
    ) -> Result<&'a mut Self, Box<dyn std::error::Error>> {
        if !canvas.as_ref().is_some_and(|c| c.fits(look)) {
            *canvas = Some(Self::new(renderer, look)?);
        }
        let Some(canvas) = canvas else {
            return Err("no canvas".into());
        };
        // The same picture shown another way is a new picture.
        if canvas.grey != look.grey {
            canvas.grey = look.grey;
            canvas.commit.increment();
        }
        let wrapped: Vec<Linear<'_, E>> = elements
            .iter()
            .map(|e| Linear {
                inner: e,
                program: &programs.plain,
                uniforms: decode_uniforms(source(e.id()), look.sdr),
            })
            .collect();
        let [r, g, b, a] = look.clear.components();
        let [r, g, b] = Source::default().decode(look.sdr, [r, g, b]);
        let mut target = renderer.bind(&mut canvas.texture)?;
        let result = canvas.damage.render_output(
            renderer,
            &mut target,
            usize::from(canvas.drawn),
            &wrapped,
            Color32F::new(r, g, b, a),
        );
        let changed = matches!(&result, Ok(r) if r.damage.is_some());
        let result = result.map(drop);
        drop(target);
        match result {
            Ok(()) => {
                if changed {
                    canvas.commit.increment();
                }
                canvas.drawn = true;
                Ok(canvas)
            }
            Err(DamageError::Rendering(err)) => {
                canvas.drawn = false;
                Err(err.into())
            }
            Err(err) => {
                canvas.drawn = false;
                Err(err.to_string().into())
            }
        }
    }

    /// The canvas as the monitor's PQ signal.
    pub fn for_monitor(&self, programs: &Programs, sdr: f32) -> Output {
        self.output(programs.encode.clone(), shaders::encode_uniforms(sdr, self.grey), true)
    }

    /// The canvas as an sRGB picture. `peak` is the brightest content in SDR
    /// whites, 1 if there is none that is brighter.
    pub fn for_screenshot(&self, programs: &Programs, peak: f32) -> Output {
        // A window on its own may have see-through parts.
        let opaque = self.opaque;
        self.output(
            programs.tone_map.clone(),
            shaders::tone_map_uniforms(peak, self.grey),
            opaque,
        )
    }

    fn output(
        &self,
        program: GlesTexProgram,
        uniforms: Vec<Uniform<'static>>,
        opaque: bool,
    ) -> Output {
        Output {
            opaque,
            texture: self.texture.clone(),
            size: self.size,
            id: self.id.clone(),
            commit: self.commit,
            program,
            uniforms,
        }
    }
}

/// The grey picture of a screen that needs no linear light: it is drawn as
/// always into this, then shown through `shaders::grey`.
pub struct Plain {
    texture: GlesTexture,
    size: Size<i32, Physical>,
    scale: f64,
    damage: OutputDamageTracker,
    drawn: bool,
    id: Id,
    commit: CommitCounter,
    tint: [f32; 3],
}

impl Plain {
    /// Make the picture show `elements`, drawing only what changed.
    pub fn compose<E: RenderElement<GlesRenderer>>(
        slot: &mut Option<Self>,
        renderer: &mut GlesRenderer,
        program: GlesTexProgram,
        look: &Look,
        elements: &[E],
    ) -> Result<Output, Box<dyn std::error::Error>> {
        if !slot
            .as_ref()
            .is_some_and(|p| p.size == look.size && p.scale == look.scale)
        {
            *slot = None;
        }
        let plain = match slot {
            Some(plain) => plain,
            None => slot.insert(Self {
                texture: renderer
                    .create_buffer(Fourcc::Abgr8888, (look.size.w, look.size.h).into())?,
                size: look.size,
                scale: look.scale,
                damage: OutputDamageTracker::new(look.size, look.scale, Transform::Normal),
                drawn: false,
                id: Id::new(),
                commit: CommitCounter::default(),
                tint: [1.0; 3],
            }),
        };
        let mut target = renderer.bind(&mut plain.texture)?;
        let result = plain.damage.render_output(
            renderer,
            &mut target,
            usize::from(plain.drawn),
            elements,
            look.clear,
        );
        let changed = matches!(&result, Ok(r) if r.damage.is_some());
        let failed = result.err().map(|e| e.to_string());
        drop(target);
        plain.drawn = failed.is_none();
        if let Some(err) = failed {
            return Err(err.into());
        }
        let tint = look.grey.unwrap_or([1.0; 3]);
        if changed || tint != plain.tint {
            plain.commit.increment();
            plain.tint = tint;
        }
        Ok(Output {
            opaque: true,
            texture: plain.texture.clone(),
            size: plain.size,
            id: plain.id.clone(),
            commit: plain.commit,
            program,
            uniforms: shaders::grey_uniforms(tint),
        })
    }
}

/// A finished canvas, as the only element of the real picture.
pub struct Output {
    texture: GlesTexture,
    size: Size<i32, Physical>,
    id: Id,
    commit: CommitCounter,
    program: GlesTexProgram,
    uniforms: Vec<Uniform<'static>>,
    opaque: bool,
}

impl Element for Output {
    fn id(&self) -> &Id {
        &self.id
    }
    fn current_commit(&self) -> CommitCounter {
        self.commit
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        Rectangle::from_size((self.size.w, self.size.h).into()).to_f64()
    }
    fn geometry(&self, _: Scale<f64>) -> Rectangle<i32, Physical> {
        Rectangle::from_size(self.size)
    }
    fn opaque_regions(&self, _: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        if self.opaque {
            OpaqueRegions::from_slice(&[Rectangle::from_size(self.size)])
        } else {
            OpaqueRegions::default()
        }
    }
}

impl RenderElement<GlesRenderer> for Output {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        frame.render_texture_from_to(
            &self.texture,
            src,
            dst,
            damage,
            &[],
            Transform::Normal,
            1.0,
            Some(&self.program),
            &self.uniforms,
        )
    }
}

#[cfg(test)]
mod tests {
    //! The shaders against `color.rs`, on whatever GPU the machine has; in the
    //! test container that is Mesa's software one.

    use super::*;
    use crate::hdr::color::{self, Primaries, Tf};
    use smithay::backend::{
        egl::{EGLContext, EGLDevice, EGLDisplay},
        renderer::{
            ExportMem, ImportMem, Renderer, element::texture::TextureRenderElement, gles::ffi,
        },
    };

    const W: i32 = 8;
    /// Two rows, so that a picture upside down is noticed. Red, green, blue,
    /// alpha, premultiplied.
    const PIXELS: [[u8; 4]; 16] = [
        [255, 255, 255, 255],
        [0, 0, 0, 255],
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [128, 128, 128, 255],
        [10, 80, 200, 255],
        [148, 148, 148, 255],
        [128, 128, 128, 128],
        [64, 64, 64, 255],
        [1, 1, 1, 255],
        [250, 200, 20, 255],
        [192, 192, 192, 255],
        [100, 0, 0, 128],
        [0, 0, 0, 0],
        [30, 30, 30, 255],
    ];

    fn renderer() -> Option<GlesRenderer> {
        let device = EGLDevice::enumerate().ok()?.find(EGLDevice::is_software)?;
        // SAFETY: the display is used by this renderer only.
        let display = unsafe { EGLDisplay::new(device) }.ok()?;
        let context = EGLContext::new(&display).ok()?;
        // SAFETY: the context was just made and nothing else uses it.
        unsafe { GlesRenderer::new(context) }.ok()
    }

    fn element(renderer: &mut GlesRenderer) -> TextureRenderElement<GlesTexture> {
        let bytes: Vec<u8> = PIXELS.concat();
        let texture = renderer
            .import_memory(&bytes, Fourcc::Abgr8888, (W, 2).into(), false)
            .unwrap();
        TextureRenderElement::from_static_texture(
            Id::new(),
            renderer.context_id(),
            (0.0, 0.0),
            texture,
            1,
            Transform::Normal,
            None,
            None,
            None,
            None,
            Kind::Unspecified,
        )
    }

    fn read(renderer: &mut GlesRenderer, texture: &mut GlesTexture, format: Fourcc) -> Vec<u8> {
        let target = renderer.bind(texture).unwrap();
        let mapping = renderer
            .copy_framebuffer(&target, Rectangle::from_size((W, 2).into()), format)
            .unwrap();
        renderer.map_texture(&mapping).unwrap().to_vec()
    }

    fn half(bits: u16) -> f32 {
        let (e, m) = (i32::from((bits >> 10) & 31), f32::from(bits & 1023));
        let v = if e == 0 {
            m * 2f32.powi(-24)
        } else {
            (1.0 + m / 1024.0) * 2f32.powi(e - 15)
        };
        if bits & 0x8000 != 0 { -v } else { v }
    }

    /// The half-float picture. Smithay's mapping assumes four bytes a pixel,
    /// so GL is asked directly.
    fn halves(renderer: &mut GlesRenderer, texture: &mut GlesTexture) -> Vec<[f32; 4]> {
        let mut raw = [0u16; (W * 2 * 4) as usize];
        let mut target = renderer.bind(texture).unwrap();
        let mut frame = renderer
            .render(&mut target, (W, 2).into(), Transform::Normal)
            .unwrap();
        frame
            // SAFETY: `raw` holds the eight pixels by two asked for.
            .with_context(|gl| unsafe {
                gl.ReadPixels(
                    0,
                    0,
                    W,
                    2,
                    ffi::RGBA,
                    ffi::HALF_FLOAT,
                    raw.as_mut_ptr().cast(),
                );
            })
            .unwrap();
        drop(frame);
        raw.as_chunks::<4>().0.iter().map(|p| p.map(half)).collect()
    }

    /// The colour a pixel of `PIXELS` should become in linear light.
    fn expected(p: [u8; 4], source: Source, sdr: f32) -> [f32; 3] {
        let a = f32::from(p[3]) / 255.0;
        if a == 0.0 {
            return [0.0; 3];
        }
        let straight = [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0 / a);
        source.decode(sdr, straight).map(|v| v * a)
    }

    fn through(renderer: &mut GlesRenderer, out: Output) -> Vec<u8> {
        let mut texture: GlesTexture = renderer
            .create_buffer(Fourcc::Abgr8888, (W, 2).into())
            .unwrap();
        let mut target = renderer.bind(&mut texture).unwrap();
        OutputDamageTracker::new((W, 2), 1.0, Transform::Normal)
            .render_output(renderer, &mut target, 0, &[out], Color32F::BLACK)
            .unwrap();
        drop(target);
        read(renderer, &mut texture, Fourcc::Abgr8888)
    }

    #[test]
    fn shaders_agree_with_the_maths() {
        let Some(mut renderer) = renderer() else {
            eprintln!("HDR-GPU-SKIPPED: no software GPU here");
            return;
        };
        let renderer = &mut renderer;
        assert!(can_float(renderer), "no half-float target");
        let programs = Programs::compile(renderer).unwrap();
        let sdr = 203.0;
        let sources = [
            Source::default(),
            Source {
                tf: Tf::Gamma22,
                primaries: Primaries::DisplayP3,
                yuv: false,
            },
            Source {
                tf: Tf::Pq,
                primaries: Primaries::Bt2020,
                yuv: false,
            },
            Source {
                tf: Tf::Pq,
                primaries: Primaries::Bt2020,
                yuv: true,
            },
            Source {
                tf: Tf::ExtLinear,
                primaries: Primaries::Srgb,
                yuv: false,
            },
            Source {
                tf: Tf::ScRgb,
                primaries: Primaries::Srgb,
                yuv: false,
            },
        ];
        for source in sources {
            let elements = [element(renderer)];
            let look = Look {
                size: (W, 2).into(),
                scale: 1.0,
                transform: Transform::Normal,
                sdr,
                clear: Color32F::new(0.0, 0.0, 0.0, 1.0),
                grey: None,
            };
            let mut canvas = None;
            let canvas =
                Canvas::compose(&mut canvas, renderer, &programs, &look, &elements, |_| {
                    source
                })
                .unwrap();
            let linear = halves(renderer, &mut canvas.texture);
            for (i, p) in PIXELS.iter().enumerate() {
                let want = expected(*p, source, sdr);
                for c in 0..3 {
                    let within = 0.003 + want[c].abs() * 0.01;
                    assert!(
                        (linear[i][c] - want[c]).abs() <= within,
                        "{source:?} pixel {i}: {:?} is not {want:?}",
                        linear[i]
                    );
                }
            }
            // Out to the monitor, and down to a screenshot.
            let peak = 1000.0 / sdr;
            let pq = through(renderer, canvas.for_monitor(&programs, sdr));
            let flat = through(renderer, canvas.for_screenshot(&programs, 1.0));
            let bent = through(renderer, canvas.for_screenshot(&programs, peak));
            for (i, p) in PIXELS.iter().enumerate() {
                let light = expected(*p, source, sdr);
                for (name, got, want) in [
                    ("PQ", &pq, color::to_monitor(sdr, light)),
                    ("screenshot", &flat, color::tone_map(light, 1.0)),
                    ("tone map", &bent, color::tone_map(light, peak)),
                ] {
                    for c in 0..3 {
                        let got = f32::from(got[i * 4 + c]);
                        // The dark end of the sRGB curve magnifies half-float steps.
                        // What half floats leave of a zero, the 2.2 curve
                        // makes a shade of 3 or 4 in screenshots.
                        let black = name != "PQ" && want[c] * 255.0 < 1.0 && got <= 4.0;
                        assert!(
                            black || (got - want[c] * 255.0).abs() <= 2.0,
                            "{name} {source:?} pixel {i}: {got} is not {}",
                            want[c] * 255.0
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_grey_picture_has_no_colour_but_keeps_the_warmth() {
        let Some(mut renderer) = renderer() else {
            eprintln!("HDR-GPU-SKIPPED: no software GPU here");
            return;
        };
        let renderer = &mut renderer;
        let programs = Programs::compile(renderer).unwrap();
        let grey = shaders::grey(renderer).unwrap();
        let tint = [1.0, 0.8, 0.6];
        let look = Look {
            size: (W, 2).into(),
            scale: 1.0,
            transform: Transform::Normal,
            sdr: 203.0,
            clear: Color32F::new(0.0, 0.0, 0.0, 1.0),
            grey: Some(tint),
        };
        let elements = [element(renderer)];
        let plain = Plain::compose(&mut None, renderer, grey, &look, &elements).unwrap();
        let plain = through(renderer, plain);
        let mut canvas = None;
        let canvas = Canvas::compose(&mut canvas, renderer, &programs, &look, &elements, |_| {
            Source::default()
        })
        .unwrap();
        let linear = through(renderer, canvas.for_screenshot(&programs, 1.0));
        let monitor = through(renderer, canvas.for_monitor(&programs, 203.0));
        // Pure red, green, blue and an orange all come out as shades of the tint.
        for i in [2, 3, 4, 11] {
            for (name, got) in [("plain", &plain), ("linear", &linear)] {
                let p = &got[i * 4..i * 4 + 3];
                for c in 1..3 {
                    // The tint leaves red alone. The linear passes tint light,
                    // the plain one the finished picture.
                    let want = if name == "plain" {
                        f32::from(p[0]) * tint[c]
                    } else {
                        let light = color::srgb_decode;
                        let lit = light(f32::from(p[0]) / 255.0) * light(tint[c]);
                        color::tone_map([lit; 3], 1.0)[0] * 255.0
                    };
                    assert!(
                        (f32::from(p[c]) - want).abs() <= 3.0,
                        "{name} pixel {i}: {p:?} is not grey"
                    );
                }
            }
            let p = &monitor[i * 4..i * 4 + 3];
            assert!(p[0] > p[1] && p[1] > p[2], "monitor pixel {i}: {p:?}");
        }
        // Green looks lighter than blue.
        assert!(plain[3 * 4] > plain[4 * 4]);
    }
}
