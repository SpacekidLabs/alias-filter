//! Every factory preset through a 24-bit WAV, with levels and speed:
//!   cargo run --release --example render -- in.wav out_dir
//! `sweep` as a third argument instead makes the ear test's move: 6 kHz → 200 Hz → 6 kHz.
use std::time::Instant;

fn read(path: &str) -> (Vec<[f32; 2]>, u32) {
    let b = std::fs::read(path).expect("read");
    let ch = u16::from_le_bytes(b[22..24].try_into().unwrap()) as usize;
    let sr = u32::from_le_bytes(b[24..28].try_into().unwrap());
    let bits = u16::from_le_bytes(b[34..36].try_into().unwrap());
    assert_eq!(bits, 24);
    let mut i = 12;
    while &b[i..i + 4] != b"data" {
        i += 8 + u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
    }
    let n = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
    let data = &b[i + 8..(i + 8 + n).min(b.len())];
    let s: Vec<f32> = data.chunks_exact(3).map(|c| (((c[2] as i8 as i32) << 16) | ((c[1] as i32) << 8) | c[0] as i32) as f32 / 8_388_608.).collect();
    (s.chunks_exact(ch).map(|f| [f[0], f[ch - 1]]).collect(), sr)
}

fn write(path: &str, x: &[[f32; 2]], sr: u32) {
    let mut out = Vec::new();
    let n = (x.len() * 6) as u32;
    out.extend(b"RIFF");
    out.extend((36 + n).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(sr.to_le_bytes());
    out.extend((sr * 6).to_le_bytes());
    out.extend(6u16.to_le_bytes());
    out.extend(24u16.to_le_bytes());
    out.extend(b"data");
    out.extend(n.to_le_bytes());
    for f in x {
        for v in f {
            let s = (v.clamp(-1., 1.) * 8_388_607.) as i32;
            out.extend(&s.to_le_bytes()[..3]);
        }
    }
    std::fs::write(path, out).expect("write");
}

use alias_filter::ceiling::{Controls, Engine};
use alias_filter::presets::{controls, FACTORY};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (x, sr) = read(&args[1]);
    std::fs::create_dir_all(&args[2]).unwrap();
    let sweep = args.get(3).is_some_and(|a| a == "sweep");
    let rms = |v: &[[f32; 2]]| (v.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / (2 * v.len()) as f32).sqrt();
    for (k, q) in FACTORY.iter().enumerate() {
        let c = controls(q);
        let mut e = Engine::new(sr as f32);
        e.settle(&c);
        let t = Instant::now();
        let n = x.len() as f32;
        let y: Vec<[f32; 2]> = x
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let up = (2. * i as f32 / n - 1.).abs();
                e.process(s, 2, &if sweep { Controls { ceiling: 200. * 30f32.powf(up), ..c } } else { c })
            })
            .collect();
        let secs = t.elapsed().as_secs_f32();
        let peak = y.iter().fold(0f32, |a, f| a.max(f[0].abs()).max(f[1].abs()));
        println!("{:02} {:18} peak {:4.2}  {:+5.1} dB vs dry  {:.2}% of real time", k + 1, q.name, peak, 20. * (rms(&y) / rms(&x)).log10(), 100. * secs / (n / sr as f32));
        write(&format!("{}/{:02} {}.wav", args[2], k + 1, q.name), &y, sr);
    }
}
