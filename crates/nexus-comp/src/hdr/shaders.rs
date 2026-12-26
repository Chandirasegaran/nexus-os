//! The GLSL side of `color.rs`: into linear light, out to the monitor's PQ
//! signal, and down to sRGB for screenshots.

use super::color::{self, Primaries, Source, Tf};
use smithay::backend::renderer::gles::{
    GlesError, GlesRenderer, GlesTexProgram, Uniform, UniformName, UniformType, UniformValue,
};

const DECODE_UNIFORMS: &str =
    "uniform float tf;\nuniform mat3 gamut;\nuniform float gain;\nuniform mat3 yuv;\n";

const TO_LINEAR: &str = r#"
float pq_in(float v) {
    float p = pow(clamp(v, 0.0, 1.0), 1.0 / 78.84375);
    return pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), 1.0 / 0.1593017578125);
}
vec3 decode(vec3 v) {
    vec3 u = max(v, vec3(0.0));
    if (tf < 1.5)
        return pow(u, vec3(2.2));
    if (tf < 2.5)
        return vec3(pq_in(u.r), pq_in(u.g), pq_in(u.b));
    return v;
}
vec4 to_linear(vec4 c) {
    if (c.a <= 0.0)
        return vec4(0.0);
    return vec4(gamut * (decode(yuv * (c.rgb / c.a)) * gain) * c.a, c.a);
}
"#;

/// Column by column, as GL reads a matrix.
fn columns(m: color::Mat) -> [f32; 9] {
    std::array::from_fn(|i| m[i % 3][i / 3])
}

/// Turn one of the desktop's shaders into one that writes linear light. Window
/// `content` is told what its pixels mean; decorations are sRGB.
pub fn into_linear(shader: &str, content: bool) -> String {
    let head = if content {
        DECODE_UNIFORMS.to_owned()
    } else {
        let m =
            columns(color::gamut(Primaries::Srgb, Primaries::Bt2020)).map(|v| format!("{v:.8}"));
        format!(
            "const float tf = 0.0;\nconst float gain = 1.0;\nconst mat3 yuv = mat3(1.0);\nconst mat3 gamut = mat3({});\n",
            m.join(", ")
        )
    };
    let mut out = shader.replace("//_SDF_", &format!("{head}{TO_LINEAR}//_SDF_"));
    for name in ["color", "gl_FragColor"] {
        out = out.replace(
            &format!("//_CONVERT_{name}\n"),
            &format!("{name} = to_linear({name});\n"),
        );
    }
    out
}

pub fn decode_names() -> [UniformName<'static>; 4] {
    [
        UniformName::new("tf", UniformType::_1f),
        UniformName::new("gamut", UniformType::Matrix3x3),
        UniformName::new("gain", UniformType::_1f),
        UniformName::new("yuv", UniformType::Matrix3x3),
    ]
}

fn matrix(name: &'static str, m: color::Mat) -> Uniform<'static> {
    Uniform::new(
        name,
        UniformValue::Matrix3x3 {
            matrices: vec![columns(m)],
            transpose: false,
        },
    )
}

/// What a surface's pixels mean, for a screen whose SDR white is `sdr` nits.
pub fn decode_uniforms(source: Source, sdr: f32) -> [Uniform<'static>; 4] {
    let tf = match source.tf {
        Tf::Srgb => 0.0,
        Tf::Gamma22 => 1.0,
        Tf::Pq => 2.0,
        Tf::ExtLinear | Tf::ScRgb => 3.0,
    };
    [
        Uniform::new("tf", tf),
        matrix("gamut", color::gamut(source.primaries, Primaries::Bt2020)),
        Uniform::new("gain", source.gain(sdr)),
        matrix("yuv", source.yuv_matrix()),
    ]
}

const HEAD: &str = r#"#version 100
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
"#;

/// A surface or a picture of the desktop's own, into linear light.
const PLAIN: &str = r#"//_SDF_
void main() {
    vec4 color = texture2D(tex, v_coords);
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif
    //_CONVERT_color
    gl_FragColor = color * alpha;
}
"#;

/// The linear picture as PQ, with a little noise against banding.
const ENCODE: &str = r#"
uniform float white;
uniform float grey;
uniform vec3 shade;
vec3 pq_out(vec3 l) {
    vec3 p = pow(clamp(l, 0.0, 1.0), vec3(0.1593017578125));
    return pow((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p), vec3(78.84375));
}
void main() {
    vec3 l = max(texture2D(tex, v_coords).rgb, vec3(0.0));
    if (grey > 0.5)
        l = vec3(dot(l, vec3(0.2627, 0.6780, 0.0593))) * shade;
    vec3 v = pq_out(l * white);
    float noise = fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453);
    gl_FragColor = vec4(v + (noise - 0.5) / 1023.0, 1.0) * alpha;
}
"#;

/// The linear picture as sRGB; see `color::tone_map`.
const TONE_MAP: &str = r#"
uniform mat3 to709;
uniform float peak;
uniform float grey;
uniform vec3 shade;
float roll_off(float x) {
    if (peak <= 1.0)
        return min(x, 1.0);
    if (x <= 0.75)
        return x;
    float d = min(x, peak) - 0.75;
    return 0.75 + d / (1.0 + d * (4.0 - 1.0 / (peak - 0.75)));
}
void main() {
    vec4 t = texture2D(tex, v_coords);
    vec3 c = max(to709 * t.rgb / max(t.a, 0.001), vec3(0.0));
    float top = max(c.r, max(c.g, c.b));
    if (top > 0.0)
        c *= roll_off(top) / top;
    c = clamp(c, 0.0, 1.0);
    if (grey > 0.5)
        c = vec3(dot(c, vec3(0.2126, 0.7152, 0.0722))) * shade;
    c = pow(c, vec3(1.0 / 2.2));
    gl_FragColor = vec4(c, 1.0) * t.a * alpha;
}
"#;

pub fn plain(renderer: &mut GlesRenderer) -> Result<GlesTexProgram, GlesError> {
    let source = into_linear(&format!("{HEAD}{PLAIN}"), true).replace("//_SDF_", "");
    renderer.compile_custom_texture_shader(source, &decode_names())
}

pub fn encode(renderer: &mut GlesRenderer) -> Result<GlesTexProgram, GlesError> {
    renderer.compile_custom_texture_shader(
        format!("{HEAD}{ENCODE}"),
        &[
            UniformName::new("white", UniformType::_1f),
            UniformName::new("grey", UniformType::_1f),
            UniformName::new("shade", UniformType::_3f),
        ],
    )
}

pub fn encode_uniforms(sdr: f32, grey: Option<[f32; 3]>) -> Vec<Uniform<'static>> {
    let mut out = vec![Uniform::new("white", sdr / color::PQ_PEAK)];
    out.extend(linear_grey(grey));
    out
}

/// `grey` and `shade` for the programs that work on linear light.
fn linear_grey(grey: Option<[f32; 3]>) -> [Uniform<'static>; 2] {
    let [r, g, b] = grey.unwrap_or([1.0; 3]).map(|v| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    [
        Uniform::new("grey", if grey.is_some() { 1.0f32 } else { 0.0 }),
        Uniform::new("shade", (r, g, b)),
    ]
}

/// A finished sRGB picture, grey and then tinted as the night light would.
const GREY: &str = r#"
uniform vec3 shade;
void main() {
    vec3 c = texture2D(tex, v_coords).rgb;
    gl_FragColor = vec4(vec3(dot(c, vec3(0.2126, 0.7152, 0.0722))) * shade, 1.0) * alpha;
}
"#;

pub fn grey(renderer: &mut GlesRenderer) -> Result<GlesTexProgram, GlesError> {
    renderer.compile_custom_texture_shader(
        format!("{HEAD}{GREY}"),
        &[UniformName::new("shade", UniformType::_3f)],
    )
}

pub fn grey_uniforms([r, g, b]: [f32; 3]) -> Vec<Uniform<'static>> {
    vec![Uniform::new("shade", (r, g, b))]
}

pub fn tone_map(renderer: &mut GlesRenderer) -> Result<GlesTexProgram, GlesError> {
    renderer.compile_custom_texture_shader(
        format!("{HEAD}{TONE_MAP}"),
        &[
            UniformName::new("to709", UniformType::Matrix3x3),
            UniformName::new("peak", UniformType::_1f),
            UniformName::new("grey", UniformType::_1f),
            UniformName::new("shade", UniformType::_3f),
        ],
    )
}

/// `peak` is the brightest content, in SDR whites; 1 without HDR content.
pub fn tone_map_uniforms(peak: f32, grey: Option<[f32; 3]>) -> Vec<Uniform<'static>> {
    let mut out = vec![
        matrix("to709", color::gamut(Primaries::Bt2020, Primaries::Srgb)),
        Uniform::new("peak", peak),
    ];
    out.extend(linear_grey(grey));
    out
}
