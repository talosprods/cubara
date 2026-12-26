// The GPU lifecycle lock (crates/render/tests/common/gpu_lifecycle.rs): a
// test that makes a device takes the lock first. Trips check-architecture.sh's
// "GPU lifecycle lock" block -- and not by naming wgpu itself: the test
// reaches the skeleton's instance.rs through a helper and then a path, so
// what is tested is the block following calls, which is all it is.
fn a_device() {
    let _ = crate::instance::new_instance();
}

#[test]
fn offending() {
    a_device();
}
