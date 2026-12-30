//! Dynamique d'une compacte de rallye à quatre roues motrices, sans dépendance au moteur.
//!
//! Châssis rigide à six degrés de liberté, suspensions par requête de hauteur de sol,
//! pneus à déflexion transitoire et glissement combiné. Repère du châssis : avant = −Z,
//! droite = +X, haut = +Y ; l'origine est le centre de gravité.

use crate::collision::{ColliderGrid, closest_core};
use crate::condition::Condition;
use crate::dents::Dent;
use glam::{Mat3, Quat, Vec2, Vec3, vec3};
use track_core::SurfaceType;
use world_gen::{Collider, GroundHit, World};

pub const STEP: f32 = 1.0 / 240.0;
const GRAVITY: f32 = 9.81;

pub const MASS: f32 = 1230.0;
/// Inerties principales : tangage (X), lacet (Y), roulis (Z).
const INERTIA: Vec3 = Vec3::new(1650.0, 1800.0, 520.0);
pub const WHEEL_RADIUS: f32 = 0.32;
pub const HALF_TRACK: f32 = 0.78;
pub const AXLE_FRONT: f32 = 1.24;
pub const AXLE_REAR: f32 = 1.30;
pub const WHEELBASE: f32 = AXLE_FRONT + AXLE_REAR;
const WHEEL_INERTIA: f32 = 1.3;
const ENGINE_INERTIA: f32 = 0.07;

/// Hauteur de l'ancrage de suspension par rapport au centre de gravité.
const MOUNT_Y: f32 = 0.10;
/// Longueur de suspension détendue, de l'ancrage au centre de la roue.
const REST_LENGTH: f32 = 0.35;
pub const TRAVEL: f32 = 0.22;
const SPRING: [f32; 2] = [39_000.0, 36_000.0];
const DAMPER_BUMP: f32 = 3_400.0;
const DAMPER_REBOUND: f32 = 4_300.0;
const ANTI_ROLL: [f32; 2] = [9_000.0, 14_000.0];
const BUMP_STOP: f32 = 180_000.0;

/// Longueur de relaxation du pneu.
const RELAXATION: f32 = 0.30;
const BASE_GRIP: f32 = 1.18;
const NOMINAL_LOAD: f32 = MASS * GRAVITY / 4.0;

const GEARS: [f32; 6] = [3.10, 2.20, 1.68, 1.33, 1.08, 0.90];
const REVERSE: f32 = 2.9;
const FINAL_DRIVE: f32 = 4.0;
const DRIVELINE_EFFICIENCY: f32 = 0.88;
pub const IDLE_RPM: f32 = 1_000.0;
pub const MAX_RPM: f32 = 7_200.0;
const SHIFT_TIME: f32 = 0.11;
/// Part du couple envoyée aux roues avant.
const FRONT_SPLIT: f32 = 0.45;
/// Couple moteur (N·m) à pleine charge, tous les 1000 tr/min à partir de 0.
const TORQUE: [f32; 9] = [90.0, 170.0, 290.0, 405.0, 435.0, 415.0, 360.0, 285.0, 120.0];

const BRAKE_TORQUE: [f32; 2] = [2_300.0, 1_450.0];
const HANDBRAKE_TORQUE: f32 = 3_200.0;

const DRAG_AREA: f32 = 0.78;
const LIFT_AREA: [f32; 2] = [0.32, 0.55];
const AIR_DENSITY: f32 = 1.15;

/// Rayon et positions longitudinales des disques de collision de la carrosserie.
const HULL_RADIUS: f32 = 0.86;
const HULL_Z: [f32; 3] = [-1.15, 0.0, 1.15];

/// Sol sous le véhicule.
pub trait Terrain {
    fn ground(&self, x: f32, z: f32) -> GroundHit;
}

impl Terrain for World {
    fn ground(&self, x: f32, z: f32) -> GroundHit {
        World::ground(self, x, z)
    }
}

/// Commandes du pilote.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Controls {
    /// 0 à 1.
    pub throttle: f32,
    /// 0 à 1 ; enclenche la marche arrière une fois à l'arrêt.
    pub brake: f32,
    /// −1 (gauche) à 1 (droite).
    pub steer: f32,
    pub handbrake: bool,
    /// Boîte manuelle : seuls `shift_up` et `shift_down` changent de rapport.
    pub manual: bool,
    /// Impulsions, à lever pour un seul appel de [`Vehicle::advance`].
    pub shift_up: bool,
    pub shift_down: bool,
    /// Impulsion : déclenche une poussée électrique.
    pub boost: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wheel {
    /// Vitesse de rotation (rad/s), positive en marche avant.
    pub spin: f32,
    /// Angle de rotation cumulé, pour l'affichage.
    pub angle: f32,
    /// Distance entre l'ancrage et le centre de la roue.
    pub length: f32,
    pub load: f32,
    pub grounded: bool,
    pub surface: SurfaceType,
    pub contact: Vec3,
    /// Vitesse de glissement de la gomme sur le sol (m/s).
    pub slip_speed: f32,
    /// Déflexion longitudinale et latérale de la gomme (m).
    deflection: Vec2,
}

impl Default for Wheel {
    fn default() -> Self {
        Self {
            spin: 0.0,
            angle: 0.0,
            length: REST_LENGTH,
            load: 0.0,
            grounded: false,
            surface: SurfaceType::Asphalt,
            contact: Vec3::ZERO,
            slip_speed: 0.0,
            deflection: Vec2::ZERO,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vehicle {
    pub pos: Vec3,
    pub rot: Quat,
    pub vel: Vec3,
    /// Vitesse angulaire en repère monde.
    pub ang_vel: Vec3,
    /// Avant gauche, avant droite, arrière gauche, arrière droite.
    pub wheels: [Wheel; 4],
    /// Angle de braquage appliqué (rad), positif à droite.
    pub steer_angle: f32,
    /// −1 = marche arrière, 1 à 6 sinon.
    pub gear: i8,
    pub rpm: f32,
    /// Plus forte vitesse d'impact rigide depuis l'apparition (m/s).
    pub impact: f32,
    /// Tôle enfoncée depuis l'apparition.
    pub dents: Vec<Dent>,
    /// Pneus, freins, batterie, carburant.
    pub condition: Condition,
    boost: f32,
    shift_timer: f32,
    /// Délai minimal entre deux passages automatiques.
    shift_hold: f32,
    reverse_timer: f32,
    accumulator: f32,
}

/// Ancrage de suspension d'une roue dans le repère du châssis.
pub fn wheel_mount(i: usize) -> Vec3 {
    let x = if i.is_multiple_of(2) { -HALF_TRACK } else { HALF_TRACK };
    let z = if i < 2 { -AXLE_FRONT } else { AXLE_REAR };
    Vec3::new(x, MOUNT_Y, z)
}

struct TyreCurve {
    /// Glissements longitudinal et latéral au pic d'adhérence.
    peak: Vec2,
    /// Facteur de forme : proche de 1, l'adhérence se maintient après le pic.
    shape: f32,
}

fn tyre_curve(surface: SurfaceType) -> TyreCurve {
    let (x, y, shape) = match surface {
        SurfaceType::Asphalt => (0.10, 0.14, 1.36),
        SurfaceType::Gravel => (0.17, 0.22, 1.12),
        SurfaceType::Dirt => (0.17, 0.23, 1.14),
        SurfaceType::Grass => (0.15, 0.21, 1.20),
    };
    TyreCurve { peak: Vec2::new(x, y), shape }
}

/// Courbe de Pacejka simplifiée, normalisée : vaut 1 pour `s = 1`.
fn magic(s: f32, shape: f32) -> f32 {
    let stiffness = (std::f32::consts::FRAC_PI_2 / shape).tan();
    (shape * (stiffness * s).atan()).sin()
}

/// Braquage maximal selon la vitesse : juste au-delà du besoin à la limite d'adhérence.
pub fn max_steer(speed: f32) -> f32 {
    let needed = (WHEELBASE * 1.25 * GRAVITY / speed.max(1.0).powi(2)).atan();
    (needed + 0.11).min(0.60)
}

impl Vehicle {
    /// Pose la voiture au point donné, orientée selon un cap depuis le nord (horaire).
    pub fn spawn(terrain: &dyn Terrain, x: f32, z: f32, heading: f32) -> Self {
        let hit = terrain.ground(x, z);
        let n = Vec3::from(hit.normal).normalize_or(Vec3::Y);
        let rot = Quat::from_rotation_arc(Vec3::Y, n) * Quat::from_rotation_y(-heading);
        let sag = NOMINAL_LOAD / (0.5 * (SPRING[0] + SPRING[1]));
        let height = WHEEL_RADIUS + REST_LENGTH - sag - MOUNT_Y;
        Self {
            pos: Vec3::new(x, hit.height, z) + n * height,
            rot,
            vel: Vec3::ZERO,
            ang_vel: Vec3::ZERO,
            wheels: [Wheel { length: REST_LENGTH - sag, ..Default::default() }; 4],
            steer_angle: 0.0,
            gear: 1,
            rpm: IDLE_RPM,
            impact: 0.0,
            dents: Vec::new(),
            condition: Condition::default(),
            boost: 0.0,
            shift_timer: 0.0,
            shift_hold: 0.0,
            reverse_timer: 0.0,
            accumulator: 0.0,
        }
    }

    /// Pression du turbo, de 0 à 1.
    pub fn turbo(&self) -> f32 {
        self.boost
    }

    /// Enfoncement d'une suspension, de 0 (détendue) à 1 (en butée).
    pub fn compression(&self, i: usize) -> f32 {
        ((REST_LENGTH - self.wheels[i].length) / TRAVEL).clamp(0.0, 1.0)
    }

    /// Adhérence disponible sous les roues, 1 = pneu neuf à température sur asphalte.
    pub fn grip(&self) -> f32 {
        let one = |i: usize| self.wheels[i].surface.grip() * self.condition.tyres[i].grip();
        (0..4).map(one).sum::<f32>() / 4.0
    }

    pub fn forward(&self) -> Vec3 {
        self.rot * Vec3::NEG_Z
    }

    /// Vitesse dans l'axe de la voiture (m/s), négative en marche arrière.
    pub fn forward_speed(&self) -> f32 {
        self.vel.dot(self.forward())
    }

    /// Position prolongée jusqu'à l'instant affiché, entre deux sous-pas.
    pub fn visual_pos(&self) -> Vec3 {
        self.pos + self.vel * self.accumulator
    }

    /// Dérive : angle entre l'axe de la voiture et sa trajectoire, positif si elle
    /// glisse vers la droite.
    pub fn drift_angle(&self) -> f32 {
        let fwd = self.forward_speed();
        if fwd < 3.0 { 0.0 } else { self.vel.dot(self.rot * Vec3::X).atan2(fwd) }
    }

    /// Avance la simulation de `dt` secondes par sous-pas fixes. Le reliquat est gardé
    /// pour l'appel suivant ; un très long gel est tronqué au lieu d'être rattrapé.
    #[cfg(test)]
    pub fn advance(
        &mut self,
        dt: f32,
        controls: &Controls,
        terrain: &dyn Terrain,
        obstacles: &ColliderGrid,
    ) {
        let mut near = Vec::new();
        self.advance_with_buf(dt, controls, terrain, obstacles, &mut near);
    }

    /// Variante sans allocation tas utilisant un tampon réutilisable d'obstacles proches.
    pub fn advance_with_buf(
        &mut self,
        dt: f32,
        controls: &Controls,
        terrain: &dyn Terrain,
        obstacles: &ColliderGrid,
        near: &mut Vec<world_gen::Collider>,
    ) {
        if !dt.is_finite() {
            return;
        }
        self.manual_shift(controls);
        self.accumulator = (self.accumulator + dt.max(0.0)).min(0.1);
        obstacles.near(self.pos.x, self.pos.z, 3.0 + self.vel.length() * 0.1, near);
        while self.accumulator >= STEP {
            self.accumulator -= STEP;
            let before = self.clone();
            self.step(controls, terrain, near);
            if !self.is_finite() {
                // Dernier état sain, à l'arrêt : préférable à une voiture perdue.
                *self = Self { vel: Vec3::ZERO, ang_vel: Vec3::ZERO, ..before };
                self.wheels = [Wheel::default(); 4];
                self.boost = 0.0;
                self.accumulator = 0.0;
                return;
            }
        }
    }

    fn is_finite(&self) -> bool {
        self.pos.is_finite()
            && self.rot.is_finite()
            && self.vel.is_finite()
            && self.ang_vel.is_finite()
            && self.rpm.is_finite()
            && self.condition.is_finite()
            && self.wheels.iter().all(|w| w.spin.is_finite() && w.deflection.is_finite())
    }

    fn step(&mut self, input: &Controls, terrain: &dyn Terrain, near: &[Collider]) {
        let dt = STEP;
        let (throttle, brake) = self.pedals(input);
        self.steer(input);

        let pos = self.pos;
        let mut force = Vec3::NEG_Y * MASS * GRAVITY;
        let mut torque = Vec3::ZERO;
        let mut push = |f: Vec3, at: Vec3| {
            force += f;
            torque += (at - pos).cross(f);
        };

        let up = self.rot * Vec3::Y;
        let fwd = self.forward();
        let speed = self.vel.length();
        push(-0.5 * AIR_DENSITY * DRAG_AREA * speed * self.vel, pos);
        for (area, z) in LIFT_AREA.into_iter().zip([-AXLE_FRONT, AXLE_REAR]) {
            let lift = 0.5 * AIR_DENSITY * area * self.forward_speed().powi(2);
            push(-up * lift, pos + self.rot * Vec3::new(0.0, 0.0, z));
        }

        // Suspensions.
        let mut hits = [(Vec3::Y, 0.0f32); 4];
        for (i, wheel) in self.wheels.iter_mut().enumerate() {
            let mount = pos + self.rot * wheel_mount(i);
            let hub = mount - up * wheel.length;
            let hit = terrain.ground(hub.x, hub.z);
            let n = Vec3::from(hit.normal).normalize_or(Vec3::Y);
            let facing = up.dot(n);
            let gap = (mount - Vec3::new(hub.x, hit.height, hub.z)).dot(n);
            // Distance ancrage-sol le long de l'axe de suspension.
            let reach = if facing > 0.25 { gap / facing } else { f32::INFINITY };
            let length = reach - WHEEL_RADIUS;
            wheel.surface = hit.surface;
            wheel.grounded = length < REST_LENGTH;
            wheel.length = length.clamp(REST_LENGTH - TRAVEL, REST_LENGTH);
            wheel.contact = mount - up * (wheel.length + WHEEL_RADIUS);
            hits[i] = (n, (REST_LENGTH - length).clamp(0.0, TRAVEL + 0.15));
        }
        for (i, wheel) in self.wheels.iter_mut().enumerate() {
            let axle = i / 2;
            let (n, squash) = hits[i];
            let v = self.vel + self.ang_vel.cross(wheel.contact - pos);
            let rate = -v.dot(n);
            let damper = if rate > 0.0 { DAMPER_BUMP } else { DAMPER_REBOUND };
            let load = SPRING[axle] * squash
                + ANTI_ROLL[axle] * (squash - hits[i ^ 1].1)
                + BUMP_STOP * (squash - TRAVEL).max(0.0)
                + damper * rate.clamp(-3.0, 3.0);
            wheel.load = if wheel.grounded { load.clamp(0.0, 8.0 * NOMINAL_LOAD) } else { 0.0 };
        }

        // Moteur et transmission.
        let clutch = if self.shift_timer > 0.0 || input.handbrake { 0.0 } else { 1.0 };
        let ratio = self.ratio();
        let mut drive = self.engine(throttle, clutch, ratio, input);
        let mean = self.wheels.iter().map(|w| w.spin).sum::<f32>() / 4.0;
        let able = clutch > 0.0 && self.gear > 0;
        drive += self.condition.deploy(input.boost, able, throttle, mean, dt);
        let mut wheel_torque: [f32; 4] = std::array::from_fn(|i| {
            0.5 * drive * if i < 2 { FRONT_SPLIT } else { 1.0 - FRONT_SPLIT }
        });
        let spins = self.wheels.map(|w| w.spin);
        for (l, r) in [(0, 1), (2, 3)] {
            let lock = lock_torque(spins[l] - spins[r], 70.0 + 0.16 * drive.abs());
            wheel_torque[l] -= lock;
            wheel_torque[r] += lock;
        }
        if !input.handbrake {
            let delta = 0.5 * (spins[0] + spins[1] - spins[2] - spins[3]);
            let lock = 0.5 * lock_torque(delta, 120.0 + 0.2 * drive.abs());
            for (i, t) in wheel_torque.iter_mut().enumerate() {
                *t -= if i < 2 { lock } else { -lock };
            }
        }
        let inertia = WHEEL_INERTIA + clutch * ENGINE_INERTIA * ratio * ratio / 4.0;

        // Pneus.
        let mut braking = [0.0f32; 4];
        for (i, wheel) in self.wheels.iter_mut().enumerate() {
            let mut resist = brake * BRAKE_TORQUE[i / 2] * self.condition.brake_fade(i);
            if input.handbrake && i >= 2 {
                resist += HANDBRAKE_TORQUE;
            }
            braking[i] = resist * wheel.spin.abs();
            let mut spin = wheel.spin + wheel_torque[i] / inertia * dt;
            if wheel.grounded {
                let n = hits[i].0;
                let heading =
                    if i < 2 { Quat::from_axis_angle(up, -self.steer_angle) * fwd } else { fwd };
                let along = (heading - n * heading.dot(n)).normalize_or(fwd);
                let side = along.cross(n);
                let v = self.vel + self.ang_vel.cross(wheel.contact - pos);
                let hold = self.condition.tyres[i].grip();
                let grip = tyre_force(wheel, Vec2::new(v.dot(along), v.dot(side)), hold, dt);
                let slip = grip.length() * wheel.slip_speed;
                self.condition.tyre(i, slip, wheel.load * v.length(), speed, dt);
                spin -= grip.x * WHEEL_RADIUS / inertia * dt;
                resist += wheel.surface.rolling_resistance() * wheel.load * WHEEL_RADIUS;
                push(n * wheel.load + along * grip.x + side * grip.y, wheel.contact);
            } else {
                wheel.deflection = Vec2::ZERO;
                wheel.slip_speed = 0.0;
                self.condition.tyre(i, 0.0, 0.0, speed, dt);
            }
            let drop = resist / inertia * dt;
            wheel.spin = if spin.abs() <= drop { 0.0 } else { spin - drop.copysign(spin) };
            wheel.angle = (wheel.angle + wheel.spin * dt) % std::f32::consts::TAU;
        }

        self.condition.brake(braking, speed, dt);

        // Carrosserie contre le sol (talonnage, tonneaux).
        for corner in 0..8 {
            let s = |bit: usize| if corner & bit == 0 { -1.0 } else { 1.0 };
            let local = if corner & 4 != 0 {
                Vec3::new(0.62 * s(1), 0.92, 0.25 + 0.75 * s(2))
            } else {
                Vec3::new(0.82 * s(1), -0.26, 1.92 * s(2))
            };
            let p = pos + self.rot * local;
            let hit = terrain.ground(p.x, p.z);
            let depth = (hit.height - p.y).min(0.5);
            if depth > 0.0 {
                let n = Vec3::from(hit.normal).normalize_or(Vec3::Y);
                let v = self.vel + self.ang_vel.cross(p - pos);
                let press = (90_000.0 * depth - 7_000.0 * v.dot(n)).clamp(0.0, 60_000.0);
                let slide = v - n * v.dot(n);
                let friction = -slide * (0.45 * press / slide.length().max(1.0));
                push(n * press + friction, p);
            }
        }

        // Léger amortissement du lacet : la voiture reste pilotable au clavier.
        torque -= up * self.ang_vel.dot(up) * 900.0 * (speed / 15.0).min(1.0);

        self.vel += force / MASS * dt;
        let to_body = self.rot.inverse();
        let w = to_body * self.ang_vel;
        let w = w + (to_body * torque - w.cross(INERTIA * w)) / INERTIA * dt;
        self.ang_vel = (self.rot * w).clamp_length_max(12.0);
        self.vel = self.vel.clamp_length_max(110.0);

        self.collide(near);
        self.pos += self.vel * dt;
        self.rot = (Quat::from_scaled_axis(self.ang_vel * dt) * self.rot).normalize();
    }

    /// Traduit les pédales selon le sens de marche.
    fn pedals(&mut self, input: &Controls) -> (f32, f32) {
        let (gas, brake) = (input.throttle.clamp(0.0, 1.0), input.brake.clamp(0.0, 1.0));
        if input.manual {
            return (gas, brake);
        }
        let v = self.forward_speed();
        if self.gear > 0 {
            let wants_back = brake > 0.1 && gas < 0.05 && v < 0.6;
            self.reverse_timer = if wants_back { self.reverse_timer + STEP } else { 0.0 };
            if self.reverse_timer > 0.25 {
                self.gear = -1;
                self.reverse_timer = 0.0;
            }
            return (gas, brake);
        }
        if gas > 0.05 && v > -1.0 {
            self.gear = 1;
            return (gas, 0.0);
        }
        // En marche arrière, frein = accélérateur et réciproquement.
        (brake, gas)
    }

    fn steer(&mut self, input: &Controls) {
        let speed = self.vel.length();
        // Contre-braquage assisté : les roues avant suivent en partie la trajectoire.
        let assist = 0.55 * self.drift_angle().clamp(-0.6, 0.6);
        let target = (input.steer.clamp(-1.0, 1.0) * max_steer(speed) + assist).clamp(-0.62, 0.62);
        // Retour au centre plus vif que le braquage ; tout ralentit avec la vitesse.
        let returning = target.abs() < self.steer_angle.abs();
        let rate = (if returning { 4.2 } else { 2.8 }) / (1.0 + speed * 0.018);
        self.steer_angle += (target - self.steer_angle).clamp(-rate * STEP, rate * STEP);
    }

    fn ratio(&self) -> f32 {
        FINAL_DRIVE * if self.gear < 0 { -REVERSE } else { GEARS[gear_index(self.gear)] }
    }

    fn manual_shift(&mut self, input: &Controls) {
        if !input.manual || self.shift_timer > 0.0 {
            return;
        }
        let wanted = match self.gear + input.shift_up as i8 - input.shift_down as i8 {
            0 if input.shift_up => 1,
            0 => -1,
            g => g.clamp(-1, GEARS.len() as i8),
        };
        let reversal = (wanted < 0) != (self.gear < 0);
        if wanted != self.gear && (!reversal || self.forward_speed().abs() < 3.0) {
            self.gear = wanted;
            self.shift_timer = SHIFT_TIME;
        }
    }

    /// Met à jour le régime et la boîte ; renvoie le couple total aux roues.
    fn engine(&mut self, throttle: f32, clutch: f32, ratio: f32, input: &Controls) -> f32 {
        let dt = STEP;
        self.shift_timer -= dt;
        self.shift_hold -= dt;
        let mean = self.wheels.iter().map(|w| w.spin).sum::<f32>() / 4.0;
        let to_rpm = 60.0 / std::f32::consts::TAU;
        let wheel_rpm = (mean * ratio * to_rpm).max(0.0);
        let target = if input.handbrake {
            IDLE_RPM + 4_500.0 * throttle
        } else if clutch > 0.0 && self.gear.abs() == 1 {
            // Embrayage patinant au démarrage : le moteur tient son régime de décollage.
            wheel_rpm.max(IDLE_RPM + 2_900.0 * throttle)
        } else {
            wheel_rpm.max(IDLE_RPM)
        };
        self.rpm += (target.min(MAX_RPM * 1.08) - self.rpm) * (1.0 - (-30.0 * dt).exp());

        let boost_target = throttle * ((self.rpm - 1_500.0) / 1_800.0).clamp(0.0, 1.0);
        let lag = if boost_target > self.boost { 4.0 } else { 7.0 };
        self.boost += (boost_target - self.boost) * (1.0 - (-lag * dt).exp());

        if !input.manual && self.gear > 0 && self.shift_timer <= 0.0 && self.shift_hold <= 0.0 {
            // La vitesse réelle évite de monter les rapports sur du patinage.
            let ground = self.forward_speed().max(0.0) / WHEEL_RADIUS * to_rpm * FINAL_DRIVE;
            let i = gear_index(self.gear);
            let up_at = if throttle > 0.6 { 6_500.0 } else { 4_600.0 };
            let down_to = if throttle > 0.6 || input.brake > 0.2 { 5_300.0 } else { 3_000.0 };
            let change = if i + 1 < GEARS.len() && ground * GEARS[i] > up_at {
                1
            } else if i > 0 && ground * GEARS[i - 1] < down_to {
                -1
            } else {
                0
            };
            if change != 0 {
                self.gear += change;
                self.shift_timer = SHIFT_TIME;
                self.shift_hold = if change > 0 { 0.35 } else { 0.15 };
            }
        }

        if clutch == 0.0 {
            self.condition.burn(0.0, self.rpm, dt);
            return 0.0;
        }
        let limiter = 1.0 - smoothstep((wheel_rpm - MAX_RPM + 200.0) / 250.0);
        let full = curve(&TORQUE, self.rpm / 1_000.0) * (0.55 + 0.45 * self.boost);
        let friction = 55.0 * (wheel_rpm / 6_000.0) * (1.0 - throttle);
        let combustion = if self.condition.fuel > 0.0 { full * throttle * limiter } else { 0.0 };
        self.condition.burn(combustion, self.rpm, dt);
        (combustion - friction) * ratio * DRIVELINE_EFFICIENCY
    }

    /// Chocs par impulsions, résolus dans le plan horizontal.
    fn collide(&mut self, near: &[Collider]) {
        for c in near {
            if self.pos.y - 0.35 > c.y[1] || self.pos.y + 0.9 < c.y[0] {
                continue;
            }
            for z in HULL_Z {
                let center = self.pos + self.rot * Vec3::new(0.0, 0.0, z);
                let (core, radius) = closest_core(&c.shape, center.x, center.z);
                let away = Vec3::new(center.x - core[0], 0.0, center.z - core[1]);
                let gap = away.length();
                let depth = HULL_RADIUS + radius - gap;
                if depth <= 0.0 {
                    continue;
                }
                if c.softness > 0.5 {
                    // Végétation : traînée croissante avec l'enfoncement.
                    let bite = (depth / HULL_RADIUS).min(1.0) * (1.6 - c.softness);
                    let drag = (-(2.2 + 0.12 * self.vel.length()) * bite * STEP).exp();
                    self.vel.x *= drag;
                    self.vel.z *= drag;
                    self.ang_vel.y *= drag;
                    continue;
                }
                let n = if gap > 1e-3 { away / gap } else { -self.vel };
                let n = Vec3::new(n.x, 0.0, n.z).normalize_or(Vec3::X);
                let arm = center - self.pos - n * (HULL_RADIUS - 0.5 * depth);
                let arm = Vec3::new(arm.x, 0.0, arm.z);
                self.pos += n * depth;
                let v = self.vel + self.ang_vel.cross(arm);
                let closing = -v.dot(n);
                if closing <= 0.0 {
                    continue;
                }
                self.impact = self.impact.max(closing);
                let inward = self.rot.inverse() * n;
                // Le contact se fait à la hauteur de l'obstacle, dans les limites de la caisse.
                let high = (c.y[1] - 0.15 - self.pos.y).clamp(-0.05, 0.30);
                let at = vec3(0.0, high, z) - inward * HULL_RADIUS;
                if let Some(dent) = Dent::from_impact(at, inward, closing) {
                    dent.add(&mut self.dents);
                }
                let bounce = if closing > 1.0 { 0.22 * (1.0 - c.softness) } else { 0.0 };
                let j = (1.0 + bounce) * closing / self.compliance(arm, n);
                self.apply_impulse(arm, n * j);
                let v = self.vel + self.ang_vel.cross(arm);
                let slide = Vec3::new(v.x, 0.0, v.z);
                let slide = slide - n * slide.dot(n);
                if let Some(t) = slide.try_normalize() {
                    let stop = slide.length() / self.compliance(arm, t);
                    self.apply_impulse(arm, -t * stop.min(0.3 * j));
                }
            }
        }
    }

    fn inverse_inertia(&self, v: Vec3) -> Vec3 {
        let r = Mat3::from_quat(self.rot);
        r * ((r.transpose() * v) / INERTIA)
    }

    /// Vitesse gagnée au point d'appui par unité d'impulsion dans la direction donnée.
    fn compliance(&self, arm: Vec3, dir: Vec3) -> f32 {
        1.0 / MASS + self.inverse_inertia(arm.cross(dir)).cross(arm).dot(dir)
    }

    fn apply_impulse(&mut self, arm: Vec3, impulse: Vec3) {
        self.vel += impulse / MASS;
        self.ang_vel += self.inverse_inertia(arm.cross(impulse));
    }
}

/// Force longitudinale et latérale du pneu. `v` : vitesse du point de contact ;
/// `hold` : état de la gomme.
fn tyre_force(wheel: &mut Wheel, v: Vec2, hold: f32, dt: f32) -> Vec2 {
    let curve = tyre_curve(wheel.surface);
    let rolling = wheel.spin * WHEEL_RADIUS;
    let slip = Vec2::new(rolling - v.x, -v.y);
    wheel.slip_speed = slip.length();
    // La gomme se déforme avec le glissement et se relâche en roulant : au repos,
    // ce ressort retient la voiture dans une pente sans dérive résiduelle.
    let travel = v.x.abs().max(rolling.abs());
    let relax = travel / RELAXATION;
    let decay = (-relax * dt).exp();
    let gain = if relax * dt > 1e-3 { (1.0 - decay) / relax } else { dt };
    let limit = 4.0 * RELAXATION * curve.peak.y;
    wheel.deflection = (wheel.deflection * decay + slip * gain).clamp_length_max(limit);
    let damping = 0.012 * (1.0 - travel / 4.0).max(0.0);
    let s = (wheel.deflection + slip * damping) / RELAXATION / curve.peak;
    let amount = s.length();
    if amount < 1e-6 {
        return Vec2::ZERO;
    }
    let sensitivity = (1.0 - 0.10 * (wheel.load / NOMINAL_LOAD - 1.0)).clamp(0.6, 1.1);
    let grip = BASE_GRIP * hold * wheel.surface.grip() * sensitivity * wheel.load;
    s / amount * grip * magic(amount, curve.shape)
}

/// Couple de blocage d'un différentiel, borné et opposé à l'écart de vitesse.
fn lock_torque(delta: f32, max: f32) -> f32 {
    (45.0 * delta).clamp(-max, max)
}

fn gear_index(gear: i8) -> usize {
    (gear.max(1) as usize - 1).min(GEARS.len() - 1)
}

fn curve(table: &[f32], x: f32) -> f32 {
    let x = x.clamp(0.0, (table.len() - 1) as f32);
    let i = (x as usize).min(table.len() - 2);
    table[i] + (table[i + 1] - table[i]) * (x - i as f32)
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autopilot::Autopilot;
    use world_gen::ColliderShape;

    struct Plane {
        surface: SurfaceType,
        slope: f32,
    }

    impl Terrain for Plane {
        fn ground(&self, _x: f32, z: f32) -> GroundHit {
            let n = Vec3::new(0.0, 1.0, self.slope).normalize();
            GroundHit { height: -z * self.slope, normal: n.into(), surface: self.surface }
        }
    }

    fn flat(surface: SurfaceType) -> Plane {
        Plane { surface, slope: 0.0 }
    }

    fn run(car: &mut Vehicle, ground: &Plane, input: Controls, seconds: f32) {
        let none = ColliderGrid::default();
        for _ in 0..(seconds * 60.0).round() as usize {
            car.advance(1.0 / 60.0, &input, ground, &none);
        }
    }

    fn at_speed(ground: &Plane, speed: f32) -> Vehicle {
        let mut car = Vehicle::spawn(ground, 0.0, 0.0, 0.0);
        car.vel = car.forward() * speed;
        car.wheels.iter_mut().for_each(|w| w.spin = speed / WHEEL_RADIUS);
        car.gear = 4;
        car
    }

    #[test]
    fn rests_still_on_flat_and_on_a_slope() {
        for slope in [0.0, 0.12] {
            let ground = Plane { surface: SurfaceType::Asphalt, slope };
            let mut car = Vehicle::spawn(&ground, 0.0, 0.0, 0.0);
            // Frein à main : au point mort, elle descendrait la pente, à juste titre.
            let hold = Controls { handbrake: true, ..Default::default() };
            run(&mut car, &ground, hold, 3.0);
            let p = car.pos;
            run(&mut car, &ground, hold, 5.0);
            assert!(car.pos.distance(p) < 0.02, "pente {slope} : {}", car.pos.distance(p));
            assert!(car.vel.length() < 0.01 && car.ang_vel.length() < 0.01);
            assert!((car.rot * Vec3::Y).y > 0.98);
            let load: f32 = car.wheels.iter().map(|w| w.load).sum();
            assert!((load / (MASS * GRAVITY) - 1.0).abs() < 0.05, "{load}");
        }
    }

    fn zero_to_hundred(surface: SurfaceType) -> f32 {
        let ground = flat(surface);
        let mut car = Vehicle::spawn(&ground, 0.0, 0.0, 0.0);
        let gas = Controls { throttle: 1.0, ..Default::default() };
        let mut t = 0.0;
        while car.forward_speed() < 100.0 / 3.6 && t < 60.0 {
            run(&mut car, &ground, gas, 0.05);
            t += 0.05;
        }
        assert!(car.pos.x.abs() < 1.0, "dévie de {}", car.pos.x);
        t
    }

    #[test]
    fn acceleration_is_plausible_per_surface() {
        let asphalt = zero_to_hundred(SurfaceType::Asphalt);
        let gravel = zero_to_hundred(SurfaceType::Gravel);
        let grass = zero_to_hundred(SurfaceType::Grass);
        println!("0-100 : asphalte {asphalt:.1} s, gravier {gravel:.1} s, herbe {grass:.1} s");
        assert!((3.5..5.8).contains(&asphalt), "{asphalt}");
        assert!(gravel > asphalt && gravel < 8.5, "{gravel}");
        assert!(grass > gravel && grass < 14.0, "{grass}");
    }

    #[test]
    fn braking_distance_grows_as_grip_drops() {
        let stop = |surface| {
            let ground = flat(surface);
            let mut car = at_speed(&ground, 100.0 / 3.6);
            let input = Controls { brake: 1.0, ..Default::default() };
            let mut t = 0.0;
            while car.forward_speed() > 0.7 && t < 20.0 {
                run(&mut car, &ground, input, 0.05);
                t += 0.05;
            }
            car.pos.z.abs()
        };
        let d = [SurfaceType::Asphalt, SurfaceType::Gravel, SurfaceType::Grass].map(stop);
        println!("freinage 100-0 : {d:?} m");
        assert!((32.0..48.0).contains(&d[0]), "{d:?}");
        assert!(d[0] < d[1] && d[1] < d[2] && d[2] < 110.0, "{d:?}");
    }

    #[test]
    fn handbrake_provokes_oversteer() {
        let ground = flat(SurfaceType::Gravel);
        let slide = |handbrake| {
            let mut car = at_speed(&ground, 18.0);
            run(&mut car, &ground, Controls { steer: 1.0, handbrake, ..Default::default() }, 0.9);
            // Glisse vers l'extérieur (gauche) d'un virage à droite.
            -car.drift_angle()
        };
        let (with, without) = (slide(true), slide(false));
        assert!(with > 0.35 && with > 2.0 * without.abs(), "{with} contre {without}");
    }

    #[test]
    fn steering_right_turns_right_and_stays_upright_at_speed() {
        let ground = flat(SurfaceType::Asphalt);
        let mut car = at_speed(&ground, 35.0);
        run(&mut car, &ground, Controls { steer: 1.0, throttle: 0.5, ..Default::default() }, 2.0);
        assert!(car.pos.x > 5.0, "{}", car.pos);
        assert!((car.rot * Vec3::Y).y > 0.95);
        assert!(car.drift_angle().abs() < 0.5, "tête-à-queue : {}", car.drift_angle());
    }

    #[test]
    fn rigid_wall_holds_at_150_kmh_but_hedge_only_slows() {
        let ground = flat(SurfaceType::Asphalt);
        let crash = |softness, angle: f32| {
            let wall = Collider {
                shape: ColliderShape::Capsule { a: [-80.0, -30.0], b: [80.0, -30.0], radius: 0.2 },
                y: [0.0, 1.2],
                softness,
            };
            let grid = ColliderGrid::new(&[wall]);
            let mut car = Vehicle::spawn(&ground, 0.0, 0.0, angle);
            car.vel = car.forward() * (150.0 / 3.6);
            for _ in 0..120 {
                car.advance(1.0 / 60.0, &Controls::default(), &ground, &grid);
                assert!(softness > 0.5 || car.pos.z > -30.0, "mur traversé : {}", car.pos);
            }
            car
        };
        for angle in [0.0, 0.5, 1.1] {
            let car = crash(0.0, angle);
            assert!((car.rot * Vec3::Y).y > 0.8);
        }
        let through = crash(0.9, 0.0);
        assert!(through.pos.z < -31.0 && through.vel.length() < 150.0 / 3.6);
    }

    #[test]
    fn brake_at_standstill_reverses_then_throttle_drives_forward() {
        let ground = flat(SurfaceType::Asphalt);
        let mut car = Vehicle::spawn(&ground, 0.0, 0.0, 0.0);
        run(&mut car, &ground, Controls { brake: 1.0, ..Default::default() }, 2.0);
        assert!(car.gear == -1 && car.forward_speed() < -2.0, "{}", car.forward_speed());
        run(&mut car, &ground, Controls { throttle: 1.0, ..Default::default() }, 3.0);
        assert!(car.gear > 0 && car.forward_speed() > 5.0, "{}", car.forward_speed());
    }

    #[test]
    fn invalid_ground_never_yields_nan() {
        struct Broken;
        impl Terrain for Broken {
            fn ground(&self, _: f32, _: f32) -> GroundHit {
                GroundHit { height: f32::NAN, normal: [f32::NAN; 3], surface: SurfaceType::Dirt }
            }
        }
        let mut car = Vehicle::spawn(&flat(SurfaceType::Dirt), 0.0, 0.0, 0.0);
        let none = ColliderGrid::default();
        for _ in 0..100 {
            let gas = Controls { throttle: 1.0, steer: 0.3, ..Default::default() };
            car.advance(1.0 / 60.0, &gas, &Broken, &none);
        }
        assert!(car.pos.is_finite() && car.rot.is_finite());
    }

    #[test]
    fn autopilot_completes_the_demo_on_the_road() {
        let world = world_gen::generate(&track_core::demo_project()).unwrap();
        let grid = ColliderGrid::new(&world.colliders);
        let m = world.markers.start;
        let mut car = Vehicle::spawn(&world, m.pos[0], m.pos[2], m.heading);
        let mut pilot = Autopilot::new(&world.line);
        let finish = world.finish_distance();
        let (mut t, mut worst) = (0.0, f32::NEG_INFINITY);
        loop {
            let input = pilot.drive(&car, &world.line, 1.0 / 60.0);
            car.advance(1.0 / 60.0, &input, &world, &grid);
            t += 1.0 / 60.0;
            let near = world.line.nearest(car.pos.x, car.pos.z, 30.0).expect("hors de la route");
            let half = 0.5 * world.line.sample_at(near.distance).width;
            // Flanc de la voiture, pas seulement son centre.
            worst = worst.max(near.lateral.abs() + 0.9 - half);
            assert!(worst < 0.0, "sorti de {worst:.2} m à {:.0} m", near.distance);
            assert!(t < 400.0, "bloqué à {:.0} m", near.distance);
            if near.distance >= finish - 1.0 {
                break;
            }
        }
        println!("démo bouclée en {t:.1} s, marge au bord {:.2} m", -worst);
        assert_eq!(car.impact, 0.0);
    }
}
