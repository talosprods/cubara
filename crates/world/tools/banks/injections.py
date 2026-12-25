"""Switches in the rule of PHASE3 12.32, so that one test binary shows each part taken out.

Run from the root of a clean worktree at 69e3cd21, build the tests, then `git checkout -- crates`.
Run the binary with BANKS_OFF as a sum of:
  1 no bank at lakes, 2 no rule for basins, 4 caves open in the bank and the shore,
  8 the river does not pass the bank, 16 the shore is not lifted, 32 a bank 3 wide,
  64 the round pool beside the notch stays, 128 a coarse cell takes the outline for the lake,
  256 the notch as wide as the river, 512 the three lone columns beside the notch stay
"""
R='crates/world/src/worldgen/'
s=open(R+'river_ground.rs').read()
def rep(a,b):
    global s
    assert s.count(a)==1,(s.count(a),a); s=s.replace(a,b)
rep("pub const NOTCH: f64 = 1.5;\n","""pub const NOTCH: f64 = 1.5;
pub(crate) fn off(bit: u32) -> bool {
    static S: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("BANKS_OFF").ok().and_then(|v| v.parse().ok()).unwrap_or(0)) & bit != 0
}
""")
rep("let beside = if l.dry {","let beside = if l.dry || off(1) {")
rep("if let Some(m) = self.mouth_at(l, x, z) {","if let Some(m) = self.mouth_at(l, x, z).filter(|_| !off(8)) {")
rep("&& self.beside_a_notch(l, x, z)","&& self.beside_a_notch(l, x, z) && !off(8)")
rep("if d < SHORE_LIFT_REACH {\n                    g = g.max(top + BANK_LIFT);","if d < SHORE_LIFT_REACH {\n                    if !off(16) { g = g.max(top + BANK_LIFT); }")
rep("        if r.water.is_none() {\n            if let Some(w) = self.off_level(lines, x, z, r, level, true)","        if off(2) { if r.water.is_none() { r.water = Some(level); r.dir = 0; r.dry_bed = false; } return; }\n        if r.water.is_none() {\n            if let Some(w) = self.off_level(lines, x, z, r, level, true)")
rep("let (n, mut highest) = (STILL_BANK as i32, None::<f64>);","let (n, mut highest) = (if off(32) { 3 } else { STILL_BANK as i32 }, None::<f64>);")
rep("&& self.beside_a_notch(l, x, z) && !off(8)","&& self.beside_a_notch(l, x, z) && !off(8) && !off(64)")
rep("if self.reach.segs.is_empty() || !self.contains(x, z) {","if off(128) || self.reach.segs.is_empty() || !self.contains(x, z) {")
rep("half: if falls { hw.min(NOTCH) } else { hw },","half: if falls && !self::off(256) { hw.min(NOTCH) } else { hw },")
rep("beside > m.half && along * along + beside * beside <= m.hw * m.hw","(!off(512) || along <= 0.0) && beside > m.half && along * along + beside * beside <= m.hw * m.hw")
open(R+'river_ground.rs','w').write(s)
s=open(R+'mod.rs').read()
rep("if own.bank.is_some_and(|l| y <= l && y > l - RIVER_SEAL)","if !river_ground::off(4) && own.bank.is_some_and(|l| y <= l && y > l - RIVER_SEAL)")
open(R+'mod.rs','w').write(s)
