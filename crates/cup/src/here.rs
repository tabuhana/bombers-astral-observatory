/// About 5 km, so a street or a house can't be told from it.
const BLUR: f64 = 0.05;

/// Where this computer is, blurred. The exact answer never leaves this file.
pub fn here() -> Option<(f64, f64)> {
    exact().map(blurred)
}

fn blurred((latitude, longitude): (f64, f64)) -> (f64, f64) {
    let middle = |value: f64, wide: f64| ((value / wide).floor() + 0.5) * wide;
    let latitude = middle(latitude, BLUR).clamp(-90.0, 90.0);
    // A degree across gets shorter towards the poles.
    let wide = BLUR / latitude.to_radians().cos().max(0.02);
    (latitude, middle(longitude, wide).clamp(-180.0, 180.0))
}

#[cfg(windows)]
fn exact() -> Option<(f64, f64)> {
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
    use windows::Foundation::TimeSpan;

    let allowed = Geolocator::RequestAccessAsync().ok()?.join().ok()?;
    if allowed != GeolocationAccessStatus::Allowed {
        return None;
    }
    let computer = Geolocator::new().ok()?;
    let found = computer.GetGeopositionAsyncWithAgeAndTimeout(
        TimeSpan::from_minutes(10),
        TimeSpan::from_seconds(10),
    );
    let found = found.ok()?;
    let point = found.join().ok()?.Coordinate().ok()?.Point().ok()?;
    let place = point.Position().ok()?;
    Some((place.Latitude, place.Longitude))
}

#[cfg(unix)]
fn exact() -> Option<(f64, f64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everywhere_within_a_few_km_looks_the_same() {
        let inn = blurred((35.0116, 135.7681));
        assert_eq!(blurred((35.0301, 135.7702)), inn);
        assert_ne!(blurred((35.0616, 135.7681)), inn);
        for exact in [
            (35.0116, 135.7681),
            (-33.8688, 151.2093),
            (64.1466, -21.9426),
        ] {
            let (latitude, longitude) = blurred(exact);
            let across = (longitude - exact.1) * exact.0.to_radians().cos();
            assert!((latitude - exact.0).abs() <= 0.026, "{exact:?}");
            assert!(across.abs() <= 0.026, "{exact:?}");
        }
        for edge in [(90.0, 180.0), (-90.0, -180.0)] {
            let (latitude, longitude) = blurred(edge);
            assert!(latitude.abs() <= 90.0 && longitude.abs() <= 180.0);
        }
    }
}
