//! The backdrop blur of a surface, as an effect `program`.
//!
//! The compositor's blur plugin blurs windows and layer-shell clients, and a node a plugin tags `blur`; a tagged node has the
//! blur as its one effect, and a shell surface also has a shadow, outlines and a fill as effects. A shell surface therefore
//! carries the program on its own node, with the `backdrop` as its first input. The WGSL and the pass plan below are the blur
//! plugin's (`plugins/blur/src/program.rs` in Gnoblin), so a surface blurs exactly as a window does; the contract tests pin the
//! plan's shape and the passes' numbers.
//!
//! A blur is a Gaussian of sigma `radius / 2 * sqrt(passes)` logical pixels, made so that no pass reads its picture more sparsely
//! than the pixels it has: a sparse read lets the picture's finest detail through as a comb, which is what a coarse blur looks
//! like.
//!
//! 1. **Reduce**, once for each halving from full resolution to `1 / reduction` of the program's area: a 13-tap filter over a
//!    6 by 6 pixel square. The reduction is `downscale`, or more when the radius needs it.
//! 2. **Sweeps**, `passes` times: a horizontal and then a vertical Gaussian over the reduced picture, one pixel apart, with the
//!    weights of two neighbouring pixels folded into one linear read. Each sweep has the sigma of the blur less what the filters
//!    before and after already spent.
//! 3. **Resolve**, at full resolution: the picture read back through a cubic B-spline, graded (saturation, brightness, contrast),
//!    mixed with the tint, given grain.
//!
//! The program reads as far around the node as its passes reach, which is its `pad`.

use crate::stage::{Fx, Pass};

/// The most sweeps a blur makes.
pub const MAX_PASSES: u32 = 8;

/// The largest radius, in logical pixels.
pub const MAX_RADIUS: f64 = 100.0;

/// The divisors of full resolution the blur may run at.
pub const DOWNSCALES: [u32; 6] = [1, 2, 4, 8, 16, 32];

/// The most passes a program runs.
const MAX_PROGRAM_PASSES: usize = 20;

/// The widest sweep the 15 reads of one pass keep sharp, as the sigma of its Gaussian in pixels.
const MAX_SIGMA: f64 = 4.0;

/// The scale of the output the reduction is chosen for. A higher scale spaces the taps of a sweep further apart.
const REFERENCE_SCALE: f64 = 2.0;

/// One halving of the picture: a filter of 13 linear reads over a 6 by 6 pixel square of the picture being reduced, weighted
/// as a tent. Each read at a whole pixel offset from the middle of four pixels takes the average of those four, so the taps
/// overlap and no pixel is skipped.
pub const REDUCE: &str = "fn draw(uv: vec2<f32>, p: array<f32, 8>, t: f32) -> vec4<f32> {
    let o = first_texel();
    let centre = first(uv) * 0.125;
    let corners = first(uv + vec2<f32>(-2.0, -2.0) * o) + first(uv + vec2<f32>(2.0, -2.0) * o)
        + first(uv + vec2<f32>(-2.0, 2.0) * o) + first(uv + vec2<f32>(2.0, 2.0) * o);
    let edges = first(uv + vec2<f32>(0.0, -2.0) * o) + first(uv + vec2<f32>(-2.0, 0.0) * o)
        + first(uv + vec2<f32>(2.0, 0.0) * o) + first(uv + vec2<f32>(0.0, 2.0) * o);
    let inner = first(uv + vec2<f32>(-1.0, -1.0) * o) + first(uv + vec2<f32>(1.0, -1.0) * o)
        + first(uv + vec2<f32>(-1.0, 1.0) * o) + first(uv + vec2<f32>(1.0, 1.0) * o);
    return centre + corners * 0.03125 + edges * 0.0625 + inner * 0.125;
}
";

/// One sweep of the Gaussian along `(p[2], p[3])`: a pixel is the weighted sum of its neighbours one pixel apart, the weights of
/// each pair of neighbours folded into one linear read. `p[0]` is the sigma of the sweep in logical pixels, `p[1]` the variance in
/// physical pixels squared that the filters around the sweeps already spend (taken off before the sweep spends its own), and
/// `p[4]` the reduction.
pub const SWEEP: &str = "fn gauss(x: f32, sigma: f32) -> f32 {
    return exp(-0.5 * x * x / (sigma * sigma));
}

fn draw(uv: vec2<f32>, p: array<f32, 8>, t: f32) -> vec4<f32> {
    let axis = vec2<f32>(p[2], p[3]);
    let texel = dot(target_texel(), axis);
    let physical = dot(logical_pixel(), axis) / texel * p[4];
    let variance = max(p[0] * p[0] * physical * physical - p[1], 0.0);
    let sigma = max(sqrt(variance) / p[4], 0.05);
    let spacing = max(1.0, sigma / 4.0);
    let step = axis * texel;
    var total = first(uv);
    var weight = 1.0;
    for (var i = 1; i <= 7; i++) {
        let near = f32(2 * i - 1) * spacing;
        let far = near + spacing;
        let w_near = gauss(near, sigma);
        let w_far = gauss(far, sigma);
        let both = w_near + w_far;
        let offset = (near + w_far / max(both, 1e-20) * spacing) * step;
        total += (first(uv + offset) + first(uv - offset)) * both;
        weight += 2.0 * both;
    }
    return total / weight;
}
";

/// The picture a sweep drew, read at `uv` through a cubic B-spline (the usual four linear reads). A picture
/// at a fraction of the size read through a linear filter has a seam at every pixel of its own; the spline has none.
const SPLINE: &str = "fn spline(uv: vec2<f32>) -> vec4<f32> {
    let texel = first_texel();
    let at = uv / texel - vec2<f32>(0.5);
    let base = floor(at);
    let f = at - base;
    let f2 = f * f;
    let f3 = f2 * f;
    let w0 = (vec2<f32>(1.0) - f) * (vec2<f32>(1.0) - f) * (vec2<f32>(1.0) - f) / 6.0;
    let w1 = (3.0 * f3 - 6.0 * f2 + vec2<f32>(4.0)) / 6.0;
    let w2 = (-3.0 * f3 + 3.0 * f2 + 3.0 * f + vec2<f32>(1.0)) / 6.0;
    let w3 = f3 / 6.0;
    let g0 = w0 + w1;
    let g1 = w2 + w3;
    let h0 = (base - vec2<f32>(0.5) + w1 / g0) * texel;
    let h1 = (base + vec2<f32>(1.5) + w3 / g1) * texel;
    let top = first(vec2<f32>(h0.x, h0.y)) * g0.x + first(vec2<f32>(h1.x, h0.y)) * g1.x;
    let bottom = first(vec2<f32>(h0.x, h1.y)) * g0.x + first(vec2<f32>(h1.x, h1.y)) * g1.x;
    return top * g0.y + bottom * g1.y;
}
";

/// The write: the blurred picture, graded by saturation `p[0]`, brightness `p[1]` and contrast `p[2]`, given grain of strength
/// `p[3]` and mixed with the tint `p[4..8]` (straight colour, by its alpha). `REDUCTION` is how many times smaller the picture is
/// than the output: 1 reads it as it is, more reads it through the spline.
const RESOLVE: &str = "fn pcg(value: u32) -> u32 {
    let state = value * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn draw(uv: vec2<f32>, p: array<f32, 8>, t: f32) -> vec4<f32> {
    var c = first(uv);
    if (REDUCTION > 1.0) {
        c = spline(uv);
    }
    let luma = dot(c.rgb, vec3<f32>(0.213, 0.715, 0.072));
    let saturated = clamp(vec3<f32>(luma) + (c.rgb - vec3<f32>(luma)) * p[0], vec3<f32>(0.0), vec3<f32>(1.0));
    let lit = clamp(saturated * p[1], vec3<f32>(0.0), vec3<f32>(1.0));
    let graded = clamp((lit - vec3<f32>(0.5)) * p[2] + vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0));
    let tinted = mix(graded, vec3<f32>(p[4], p[5], p[6]), p[7]);
    let pixel = vec2<u32>(max(floor((uv - node_rect().xy) / target_texel()), vec2<f32>(0.0)));
    let hash = pcg(pixel.x ^ pcg(pixel.y));
    let grain = (f32(hash) / 4294967295.0 - 0.5) * p[3] * 0.0625;
    return vec4<f32>(clamp(tinted + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0)), c.a);
}
";

/// The source of the resolve for a picture `reduction` times smaller than the output.
fn resolve_source(reduction: u32) -> String {
    format!("const REDUCTION: f32 = {reduction}.0;\n\n{SPLINE}\n{RESOLVE}")
}

/// How the blur looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blur {
    /// The radius in logical pixels, 0 to [`MAX_RADIUS`]; 0 is no blur.
    pub radius: f64,
    /// How many times the sweeps run, 1 to [`MAX_PASSES`].
    pub passes: u32,
    /// The least divisor of full resolution the sweeps run at: one of [`DOWNSCALES`]. A wide blur runs at a larger one.
    pub downscale: u32,
    /// Grain, 0 (none) to 1.
    pub noise: f64,
    /// The tint as straight red, green, blue and alpha, each 0 to 1; alpha 0 is no tint.
    pub tint: [f64; 4],
    /// The saturation gain, 0 (grey) to 2; 1 changes nothing.
    pub saturation: f64,
    /// The brightness gain, 0 to 2; 1 changes nothing.
    pub brightness: f64,
    /// The contrast gain about mid grey, 0 to 2; 1 changes nothing.
    pub contrast: f64,
}

impl Default for Blur {
    /// A 12 pixel radius, three sweeps at half resolution at least, no grain, no tint and no grade.
    fn default() -> Self {
        Self {
            radius: 12.0,
            passes: 3,
            downscale: 2,
            noise: 0.0,
            tint: [0.0; 4],
            saturation: 1.0,
            brightness: 1.0,
            contrast: 1.0,
        }
    }
}

/// The variance, in physical pixels squared along one axis, that reducing a picture to `1 / reduction` of the output and reading
/// it back through the spline spends: each halving spends 1.75 pixels squared of the picture it reads (the 13 taps' offsets and
/// the four pixels each averages), and the spline 1/3 pixel squared of the picture it reads. Nothing is spent at full resolution.
fn spent_variance(reduction: u32) -> f64 {
    if reduction <= 1 {
        return 0.0;
    }
    let (mut variance, mut pixel) = (0.0, 1.0);
    let mut size = 1;
    while size < reduction {
        variance += 1.75 * pixel * pixel;
        pixel *= 2.0;
        size *= 2;
    }
    variance + f64::from(reduction).powi(2) / 3.0
}

/// How many halvings the picture is reduced by and how many sweeps run: the fewest halvings, at least those `downscale` asks
/// for, at which a sweep of the blur has a sigma of at most [`MAX_SIGMA`] pixels of the reduced picture. The program holds
/// [`MAX_PROGRAM_PASSES`] passes, so the sweeps that fit are all that run when the radius needs the most halvings, and each
/// of them is then wider so that the blur is the same.
fn shape(radius: f64, passes: u32, downscale: u32) -> (u32, u32) {
    let least = DOWNSCALES.iter().rposition(|scale| *scale <= downscale.max(1)).unwrap_or(0);
    let last = DOWNSCALES.len() - 1;
    for halvings in least..=last {
        let sweeps = passes.min(((MAX_PROGRAM_PASSES - 1 - halvings) / 2) as u32).max(1);
        let sigma = radius / 2.0 * (f64::from(passes) / f64::from(sweeps)).sqrt();
        if sigma * REFERENCE_SCALE / f64::from(DOWNSCALES[halvings]) <= MAX_SIGMA || halvings == last {
            return (halvings as u32, sweeps);
        }
    }
    (last as u32, 1)
}

/// The `program` effect that draws `blur`, or `None` for a radius of 0. Every value is brought into its range first; a
/// downscale that is not one of [`DOWNSCALES`] is the largest of them below it.
pub fn effect(blur: &Blur) -> Option<Fx> {
    let radius = if blur.radius.is_finite() {
        blur.radius.clamp(0.0, MAX_RADIUS)
    } else {
        0.0
    };
    if radius <= 0.0 {
        return None;
    }
    let passes = blur.passes.clamp(1, MAX_PASSES);
    let (halvings, sweeps) = shape(radius, passes, blur.downscale);
    let reduction = DOWNSCALES[halvings as usize];
    let unit = |value: f64| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let gain = |value: f64| {
        if value.is_finite() {
            value.clamp(0.0, 2.0)
        } else {
            1.0
        }
    };
    let mut list: Vec<Pass> = Vec::new();
    let mut last = "backdrop".to_owned();
    let mut push = |source: String, scale: u32, params: Vec<f64>, last: &mut String| {
        list.push(Pass {
            source,
            first: last.clone(),
            downscale: scale,
            params,
        });
        *last = format!("pass:{}", list.len() - 1);
    };
    let mut scale = 1;
    while scale < reduction {
        scale *= 2;
        push(REDUCE.to_owned(), scale, Vec::new(), &mut last);
    }
    let sigma = radius / 2.0 * (f64::from(passes) / f64::from(sweeps)).sqrt();
    let spent = spent_variance(reduction) / f64::from(sweeps);
    let reduction_param = f64::from(reduction);
    for _ in 0..sweeps {
        push(
            SWEEP.to_owned(),
            reduction,
            vec![sigma, spent, 1.0, 0.0, reduction_param],
            &mut last,
        );
        push(
            SWEEP.to_owned(),
            reduction,
            vec![sigma, spent, 0.0, 1.0, reduction_param],
            &mut last,
        );
    }
    let [red, green, blue, alpha] = blur.tint.map(unit);
    push(
        resolve_source(reduction),
        1,
        vec![
            gain(blur.saturation),
            gain(blur.brightness),
            gain(blur.contrast),
            unit(blur.noise),
            red,
            green,
            blue,
            alpha,
        ],
        &mut last,
    );
    let whole = radius / 2.0 * f64::from(passes).sqrt();
    Some(Fx::Program {
        passes: list,
        pad: (3.5 * whole).ceil() + 5.0 * reduction_param + 1.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passes(fx: Fx) -> (Vec<Pass>, f64) {
        match fx {
            Fx::Program { passes, pad } => (passes, pad),
            other => panic!("not a program: {other:?}"),
        }
    }

    #[test]
    fn the_default_reduces_to_a_quarter_and_sweeps_three_times() {
        let (passes, pad) = passes(effect(&Blur::default()).expect("a blur"));
        let shape: Vec<(&str, u32)> = passes
            .iter()
            .map(|pass| (pass.first.as_str(), pass.downscale))
            .collect();
        assert_eq!(
            shape,
            [
                ("backdrop", 2),
                ("pass:0", 4),
                ("pass:1", 4),
                ("pass:2", 4),
                ("pass:3", 4),
                ("pass:4", 4),
                ("pass:5", 4),
                ("pass:6", 4),
                ("pass:7", 1),
            ]
        );
        assert_eq!(pad, 58.0, "ceil(3.5 * 6 * sqrt(3)) + 5 * 4 + 1");
        assert!(
            passes
                .last()
                .is_some_and(|pass| pass.source.contains("fn pcg(")),
            "the last pass is the resolve"
        );
    }

    #[test]
    fn a_wider_blur_is_made_on_a_smaller_picture_and_never_below_the_downscale_asked_for() {
        let reduction = |radius: f64, downscale: u32| {
            let (passes, _) = passes(
                effect(&Blur {
                    radius,
                    downscale,
                    ..Blur::default()
                })
                .expect("a blur"),
            );
            passes.last().expect("the resolve").source.clone()
        };
        assert!(reduction(4.0, 1).contains("REDUCTION: f32 = 1.0"));
        assert!(reduction(4.0, 2).contains("REDUCTION: f32 = 2.0"));
        assert!(reduction(100.0, 1).contains("REDUCTION: f32 = 32.0"));
        assert!(reduction(12.0, 8).contains("REDUCTION: f32 = 8.0"));
    }

    #[test]
    fn no_radius_is_no_program() {
        assert_eq!(
            effect(&Blur {
                radius: 0.0,
                ..Blur::default()
            }),
            None
        );
        assert_eq!(
            effect(&Blur {
                radius: f64::NAN,
                ..Blur::default()
            }),
            None
        );
    }

    #[test]
    fn odd_values_are_brought_into_range() {
        let blur = Blur {
            downscale: 3,
            noise: 5.0,
            saturation: f64::NAN,
            radius: 2.0,
            ..Blur::default()
        };
        let (passes, _) = passes(effect(&blur).expect("a blur"));
        assert_eq!(passes[0].downscale, 2, "3 is taken as 2");
        let resolve = passes.last().expect("the resolve");
        assert_eq!(
            resolve.params[0], 1.0,
            "a saturation that is not a number changes nothing"
        );
        assert_eq!(resolve.params[3], 1.0, "grain is at most 1");
    }

    #[test]
    fn the_most_sweeps_at_the_widest_blur_fit_a_programs_twenty() {
        let (list, _) = passes(
            effect(&Blur {
                passes: 99,
                radius: 100.0,
                downscale: 1,
                ..Blur::default()
            })
            .expect("a blur"),
        );
        assert_eq!(list.len(), 5 + 14 + 1, "five halvings, seven sweeps and the resolve");
        let sigma = list[5].params[0];
        assert!(
            (sigma * 7.0_f64.sqrt() - 50.0 * 8.0_f64.sqrt()).abs() < 1e-9,
            "seven wider sweeps are the blur of eight"
        );
    }
}
