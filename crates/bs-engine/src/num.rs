//! Numeric helpers: a scalar trait shared by the real and complex solvers,
//! a small complex type and smooth (C1/C-inf) helper functions used by the
//! behavioural models so Newton never sees a kink.

use crate::math::CrMath as _;
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

pub trait Scalar:
    Copy
    + Default
    + PartialEq
    + std::fmt::Debug
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
    + AddAssign
    + SubAssign
{
    fn zero() -> Self;
    fn mag(self) -> f64;
    fn is_finite_s(self) -> bool;
}

impl Scalar for f64 {
    #[inline]
    fn zero() -> Self {
        0.0
    }
    #[inline]
    fn mag(self) -> f64 {
        self.abs()
    }
    #[inline]
    fn is_finite_s(self) -> bool {
        self.is_finite()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C64 {
    pub re: f64,
    pub im: f64,
}

impl C64 {
    pub const fn new(re: f64, im: f64) -> C64 {
        C64 { re, im }
    }
    pub fn norm(self) -> f64 {
        self.re.cr_hypot(self.im)
    }
    pub fn arg(self) -> f64 {
        self.im.cr_atan2(self.re)
    }
}

impl Add for C64 {
    type Output = C64;
    #[inline]
    fn add(self, o: C64) -> C64 {
        C64::new(self.re + o.re, self.im + o.im)
    }
}
impl Sub for C64 {
    type Output = C64;
    #[inline]
    fn sub(self, o: C64) -> C64 {
        C64::new(self.re - o.re, self.im - o.im)
    }
}
impl Mul for C64 {
    type Output = C64;
    #[inline]
    fn mul(self, o: C64) -> C64 {
        C64::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
}
impl Div for C64 {
    type Output = C64;
    #[inline]
    fn div(self, o: C64) -> C64 {
        // Smith's algorithm
        if o.re.abs() >= o.im.abs() {
            let r = o.im / o.re;
            let d = o.re + o.im * r;
            C64::new((self.re + self.im * r) / d, (self.im - self.re * r) / d)
        } else {
            let r = o.re / o.im;
            let d = o.re * r + o.im;
            C64::new((self.re * r + self.im) / d, (self.im * r - self.re) / d)
        }
    }
}
impl Neg for C64 {
    type Output = C64;
    #[inline]
    fn neg(self) -> C64 {
        C64::new(-self.re, -self.im)
    }
}
impl AddAssign for C64 {
    #[inline]
    fn add_assign(&mut self, o: C64) {
        self.re += o.re;
        self.im += o.im;
    }
}
impl SubAssign for C64 {
    #[inline]
    fn sub_assign(&mut self, o: C64) {
        self.re -= o.re;
        self.im -= o.im;
    }
}
impl Scalar for C64 {
    fn zero() -> Self {
        C64::new(0.0, 0.0)
    }
    #[inline]
    fn mag(self) -> f64 {
        self.re.abs() + self.im.abs()
    }
    fn is_finite_s(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }
}

thread_local! {
    static CONV_TOL: std::cell::Cell<(f64, f64)> = const { std::cell::Cell::new((1e-3, 1e-12)) };
}

/// Device convergence tolerances (reltol, abstol) of the engine running on
/// this thread; set by the engine before every Newton solve (ngspice's
/// DEVconvTest use CKTreltol / CKTabstol).
#[inline]
pub fn conv_tol() -> (f64, f64) {
    CONV_TOL.with(|c| c.get())
}

pub fn set_conv_tol(reltol: f64, abstol: f64) {
    CONV_TOL.with(|c| c.set((reltol, abstol)));
}

/// Logistic sigmoid 0..1.
#[inline]
pub fn sigmoid(x: f64) -> f64 {
    if x >= 0.0 {
        1.0 / (1.0 + (-x).cr_exp())
    } else {
        let e = x.cr_exp();
        e / (1.0 + e)
    }
}

/// ln(1 + e^x) without overflow.
#[inline]
pub fn softplus(x: f64) -> f64 {
    if x > 30.0 {
        x
    } else if x < -30.0 {
        x.cr_exp()
    } else {
        x.cr_exp().cr_ln_1p()
    }
}

/// Smooth max(a, b) with corner width w.
#[inline]
pub fn smax(a: f64, b: f64, w: f64) -> f64 {
    let d = a - b;
    0.5 * (a + b + (d * d + w * w).sqrt())
}

/// Smooth min(a, b) with corner width w.
#[inline]
pub fn smin(a: f64, b: f64, w: f64) -> f64 {
    let d = a - b;
    0.5 * (a + b - (d * d + w * w).sqrt())
}

/// Smooth clamp of x into [lo, hi] with corner width w (hi > lo).
#[inline]
pub fn sclamp(x: f64, lo: f64, hi: f64, w: f64) -> f64 {
    if hi <= lo {
        return 0.5 * (lo + hi);
    }
    let w = w.min(0.25 * (hi - lo));
    smin(smax(x, lo, w), hi, w)
}

/// C1 smoothstep 0..1 for x in 0..1.
#[inline]
pub fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Safe exponential (linear continuation above `lim`).
#[inline]
pub fn exp_lim(x: f64) -> (f64, f64) {
    const LIM: f64 = 80.0;
    if x > LIM {
        let e = LIM.cr_exp();
        (e * (1.0 + x - LIM), e)
    } else {
        let e = x.cr_exp();
        (e, e)
    }
}

/// kT/q at 27 °C with ngspice constants (CONSTboltz / CHARGE * REFTEMP).
pub const VT: f64 = 1.38064852e-23 / 1.6021766208e-19 * 300.15;

/// SPICE junction voltage limiting (after ngspice DEVpnjlim, BSD-3).
pub fn pnjlim(vnew: f64, vold: f64, vt: f64, vcrit: f64) -> (f64, bool) {
    if vnew > vcrit && (vnew - vold).abs() > vt + vt {
        if vold > 0.0 {
            let arg = 1.0 + (vnew - vold) / vt;
            if arg > 0.0 {
                (vold + vt * arg.cr_ln(), true)
            } else {
                (vcrit, true)
            }
        } else {
            (vt * (vnew / vt).cr_ln(), true)
        }
    } else if vnew < 0.0 {
        // ngspice 3f5 reverse limiting
        let arg = if vold > 0.0 { -vold - 1.0 } else { 2.0 * vold - 1.0 };
        if vnew < arg {
            (arg, true)
        } else {
            (vnew, false)
        }
    } else {
        (vnew, false)
    }
}

/// SPICE FET gate voltage limiting (after ngspice DEVfetlim, BSD-3).
pub fn fetlim(vnew: f64, vold: f64, vto: f64) -> f64 {
    let vtsthi = (2.0 * (vold - vto)).abs() + 2.0;
    let vtstlo = 0.5 * vtsthi + 2.0;
    let vtox = vto + 3.5;
    let delv = vnew - vold;
    let mut v = vnew;
    if vold >= vto {
        if vold >= vtox {
            if delv <= 0.0 {
                if vnew >= vtox {
                    if -delv > vtstlo {
                        v = vold - vtstlo;
                    }
                } else {
                    v = vnew.max(vto + 2.0);
                }
            } else if delv >= vtsthi {
                v = vold + vtsthi;
            }
        } else if delv <= 0.0 {
            v = vnew.max(vto - 0.5);
        } else {
            v = vnew.min(vto + 4.0);
        }
    } else if delv <= 0.0 {
        if -delv > vtsthi {
            v = vold - vtsthi;
        }
    } else {
        let vtemp = vto + 0.5;
        if vnew <= vtemp {
            if delv > vtstlo {
                v = vold + vtstlo;
            }
        } else {
            v = vtemp;
        }
    }
    v
}

/// SPICE drain-source limiting (after ngspice DEVlimvds, BSD-3).
pub fn limvds(vnew: f64, vold: f64) -> f64 {
    if vold >= 3.5 {
        if vnew > vold {
            vnew.min(3.0 * vold + 2.0)
        } else if vnew < 3.5 {
            vnew.max(2.0)
        } else {
            vnew
        }
    } else if vnew > vold {
        vnew.min(4.0)
    } else {
        vnew.max(-0.5)
    }
}

/// Supply-presence factor for behavioural blocks: exactly 0 below
/// `von - span`, 1 above `von`, C1 smoothstep in between. Blocks multiply
/// their quiescent and conversion currents by it so an unpowered part draws
/// nothing from its input (no negative pull on a dead rail).
#[inline]
pub fn powered(v: f64, von: f64, span: f64) -> f64 {
    let span = span.max(1e-3);
    smoothstep((v - (von - span)) / span)
}

/// Smooth positive part: exactly 0 for x <= 0, x^2/(2w) up to w, then
/// x - w/2 (C1). It keeps the slope of a conductor beyond a knee; for a current itself see [`sourced`].
#[inline]
pub fn pos(x: f64, w: f64) -> f64 {
    if x <= 0.0 {
        0.0
    } else if x < w {
        x * x / (2.0 * w)
    } else {
        x - 0.5 * w
    }
}

/// The part of a current that flows out: 0 for x <= 0 and exactly x from w on, a cubic between them (C1). What an output sources
/// comes out of the supply pin, all of it: with [`pos`] every regulator and amplifier drew w/2 too little, half of the supply
/// current of a 1 uA part.
#[inline]
pub fn sourced(x: f64, w: f64) -> f64 {
    if x <= 0.0 {
        0.0
    } else if x < w {
        let u = x / w;
        x * u * (2.0 - u)
    } else {
        x
    }
}

/// `clamp` that never panics: odd parameters can put the upper bound below the lower one (or make
/// a bound NaN), where `f64::clamp` panics; then the lower bound wins. A NaN value stays NaN.
pub trait ClampF {
    fn clampf(self, lo: f64, hi: f64) -> f64;
}

impl ClampF for f64 {
    #[inline]
    fn clampf(self, lo: f64, hi: f64) -> f64 {
        if self.is_nan() {
            self
        } else {
            let x = if self > hi { hi } else { self };
            if x < lo || x.is_nan() {
                lo
            } else {
                x
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sourced_joins_with_value_and_slope() {
        let w = 1e-6;
        // the slope from both sides of a point, and both agree with the cubic: (4 u - 3 u^2) at u = x / w
        let slope = |x: f64, h: f64| (sourced(x + h, w) - sourced(x, w)) / h;
        let h = 1e-6 * w;
        for (x, value, want) in [(0.0, 0.0, 0.0), (w, w, 1.0)] {
            assert!((sourced(x, w) - value).abs() < 1e-18, "{x}");
            assert!((slope(x, h) - want).abs() < 1e-5 && (slope(x, -h) - want).abs() < 1e-5, "{x}: {} {}", slope(x, h), slope(x, -h));
        }
        assert_eq!((sourced(-w, w), sourced(3.0 * w, w), sourced(1.0, w)), (0.0, 3.0 * w, 1.0));
        // rising all the way, never above x + 0.15 w
        let v: Vec<f64> = (0..=1000).map(|k| sourced(k as f64 * 1e-3 * w, w)).collect();
        assert!(v.windows(2).all(|p| p[1] > p[0]));
        assert!((0..=1000).all(|k| (v[k] - k as f64 * 1e-3 * w).abs() < 0.15 * w));
    }
}
