//! Synthèse audio procédurale temps réel (moteur, turbo, pneus, gravier, vent, chocs).
//!
//! Aucun fichier audio externe : un seul thread dédié alimente la sortie système
//! (`winmm` sous Windows, `libpulse-simple.so.0` chargé dynamiquement sous Linux,
//! `aaudio` sous Android). En cas d'absence de périphérique audio, le thread se
//! termine discrètement sans affecter le jeu.

use crate::menu::Paused;
use crate::settings::Settings;
use crate::stage::{Frozen, Stage, Tick};
use crate::vehicle::MAX_RPM;
use bevy::prelude::*;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use track_core::SurfaceType;

pub const SAMPLE_RATE: u32 = 44_100;
const CHUNK_FRAMES: usize = 512;

/// Active ou coupe le son (`M` ou menu pause).
#[derive(Resource, Default, Clone, Copy)]
pub struct AudioMute(pub bool);

#[derive(Resource)]
struct AudioHandle {
    state: Arc<Mutex<SynthFrame>>,
    stop: Arc<AtomicBool>,
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct AudioPlugin {
    pub enabled: bool,
}

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AudioMute>();
        if !self.enabled {
            return;
        }
        let state = Arc::new(Mutex::new(SynthFrame::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (state_bg, stop_bg) = (Arc::clone(&state), Arc::clone(&stop));
        if let Err(e) =
            std::thread::Builder::new().name("audio".into()).spawn(move || run(state_bg, stop_bg))
        {
            warn!("thread audio non lancé : {e}");
            return;
        }
        app.insert_resource(AudioHandle { state, stop })
            .add_systems(Update, sync.in_set(Tick::Show).run_if(resource_exists::<Stage>));
    }
}

#[allow(clippy::too_many_arguments)]
fn sync(
    stage: Res<Stage>,
    frozen: Res<Frozen>,
    paused: Res<Paused>,
    intro: Res<crate::intro::Intro>,
    mute: Res<AudioMute>,
    settings: Res<Settings>,
    openness: Option<Res<crate::openness::OpennessField>>,
    handle: Res<AudioHandle>,
    mut last_impact: Local<f32>,
) {
    let car = &stage.car;
    if car.impact < *last_impact {
        *last_impact = 0.0;
    }
    let impact_delta = (car.impact - *last_impact).max(0.0);
    if impact_delta > 0.0 {
        *last_impact = car.impact;
    }
    let (mut asphalt_slip, mut loose_slip, mut loose_roll) = (0.0f32, 0.0f32, 0.0f32);
    let speed = car.vel.length();
    for w in &car.wheels {
        if !w.grounded {
            continue;
        }
        match w.surface {
            SurfaceType::Asphalt => asphalt_slip = asphalt_slip.max((w.slip_speed - 2.0).max(0.0)),
            s => {
                let weight = match s {
                    SurfaceType::Gravel => 1.0,
                    SurfaceType::Dirt => 0.85,
                    SurfaceType::Grass => 0.55,
                    SurfaceType::Asphalt => 0.0,
                };
                loose_slip = loose_slip.max((w.slip_speed - 1.0).max(0.0) * weight);
                loose_roll += 0.25 * weight;
            }
        }
    }
    loose_roll *= (speed / 28.0).clamp(0.0, 1.0);
    // Fermeture acoustique d'après la carte `openness` (sec en plaine, réverbéré en forêt/falaise).
    let open = openness.map_or(1.0, |f| f.sample(car.pos.x, car.pos.z));
    let enclosure = ((1.0 - open) / 0.72).clamp(0.0, 1.0);
    if let Ok(mut frame) = handle.state.lock() {
        frame.rpm = car.rpm;
        frame.throttle = stage.controls.throttle;
        frame.gear = car.gear;
        frame.speed = speed;
        frame.asphalt_slip = asphalt_slip;
        frame.loose_slip = loose_slip;
        frame.loose_roll = loose_roll;
        frame.impact += impact_delta;
        frame.reverb = enclosure;
        frame.engine_gain = settings.master * settings.engine;
        frame.effects_gain = settings.master * settings.effects;
        frame.active = !frozen.0 && !paused.0 && !mute.0 && !intro.is_overview();
    }
}

/// Instantané des paramètres de conduite transmis au thread audio.
#[derive(Debug, Clone, Copy)]
pub struct SynthFrame {
    pub rpm: f32,
    pub throttle: f32,
    pub gear: i8,
    pub speed: f32,
    pub asphalt_slip: f32,
    pub loose_slip: f32,
    pub loose_roll: f32,
    /// Cumul d'impacts à consommer par le thread audio.
    pub impact: f32,
    /// Fermeture acoustique (0 = plaine sèche, 1 = forêt dense / falaise réverbérée).
    pub reverb: f32,
    pub active: bool,
    /// Volumes, de 0 à 1.
    pub engine_gain: f32,
    pub effects_gain: f32,
}

impl Default for SynthFrame {
    fn default() -> Self {
        Self {
            rpm: 0.0,
            throttle: 0.0,
            gear: 0,
            speed: 0.0,
            asphalt_slip: 0.0,
            loose_slip: 0.0,
            loose_roll: 0.0,
            impact: 0.0,
            reverb: 0.0,
            active: false,
            engine_gain: 1.0,
            effects_gain: 1.0,
        }
    }
}

/// Synthétiseur pur Rust, sans allocation en cours de lecture.
pub struct Synth {
    rpm: f32,
    throttle: f32,
    prev_throttle: f32,
    speed: f32,
    asphalt_slip: f32,
    loose_slip: f32,
    loose_roll: f32,
    gain: f32,
    engine_gain: f32,
    effects_gain: f32,
    prev_gear: i8,
    phase: f32,
    turbo_env: f32,
    turbo_phase: f32,
    impact_env: f32,
    impact_phase: f32,
    rng: u32,
    // Filtres à 1 pôle et résonateurs.
    lp_engine: f32,
    lp_wind: f32,
    lp_rumble: f32,
    hp_prev_in: f32,
    hp_prev_out: f32,
    bp_low: f32,
    bp_band: f32,
    grain_env: f32,
    limiter_phase: f32,
    // Réverbération légère en boucle fixe (zéro allocation sur le thread audio).
    reverb: f32,
    delay_a: Box<[f32]>,
    delay_b: Box<[f32]>,
    idx_a: usize,
    idx_b: usize,
    lp_rev_a: f32,
    lp_rev_b: f32,
}

impl Default for Synth {
    fn default() -> Self {
        Self {
            rpm: 1_000.0,
            throttle: 0.0,
            prev_throttle: 0.0,
            speed: 0.0,
            asphalt_slip: 0.0,
            loose_slip: 0.0,
            loose_roll: 0.0,
            gain: 0.0,
            engine_gain: 1.0,
            effects_gain: 1.0,
            prev_gear: 1,
            phase: 0.0,
            turbo_env: 0.0,
            turbo_phase: 0.0,
            impact_env: 0.0,
            impact_phase: 0.0,
            rng: 0x1357_9BDF,
            lp_engine: 0.0,
            lp_wind: 0.0,
            lp_rumble: 0.0,
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            bp_low: 0.0,
            bp_band: 0.0,
            grain_env: 0.0,
            limiter_phase: 0.0,
            reverb: 0.0,
            delay_a: vec![0.0; 2205].into_boxed_slice(), // ~50 ms à 44.1 kHz
            delay_b: vec![0.0; 3528].into_boxed_slice(), // ~80 ms à 44.1 kHz
            idx_a: 0,
            idx_b: 0,
            lp_rev_a: 0.0,
            lp_rev_b: 0.0,
        }
    }
}

impl Synth {
    fn noise(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    /// Génère un bloc stéréo entrelacé (`out.len()` pair).
    pub fn render(&mut self, target: &SynthFrame, out: &mut [i16]) {
        let dt = 1.0 / SAMPLE_RATE as f32;
        if target.impact > 0.0 {
            self.impact_env = self.impact_env.max((target.impact / 10.0).clamp(0.25, 1.0));
        }
        let lift = self.prev_throttle > 0.55 && target.throttle < 0.25 && target.rpm > 3_400.0;
        let shift = target.gear != self.prev_gear && self.prev_gear > 0 && target.rpm > 3_000.0;
        if lift || shift {
            self.turbo_env = self.turbo_env.max(0.75);
        }
        self.prev_throttle = target.throttle;
        self.prev_gear = target.gear;

        for pair in out.as_chunks_mut::<2>().0 {
            // Lissage anti-clics.
            let k = 0.0025;
            self.rpm += (target.rpm.clamp(600.0, MAX_RPM + 200.0) - self.rpm) * k;
            self.throttle += (target.throttle.clamp(0.0, 1.0) - self.throttle) * k;
            self.speed += (target.speed.clamp(0.0, 90.0) - self.speed) * k;
            self.asphalt_slip += (target.asphalt_slip.clamp(0.0, 30.0) - self.asphalt_slip) * 0.004;
            self.loose_slip += (target.loose_slip.clamp(0.0, 30.0) - self.loose_slip) * 0.004;
            self.loose_roll += (target.loose_roll.clamp(0.0, 1.0) - self.loose_roll) * 0.004;
            let want_gain = if target.active { 1.0 } else { 0.0 };
            self.gain += (want_gain - self.gain) * 0.0012;
            self.engine_gain += (target.engine_gain - self.engine_gain) * 0.0012;
            self.effects_gain += (target.effects_gain - self.effects_gain) * 0.0012;
            self.reverb += (target.reverb.clamp(0.0, 1.0) - self.reverb) * 0.0008;

            let n = self.noise();

            // Moteur 4 cylindres rallye : fondamental + demi-harmonique rugueux + harmoniques.
            let f0 = self.rpm / 30.0;
            self.phase = (self.phase + f0 * dt).rem_euclid(2.0);
            let p = self.phase * TAU;
            let raw_eng = 0.42 * (p * 0.5).sin()
                + 0.55 * p.sin()
                + 0.30 * (2.0 * p).sin()
                + 0.16 * (3.0 * p + 0.4).sin()
                + 0.08 * n * (0.3 + 0.7 * self.throttle);
            let drive = 1.15 + 1.85 * self.throttle;
            let mut eng = (raw_eng * drive).tanh();
            // Rupteur.
            if self.rpm > MAX_RPM - 140.0 {
                self.limiter_phase = (self.limiter_phase + 22.0 * dt).rem_euclid(1.0);
                if self.limiter_phase < 0.42 {
                    eng *= 0.18;
                }
            }
            self.lp_engine += (eng - self.lp_engine) * (0.12 + 0.25 * self.throttle);
            let eng_amp = 0.16 + 0.18 * self.throttle + 0.10 * (self.rpm / MAX_RPM);
            let engine_out = self.lp_engine * eng_amp;

            // Décharge turbo (« flut-ut-ut »).
            let mut turbo_out = 0.0;
            if self.turbo_env > 0.002 {
                self.turbo_phase = (self.turbo_phase + 38.0 * dt).rem_euclid(1.0);
                let flutter = 0.45 + 0.55 * (self.turbo_phase * TAU).sin().max(0.0);
                turbo_out = n * self.turbo_env * flutter * 0.09;
                self.turbo_env *= (-5.5 * dt).exp();
            }

            // Crissement pneus sur asphalte (filtre passe-bande résonant).
            let squeal_amt = (self.asphalt_slip / 10.0).clamp(0.0, 1.0);
            let sq_freq = 880.0 + 380.0 * squeal_amt;
            let f = 2.0 * (std::f32::consts::PI * sq_freq / SAMPLE_RATE as f32).sin();
            let q = 0.11;
            self.bp_low += f * self.bp_band;
            let bp_high = n - self.bp_low - q * self.bp_band;
            self.bp_band += f * bp_high;
            let squeal_out = self.bp_band * squeal_amt * 0.09;

            // Gravier / terre / herbe : grondement sourd + projection aiguë + gravillons.
            let loose = (self.loose_roll + self.loose_slip / 9.0).clamp(0.0, 1.5);
            self.lp_rumble += (n - self.lp_rumble) * 0.025;
            let hp = 0.72 * (self.hp_prev_out + n - self.hp_prev_in);
            self.hp_prev_in = n;
            self.hp_prev_out = hp;
            if loose > 0.2 && n.abs() > 0.996 {
                self.grain_env = self.grain_env.max(loose * 0.25);
            }
            self.grain_env *= (-65.0 * dt).exp();
            let gravel_out =
                (self.lp_rumble * 0.26 + hp * 0.08) * loose + n * self.grain_env * 0.18;

            // Vent.
            self.lp_wind += (n - self.lp_wind) * 0.055;
            let wind_amt = (self.speed / 50.0).powi(2).clamp(0.0, 1.0);
            let wind_out = self.lp_wind * wind_amt * 0.22;

            // Choc.
            let mut impact_out = 0.0;
            if self.impact_env > 0.002 {
                self.impact_phase = (self.impact_phase + 92.0 * dt).rem_euclid(1.0);
                let thud = (self.impact_phase * TAU).sin() + 0.55 * self.lp_rumble;
                impact_out = thud * self.impact_env * 0.45;
                self.impact_env *= (-9.5 * dt).exp();
            }

            let dry = (engine_out + turbo_out) * self.engine_gain
                + (squeal_out + gravel_out + wind_out + impact_out) * self.effects_gain;
            // Réflexions précoces stéréo modulées par la carte `openness` (forêt / falaises).
            let da = self.delay_a[self.idx_a];
            let db = self.delay_b[self.idx_b];
            self.lp_rev_a += (da - self.lp_rev_a) * 0.32;
            self.lp_rev_b += (db - self.lp_rev_b) * 0.24;
            let fb = 0.22 + 0.32 * self.reverb;
            self.delay_a[self.idx_a] = dry + self.lp_rev_a * fb;
            self.delay_b[self.idx_b] = dry + self.lp_rev_b * fb;
            self.idx_a = (self.idx_a + 1) % self.delay_a.len();
            self.idx_b = (self.idx_b + 1) % self.delay_b.len();
            let wet = 0.03 + 0.26 * self.reverb;
            let mono_l = ((dry + self.lp_rev_a * wet) * self.gain * 0.85).tanh();
            let mono_r = ((dry + self.lp_rev_b * wet) * self.gain * 0.85).tanh();
            pair[0] = (mono_l * 32_760.0) as i16;
            pair[1] = (mono_r * 32_760.0) as i16;
        }
    }
}

fn pull(state: &Mutex<SynthFrame>) -> SynthFrame {
    let Ok(mut frame) = state.lock() else { return SynthFrame::default() };
    let copy = *frame;
    frame.impact = 0.0;
    copy
}

#[cfg(target_os = "windows")]
fn run(state: Arc<Mutex<SynthFrame>>, stop: Arc<AtomicBool>) {
    use std::ffi::c_void;
    const BUFFERS: usize = 4;
    const SAMPLES: usize = CHUNK_FRAMES * 2;
    const WAVE_MAPPER: u32 = u32::MAX;
    const WHDR_DONE: u32 = 1;

    #[repr(C)]
    struct WaveFormatEx {
        w_format_tag: u16,
        n_channels: u16,
        n_samples_per_sec: u32,
        n_avg_bytes_per_sec: u32,
        n_block_align: u16,
        w_bits_per_sample: u16,
        cb_size: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct WaveHdr {
        lp_data: *mut u8,
        dw_buffer_length: u32,
        dw_bytes_recorded: u32,
        dw_user: usize,
        dw_flags: u32,
        dw_loops: u32,
        lp_next: *mut WaveHdr,
        reserved: usize,
    }

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn waveOutOpen(
            phwo: *mut *mut c_void,
            u_device_id: u32,
            pwfx: *const WaveFormatEx,
            dw_callback: usize,
            dw_instance: usize,
            fdw_open: u32,
        ) -> u32;
        fn waveOutPrepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveOutWrite(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveOutUnprepareHeader(hwo: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
        fn waveOutReset(hwo: *mut c_void) -> u32;
        fn waveOutClose(hwo: *mut c_void) -> u32;
    }

    let fmt = WaveFormatEx {
        w_format_tag: 1,
        n_channels: 2,
        n_samples_per_sec: SAMPLE_RATE,
        n_avg_bytes_per_sec: SAMPLE_RATE * 4,
        n_block_align: 4,
        w_bits_per_sample: 16,
        cb_size: 0,
    };
    let mut handle: *mut c_void = std::ptr::null_mut();
    // SAFETY : `fmt` et `handle` sont valides pour l'appel synchrone sans callback.
    let rc = unsafe { waveOutOpen(&mut handle, WAVE_MAPPER, &fmt, 0, 0, 0) };
    if rc != 0 || handle.is_null() {
        warn!("audio Windows indisponible (code {rc})");
        return;
    }

    let mut bufs: Vec<Box<[i16; SAMPLES]>> =
        (0..BUFFERS).map(|_| Box::new([0i16; SAMPLES])).collect();
    let empty_hdr = WaveHdr {
        lp_data: std::ptr::null_mut(),
        dw_buffer_length: 0,
        dw_bytes_recorded: 0,
        dw_user: 0,
        dw_flags: 0,
        dw_loops: 0,
        lp_next: std::ptr::null_mut(),
        reserved: 0,
    };
    let mut hdrs = Box::new([empty_hdr; BUFFERS]);
    let hdr_size = size_of::<WaveHdr>() as u32;
    let mut synth = Synth::default();
    for i in 0..BUFFERS {
        let frame = pull(&state);
        synth.render(&frame, bufs[i].as_mut_slice());
        hdrs[i].lp_data = bufs[i].as_mut_ptr().cast();
        hdrs[i].dw_buffer_length = (SAMPLES * 2) as u32;
        // SAFETY : les tampons `bufs[i]` et `hdrs[i]` restent figés sur le tas.
        unsafe {
            waveOutPrepareHeader(handle, &mut hdrs[i], hdr_size);
            waveOutWrite(handle, &mut hdrs[i], hdr_size);
        }
    }

    let mut cursor = 0;
    while !stop.load(Ordering::Relaxed) {
        if hdrs[cursor].dw_flags & WHDR_DONE == 0 {
            std::thread::sleep(std::time::Duration::from_millis(4));
            continue;
        }
        let frame = pull(&state);
        synth.render(&frame, bufs[cursor].as_mut_slice());
        // SAFETY : `WHDR_DONE` garantit que winmm ne lit plus ce tampon.
        unsafe {
            waveOutWrite(handle, &mut hdrs[cursor], hdr_size);
        }
        cursor = (cursor + 1) % BUFFERS;
    }

    // SAFETY : `waveOutReset` termine tous les tampons en cours avant libération.
    unsafe {
        waveOutReset(handle);
        for hdr in hdrs.iter_mut() {
            waveOutUnprepareHeader(handle, hdr, hdr_size);
        }
        waveOutClose(handle);
    }
}

#[cfg(target_os = "linux")]
fn run(state: Arc<Mutex<SynthFrame>>, stop: Arc<AtomicBool>) {
    use std::ffi::{CStr, c_char, c_int, c_void};

    #[repr(C)]
    struct PaSampleSpec {
        format: c_int,
        rate: u32,
        channels: u8,
    }

    type PaNew = unsafe extern "C" fn(
        server: *const c_char,
        name: *const c_char,
        dir: c_int,
        dev: *const c_char,
        stream_name: *const c_char,
        ss: *const PaSampleSpec,
        map: *const c_void,
        attr: *const c_void,
        error: *mut c_int,
    ) -> *mut c_void;
    type PaWrite = unsafe extern "C" fn(
        s: *mut c_void,
        data: *const c_void,
        bytes: usize,
        error: *mut c_int,
    ) -> c_int;
    type PaFree = unsafe extern "C" fn(s: *mut c_void);

    // SAFETY : chargement optionnel de la bibliothèque système PulseAudio / PipeWire.
    let lib = match unsafe { libloading::Library::new("libpulse-simple.so.0") } {
        Ok(l) => l,
        Err(e) => {
            warn!("audio Linux indisponible (libpulse-simple absente : {e})");
            return;
        }
    };
    let (pa_new, pa_write, pa_free) = unsafe {
        let Ok(pa_new) = lib.get::<PaNew>(b"pa_simple_new\0") else { return };
        let Ok(pa_write) = lib.get::<PaWrite>(b"pa_simple_write\0") else { return };
        let Ok(pa_free) = lib.get::<PaFree>(b"pa_simple_free\0") else { return };
        (*pa_new, *pa_write, *pa_free)
    };
    let ss = PaSampleSpec { format: 3, rate: SAMPLE_RATE, channels: 2 };
    let app: &CStr = c"SimRacingWorld";
    let stream_name: &CStr = c"rally";
    let mut err: c_int = 0;
    let conn = unsafe {
        pa_new(
            std::ptr::null(),
            app.as_ptr(),
            1,
            std::ptr::null(),
            stream_name.as_ptr(),
            &ss,
            std::ptr::null(),
            std::ptr::null(),
            &mut err,
        )
    };
    if conn.is_null() {
        warn!("audio Linux : échec d'ouverture PulseAudio ({err})");
        return;
    }
    let mut synth = Synth::default();
    let mut buf = [0i16; CHUNK_FRAMES * 2];
    while !stop.load(Ordering::Relaxed) {
        let frame = pull(&state);
        synth.render(&frame, &mut buf);
        let bytes = size_of_val(&buf);
        if unsafe { pa_write(conn, buf.as_ptr().cast(), bytes, &mut err) } < 0 {
            break;
        }
    }
    unsafe { pa_free(conn) };
}

#[cfg(target_os = "android")]
fn run(state: Arc<Mutex<SynthFrame>>, stop: Arc<AtomicBool>) {
    use std::ffi::c_void;

    #[link(name = "aaudio")]
    unsafe extern "C" {
        fn AAudio_createStreamBuilder(builder: *mut *mut c_void) -> i32;
        fn AAudioStreamBuilder_setFormat(builder: *mut c_void, format: i32);
        fn AAudioStreamBuilder_setChannelCount(builder: *mut c_void, count: i32);
        fn AAudioStreamBuilder_setSampleRate(builder: *mut c_void, rate: i32);
        fn AAudioStreamBuilder_setDirection(builder: *mut c_void, direction: i32);
        fn AAudioStreamBuilder_setPerformanceMode(builder: *mut c_void, mode: i32);
        fn AAudioStreamBuilder_openStream(builder: *mut c_void, stream: *mut *mut c_void) -> i32;
        fn AAudioStreamBuilder_delete(builder: *mut c_void) -> i32;
        fn AAudioStream_requestStart(stream: *mut c_void) -> i32;
        fn AAudioStream_write(
            stream: *mut c_void,
            buffer: *const c_void,
            num_frames: i32,
            timeout_nanos: i64,
        ) -> i32;
        fn AAudioStream_requestStop(stream: *mut c_void) -> i32;
        fn AAudioStream_close(stream: *mut c_void) -> i32;
    }

    let mut builder: *mut c_void = std::ptr::null_mut();
    let mut stream: *mut c_void = std::ptr::null_mut();
    unsafe {
        if AAudio_createStreamBuilder(&mut builder) != 0 || builder.is_null() {
            warn!("audio Android : création du flux impossible");
            return;
        }
        AAudioStreamBuilder_setDirection(builder, 0);
        AAudioStreamBuilder_setFormat(builder, 1);
        AAudioStreamBuilder_setChannelCount(builder, 2);
        AAudioStreamBuilder_setSampleRate(builder, SAMPLE_RATE as i32);
        AAudioStreamBuilder_setPerformanceMode(builder, 12);
        let rc = AAudioStreamBuilder_openStream(builder, &mut stream);
        AAudioStreamBuilder_delete(builder);
        if rc != 0 || stream.is_null() {
            warn!("audio Android : ouverture AAudio refusée ({rc})");
            return;
        }
        if AAudioStream_requestStart(stream) != 0 {
            AAudioStream_close(stream);
            return;
        }
    }
    let mut synth = Synth::default();
    let mut buf = [0i16; CHUNK_FRAMES * 2];
    while !stop.load(Ordering::Relaxed) {
        let frame = pull(&state);
        synth.render(&frame, &mut buf);
        let written = unsafe {
            AAudioStream_write(stream, buf.as_ptr().cast(), CHUNK_FRAMES as i32, 100_000_000)
        };
        if written < 0 {
            break;
        }
    }
    unsafe {
        AAudioStream_requestStop(stream);
        AAudioStream_close(stream);
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
fn run(_state: Arc<Mutex<SynthFrame>>, _stop: Arc<AtomicBool>) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(buf: &[i16]) -> f32 {
        let sum: f64 = buf.iter().map(|&s| (s as f64 / 32_768.0).powi(2)).sum();
        (sum / buf.len() as f64).sqrt() as f32
    }

    #[test]
    fn synth_produces_clean_signal_and_fades_when_inactive() {
        let mut s = Synth::default();
        let mut buf = vec![0i16; 4096];

        let idle = SynthFrame { rpm: 1_000.0, gear: 1, active: true, ..default() };
        for _ in 0..20 {
            s.render(&idle, &mut buf);
        }
        let idle_rms = rms(&buf);
        assert!(idle_rms > 0.01 && idle_rms < 0.85, "ralenti {idle_rms}");

        let wot = SynthFrame {
            rpm: 6_500.0,
            throttle: 1.0,
            gear: 3,
            speed: 35.0,
            asphalt_slip: 8.0,
            loose_roll: 0.7,
            loose_slip: 5.0,
            impact: 4.0,
            active: true,
            ..default()
        };
        for _ in 0..20 {
            s.render(&wot, &mut buf);
        }
        let wot_rms = rms(&buf);
        assert!(wot_rms > idle_rms, "{wot_rms} <= {idle_rms}");
        assert!(buf.iter().all(|&v| v.unsigned_abs() < 32_767));

        let off = SynthFrame { active: false, ..wot };
        for _ in 0..60 {
            s.render(&off, &mut buf);
        }
        assert!(rms(&buf) < 0.002, "son résiduel {}", rms(&buf));
    }
}
