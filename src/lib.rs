//! ALIAS FILTER (VST3 / CLAP / AU): a digital ceiling you move. Highs above it are not cut, they
//! fold back down below it, as in the ALIAS synth. The sound comes from the 2026-12-21 ear test
//! (NAPKIN "ALIAS FILTER · moving ceiling"), the window from NAPKIN "ALIAS FILTER · mockups"
//! round 1, layout 1 Wall, in ALIAS's inks.

use nih_plug::prelude::*;
use nih_plug_egui::EguiState;
use std::sync::{
    atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
    Arc, RwLock,
};

pub mod ceiling;
pub mod dsp;
mod editor;
mod folders;
pub mod presets;
mod update_check;

use ceiling::{Controls, Engine, MAX_CEILING, MIN_CEILING};

#[derive(Params)]
pub struct AliasFilterParams {
    /// Octaves above MIN_CEILING, so every octave takes the same travel; shown and typed in Hz.
    #[id = "ceiling"]
    pub ceiling: FloatParam,
    #[id = "reso"]
    pub reso: FloatParam,
    #[id = "wide"]
    pub wide: FloatParam,
    #[id = "mix"]
    pub mix: FloatParam,
    #[id = "floor"]
    pub floor: BoolParam,
    /// How far the floor sits under the ceiling: it moves with it.
    #[id = "floor_dist"]
    pub floor_oct: FloatParam,
    /// Level of the processed sound, in dB. Not in presets, so a preset change keeps the level.
    #[id = "output"]
    pub output: FloatParam,
    #[id = "bypass"]
    pub bypass: BoolParam,
    /// The preset last loaded or saved.
    #[persist = "preset"]
    pub preset: Arc<RwLock<String>>,
    #[persist = "editor-state"]
    pub editor_state: Arc<EguiState>,
}

pub fn to_hz(oct: f32) -> f32 {
    MIN_CEILING * oct.exp2()
}
pub fn to_oct(hz: f32) -> f32 {
    (hz.clamp(MIN_CEILING, MAX_CEILING) / MIN_CEILING).log2()
}

/// "2.40 kHz", "600 Hz".
pub fn hz(v: f32) -> String {
    if v >= 9_995. { format!("{:.1} kHz", v / 1000.) } else if v >= 999.5 { format!("{:.2} kHz", v / 1000.) } else { format!("{v:.0} Hz") }
}

/// "2.4k", "2.4 kHz", "2400" and "2400 Hz" all mean 2400.
pub fn parse_hz(s: &str) -> Option<f32> {
    let s = s.trim().to_lowercase();
    let s = s.trim_end_matches("hz").trim_end();
    let (s, k) = match s.strip_suffix('k') {
        Some(s) => (s, 1000.),
        None => (s, 1.),
    };
    s.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v * k)
}

fn percent(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0., max: 100. })
        .with_smoother(SmoothingStyle::Linear(20.))
        .with_value_to_string(formatters::v2s_f32_rounded(0))
        .with_unit("%")
}

impl Default for AliasFilterParams {
    fn default() -> Self {
        Self {
            ceiling: FloatParam::new("Ceiling", to_oct(2_400.), FloatRange::Linear { min: 0., max: to_oct(MAX_CEILING) })
                .with_smoother(SmoothingStyle::Linear(20.))
                .with_value_to_string(Arc::new(|v| hz(to_hz(v))))
                .with_string_to_value(Arc::new(|s| parse_hz(s).map(to_oct))),
            reso: percent("Reso", 0.),
            wide: percent("Wide", 0.),
            mix: percent("Mix", 100.),
            floor: BoolParam::new("Floor", false),
            floor_oct: FloatParam::new("Floor Distance", 2., FloatRange::Linear { min: 1., max: 6. })
                .with_smoother(SmoothingStyle::Linear(20.))
                .with_value_to_string(formatters::v2s_f32_rounded(2))
                .with_unit(" oct"),
            output: FloatParam::new("Output", 0., FloatRange::Linear { min: -24., max: 12. })
                .with_smoother(SmoothingStyle::Linear(20.))
                .with_value_to_string(Arc::new(|v| format!("{v:+.1} dB").replace("+0.0", "0.0").replace("-0.0", "0.0")))
                .with_string_to_value(Arc::new(|s| s.trim().trim_end_matches("dB").trim().parse().ok())),
            bypass: BoolParam::new("Bypass", false).make_bypass(),
            preset: Arc::new(RwLock::new("Default".into())),
            editor_state: EguiState::from_size(editor::WIDTH as u32, editor::HEIGHT as u32),
        }
    }
}

/// Input samples kept for the window's spectrum.
pub const SCOPE: usize = 8192;

/// What the window shows, written by the audio thread: the input, both sides together.
pub struct Shared {
    pub input: Vec<AtomicU32>,
    pub written: AtomicU64,
    pub sample_rate: AtomicU32,
    pub stereo: std::sync::atomic::AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            input: (0..SCOPE).map(|_| AtomicU32::new(0)).collect(),
            written: AtomicU64::new(0),
            sample_rate: AtomicU32::new(48_000f32.to_bits()),
            stereo: true.into(),
        }
    }
}

pub struct AliasFilter {
    params: Arc<AliasFilterParams>,
    shared: Arc<Shared>,
    engine: Engine,
    channels: usize,
    sample_rate: f32,
    /// How far bypass has faded in (0..1), and the step per sample (20 ms).
    bypassed: f32,
    fade: f32,
    #[cfg(feature = "demo")]
    demo_t: u64,
}

impl Default for AliasFilter {
    fn default() -> Self {
        Self {
            params: Arc::new(AliasFilterParams::default()),
            shared: Arc::new(Shared::default()),
            engine: Engine::new(48_000.),
            channels: 2,
            sample_rate: 48_000.,
            bypassed: 0.,
            fade: 1. / (0.02 * 48_000.),
            #[cfg(feature = "demo")]
            demo_t: 0,
        }
    }
}

impl AliasFilter {
    /// Whether a knob is still on its way to where it was put.
    fn moving(&self) -> bool {
        let p = &self.params;
        [&p.ceiling, &p.reso, &p.wide, &p.mix, &p.floor_oct, &p.output].iter().any(|p| p.smoothed.is_smoothing())
    }
    fn controls(&self) -> Controls {
        let p = &self.params;
        Controls {
            ceiling: to_hz(p.ceiling.smoothed.next()),
            reso: p.reso.smoothed.next() / 100.,
            wide: p.wide.smoothed.next() / 100.,
            mix: p.mix.smoothed.next() / 100.,
            floor: p.floor.value(),
            floor_oct: p.floor_oct.smoothed.next(),
        }
    }
}

impl Plugin for AliasFilter {
    const NAME: &'static str = "ALIAS FILTER";
    const VENDOR: &'static str = "SpaceKidLabs";
    const URL: &'static str = "https://spacekidlabs.com";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout { main_input_channels: NonZeroU32::new(2), main_output_channels: NonZeroU32::new(2), ..AudioIOLayout::const_default() },
        AudioIOLayout { main_input_channels: NonZeroU32::new(1), main_output_channels: NonZeroU32::new(2), ..AudioIOLayout::const_default() },
        AudioIOLayout { main_input_channels: NonZeroU32::new(1), main_output_channels: NonZeroU32::new(1), ..AudioIOLayout::const_default() },
    ];

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create(self.params.clone(), self.shared.clone())
    }

    fn initialize(&mut self, layout: &AudioIOLayout, buffer_config: &BufferConfig, context: &mut impl InitContext<Self>) -> bool {
        self.channels = layout.main_input_channels.map(|c| c.get() as usize).unwrap_or(2).min(2);
        self.sample_rate = buffer_config.sample_rate;
        self.engine = Engine::new(buffer_config.sample_rate);
        self.engine.settle(&self.controls());
        context.set_latency_samples(Engine::latency_for(buffer_config.sample_rate) as u32);
        self.shared.sample_rate.store(buffer_config.sample_rate.to_bits(), Relaxed);
        self.shared.stereo.store(self.channels == 2, Relaxed);
        self.fade = 1. / (0.02 * buffer_config.sample_rate);
        self.bypassed = if self.params.bypass.value() { 1. } else { 0. };
        true
    }

    fn reset(&mut self) {
        self.engine.reset();
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, _context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let n = self.channels;
        let bypass = if self.params.bypass.value() { 1. } else { 0. };
        let mut w = self.shared.written.load(Relaxed);
        // Knobs that stand still are read once per block.
        let mut moving = self.moving();
        let mut c = self.controls();
        let mut gain = util::db_to_gain(self.params.output.smoothed.next());
        let mut first = true;
        for mut frame in buffer.iter_samples() {
            if moving && !first {
                c = self.controls();
                gain = util::db_to_gain(self.params.output.smoothed.next());
                moving = self.moving();
            }
            first = false;
            let mut x = [0f32; 2];
            for (i, s) in frame.iter_mut().enumerate().take(2) {
                x[i] = *s;
            }
            if n == 1 {
                x[1] = x[0];
            }
            #[cfg(feature = "demo")]
            {
                // A chord with bright overtones, so the window has something to show.
                let t = self.demo_t as f32 / self.sample_rate;
                self.demo_t += 1;
                let v: f32 = [98f32, 146.8, 233.1].iter().map(|f| (1..60).map(|k| f * k as f32).take_while(|h| *h < 15_000.).map(|h| (std::f32::consts::TAU * (h * t).fract()).sin() * (98. / h).powf(0.75)).sum::<f32>()).sum();
                x = [v * 0.12; 2];
            }
            self.shared.input[w as usize % SCOPE].store((0.5 * (x[0] + x[1])).to_bits(), Relaxed);
            w += 1;
            let wet = self.engine.process_at(x, n, &c, gain);
            // Output (inside the engine, before its safety limit) sets the processed sound's level; bypass fades over 20 ms to the dry sound, in
            // time with the wet one, at its own level.
            self.bypassed += (bypass - self.bypassed).clamp(-self.fade, self.fade);
            let b = self.bypassed;
            for (i, s) in frame.iter_mut().enumerate().take(2) {
                *s = wet[i] * (1. - b) + self.engine.dry(i.min(n - 1)) * b;
            }
        }
        self.shared.written.store(w, Relaxed);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for AliasFilter {
    const CLAP_ID: &'static str = "com.spacekidlabs.aliasfilter";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("A moving digital ceiling: highs fold back down below it");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Filter, ClapFeature::Distortion, ClapFeature::Stereo, ClapFeature::Mono];
}

impl Vst3Plugin for AliasFilter {
    const VST3_CLASS_ID: [u8; 16] = *b"SpKLAliasFilter1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Filter, Vst3SubCategory::Distortion];
}

nih_export_clap!(AliasFilter);
nih_export_vst3!(AliasFilter);

// AU through clap-wrapper; scripts/bundle-au.py makes the .component.
#[cfg(target_os = "macos")]
clap_wrapper::export_auv2!();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequencies_read_and_type_back() {
        for v in [100., 600., 2_400., 20_000.] {
            assert!((parse_hz(&hz(v)).unwrap() / v - 1.).abs() < 0.01);
            assert!((to_hz(to_oct(v)) / v - 1.).abs() < 1e-3);
        }
        assert_eq!((hz(2_400.).as_str(), hz(600.).as_str()), ("2.40 kHz", "600 Hz"));
        assert_eq!((parse_hz("2.4k"), parse_hz("2400 Hz"), parse_hz("x")), (Some(2_400.), Some(2_400.), None));
        // Knobs open where the ear test and the mockup put them: static, Wide at zero.
        let p = AliasFilterParams::default();
        assert_eq!((p.wide.value(), p.reso.value(), p.mix.value(), p.floor.value(), p.output.value()), (0., 0., 100., false, 0.));
        let o = |v: f32| p.output.normalized_value_to_string(p.output.preview_normalized(v), true);
        assert_eq!((o(-24.), o(0.), o(3.5)), ("-24.0 dB".into(), "0.0 dB".into(), "+3.5 dB".to_string()));
        assert_eq!(p.output.string_to_normalized_value("-6 dB").map(|v| p.output.preview_plain(v)), Some(-6.));
    }
}
