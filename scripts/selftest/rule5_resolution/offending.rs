// Rule 5 -- no resolution is special: one screen's rows written into the
// engine instead of read from the `Viewport` it is drawn for (issue #394).
pub fn ring_pixel() -> f64 {
    std::f64::consts::FRAC_PI_3 / 1080.0
}
