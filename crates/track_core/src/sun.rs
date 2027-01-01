//! Position du soleil et de la lune d'après le lieu, le jour et l'heure légale.

use crate::LatLon;

/// Jours écoulés au début de chaque mois d'une année ordinaire.
const MONTHS: [u16; 13] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334, 365];

/// Dernier dimanche de mars et d'octobre, à deux jours près selon l'année.
const SUMMER: std::ops::Range<u16> = 87..301;

/// `(mois 1-12, jour 1-31)` d'un jour de l'année compté depuis 0.
pub fn date_of(day: u16) -> (u16, u16) {
    let day = day.min(364);
    let month = MONTHS.iter().rposition(|m| *m <= day).unwrap_or(0);
    (month as u16 + 1, day - MONTHS[month] + 1)
}

/// Jour de l'année, compté depuis 0. Le 29 février compte comme le 28.
pub fn day_of(month: u16, day: u16) -> u16 {
    let m = (month.clamp(1, 12) - 1) as usize;
    (MONTHS[m] + day.clamp(1, 31) - 1).min(MONTHS[m + 1] - 1)
}

/// Décalage de l'heure légale sur le temps universel (h). Europe de l'Ouest et centrale : heure
/// de Paris, été compris. Ailleurs, le fuseau nautique, faute d'une carte des frontières.
pub fn utc_offset(place: LatLon, day: u16) -> f64 {
    let paris = (35.5..62.0).contains(&place.lat) && (-5.2..20.0).contains(&place.lon);
    if paris {
        1.0 + if SUMMER.contains(&day) { 1.0 } else { 0.0 }
    } else {
        (place.lon / 15.0).round()
    }
}

/// `(azimut depuis le nord, sens horaire ; hauteur)` du soleil en degrés, à un quart de degré
/// près. `minute` : heure légale, en minutes depuis minuit.
pub fn sun_angles_deg(place: LatLon, day: u16, minute: u16) -> (f32, f32) {
    let utc = minute as f64 / 60.0 - utc_offset(place, day);
    // Formules de Spencer, telles que la NOAA les publie.
    let g = std::f64::consts::TAU / 365.0 * (day as f64 + (utc - 12.0) / 24.0);
    let equation = 229.18
        * (0.000_075 + 0.001_868 * g.cos()
            - 0.032_077 * g.sin()
            - 0.014_615 * (2.0 * g).cos()
            - 0.040_849 * (2.0 * g).sin());
    let declination = 0.006_918 - 0.399_912 * g.cos() + 0.070_257 * g.sin()
        - 0.006_758 * (2.0 * g).cos()
        + 0.000_907 * (2.0 * g).sin()
        - 0.002_697 * (3.0 * g).cos()
        + 0.001_48 * (3.0 * g).sin();
    let solar = utc * 60.0 + equation + 4.0 * place.lon;
    horizontal(place.lat.to_radians(), declination, (solar / 4.0 - 180.0).to_radians())
}

/// Jour de l'année et minute, en heure légale du lieu, d'un instant donné en secondes depuis 1970.
pub fn local(place: LatLon, unix: u64) -> (u16, u16) {
    let at = |offset: f64| {
        let minutes = (unix as f64 / 60.0 + offset * 60.0).max(0.0) as i64;
        let (days, minute) = (minutes / 1440, (minutes % 1440) as u16);
        // Date civile, d'après Howard Hinnant : années comptées à partir du 1er mars.
        let z = days + 719_468;
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let m = (5 * doy + 2) / 153;
        let (day, month) = (doy - (153 * m + 2) / 5 + 1, if m < 10 { m + 3 } else { m - 9 });
        (day_of(month as u16, day as u16), minute)
    };
    let day = at(0.0).0;
    at(utc_offset(place, day))
}

/// Angle horaire et déclinaison ramenés à l'horizon du lieu.
fn horizontal(lat: f64, declination: f64, hour: f64) -> (f32, f32) {
    let up = lat.sin() * declination.sin() + lat.cos() * declination.cos() * hour.cos();
    let east = -declination.cos() * hour.sin();
    let north = declination.sin() * lat.cos() - declination.cos() * lat.sin() * hour.cos();
    let azimuth = east.atan2(north).to_degrees().rem_euclid(360.0);
    (azimuth as f32, up.clamp(-1.0, 1.0).asin().to_degrees() as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLERMONT: LatLon = LatLon::new(45.78, 3.08);
    const PARIS: LatLon = LatLon::new(48.857, 2.352);

    /// Première minute où le soleil passe (ou repasse) à -0,83°.
    fn crossing(place: LatLon, day: u16, rising: bool) -> u16 {
        let up = |m| sun_angles_deg(place, day, m).1 > -0.833;
        (1..1440).find(|m| up(*m) == rising && up(*m - 1) != rising).unwrap()
    }

    #[test]
    fn paris_sunrise_and_sunset_match_the_almanac() {
        // Éphémérides publiées, heure légale, à quelques minutes près.
        for (month, day, rise, set) in [
            (6, 21, 5 * 60 + 47, 21 * 60 + 58),
            (12, 21, 8 * 60 + 41, 16 * 60 + 56),
            (3, 20, 6 * 60 + 58, 19 * 60 + 5),
        ] {
            let d = day_of(month, day);
            assert!(crossing(PARIS, d, true).abs_diff(rise) <= 4, "{month} : lever");
            assert!(crossing(PARIS, d, false).abs_diff(set) <= 4, "{month} : coucher");
        }
    }

    #[test]
    fn the_sun_culminates_due_south_at_the_right_height() {
        for (day, expected) in [(171, 90.0 - 45.78 + 23.44), (354, 90.0 - 45.78 - 23.44)] {
            let noon = (0..1440)
                .map(|m| sun_angles_deg(CLERMONT, day, m))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            assert!((noon.1 - expected as f32).abs() < 0.3, "{noon:?}");
            assert!((noon.0 - 180.0).abs() < 1.0, "{noon:?}");
        }
        // Matin à l'est, soir à l'ouest ; au sud de l'équateur, midi au nord.
        assert!((60.0..120.0).contains(&sun_angles_deg(CLERMONT, 171, 9 * 60).0));
        assert!((240.0..300.0).contains(&sun_angles_deg(CLERMONT, 171, 20 * 60).0));
        let sydney = sun_angles_deg(LatLon::new(-33.87, 151.2), 171, 12 * 60);
        assert!(!(20.0..340.0).contains(&sydney.0), "{sydney:?}");
    }

    #[test]
    fn local_time_follows_the_calendar() {
        // 21 juin 2024 à 10 h UTC : midi à Paris ; 1er janvier 2027 à 23 h 30 UTC : le 2 à 0 h 30.
        assert_eq!(local(PARIS, 1_718_964_000), (day_of(6, 21), 12 * 60));
        assert_eq!(local(PARIS, 1_798_846_200), (1, 30));
        assert_eq!(local(LatLon::new(0.0, 0.0), 0), (0, 0));
    }

    #[test]
    fn dates_round_trip() {
        for day in 0..365 {
            let (m, d) = date_of(day);
            assert!((1..=12).contains(&m) && (1..=31).contains(&d));
            assert_eq!(day_of(m, d), day);
        }
        assert_eq!(date_of(day_of(2, 29)), (2, 28));
        assert_eq!(date_of(171), (6, 21));
    }
}
