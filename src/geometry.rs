use std::f64::consts::{FRAC_PI_2, PI, TAU};

#[inline]
pub fn item_angle(idx: usize, count: usize) -> f64 {
    idx as f64 * TAU / count as f64 - FRAC_PI_2
}

#[inline]
pub fn wedge_start_angle(idx: usize, count: usize) -> f64 {
    item_angle(idx, count) - PI / count as f64
}

#[inline]
pub fn wedge_end_angle(idx: usize, count: usize) -> f64 {
    item_angle(idx, count) + PI / count as f64
}

#[inline]
pub fn point_angle(cx: f64, cy: f64, x: f64, y: f64) -> f64 {
    (y - cy).atan2(x - cx)
}

#[inline]
pub fn angle_diff(a: f64, b: f64) -> f64 {
    let mut diff = (a - b).abs() % TAU;
    if diff > PI {
        diff = TAU - diff;
    }
    diff.to_degrees()
}

#[inline]
pub fn normalize_angle(angle: f64) -> f64 {
    angle.rem_euclid(TAU)
}

#[inline]
pub fn angle_is_in_wedge(angle: f64, start: f64, end: f64) -> bool {
    let a = normalize_angle(angle);
    let s = normalize_angle(start);
    let e = normalize_angle(end);
    if s <= e {
        a >= s && a < e
    } else {
        a >= s || a < e
    }
}

#[inline]
pub fn shortest_angle_delta(from: f64, to: f64) -> f64 {
    let mut delta = (to - from).rem_euclid(TAU);
    if delta > PI {
        delta -= TAU;
    }
    delta
}

#[inline]
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
pub fn approach(current: f64, target: f64, factor: f64) -> f64 {
    current + (target - current) * factor
}

#[inline]
pub fn approach_angle(current: f64, target: f64, factor: f64) -> f64 {
    let delta = shortest_angle_delta(current, target);
    normalize_angle(current + delta * factor)
}

#[inline]
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

#[inline]
pub fn ease_out_back(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let c1 = 1.70158;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

#[inline]
pub fn polar_point(cx: f64, cy: f64, radius: f64, angle: f64) -> (f64, f64) {
    (cx + angle.cos() * radius, cy + angle.sin() * radius)
}
