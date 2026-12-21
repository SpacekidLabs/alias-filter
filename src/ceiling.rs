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
/// The output never goes over 0 dBFS (as PHASER): the ring can get loud.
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

/// Topology-preserving state variable filter: stays stable while its frequency moves.
#[derive(Clone, Copy, Default)]
struct Svf {
    a: f32,
    b: f32,
}
impl Svf {
    /// (low, band, high) with `g` = tan(π f / sr), `k` = 1 / Q.
    #[inline]
    fn run(&mut self, x: f32, g: f32, k: f32) -> (f32, f32, f32) {
        let hp = (x - (g + k) * self.a - self.b) / (1. + g * (g + k));
        let bp = g * hp + self.a;
        let lp = g * bp + self.b;
        self.a = g * hp + bp;
        self.b = g * bp + lp;
        (lp, bp, hp)
    }
}

/// 1/Q of the four sections of an 8th-order Butterworth.
const BUTTER8: [f32; 4] = [1.961_570_6, 1.662_939_2, 1.111_140_5, 0.390_180_64];

/// Splits a sound into two copies 90° apart (two chains of allpasses, Olli Niemitalo's
/// coefficients), so it can be flipped in frequency without a mirror tone.
#[derive(Clone, Copy, Default)]
struct Quadrature {
    /// Per chain and section: x and y, one and two samples ago.
    z: [[[f64; 4]; 4]; 2],
    late: f64,
}
const QUAD: [[f64; 4]; 2] = [
    [0.692_387_8, 0.936_065_432_295_9, 0.988_229_522_686, 0.998_748_845_273_7],
    [0.402_192_116_242_6, 0.856_171_088_242, 0.972_290_954_565_1, 0.995_288_479_127_8],
];
impl Quadrature {
    fn run(&mut self, x: f32) -> (f32, f32) {
        let mut out = [x as f64; 2];
        for (c, v) in out.iter_mut().enumerate() {
            for (z, a) in self.z[c].iter_mut().zip(QUAD[c]) {
                let y = a * a * (*v + z[3]) - z[1];
                *z = [*v, z[0], y, z[2]];
                *v = y;
            }
        }
        let i = self.late;
        self.late = out[0];
        (i as f32, out[1] as f32)
    }
}

struct Side {
    input: Vec<f32>,
    /// The virtual clock at each past input sample.
    clock: Vec<f64>,
    now: f64,
    /// The virtual samples, by number (at most one per real sample, so the same length does).
    points: Vec<f32>,
    // Floor
    hp: [Svf; 4],
    lp: [Svf; 4],
    quad: Quadrature,
    turn: f32,
    // Resonance
    ring: Svf,
    env: f32,
}

impl Side {
    fn new(len: usize) -> Self {
        Self { input: vec![0.; len], clock: vec![0.; len], now: 0., points: vec![0.; len], hp: Default::default(), lp: Default::default(), quad: Default::default(), turn: 0., ring: Svf::default(), env: 0. }
    }
}

pub struct Engine {
    sr: f32,
    latency: usize,
    mask: usize,
    pos: usize,
    t: Tables,
    sides: [Side; 2],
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
        let len = self.mask + 1;
        self.sides = [Side::new(len), Side::new(len)];
        self.pos = 0;
        self.peak = 0.;
    }

    /// Start with the switches where the controls say, no fade.
    pub fn settle(&mut self, c: &Controls) {
        self.floor = if c.floor { 1. } else { 0. };
    }

    /// The input as it was `latency` samples ago, in time with the output.
    pub fn dry(&self, side: usize) -> f32 {
        self.sides[side].input[self.pos.wrapping_sub(1).wrapping_sub(self.latency) & self.mask]
    }

    pub fn process(&mut self, x: [f32; 2], channels: usize, c: &Controls) -> [f32; 2] {
        let stereo = channels == 2;
        let target = if c.floor { 1. } else { 0. };
        self.floor += (target - self.floor).clamp(-self.fade, self.fade);
        let mut y = [0f32; 2];
        for i in 0..channels.min(2) {
            let ceiling = c.ceiling_of(i, stereo, self.sr);
            let x = if x[i].is_finite() { x[i] } else { 0. };
            y[i] = self.fold_side(i, x, ceiling);
            if self.floor > 0. {
                y[i] = self.floor_side(i, y[i], (ceiling * (-c.floor_oct.max(1.)).exp2()).max(15.));
            }
            if c.reso > 0. {
                y[i] += self.ring_side(i, y[i], ceiling, c.reso);
            }
        }
        self.pos = (self.pos + 1) & self.mask;
        for i in 0..channels.min(2) {
            y[i] = self.dry(i) * (1. - c.mix) + y[i] * c.mix;
        }
        if channels == 1 {
            y[1] = y[0];
        }
        let p = y[0].abs().max(y[1].abs());
        self.peak = if p > self.peak { p } else { self.peak * self.a_limit };
        if self.peak > LIMIT {
            let g = LIMIT / self.peak;
            y = y.map(|v| (v * g).clamp(-LIMIT, LIMIT));
        }
        y
    }

    fn fold_side(&mut self, i: usize, x: f32, ceiling: f32) -> f32 {
        let (mask, pos, latency) = (self.mask, self.pos, self.latency);
        let s = &mut self.sides[i];
        s.input[pos] = x;

        // Turn the virtual clock; when it passes a whole number, take a sample there. This runs
        // READ samples behind the input, so there is input on both sides of the reading point.
        let step = (2. * ceiling / self.sr) as f64;
        let before = s.now;
        s.now += step;
        s.clock[pos] = s.now;
        let n = s.now.floor();
        if n > before.floor() {
            // The point lies between (pos − READ − 1) and (pos − READ), `frac` of the way.
            let frac = ((n - before) / step).clamp(0., 1.) as f32 * STEPS as f32;
            let k = (frac as usize).min(STEPS - 1);
            let f = frac - k as f32;
            let (a, b) = (&self.t.read[k], &self.t.read[k + 1]);
            let first = pos.wrapping_sub(2 * READ);
            let mut v = 0f32;
            for j in 0..2 * READ {
                v += s.input[first.wrapping_add(j) & mask] * (a[j] + f * (b[j] - a[j]));
            }
            s.points[n as i64 as usize & mask] = v;
        }

        // Rebuild at the output's moment.
        let at = s.clock[pos.wrapping_sub(latency - READ) & mask];
        let half = (s.now - at).min(HALF);
        if half <= 0. {
            return 0.;
        }
        let lo = (at - half).ceil() as i64;
        let hi = (at + half).floor() as i64;
        let scale = WINDOW as f32 / (half * half) as f32;
        let sin = (PI as f64 * (at - at.floor())).sin() as f32;
        // sin(π(at − n)) only changes sign from one n to the next.
        let mut sign = if (at.floor() as i64 - lo) & 1 == 0 { sin } else { -sin };
        let mut y = 0f32;
        for n in lo..=hi {
            let d = (at - n as f64) as f32;
            let u = (d * d * scale).min(WINDOW as f32);
            let k = u as usize;
            let w = self.t.window[k] + (u - k as f32) * (self.t.window[k + 1] - self.t.window[k]);
            let sinc = if d.abs() < 1e-4 { 1. } else { sign / (PI * d) };
            y += s.points[n as usize & mask] * sinc * w;
            sign = -sign;
        }
        y
    }

    /// Lows under the floor bounce up: f becomes 2·floor − f.
    fn floor_side(&mut self, i: usize, x: f32, floor: f32) -> f32 {
        let s = &mut self.sides[i];
        let g = (PI * floor / self.sr).tan();
        let (mut hi, mut lo) = (x, x);
        for (k, q) in BUTTER8.into_iter().enumerate() {
            hi = s.hp[k].run(hi, g, q).2;
            lo = s.lp[k].run(lo, g, q).0;
        }
        s.turn = (s.turn + 2. * floor / self.sr).fract();
        let (a, b) = s.quad.run(lo);
        let (sin, cos) = (TAU * s.turn).sin_cos();
        let up = a * cos - b * sin;
        x + (hi + up - x) * self.floor
    }

    /// What touches the ceiling rings: a peak just under it, held to the sound's own level.
    fn ring_side(&mut self, i: usize, x: f32, ceiling: f32, reso: f32) -> f32 {
        let s = &mut self.sides[i];
        s.env = x.abs().max(s.env * self.env_fall);
        if s.env < 1e-7 {
            s.env = 0.;
            s.ring = Svf::default();
            return 0.;
        }
        // 60 % is the ear test's GLOW: Q 9, gain 1.5.
        let k = 1. / (4. + 8.333 * reso);
        let g = (PI * (ceiling * 0.94) / self.sr).tan();
        let bp = s.ring.run(x, g, k).1 * k;
        let top = 1.6 * s.env;
        2.5 * reso * top * (bp * 3.5 / top).tanh()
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
        // A bad sample from the host does not stick.
        e.process([f32::NAN, f32::INFINITY], 2, &Controls::default());
        for _ in 0..2_000 {
            assert!(e.process([0.1; 2], 2, &Controls::default()).iter().all(|v| v.is_finite()));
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
