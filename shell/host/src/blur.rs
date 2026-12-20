//! The backdrop blur of a surface, as an effect `program`.
//!
//! The compositor's blur plugin blurs windows and layer-shell clients; it does not look at the `buffer` nodes a plugin makes
//! (a gap listed in `docs/desktop-testing.md`). A shell surface therefore carries the same program on its own node, with the
//! `backdrop` as its first input. The WGSL and the pass plan below are the blur plugin's (`plugins/blur/src/program.rs` in
//! Gnoblin, revision 05f620cdd), so a surface blurs exactly as a window does; the contract tests pin the plan's shape.
//!
//! 1. **Reduce**, when `downscale` is 2, 4 or 8: the backdrop halved until it is `1 / downscale` of the program's area.
//! 2. **Sweeps**, `passes` times: a horizontal and then a vertical Gaussian of nine taps, `radius / 3` logical pixels apart.
//! 3. **Resolve**, at full resolution: graded (saturation, brightness, contrast), mixed with the tint, given grain.
//!
//! The program reads as far around the node as its sweeps reach, which is its `pad`.

use crate::stage::{Fx, Pass};

/// The most sweeps a blur makes.
pub const MAX_PASSES: u32 = 8;

/// The largest radius, in logical pixels.
pub const MAX_RADIUS: f64 = 100.0;

/// The divisors of full resolution the sweeps may run at.
pub const DOWNSCALES: [u32; 4] = [1, 2, 4, 8];

/// One halving of the picture: a bilinear tap at the middle of the four pixels each new pixel covers.
const REDUCE: &str = "fn draw(uv: vec2<f32>, p: array<f32, 8>, t: f32) -> vec4<f32> {
    return first(uv);
}
";

/// One sweep of the separable Gaussian: nine taps along `(p[1], p[2])`, `p[0] / 3` logical pixels apart.
const SWEEP: &str = "fn draw(uv: vec2<f32>, p: array<f32, 8>, t: f32) -> vec4<f32> {
    let step = vec2<f32>(p[1], p[2]) * (p[0] / 3.0) * logical_pixel();
    var total = vec4<f32>(0.0);
    for (var i = -4; i <= 4; i++) {
        let x = f32(i);
        total += first(uv + step * x) * (exp(-0.5 * x * x / 2.25) / 3.7514);
    }
    return total;
}
";

/// The write: the blurred picture, graded by saturation `p[0]`, brightness `p[1]` and contrast `p[2]`, given grain of
/// strength `p[3]` and mixed with the tint `p[4..8]` (straight colour, by its alpha).
const RESOLVE: &str = "fn pcg(value: u32) -> u32 {
    let state = value * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn draw(uv: vec2<f32>, p: array<f32, 8>, t: f32) -> vec4<f32> {
    let c = first(uv);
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

/// How the blur looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blur {
    /// The radius in logical pixels, 0 to [`MAX_RADIUS`]; 0 is no blur.
    pub radius: f64,
    /// How many times the sweeps run, 1 to [`MAX_PASSES`].
    pub passes: u32,
    /// The divisor of full resolution the sweeps run at: one of [`DOWNSCALES`].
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
    /// A 12 pixel radius, three sweeps at half resolution, no grain, no tint and no grade.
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
    let sweeps = blur.passes.clamp(1, MAX_PASSES);
    let downscale = DOWNSCALES
        .iter()
        .copied()
        .rfind(|scale| *scale <= blur.downscale.max(1))
        .unwrap_or(1);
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
    let mut passes: Vec<Pass> = Vec::new();
    let mut last = "backdrop".to_owned();
    let mut push = |source: &str, scale: u32, params: Vec<f64>, last: &mut String| {
        passes.push(Pass {
            source: source.to_owned(),
            first: last.clone(),
            downscale: scale,
            params,
        });
        *last = format!("pass:{}", passes.len() - 1);
    };
    let mut scale = 1;
    while scale < downscale {
        scale *= 2;
        push(REDUCE, scale, Vec::new(), &mut last);
    }
    for _ in 0..sweeps {
        push(SWEEP, downscale, vec![radius, 1.0, 0.0], &mut last);
        push(SWEEP, downscale, vec![radius, 0.0, 1.0], &mut last);
    }
    let [red, green, blue, alpha] = blur.tint.map(unit);
    push(
        RESOLVE,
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
    let reach = (radius * 4.0 / 3.0).ceil() + 1.0;
    Some(Fx::Program {
        passes,
        pad: f64::from(sweeps) * reach,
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
    fn the_default_is_three_sweeps_at_half_resolution_after_one_halving() {
        let (passes, pad) = passes(effect(&Blur::default()).expect("a blur"));
        let shape: Vec<(&str, u32)> = passes
            .iter()
            .map(|pass| (pass.first.as_str(), pass.downscale))
            .collect();
        assert_eq!(
            shape,
            [
                ("backdrop", 2),
                ("pass:0", 2),
                ("pass:1", 2),
                ("pass:2", 2),
                ("pass:3", 2),
                ("pass:4", 2),
                ("pass:5", 2),
                ("pass:6", 1),
            ]
        );
        assert_eq!(pad, 51.0, "three sweeps of ceil(16) + 1");
        assert!(
            passes
                .last()
                .is_some_and(|pass| pass.source.contains("fn pcg(")),
            "the last pass is the resolve"
        );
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
    fn the_most_passes_at_an_eighth_fit_a_programs_twenty() {
        let (passes, _) = passes(
            effect(&Blur {
                passes: 99,
                downscale: 8,
                ..Blur::default()
            })
            .expect("a blur"),
        );
        assert_eq!(passes.len(), 3 + 16 + 1);
    }
}
