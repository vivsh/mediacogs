//! Layer-local interpolation compiled into bounded FFmpeg expressions.
use super::{Layer, image::invalid};
use crate::MediaError;

/// Interpolation between adjacent keys.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Easing {
    /// Constant rate.
    #[default]
    Linear,
    /// Quadratic acceleration.
    EaseIn,
    /// Quadratic deceleration.
    EaseOut,
    /// Smoothstep.
    EaseInOut,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Curve<'a, T> {
    Endpoints(T, T),
    Keys(&'a [(u32, T)]),
}
/// Local endpoints or strictly ordered frame keys. Hold the nearest key outside its span.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Motion<'a> {
    offset: Option<Curve<'a, (i32, i32)>>,
    scale: Option<Curve<'a, f64>>,
    angle: Option<Curve<'a, f64>>,
    opacity: Option<Curve<'a, f64>>,
    easing: Easing,
}
impl<'a> Motion<'a> {
    /// Identity motion.
    pub fn new() -> Self {
        Self::default()
    }
    /// Offset relative to the anchored position.
    #[must_use]
    pub fn offset(mut self, a: (i32, i32), b: (i32, i32)) -> Self {
        self.offset = Some(Curve::Endpoints(a, b));
        self
    }
    /// Signed offsets at layer-local frames.
    #[must_use]
    pub fn offset_keys(mut self, k: &'a [(u32, (i32, i32))]) -> Self {
        self.offset = Some(Curve::Keys(k));
        self
    }
    /// Uniform scale about the layer center.
    #[must_use]
    pub fn scale(mut self, a: f64, b: f64) -> Self {
        self.scale = Some(Curve::Endpoints(a, b));
        self
    }
    /// Uniform scale keyframes.
    #[must_use]
    pub fn scale_keys(mut self, k: &'a [(u32, f64)]) -> Self {
        self.scale = Some(Curve::Keys(k));
        self
    }
    /// Additional clockwise degrees.
    #[must_use]
    pub fn rotation_degrees(mut self, a: f64, b: f64) -> Self {
        self.angle = Some(Curve::Endpoints(a, b));
        self
    }
    /// Clockwise rotation keyframes in degrees.
    #[must_use]
    pub fn rotation_degrees_keys(mut self, k: &'a [(u32, f64)]) -> Self {
        self.angle = Some(Curve::Keys(k));
        self
    }
    /// Multiply coverage by the interpolated opacity.
    #[must_use]
    pub fn opacity(mut self, a: f64, b: f64) -> Self {
        self.opacity = Some(Curve::Endpoints(a, b));
        self
    }
    /// Opacity factors between zero and one.
    #[must_use]
    pub fn opacity_keys(mut self, k: &'a [(u32, f64)]) -> Self {
        self.opacity = Some(Curve::Keys(k));
        self
    }
    /// Set the easing used on each interval.
    #[must_use]
    pub fn easing(mut self, e: Easing) -> Self {
        self.easing = e;
        self
    }
}
impl<'a> Layer<'a> {
    /// Animate this layer over its visible video frames.
    #[must_use]
    pub fn motion(mut self, motion: Motion<'a>) -> Self {
        self.motion = Some(motion);
        self
    }
}
impl<T: Copy> Curve<'_, T> {
    fn validate(&self, count: u32, valid: impl Fn(T) -> bool) -> Result<(), MediaError> {
        let ok = match self {
            Self::Endpoints(a, b) => valid(*a) && valid(*b),
            Self::Keys(keys) => {
                (1..=32).contains(&keys.len())
                    && keys.iter().all(|(f, x)| *f < count && valid(*x))
                    && keys.windows(2).all(|p| p[0].0 < p[1].0)
            }
        };
        if !ok {
            return Err(invalid(
                "render_video",
                "invalid motion values or frame ordering (1 to 32 keys)",
            ));
        }
        Ok(())
    }

    fn expr(&self, count: u32, clock: &str, e: Easing, extract: impl Fn(T) -> f64) -> String {
        let tmp;
        let keys = match self {
            Self::Endpoints(a, b) => {
                tmp = [(0, *a), (count - 1, *b)];
                &tmp[..if count == 1 { 1 } else { 2 }]
            }
            Self::Keys(k) => *k,
        };
        let mut expr = extract(keys[0].1).to_string();
        for p in keys.windows(2) {
            let ((i, a), (j, b)) = (p[0], p[1]);
            let t = format!("clip((({clock})-{i})/{},0,1)", j - i);
            let t = match e {
                Easing::Linear => t,
                Easing::EaseIn => format!("pow({t},2)"),
                Easing::EaseOut => format!("(1-pow(1-{t},2))"),
                Easing::EaseInOut => format!("(pow({t},2)*(3-2*{t}))"),
            };
            expr.push_str(&format!("+({})*{t}", extract(b) - extract(a)));
        }
        expr
    }
}
impl Motion<'_> {
    pub(super) fn validate(&self, len: u32) -> Result<(), MediaError> {
        if let Some(c) = self.offset {
            c.validate(len, |_| true)?;
        }
        if let Some(c) = self.opacity {
            c.validate(len, |v| (0.0..=1.).contains(&v))?;
        }
        if let Some(c) = self.scale {
            c.validate(len, |v| (0.01..=8.).contains(&v))?;
        }
        if let Some(c) = self.angle {
            c.validate(len, |v| v.to_radians().abs() < 10000.)?;
        }
        Ok(())
    }
    pub(super) fn filters(
        &self,
        s: &mut String,
        len: u32,
        (w, h): (u32, u32),
    ) -> Result<(i64, i64), MediaError> {
        let mut pad = (0, 0);
        if let Some(c) = self.opacity {
            let x = c.expr(len, "N", self.easing, |v| v);
            s.push_str(&format!(
                ",geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*({x})':interpolation=nearest"
            ));
        }
        if self.scale.is_some() || self.angle.is_some() {
            let mut max = 1f64;
            let scale = self.scale.unwrap_or(Curve::Endpoints(1., 1.));
            let z = scale.expr(len, "n", self.easing, |v| v);
            match scale {
                Curve::Endpoints(a, b) => max = max.max(a).max(b),
                Curve::Keys(k) => {
                    for &(_, v) in k {
                        max = max.max(v)
                    }
                }
            }
            let theta = self.angle.unwrap_or(Curve::Endpoints(0., 0.)).expr(
                len,
                "n",
                self.easing,
                f64::to_radians,
            );
            let edge = (f64::from(w).hypot(h as f64) * max).ceil() as i64;
            if edge > 4096 {
                return Err(invalid(
                    "render_video",
                    "animated bounding box exceeds 4096 pixels",
                ));
            }
            pad = ((edge - w as i64) / 2, (edge - h as i64) / 2);
            s.push_str(&format!(",premultiply=inplace=1,scale=w='max(1,round({w}*({z})))':h='max(1,round({h}*({z})))':eval=frame,rotate=angle='{theta}':ow={edge}:oh={edge}:c=black@0,setsar=1,unpremultiply=inplace=1,format=gbrap"));
        }
        Ok(pad)
    }
    pub(super) fn position(&self, at: (i64, i64), start: u32, len: u32, pad: (i64, i64)) -> String {
        let c = self.offset.unwrap_or(Curve::Endpoints((0, 0), (0, 0)));
        let n = format!("n-1-{start}");
        let x = c.expr(len, &n, self.easing, |p| p.0 as f64);
        let y = c.expr(len, &n, self.easing, |p| p.1 as f64);
        format!(
            "x='{}+{x}':y='{}+{y}':eval=frame",
            at.0 - pad.0,
            at.1 - pad.1
        )
    }
}
