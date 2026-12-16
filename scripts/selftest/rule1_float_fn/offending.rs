// ARCHITECTURE.md Rule 1: no non-portable float function in a simulation
// crate. Trips check-architecture.sh's exp/ln/powf/... grep (issue #349).
fn offending(x: f32) -> f32 {
    x.powf(1.5)
}
