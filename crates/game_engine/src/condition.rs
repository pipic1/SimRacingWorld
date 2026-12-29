//! État d'usage de la voiture : pneus, freins, système hybride et carburant.
//!
//! Modèles à un nœud thermique, volontairement simples, mais alimentés par les efforts
//! réels de [`crate::vehicle`] : ce que montre le tableau de bord agit sur la conduite.

use std::f32::consts::TAU;

/// Capacité thermique d'un pneu (J/K).
const TYRE_HEAT: f32 = 5_200.0;
/// Part de la puissance de glissement absorbée par la gomme, le reste va au sol.
const TYRE_SHARE: f32 = 0.45;
/// Pertes par hystérésis au roulement, en fraction de charge × vitesse.
const HYSTERESIS: f32 = 0.0075;
/// Énergie de glissement (J) qui use entièrement un pneu.
const TYRE_LIFE: f32 = 14.0e6;
/// Plage de température où la gomme donne son plein.
pub const TYRE_WINDOW: [f32; 2] = [60.0, 105.0];

/// Capacité thermique d'un disque (J/K), avant puis arrière.
const DISC_HEAT: [f32; 2] = [4_200.0, 3_000.0];
/// Au-delà, le frein perd de son mordant (°C).
pub const BRAKE_FADE: f32 = 600.0;

/// Énergie utilisable de la batterie (J) : douze secondes à pleine puissance.
const BATTERY: f32 = 1.2e6;
const BOOST_POWER: f32 = 100_000.0;
pub const BURST: f32 = 3.0;
const BOOST_TORQUE: f32 = 1_600.0;
const REGEN_POWER: f32 = 60_000.0;
const REGEN_SHARE: f32 = 0.5;

pub const TANK: f32 = 45.0;
/// Litres par joule mécanique : 270 g/kWh, 0,75 kg/L.
const LITRES_PER_JOULE: f32 = 0.27 / 0.75 / 3.6e6;
const IDLE_LITRES: f32 = 1.2 / 3_600.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tyre {
    /// °C.
    pub temp: f32,
    /// 0 = neuf, 1 = à la corde.
    pub wear: f32,
}

impl Tyre {
    /// Facteur d'adhérence : léger, une gomme froide ou usée reste pilotable.
    pub fn grip(&self) -> f32 {
        let cold = ((TYRE_WINDOW[0] - self.temp) / 60.0).clamp(0.0, 1.0);
        let hot = ((self.temp - TYRE_WINDOW[1]) / 60.0).clamp(0.0, 1.0);
        (1.0 - 0.07 * cold - 0.12 * hot) * (1.0 - 0.10 * self.wear)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boost {
    Ready,
    Active,
    /// Charge insuffisante pour une impulsion complète.
    Charging,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    /// Température de l'air (°C).
    pub air: f32,
    /// Même ordre que [`crate::vehicle::Vehicle::wheels`].
    pub tyres: [Tyre; 4],
    /// Température des disques (°C).
    pub brakes: [f32; 4],
    /// Charge de 0 à 1.
    pub battery: f32,
    /// Puissance électrique (W) : positive en poussée, négative en récupération.
    pub electric: f32,
    /// Litres.
    pub fuel: f32,
    burst: f32,
}

impl Default for Condition {
    fn default() -> Self {
        Self {
            air: 15.0,
            // Pneus chauffés par la liaison jusqu'au départ.
            tyres: [Tyre { temp: 55.0, wear: 0.0 }; 4],
            brakes: [90.0; 4],
            battery: 0.8,
            electric: 0.0,
            fuel: 0.9 * TANK,
            burst: 0.0,
        }
    }
}

impl Condition {
    pub fn is_finite(&self) -> bool {
        self.tyres.iter().all(|t| t.temp.is_finite() && t.wear.is_finite())
            && self.brakes.iter().all(|t| t.is_finite())
            && self.battery.is_finite()
            && self.fuel.is_finite()
    }

    pub fn boost(&self) -> Boost {
        if self.burst > 0.0 {
            Boost::Active
        } else if self.battery >= BOOST_POWER * BURST / BATTERY {
            Boost::Ready
        } else {
            Boost::Charging
        }
    }

    /// Couple électrique total aux roues. `wanted` : bouton pressé.
    pub fn deploy(&mut self, wanted: bool, able: bool, throttle: f32, spin: f32, dt: f32) -> f32 {
        if wanted && able && throttle > 0.1 && self.boost() == Boost::Ready {
            self.burst = BURST;
        }
        self.electric = 0.0;
        // Lever le pied coupe l'impulsion et garde le reste de la charge.
        if throttle < 0.1 || self.battery <= 0.0 {
            self.burst = 0.0;
        }
        if self.burst <= 0.0 || !able {
            return 0.0;
        }
        self.burst -= dt;
        let torque = (BOOST_POWER / spin.max(1.0)).min(BOOST_TORQUE) * throttle;
        self.electric = torque * spin.max(0.0);
        self.battery = (self.battery - self.electric * dt / BATTERY).max(0.0);
        torque
    }

    /// Freinage : récupère une part de l'énergie, chauffe les disques du reste.
    /// `power` : puissance de freinage par roue (W).
    pub fn brake(&mut self, power: [f32; 4], speed: f32, dt: f32) {
        let total: f32 = power.iter().sum();
        let mut left = 1.0;
        if total > 500.0 && self.battery < 1.0 {
            let regen = (total * REGEN_SHARE).min(REGEN_POWER);
            left = 1.0 - regen / total;
            self.electric = -regen;
            self.battery = (self.battery + 0.85 * regen * dt / BATTERY).min(1.0);
        }
        for (i, temp) in self.brakes.iter_mut().enumerate() {
            let cooling = (9.0 + 1.5 * speed) * (*temp - self.air);
            *temp += (power[i] * left - cooling) / DISC_HEAT[i / 2] * dt;
        }
    }

    pub fn brake_fade(&self, i: usize) -> f32 {
        1.0 - 0.30 * ((self.brakes[i] - BRAKE_FADE) / 300.0).clamp(0.0, 1.0)
    }

    /// `slip` : puissance dissipée par glissement (W) ; `rolling` : charge × vitesse.
    pub fn tyre(&mut self, i: usize, slip: f32, rolling: f32, speed: f32, dt: f32) {
        let tyre = &mut self.tyres[i];
        let heat = TYRE_SHARE * slip + HYSTERESIS * rolling;
        let cooling = (7.0 + 0.9 * speed) * (tyre.temp - self.air);
        tyre.temp += (heat - cooling) / TYRE_HEAT * dt;
        tyre.wear = (tyre.wear + slip * dt / TYRE_LIFE).min(1.0);
    }

    pub fn burn(&mut self, torque: f32, rpm: f32, dt: f32) {
        let power = torque.max(0.0) * rpm * TAU / 60.0;
        self.fuel = (self.fuel - (power * LITRES_PER_JOULE + IDLE_LITRES) * dt).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_drains_then_braking_recharges() {
        let mut c = Condition { battery: 0.5, ..Default::default() };
        let dt = 1.0 / 240.0;
        assert!(c.deploy(true, true, 1.0, 80.0, dt) > 1_000.0);
        assert_eq!(c.boost(), Boost::Active);
        for _ in 0..(4.0 / dt) as usize {
            c.deploy(false, true, 1.0, 80.0, dt);
        }
        assert!((c.battery - 0.25).abs() < 0.01, "{}", c.battery);
        c.battery = 0.2;
        assert_eq!(c.boost(), Boost::Charging);
        assert_eq!(c.deploy(true, true, 1.0, 80.0, dt), 0.0);
        for _ in 0..(3.0 / dt) as usize {
            c.brake([50_000.0, 50_000.0, 30_000.0, 30_000.0], 25.0, dt);
        }
        assert!(c.battery > 0.3 && c.brakes[0] > 90.0, "{c:?}");
        assert_eq!(c.boost(), Boost::Ready);
    }

    #[test]
    fn tyres_warm_with_slip_and_cool_to_air() {
        let mut c = Condition::default();
        for _ in 0..60_000 {
            c.tyre(0, 2_000.0, 3_000.0 * 25.0, 25.0, 0.01);
            c.tyre(1, 0.0, 0.0, 25.0, 0.01);
        }
        assert!((60.0..110.0).contains(&c.tyres[0].temp), "{:?}", c.tyres[0]);
        assert!((c.tyres[1].temp - c.air).abs() < 1.0);
        assert!(c.tyres[0].wear > 0.05 && c.tyres[1].wear == 0.0);
        assert!(c.tyres[0].grip() < Tyre { temp: 80.0, wear: 0.0 }.grip());
    }
}
