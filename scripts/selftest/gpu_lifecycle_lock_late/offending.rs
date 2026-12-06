// The GPU lifecycle lock, taken too late: the guard is declared after the
// device, so it drops before it and the teardown runs unlocked. Trips
// check-architecture.sh's "GPU lifecycle lock" block, which wants the lock on
// a line before the call that makes the device -- a block that only looked
// for the lock anywhere in the test would pass this.
struct Renderer;

impl Renderer {
    fn offscreen() -> Self {
        let _ = crate::instance::new_instance();
        Renderer
    }
}

#[test]
fn offending() {
    let _renderer = Renderer::offscreen();
    let _gpu = gpu_lifecycle::lock();
}
