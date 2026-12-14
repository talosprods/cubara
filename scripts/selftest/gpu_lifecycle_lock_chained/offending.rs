// A device made on what a call returns, `instance().request_adapter(`: the
// method's dot follows a `)`, not a name. Trips check-architecture.sh's "GPU
// lifecycle lock" block; the block as first written lost that dot, read
// `request_adapter(` as a call to a free fn of that name, found no device and
// passed this.
fn instance() -> wgpu::Instance {
    wgpu::Instance::default()
}

#[test]
fn offending() {
    let _adapter = pollster::block_on(instance().request_adapter(&Default::default()));
}
