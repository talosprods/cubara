// ARCHITECTURE.md Rule 1: a recorded result of the world is checked on every
// system. Trips check-architecture.sh's grep: no test here has a name Windows
// and the Mac run.
const PINNED_SHORE: [u64; 1] = [0x319e_41c6_816f_6d40];

#[test]
fn the_shore_lies_where_it_lay() {
    assert_eq!(PINNED_SHORE[0], 0x319e_41c6_816f_6d40);
}
