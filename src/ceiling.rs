//! ALIAS FILTER's sound: a digital ceiling that moves.
//!
//! The input is sampled at a virtual rate of twice the ceiling with no anti-alias filter, then
//! rebuilt with a clean windowed sinc that runs on the same moving clock. So everything above the
//! ceiling lands where a real converter at that rate would put it (at 2 kHz, a 3 kHz tone becomes
//! 1 kHz), and unlike a bitcrusher no copies are left above it.
//!
//! From the 2026-12-21 ear test (NAPKIN "ALIAS FILTER · moving ceiling"): CEILING is the core,
//! FLOOR an option, WIDE a control that starts at zero, GLOW the resonance.
//!
//! The delay is fixed (LATENCY_S) whatever the ceiling. The rebuild uses up to HALF virtual
//! samples each side; at the lowest ceilings fewer fit in the delay, so its edge gets softer.

use std::f32::consts::{PI, TAU};

pub const MIN_CEILING: f32 = 100.;
pub const MAX_CEILING: f32 = 20_000.;
/// The fixed delay, in seconds (512 samples at 48 kHz).
pub const LATENCY_S: f32 = 512. / 48_000.;
/// Rebuild kernel: virtual samples each side.
const HALF: f64 = 12.;
/// Reading the input between samples: real samples each side, and table steps per sample.
const READ: usize = 16;
const STEPS: usize = 512;
const WINDOW: usize = 1024;
/// Ear test: WIDE split the sides ±0.16 octaves; that is 30 % here.
const WIDE_OCT: f32 = 0.16 / 0.3;
/// The output never goes over 0 dBFS (as PHASER), Output gain included: the ring can get loud.
pub const LIMIT: f32 = 1.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    /// Hz.
    pub ceiling: f32,
    /// 0..1.
    pub reso: f32,
    pub wide: f32,
    pub mix: f32,
    pub floor: bool,
    /// How far the floor sits below the ceiling, in octaves (1..6).
    pub floor_oct: f32,
}

impl Default for Controls {
    fn default() -> Self {
        Self { ceiling: 2_400., reso: 0., wide: 0., mix: 1., floor: false, floor_oct: 2. }
    }
}

impl Controls {
    /// The ceiling on one side: Wide moves left down and right up.
    pub fn ceiling_of(&self, side: usize, stereo: bool, sr: f32) -> f32 {
        let w = if !stereo { 0. } else if side == 0 { -self.wide } else { self.wide };
        let c = if w == 0. { self.ceiling } else { self.ceiling * (w * WIDE_OCT).exp2() };
        c.clamp(MIN_CEILING * 0.5, MAX_CEILING.min(sr * 0.46))
    }
    pub fn floor_hz(&self) -> f32 {
        self.ceiling * (-self.floor_oct).exp2()
    }
}

/// Where a frequency lands, and how many times it bounced. The window draws with this.
pub fn fold(hz: f32, ceiling: f32, floor: Option<f32>) -> (f32, u32) {
    let mut n = (hz / ceiling) as u32;
    let mut f = hz % (2. * ceiling);
    if f > ceiling {
        f = 2. * ceiling - f;
    }
    if let Some(fl) = floor {
        if f < fl {
            f = 2. * fl - f;
            n += 1;
        }
    }
    (f, n)
}

fn bessel_i0(x: f64) -> f64 {
    let (mut s, mut t) = (1., 1.);
    for k in 1..40 {
        t *= (x / 2. / k as f64).powi(2);
        s += t;
    }
    s
}
fn kaiser(u2: f64, beta: f64) -> f64 {
    bessel_i0(beta * (1. - u2).max(0.).sqrt()) / bessel_i0(beta)
}

struct Tables {
    /// STEPS + 1 rows of 2·READ taps.
    read: Vec<[f32; 2 * READ]>,
    /// Kaiser window by u² (0..1).
    window: [f32; WINDOW + 2],
}

impl Tables {
    fn new() -> Self {
        let read = (0..=STEPS)
            .map(|s| {
                let frac = s as f64 / STEPS as f64;
                let mut row = [0f32; 2 * READ];
                let mut sum = 0.;
                for (i, v) in row.iter_mut().enumerate() {
                    // Tap i sits at i − (READ − 1) samples from the base sample.
                    let d = i as f64 - (READ as f64 - 1.) - frac;
                    let sinc = if d.abs() < 1e-9 { 1. } else { (std::f64::consts::PI * d).sin() / (std::f64::consts::PI * d) };
                    let k = sinc * kaiser((d / READ as f64).powi(2), 7.);
                    *v = k as f32;
                    sum += k;
                }
                row.iter_mut().for_each(|v| *v /= sum as f32);
                row
            })
            .collect();
        let mut window = [0f32; WINDOW + 2];
        for (i, w) in window.iter_mut().enumerate().take(WINDOW + 1) {
            *w = kaiser(i as f64 / WINDOW as f64, 6.5) as f32;
        }
        window[WINDOW] = 0.;
        Self { read, window }
    }
}

/// One lane each: left and right, high-pass then low-pass, so all four run at once.
type Four = [f32; 4];

/// 1/Q of the four sections of an 8th-order Butterworth.
const BUTTER8: [f32; 4] = [1.961_570_6, 1.662_939_2, 1.111_140_5, 0.390_180_64];

/// The floor's two filters for both sides: topology-preserving state variable sections, which stay
/// stable while their frequency moves.
#[derive(Clone, Copy, Default)]
struct Split {
    a: [Four; 4],
    b: [Four; 4],
}
impl Split {
    /// (highs, lows) of both sides.
    #[inline]
    fn run(&mut self, x: [f32; 2], c: &SplitSet) -> ([f32; 2], [f32; 2]) {
        let mut v = [x[0], x[1], x[0], x[1]];
        for s in 0..4 {
            let (a, b) = (&mut self.a[s], &mut self.b[s]);
            let mut hp = [0f32; 4];
            let mut lp = [0f32; 4];
            for i in 0..4 {
                hp[i] = (v[i] - c.gk[s][i] * a[i] - b[i]) / c.div[s][i];
                let bp = c.g[i] * hp[i] + a[i];
                lp[i] = c.g[i] * bp + b[i];
                a[i] = c.g[i] * hp[i] + bp;
                b[i] = c.g[i] * bp + lp[i];
            }
            v = [hp[0], hp[1], lp[2], lp[3]];
        }
        ([v[0], v[1]], [v[2], v[3]])
    }
    fn is_still(&self) -> bool {
        self.a.iter().chain(&self.b).flatten().all(|v| *v == 0.)
    }
}

/// `Split`'s numbers for one floor per side: tan(π f / sr) and what follows from it.
#[derive(Clone, Copy, Default)]
struct SplitSet {
    g: Four,
    gk: [Four; 4],
    div: [Four; 4],
}
impl SplitSet {
    fn new(g: [f32; 2]) -> Self {
        let g = [g[0], g[1], g[0], g[1]];
        Self { g, gk: BUTTER8.map(|k| g.map(|g| g + k)), div: BUTTER8.map(|k| g.map(|g| 1. + g * (g + k))) }
    }
}

/// Splits both sides into two copies 90° apart (two chains of allpasses, Olli Niemitalo's
/// coefficients), so they can be flipped in frequency without a mirror tone.
#[derive(Clone, Copy, Default)]
struct Quadrature {
    /// Per section: x and y, one and two samples ago; lanes are chain 1 left, right, chain 2.
    z: [[[f64; 4]; 4]; 4],
    late: [f64; 2],
}
const QUAD: [[f64; 4]; 2] = [
    [0.692_387_8, 0.936_065_432_295_9, 0.988_229_522_686, 0.998_748_845_273_7],
    [0.402_192_116_242_6, 0.856_171_088_242, 0.972_290_954_565_1, 0.995_288_479_127_8],
];
impl Quadrature {
    #[inline]
    fn run(&mut self, x: [f32; 2]) -> ([f32; 2], [f32; 2]) {
        let mut v = [x[0] as f64, x[1] as f64, x[0] as f64, x[1] as f64];
        for (s, z) in self.z.iter_mut().enumerate() {
            let (p, q) = (QUAD[0][s] * QUAD[0][s], QUAD[1][s] * QUAD[1][s]);
            let k = [p, p, q, q];
            let mut y = [0f64; 4];
            for i in 0..4 {
                y[i] = k[i] * (v[i] + z[3][i]) - z[1][i];
            }
            *z = [v, z[0], y, z[2]];
            v = y;
        }
        let late = std::mem::replace(&mut self.late, [v[0], v[1]]);
        (late.map(|v| v as f32), [v[2] as f32, v[3] as f32])
    }
    fn is_still(&self) -> bool {
        self.late == [0.; 2] && self.z.iter().flatten().flatten().all(|v| *v == 0.)
    }
}

/// The resonance's band-pass, the same kind of section.
#[derive(Clone, Copy, Default)]
struct Ring {
    a: f32,
    b: f32,
    env: f32,
}

struct Side {
    /// Input and virtual samples are kept twice, one buffer length apart, so any stretch of them
    /// can be read in one piece.
    input: Vec<f32>,
    /// The virtual clock at each past input sample.
    clock: Vec<f64>,
    now: f64,
    /// The virtual samples, by number (at most one per real sample, so the same length does).
    points: Vec<f32>,
    /// How many silent input samples in a row, and the last virtual sample that was not silent.
    quiet: usize,
    loud: i64,
    turn: f32,
    ring: Ring,
}

impl Side {
    fn new(len: usize) -> Self {
        Self { input: vec![0.; 2 * len], clock: vec![0.; len], now: 0., points: vec![0.; 2 * len], quiet: usize::MAX, loud: i64::MIN, turn: 0., ring: Ring::default() }
    }
    fn reset(&mut self) {
        self.input.fill(0.);
        self.clock.fill(0.);
        self.points.fill(0.);
        (self.now, self.turn, self.ring) = (0., 0., Ring::default());
        (self.quiet, self.loud) = (usize::MAX, i64::MIN);
    }
}

/// Taps for one read of the input, for the fraction they were made for.
struct ReadTaps {
    frac: f32,
    taps: [f32; 2 * READ],
}

/// Most virtual samples in one rebuild (HALF each side, and the middle), rounded up.
const SPAN: usize = 28;
/// The rebuild kernel at one moment of the virtual clock.
struct Kernel {
    at: f64,
    half: f64,
    lo: i64,
    n: usize,
    sinc: [f32; SPAN],
    window: [f32; SPAN],
}

/// What follows from the controls, worked out again only when they move.
#[derive(Clone, Copy, Default)]
struct Setting {
    ceiling: [f32; 2],
    /// Virtual samples per real sample.
    step: [f64; 2],
    split: SplitSet,
    turn: [f32; 2],
    ring_g: [f32; 2],
    ring_div: [f32; 2],
    ring_k: f32,
}

pub struct Engine {
    sr: f32,
    latency: usize,
    mask: usize,
    pos: usize,
    t: Tables,
    sides: [Side; 2],
    split: Split,
    quad: Quadrature,
    /// The floor's filters have rung out.
    still: bool,
    set: Setting,
    set_for: Option<(Controls, usize)>,
    taps: ReadTaps,
    kernel: Kernel,
    /// How far the floor has faded in (0..1).
    floor: f32,
    fade: f32,
    env_fall: f32,
    peak: f32,
    a_limit: f32,
}

impl Engine {
    pub fn new(sr: f32) -> Self {
        let latency = Self::latency_for(sr);
        let len = (latency + 2 * READ + 4).next_power_of_two();
        Self {
            sr,
            latency,
            mask: len - 1,
            pos: 0,
            t: Tables::new(),
            sides: [Side::new(len), Side::new(len)],
            split: Split::default(),
            quad: Quadrature::default(),
            still: true,
            set: Setting::default(),
            set_for: None,
            taps: ReadTaps { frac: f32::NAN, taps: [0.; 2 * READ] },
            kernel: Kernel { at: f64::NAN, half: 0., lo: 0, n: 0, sinc: [0.; SPAN], window: [0.; SPAN] },
            floor: 0.,
            fade: 1. / (0.02 * sr),
            env_fall: (-1. / (0.1 * sr)).exp(),
            peak: 0.,
            a_limit: (-1. / (0.1 * sr)).exp(),
        }
    }

    pub fn latency_for(sr: f32) -> usize {
        (LATENCY_S * sr).round() as usize
    }

    pub fn reset(&mut self) {
        self.sides.iter_mut().for_each(Side::reset);
        self.split = Split::default();
        self.quad = Quadrature::default();
        self.still = true;
        self.pos = 0;
        self.peak = 0.;
    }

    /// Start with the switches where the controls say, no fade.
    pub fn settle(&mut self, c: &Controls) {
        self.floor = if c.floor { 1. } else { 0. };
        self.set_for = None;
    }

    /// The input as it was `latency` samples ago, in time with the output.
    #[inline]
    pub fn dry(&self, side: usize) -> f32 {
        self.sides[side].input[self.pos.wrapping_sub(1).wrapping_sub(self.latency) & self.mask]
    }

    fn follow(&mut self, c: &Controls, channels: usize) {
        let (sr, stereo) = (self.sr, channels == 2);
        let both = |f: &dyn Fn(usize) -> f32| {
            let l = f(0);
            [l, if stereo && c.wide != 0. { f(1) } else { l }]
        };
        let ceiling = both(&|i| c.ceiling_of(i, stereo, sr));
        let s = &mut self.set;
        s.ceiling = ceiling;
        s.step = ceiling.map(|v| (2. * v / sr) as f64);
        if c.floor || self.floor > 0. {
            let down = (-c.floor_oct.max(1.)).exp2();
            let floor = ceiling.map(|v| (v * down).max(15.));
            s.split = SplitSet::new(both(&|i| (PI * floor[i] / sr).tan()));
            s.turn = floor.map(|v| 2. * v / sr);
        }
        if c.reso > 0. {
            // 60 % is the ear test's GLOW: Q 9, gain 1.5.
            let k = 1. / (4. + 8.333 * c.reso);
            s.ring_k = k;
            s.ring_g = both(&|i| (PI * (ceiling[i] * 0.94) / sr).tan());
            s.ring_div = s.ring_g.map(|g| 1. + g * (g + k));
        }
        self.set_for = Some((*c, channels));
    }

    #[inline]
    pub fn process(&mut self, x: [f32; 2], channels: usize, c: &Controls) -> [f32; 2] {
        self.process_at(x, channels, c, 1.)
    }

    /// As `process`, with the Output gain applied before the safety limit, so turning Output up
    /// never takes the sound over 0 dBFS. A gain of 1 is bit for bit `process`.
    pub fn process_at(&mut self, x: [f32; 2], channels: usize, c: &Controls, gain: f32) -> [f32; 2] {
        let sides = channels.min(2);
        let target = if c.floor { 1. } else { 0. };
        self.floor += (target - self.floor).clamp(-self.fade, self.fade);
        if self.set_for != Some((*c, channels)) {
            self.follow(c, channels);
        }
        let mut y = [0f32; 2];
        for i in 0..sides {
            y[i] = self.fold_side(i, if x[i].is_finite() { x[i] } else { 0. });
        }
        if self.floor > 0. {
            self.bounce_lows(&mut y, sides);
        }
        if c.reso > 0. {
            for (i, y) in y.iter_mut().enumerate().take(sides) {
                *y += self.ring_side(i, *y, c.reso);
            }
        }
        self.pos = (self.pos + 1) & self.mask;
        for (i, y) in y.iter_mut().enumerate().take(sides) {
            *y = self.dry(i) * (1. - c.mix) + *y * c.mix;
        }
        if channels == 1 {
            y[1] = y[0];
        }
        if gain != 1. {
            y = y.map(|v| v * gain);
        }
        let p = y[0].abs().max(y[1].abs());
        self.peak = if p > self.peak { p } else { self.peak * self.a_limit };
        if self.peak > LIMIT {
            let g = LIMIT / self.peak;
            y = y.map(|v| (v * g).clamp(-LIMIT, LIMIT));
        }
        y
    }

    #[inline]
    fn fold_side(&mut self, i: usize, x: f32) -> f32 {
        let (mask, pos, latency) = (self.mask, self.pos, self.latency);
        let s = &mut self.sides[i];
        s.input[pos] = x;
        s.input[pos + mask + 1] = x;
        s.quiet = if x == 0. { s.quiet.saturating_add(1) } else { 0 };

        // Turn the virtual clock; when it passes a whole number, take a sample there. This runs
        // READ samples behind the input, so there is input on both sides of the reading point.
        let step = self.set.step[i];
        let before = s.now;
        s.now += step;
        s.clock[pos] = s.now;
        let n = s.now.floor();
        if n > before.floor() {
            let mut v = 0f32;
            // The read ends just before this sample, so one more than its length must be silent.
            if s.quiet <= 2 * READ {
                // The point lies between (pos − READ − 1) and (pos − READ), `frac` of the way.
                let frac = ((n - before) / step).clamp(0., 1.) as f32 * STEPS as f32;
                self.taps.aim(frac, &self.t);
                let first = pos.wrapping_sub(2 * READ) & mask;
                let from: &[f32; 2 * READ] = s.input[first..first + 2 * READ].try_into().unwrap();
                let mut part = [0f32; 2 * READ];
                for j in 0..2 * READ {
                    part[j] = from[j] * self.taps.taps[j];
                }
                // Added in order, not in lanes: that keeps every bit of the sound.
                for p in part {
                    v += p;
                }
            }
            let k = n as i64 as usize & mask;
            s.points[k] = v;
            s.points[k + mask + 1] = v;
            if v != 0. {
                s.loud = n as i64;
            }
        }

        // Rebuild at the output's moment.
        let at = s.clock[pos.wrapping_sub(latency - READ) & mask];
        let half = (s.now - at).min(HALF);
        if half <= 0. || (at - half).ceil() as i64 > s.loud {
            return 0.;
        }
        let k = &mut self.kernel;
        // Without Wide the right side stands where the left one did.
        if k.at != at || k.half != half {
            k.aim(at, half, &self.t);
        }
        let first = k.lo as usize & mask;
        let from: &[f32; SPAN] = s.points[first..first + SPAN].try_into().unwrap();
        let n = k.n.min(SPAN);
        let mut part = [0f32; SPAN];
        for (((p, x), s), w) in part.chunks_exact_mut(4).zip(from.chunks_exact(4)).zip(k.sinc.chunks_exact(4)).zip(k.window.chunks_exact(4)).take(n.div_ceil(4)) {
            for j in 0..4 {
                p[j] = x[j] * s[j] * w[j];
            }
        }
        let mut y = 0f32;
        for p in &part[..n] {
            y += p;
        }
        y
    }

    /// Lows under the floor bounce up: f becomes 2·floor − f.
    #[inline]
    fn bounce_lows(&mut self, y: &mut [f32; 2], sides: usize) {
        let mut turn = [0f32; 2];
        for i in 0..sides {
            let s = &mut self.sides[i];
            s.turn = (s.turn + self.set.turn[i]).fract();
            turn[i] = s.turn;
        }
        if *y == [0.; 2] {
            self.still = self.still || (self.split.is_still() && self.quad.is_still());
            if self.still {
                return;
            }
        }
        self.still = false;
        let (hi, lo) = self.split.run(*y, &self.set.split);
        let (a, b) = self.quad.run(lo);
        let l = (TAU * turn[0]).sin_cos();
        let r = if turn[1] == turn[0] { l } else { (TAU * turn[1]).sin_cos() };
        for (i, (sin, cos)) in [l, r].into_iter().enumerate().take(sides) {
            let up = a[i] * cos - b[i] * sin;
            y[i] += (hi[i] + up - y[i]) * self.floor;
        }
    }

    /// What touches the ceiling rings: a peak just under it, held to the sound's own level.
    #[inline]
    fn ring_side(&mut self, i: usize, x: f32, reso: f32) -> f32 {
        let s = &mut self.sides[i].ring;
        s.env = x.abs().max(s.env * self.env_fall);
        if s.env < 1e-7 {
            *s = Ring::default();
            return 0.;
        }
        let (g, k) = (self.set.ring_g[i], self.set.ring_k);
        let hp = (x - (g + k) * s.a - s.b) / self.set.ring_div[i];
        let band = g * hp + s.a;
        let low = g * band + s.b;
        s.a = g * hp + band;
        s.b = g * band + low;
        let bp = band * k;
        let top = 1.6 * s.env;
        2.5 * reso * top * (bp * 3.5 / top).tanh()
    }
}

impl ReadTaps {
    #[inline]
    fn aim(&mut self, frac: f32, t: &Tables) {
        if frac == self.frac {
            return;
        }
        self.frac = frac;
        let k = (frac as usize).min(STEPS - 1);
        let f = frac - k as f32;
        let (a, b) = (&t.read[k], &t.read[k + 1]);
        for j in 0..2 * READ {
            self.taps[j] = a[j] + f * (b[j] - a[j]);
        }
    }
}

impl Kernel {
    #[inline]
    fn aim(&mut self, at: f64, half: f64, t: &Tables) {
        let floor = at.floor();
        let lo = (at - half).ceil();
        (self.at, self.half, self.lo) = (at, half, lo as i64);
        self.n = ((at + half).floor() as i64 - self.lo + 1).max(0) as usize;
        let scale = WINDOW as f32 / (half * half) as f32;
        let sin = (PI as f64 * (at - floor)).sin() as f32;
        // sin(π(at − n)) only changes sign from one n to the next.
        let sign = if (floor as i64 - self.lo) & 1 == 0 { sin } else { -sin };
        let signs = [sign, -sign, sign, -sign];
        let n = self.n.min(SPAN);
        let mut d = [0f32; SPAN];
        for (q, (d, sinc)) in d.chunks_exact_mut(4).zip(self.sinc.chunks_exact_mut(4)).take(n.div_ceil(4)).enumerate() {
            let from = lo + (4 * q) as f64;
            for j in 0..4 {
                d[j] = (at - (from + j as f64)) as f32;
                sinc[j] = signs[j] / (PI * d[j]);
            }
            for j in 0..4 {
                if d[j].abs() < 1e-4 {
                    sinc[j] = 1.;
                }
            }
        }
        for (d, w) in d.chunks_exact(4).zip(self.window.chunks_exact_mut(4)).take(n.div_ceil(4)) {
            let (mut u, mut k) = ([0f32; 4], [0i32; 4]);
            for j in 0..4 {
                u[j] = (d[j] * d[j] * scale).min(WINDOW as f32);
                k[j] = u[j] as i32;
            }
            let two = k.map(|k| {
                let k = (k as usize).min(WINDOW);
                [t.window[k], t.window[k + 1]]
            });
            for j in 0..4 {
                w[j] = two[j][0] + (u[j] - k[j] as f32) * (two[j][1] - two[j][0]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.;

    fn run(c: &Controls, x: impl Fn(usize) -> f32, n: usize) -> Vec<f32> {
        let mut e = Engine::new(SR);
        e.settle(c);
        (0..n).map(|i| e.process([x(i); 2], 2, c)[0]).collect()
    }
    fn sine(f: f32) -> impl Fn(usize) -> f32 {
        move |i| 0.5 * (std::f64::consts::TAU * f as f64 * i as f64 / SR as f64).sin() as f32
    }
    /// Level at `f` (dB, a 0.5 sine = 0), and everything else.
    fn level(y: &[f32], f: f32) -> (f32, f32) {
        let y = &y[y.len() - 24_000..];
        let (mut a, mut b, mut all) = (0f64, 0f64, 0f64);
        let (mut ww, mut sum) = (0f64, 0f64);
        for (i, &v) in y.iter().enumerate() {
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / y.len() as f64).cos();
            let p = std::f64::consts::TAU * f as f64 * i as f64 / SR as f64;
            a += v as f64 * w * p.cos();
            b += v as f64 * w * p.sin();
            sum += w;
            ww += w * w;
            all += (v as f64 * w).powi(2);
        }
        let amp2 = 4. * (a * a + b * b) / (sum * sum);
        let rest = (all / ww - amp2 / 2.).max(1e-14);
        ((10. * (amp2 / 0.25).max(1e-14).log10()) as f32, (10. * (rest / 0.125).log10()) as f32)
    }

    #[test]
    fn tones_land_where_a_real_converter_puts_them() {
        for (f, c, to) in [(3_000., 2_000., 1_000.), (5_200., 2_000., 1_200.), (9_100., 2_000., 1_100.), (700., 2_000., 700.), (15_000., 6_000., 3_000.), (1_000., 400., 200.)] {
            assert_eq!(fold(f, c, None).0, to);
            let y = run(&Controls { ceiling: c, ..Default::default() }, sine(f), 60_000);
            let (at, rest) = level(&y, to);
            println!("{f} Hz under {c}: {at:.2} dB at {to}, rest {rest:.1} dB");
            assert!(at.abs() < 0.3 && rest < -55., "{f} under {c}: {at} dB at {to}, rest {rest} dB");
        }
    }

    #[test]
    fn low_ceilings_still_work_softer() {
        for c in [100., 150., 200., 300.] {
            let y = run(&Controls { ceiling: c, ..Default::default() }, sine(c * 0.5), 60_000);
            let (at, rest) = level(&y, c * 0.5);
            println!("ceiling {c}: {at:.2} dB, rest {rest:.1} dB");
            assert!(at.abs() < 3. && rest < -9.);
        }
    }

    #[test]
    fn open_ceiling_and_dry_mix_pass_the_sound_in_time() {
        let l = Engine::latency_for(SR);
        for (c, max) in [(Controls { mix: 0., ..Default::default() }, 0.), (Controls { ceiling: MAX_CEILING, ..Default::default() }, 0.01)] {
            let x = sine(997.);
            let y = run(&c, &x, 10_000);
            let worst = (4_000..10_000).map(|i| (y[i] - x(i - l)).abs()).fold(0., f32::max);
            let best = (0..2_000).min_by_key(|&d| ((4_000..6_000).map(|i| (y[i] - x(i - d)).abs()).sum::<f32>() * 1e3) as u64);
            assert!(worst <= max, "{c:?}: {worst}, best delay {best:?}, wanted {l}");
        }
    }

    #[test]
    fn floor_bounces_lows_up() {
        let c = Controls { ceiling: 2_400., floor: true, ..Default::default() };
        assert_eq!(fold(200., 2_400., Some(600.)), (1_000., 1));
        let y = run(&c, sine(200.), 60_000);
        let (at, rest) = level(&y, 1_000.);
        println!("floor: {at:.2} dB, rest {rest:.1}");
        assert!(at.abs() < 1.5 && rest < -20., "{at} {rest}");
        let (at, rest) = level(&run(&c, sine(1_500.), 60_000), 1_500.);
        assert!(at.abs() < 0.5 && rest < -40., "above the floor: {at} {rest}");
    }

    #[test]
    fn silence_in_silence_out() {
        let c = Controls { reso: 1., wide: 1., floor: true, ..Default::default() };
        assert!(run(&c, |_| 0., 48_000).iter().all(|&v| v == 0.));
        // After a sound stops, everything rings out.
        let y = run(&c, |i| if i < 24_000 { sine(440.)(i) } else { 0. }, 200_000);
        let tail = y[150_000..].iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!(tail < 1e-6, "{tail}");
    }

    #[test]
    fn stays_sane_when_everything_moves() {
        let mut e = Engine::new(44_100.);
        let mut r = crate::dsp::Rng::new(5);
        let mut last = [0f32; 2];
        for i in 0..400_000 {
            let t = i as f32 / 44_100.;
            let c = Controls { ceiling: 1_500. * (3.7 * (t * 40.).sin()).exp2(), reso: 1., wide: 1., mix: 1., floor: (i / 5_000) % 2 == 0, floor_oct: 1. + 5. * (0.5 + 0.5 * t.sin()) };
            last = e.process([r.bipolar() * 2., r.bipolar() * 2.], 2, &c);
            assert!(last.iter().all(|v| v.is_finite() && v.abs() <= LIMIT));
        }
        assert!(last != [0.; 2]);
        // Output turned all the way up still stays under 0 dBFS, and a gain of 1 is plain `process`.
        let (mut a, mut b, mut plain) = (Engine::new(48_000.), Engine::new(48_000.), Engine::new(48_000.));
        let c = Controls { reso: 0.6, ..Controls::default() };
        let mut loudest = 0f32;
        for i in 0..96_000 {
            let x = 0.9 * (i as f32 * 3_100. / 48_000. * std::f32::consts::TAU).sin();
            let y = a.process_at([x; 2], 2, &c, 3.98);
            loudest = loudest.max(y[0].abs().max(y[1].abs()));
            assert_eq!(b.process_at([x; 2], 2, &c, 1.), plain.process([x; 2], 2, &c), "sample {i}");
        }
        assert!(loudest <= LIMIT && loudest > 0.9, "{loudest}");
        // A bad sample from the host does not stick.
        e.process([f32::NAN, f32::INFINITY], 2, &Controls::default());
        for _ in 0..2_000 {
            assert!(e.process([0.1; 2], 2, &Controls::default()).iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn sharing_work_between_the_sides_changes_nothing() {
        // Stereo without Wide reuses the left side's kernel; mono works each side out alone.
        let c = Controls { reso: 0.6, floor: true, ..Default::default() };
        let mut r = crate::dsp::Rng::new(3);
        let (mut both, mut l, mut rr) = (Engine::new(SR), Engine::new(SR), Engine::new(SR));
        for i in 0..96_000 {
            // With gaps, so the silence shortcuts run too.
            let x = if (i / 7_000) % 3 == 1 { [0.; 2] } else { [r.bipolar() * 0.1, r.bipolar() * 0.1] };
            let y = both.process(x, 2, &c);
            assert_eq!(y, [l.process([x[0]; 2], 1, &c)[0], rr.process([x[1]; 2], 1, &c)[0]], "sample {i}");
        }
    }

    #[test]
    fn wide_splits_the_sides_and_mono_ignores_it() {
        let c = Controls { wide: 0.3, ..Default::default() };
        let (l, r) = (c.ceiling_of(0, true, SR), c.ceiling_of(1, true, SR));
        assert!(((r / l).log2() - 0.32).abs() < 1e-3);
        assert_eq!(c.ceiling_of(0, false, SR), 2_400.);
    }
}
