//! Rounded corners for client content, and the window shadow and focus ring.

use smithay::{
    backend::renderer::{
        element::{Element as SmithayElement, Id, Kind, RenderElement, UnderlyingStorage},
        gles::{
            GlesError, GlesFrame, GlesPixelProgram, GlesRenderer, GlesTexProgram, Uniform,
            UniformName, UniformType,
        },
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Transform},
};

/// Signed distance to a rounded box, shared by the shaders.
const SDF: &str = r#"
float sdf(vec2 p, vec2 size, float r) {
    vec2 q = abs(p - size * 0.5) - size * 0.5 + r;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}
"#;

const CLIP: &str = r#"#version 100
//_DEFINES_
#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif
precision highp float;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
varying vec2 v_coords;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif
uniform vec2 win;
uniform vec4 map;
uniform float radius;
//_SDF_
void main() {
    vec4 color = texture2D(tex, v_coords);
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif
    float d = sdf(map.xy + v_coords * map.zw, win, radius);
    //_CONVERT_color
    color *= alpha * clamp(0.5 - d, 0.0, 1.0);
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif
    gl_FragColor = color;
}
"#;

/// `0 1px 2px` and `0 18px 44px -10px`, as in the prototype.
const SHADOW: &str = r#"
precision highp float;
uniform float alpha;
uniform vec2 area;
uniform vec4 box_;
uniform float radius;
varying vec2 v_coords;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif
//_SDF_
void main() {
    vec2 p = v_coords * area - box_.xy;
    float near = 1.0 - smoothstep(-2.0, 2.0, sdf(p - vec2(0.0, 1.0), box_.zw, radius));
    float far = 1.0 - smoothstep(-22.0, 22.0,
        sdf(p - vec2(10.0, 28.0), box_.zw - vec2(20.0), radius + 10.0));
    float a = 1.0 - (1.0 - 0.22 * near) * (1.0 - 0.42 * far);
    a *= clamp(sdf(p, box_.zw, radius) + 0.5, 0.0, 1.0);
    gl_FragColor = vec4(vec3(0.047, 0.125, 0.098) * a, a) * alpha;
    //_CONVERT_gl_FragColor
}
"#;

/// An inset outline.
const RING: &str = r#"
precision highp float;
uniform float alpha;
uniform vec2 area;
uniform vec4 color;
uniform float radius;
uniform float width;
varying vec2 v_coords;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif
//_SDF_
void main() {
    float d = sdf(v_coords * area, area, radius);
    float a = clamp(0.5 - d, 0.0, 1.0) * clamp(d + width + 0.5, 0.0, 1.0) * color.a;
    gl_FragColor = vec4(color.rgb * a, a) * alpha;
    //_CONVERT_gl_FragColor
}
"#;

#[derive(Debug, Clone)]
pub struct Shaders {
    pub clip: GlesTexProgram,
    pub shadow: GlesPixelProgram,
    pub ring: GlesPixelProgram,
}

impl Shaders {
    /// With `linear`, the programs that draw into an HDR screen's picture.
    pub fn compile(renderer: &mut GlesRenderer, linear: bool) -> Result<Self, GlesError> {
        // Window contents may be HDR, so they are told; the decorations are
        // always sRGB.
        let finish = |s: &str, content: bool| {
            let s = if linear {
                crate::hdr::shaders::into_linear(s, content)
            } else {
                s.to_owned()
            };
            s.replace("//_SDF_", SDF)
        };
        let name = |n: &'static str, t| UniformName::new(n, t);
        let mut clip = vec![
            name("win", UniformType::_2f),
            name("map", UniformType::_4f),
            name("radius", UniformType::_1f),
        ];
        if linear {
            clip.extend(crate::hdr::shaders::decode_names());
        }
        Ok(Self {
            clip: renderer.compile_custom_texture_shader(finish(CLIP, true), &clip)?,
            shadow: renderer.compile_custom_pixel_shader(
                finish(SHADOW, false),
                &[
                    name("area", UniformType::_2f),
                    name("box_", UniformType::_4f),
                    name("radius", UniformType::_1f),
                ],
            )?,
            ring: renderer.compile_custom_pixel_shader(
                finish(RING, false),
                &[
                    name("area", UniformType::_2f),
                    name("color", UniformType::_4f),
                    name("radius", UniformType::_1f),
                    name("width", UniformType::_1f),
                ],
            )?,
        })
    }
}

/// Draws `inner` with its corners rounded to the window it belongs to.
pub struct Rounded<E> {
    pub inner: E,
    pub program: GlesTexProgram,
    pub uniforms: Vec<Uniform<'static>>,
    /// Turns clipping off (square windows, rotated buffers).
    pub enabled: bool,
}

impl<E: SmithayElement> SmithayElement for Rounded<E> {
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
        if self.enabled {
            OpaqueRegions::default()
        } else {
            self.inner.opaque_regions(scale)
        }
    }
    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }
    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl<E: RenderElement<GlesRenderer>> RenderElement<GlesRenderer> for Rounded<E> {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        if self.enabled {
            frame.override_default_tex_program(self.program.clone(), self.uniforms.clone());
        }
        let result = self.inner.draw(frame, src, dst, damage, opaque_regions);
        frame.clear_tex_program_override();
        result
    }

    fn underlying_storage(&self, _: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        // Never scan out: the corners would come back square.
        None
    }
}
