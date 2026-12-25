# The picture tools of the lake banks

Not for main. What the pictures on `shots/lakes-bank` and the maps of columns in pull request 624 were made with (issue 354, faults B and C).

| File | For |
|---|---|
| `crates/app/src/caves.rs` | Five lines: `CUBARA_SHOT_SEED=2000` gives `--screenshot` a world of that seed, for a picture of a place that a test found. The views are in `shots/lakes-bank/README.md` |
| `crates/world/examples/pit_probe.rs` | The columns of a box as text, with the lake and the nearest river line of each: `seed x0 x1 z0 z1 detail` |
| `crates/world/examples/shore_grid.rs` | A small map round a place against a lake's level: `seed x z half level` |
| `crates/world/examples/bank_probe.rs` | A map of a box against a level, lakes and lines listed first, `*` a pit a cave opened: `seed x0 x1 z0 z1 level`. With a seventh number it times the columns of each chunk of the box instead (the cost table in 624) |
| `crates/world/tools/banks/injections.py` | Puts switches into the rule, read from the environment (`BANKS_OFF`, a sum of bits), so that one test binary shows each rule taken out |

Run one with `cargo run --release -p cubara-world --example bank_probe -- 2000 -534370 -534250 1451170 1451270 216`.
