# The light engine: the two modes above classic

**Status: a design with a measurement in front of it, repaired after one critique.** [`LIGHT.md`](LIGHT.md) is the classic mode and the base of both modes here. No choice below is final until the
throwaway of §9 has run on the RTX 4060. The rules that decide are written before the numbers, so the numbers can overturn a choice. Rays are not part of modern: they are §13, for later.

**Labels.** [R] from this repository, with the place. [S] from a source that was opened, with the link. [S*] seen only in a search result: the page refused, was too big, or was not opened.
[C] calculated from the others. [E] estimated: nobody has measured it. Nothing here is [M]: **no number in this document was measured for this design.**
"The laptop" is the RTX 4060 Laptop with a 2560 x 1440, 120 Hz screen. "The M3" is the Apple M3 laptop. ¹³⁸ and the like are footnotes of `BENCHMARKS.md`.

## 1. What the owner said, and what follows

> *"voor licht: kijk vooral wat goed werkt qua performance ook. we hoeven niet ray tracing opnieuw uit te vinden. lijkt me ook goed om het op te splisten in twee modi. [...] en de shaders/ray tracing optie die meer
> performance kost, maar er wel uitziet als een moderne game. afhankelijk van de gpu kan je dan een modus kiezen (of wellicht een halve modus ertussen)."*

| Mode | What it adds | When |
|---|---|---|
| **In between** | Real shadows from the sun and the moon | First, after step 10 of `LIGHT.md` (the torch) |
| **Modern** | The same shadows, soft shade in every corner, water that mirrors, smooth edges, a glow on what is bright | After in between |
| **Rays, later** | What the mirror misses, and sunlight that bounces, on cards that have it | Only after modern has been built and played (§13) |

What holds in all (`LIGHT.md` §1.1): the rules read the level a block, never the picture; one scene path; a mode that is off costs nothing; the game picks and the player may change it.

## 2. The choices in one table

Milliseconds are GPU time on the laptop, 1080p / 1440p, all [C] or [E]; §7 says how each was made.

| Part | In between | Modern | Expected, ms | What lost |
|---|---|---|---|---|
| Sun and moon shadows, to 1,024 blocks | Four shadow maps round the eye; two drawn each frame, two when the sun, the eye or the land has moved | the same | 0.1 to 0.7 to draw, 0.1 to 0.4 / 0.2 to 0.7 to read | Traced shadows |
| **What throws** | The ground itself: every node its surface runs through, seen or not (§5.3) | the same | 0 to 16% more nodes | Only what the eye sees; the far land's own shape |
| Mountains beyond that | The horizon texture of `LIGHT.md` §8 | the same | 0.02 to 0.05 on the M3 (its [E]) | A fifth map |
| Soft edge | Fixed 5 x 5 filter, 3 x 3 in the far maps | the same | in the reading | Edges that widen with distance, blurred maps |
| Shade in corners | The corner shade in the vertex | GTAO on top, on the sky's part of the light only | 0.31 / 0.49, with the depth it reads | Nothing at all; bounce in screen space |
| Water | As now, with shadows on it | A march through the picture | 0.7 / 1.25 | The scene once more, mirrored: the closest rival, measured beside it |
| The finished picture | none | Edge filter, colour curve, glow | 0.15 to 0.35 / 0.3 to 0.6 | TAA, FSR 2, four samples a pixel |

**In all: in between adds 0.2 to 1.1 ms at 1080p and 0.3 to 1.4 at 1440p; a whole frame in modern takes 1.5 to 2.7 and 2.6 to 4.2.**

**The thread through it:** nothing chosen needs last frame's picture. This engine has no motion vectors, no jitter, no history [R `scene.rs`], and every technique that needs them brings all three, plus smear on moving things.

## 3. What others do, and what it costs

To compare cards, times are scaled by TFLOPS. The laptop has 11.6 and is sold at 35 to 115 W ([S](https://www.notebookcheck.net/NVIDIA-GeForce-RTX-4060-Laptop-GPU-Benchmarks-and-Specs.675692.0.html)). The others are the
makers' figures from memory, not looked up for this document: PS4 1.84, HD 7950 2.9, RTX 2060 6.5, RTX 2080 10.1, RTX 2080 Ti 13.4. It is a crude measure: **read every scaled number as "half to twice"**, more so across makers and for rays.

### 3.1 Shadows from the sun

| Who | What | Cost |
|---|---|---|
| Cyberpunk 2077 ([S](https://history.siggraph.org/wp-content/uploads/2022/06/2021-Talks-Dybisz_Shadows-Optimizations-in-Cyberpunk-2077.pdf)) | Up to 4 maps a frame, 4 more for the distance, each 4 times as big, the last over the whole land. The distant ones are drawn spread over several frames and refreshed every few seconds. The map is chosen by a pixel's distance. Casters are cut to the camera's slice, stretched to the light. Sun and moon, a full day | none given |
| Insomniac, PS3 and 360 ([S](https://advances.realtimerendering.com/s2012/insomniac/Acton-CSM_Scrolling(Siggraph2012).pdf)) | Keep the map of what stands still, shift it with the camera, draw only the new edges | about 70% of still geometry not drawn; no ms |
| MJP's test program ([S](https://therealmjp.github.io/posts/shadow-maps)) | HD 7950, 1080p, 4 maps: from a 2 x 2 to a 7 x 7 fixed filter | adds about 0.4 ms; what the whole read costs is not given. Blurred (EVSM) maps: 3 to 11.5 ms more |
| Unreal, Radeon 7870, 1080p ([S*](https://docs.unrealengine.com/4.26/BuildingWorlds/LightingAndShadows/RayTracedDistanceFieldShadowing)) | 3 maps to 100 m; 6 maps to 300 m; distance fields for the same | 3.1; 4.9; 2.3 and 2.8 ms |
| Unreal 5 ([S](https://dev.epicgames.com/documentation/en-us/unreal-engine/virtual-shadow-maps-in-unreal-engine)) | Nested squares centred on the camera, each twice as wide; pages kept until the light moves | none given; any movement of the light throws all pages away |
| Fortnite ([S*](https://www.unrealengine.com/tech-blog/virtual-shadow-maps-in-fortnite-battle-royale-chapter-4)) | A sun that never stops: kept maps given up, made fast to draw instead. Says it is common to "cheat" while the sun moves slowly | not seen |
| Veloren, a voxel game in Rust ([S](https://veloren.net/devblog-60)) | Two horizon angles a chunk, for far land (March 2020) | none given |

- **The cost of a shadow map is triangles, not pixels** ([Unreal's guide, S*](https://docs.unrealengine.com/4.26/TestingAndOptimization/PerformanceAndProfiling/GPU)). It does not grow from 1080p to 1440p. Reading it does.
- **Against shimmer** the known cure is to move the map in whole texels and keep its size fixed ([S](https://learn.microsoft.com/en-us/windows/win32/dxtecharts/common-techniques-to-improve-shadow-depth-maps)). That cures a moving camera.
- **A moving sun** turns the whole grid, and whole texels do not help there. Fallout 4 has two settings for it, how often the sun's shadow moves and how long it slides
  ([a player's report, S*](https://www.nexusmods.com/fallout4/mods/5277?tab=posts)). **No engine talk was found that explains and measures this.** It is the least certain part of the in-between mode (§5.6).
- **Not found:** a published time for traced sun shadows alone. Only their denoiser: SIGMA, 0.40 ms at 1440p on an RTX 4080 ([S](https://github.com/NVIDIA-RTX/NRD)).

### 3.2 Corner shade and indirect light

| Technique | Cost, as published | Scaled to the laptop, 1080p [C] | Needs |
|---|---|---|---|
| XeGTAO, High ([S](https://github.com/GameTechDev/XeGTAO)) | 0.56 ms, RTX 2060, 1080p; 2.39 on an i7-1195G7's own graphics; 2.2 on a GTX 1050. Medium is about 2/3 of High | 0.31; Medium 0.21 | depth; its own small blur is in the price |
| GTAO as in the paper on visibility bitmasks ([S](https://ar5iv.labs.arxiv.org/html/2301.11376)) | 0.49 to 1.13 ms by samples, RTX 2080, 1080p, and 0.3 for the blur | 0.7 to 1.2 | depth, normals |
| **Bounce in screen space**, same paper, card not named beside this table | 1.07 at half size to 4.33 ms, 1080p | 0.9 to 3.8, if it is the same RTX 2080 | also the lit picture; blind to what is off screen |
| **Probes, DDGI** ([paper, S](https://jcgt.org/published/0008/02/01/paper-lowres.pdf)) | 2.6 ms, RTX 2080 Ti, 8,192 probes of 64 rays, all of them every frame | 3.0 | rays |
| Probes, tuned: RTXGI ([S](https://developer.nvidia.com/blog/rtx-global-illumination-part-i)) | 1 to 2 ms, RTX 2080 Ti, 1080p. **Neither the probes nor the rays behind it are given** | not to be scaled | rays; a weaker card updates fewer probes and light follows later |
| GI-1.0, AMD ([S](https://ar5iv.labs.arxiv.org/html/2310.19855)) | 1.9 to 3.4 ms, RTX 3080 and RX 6900 XT, 1080p | 4 to 8 [E] | rays, denoiser, motion |
| ReSTIR GI ([S*](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing)) | 8 to 18 ms, RTX 3090, 1080p, no denoiser yet | far over | rays, denoiser |
| Radiance cascades in 3D, July 2026 ([S](https://www.alphaxiv.org/abs/2607.20384)) | 11.5 ms, RTX 3080 Laptop, resolution not stated | over | leaks, by its own account; no shipped game found |
| Lumen ([S*](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)) | 4 to 8 ms, consoles, 1080p | 3 to 6 [E] | a whole system |
| Voxel cones, CryEngine ([S*](https://www.cryengine.com/docs/static/engines/cryengine-5/categories/23756816/pages/25535599)) | 3 to 4 ms on Xbox One, 2 to 3 on an average PC; resolution not stated | 1 to 2 [E] | a filtered voxel tree; thin walls leak |

### 3.3 Water

| Technique | Cost, as published | Weakness |
|---|---|---|
| March through the picture, stochastic, Frostbite ([S](https://www.cse.chalmers.se/edu/year/2018/course/TDA361/Advanced%20Computer%20Graphics/Screen-space%20reflections.pdf)) | 2.19 ms, PS4, 1600 x 900, half size; 0.8 of it is the blur for rough surfaces | Only what is on the screen |
| Pixels thrown to their mirror place (SSPR), Ghost Recon Wildlands ([S](https://remi-genin.github.io/posts/screen-space-planar-reflections-in-ghost-recon-wildlands)) | 0.3 to 0.4 ms, consoles, quarter size | A few known heights; holes; a frame late |
| The scene once more, mirrored (Unreal, [S*](https://dev.epicgames.com/documentation/unreal-engine/planar-reflections-in-unreal-engine)) | The scene is drawn twice | One height of water each time |
| Rays, Battlefield V ([S](https://developer.download.nvidia.com/video/gputechconf/gtc/2019/presentation/s91023-it-just-works-ray-traced-reflections-in-battlefield-v.pdf)) | 6.29 ms in all: 1.98 to trace, 2.7 for blur and history. GPU and resolution are not in the slides' text | Building the structure: 64 ms at first, 1.15 after leaving out small far things and refitting |

### 3.4 Rays, and smoothing

- **NVIDIA's guide** asks to keep building within about 2 ms a frame ([S*](https://developer.nvidia.com/blog/rtx-best-practices/)).
- **On wgpu itself**, Bevy's Solari: whole traced light on an RTX 3080, 1600 x 900, 8.2 to 14.6 ms, of which 5.8 to 6.3 is NVIDIA's denoiser ([S](https://jms55.github.io/posts/2025-09-20-solari-bevy-0-17)).
  So ray queries work through wgpu in a real program. The denoiser is most of the bill, which is why §2 has none.
- **Teardown** traces small blocks without ray hardware, through one 3D texture of the whole level, over 200 MB ([S](https://juandiegomontoya.github.io/teardown_breakdown.html)). Its light needs last frame's picture
  ([S](https://acko.net/blog/teardown-frame-teardown/)). Neither page has a time. Our land has no edge and changes level with distance, so that texture would be ours to invent.
- **Denoisers**, NRD on an RTX 4080 at 1440p: 2.55 ms and 263 MB (REBLUR), 3.25 ms and 300 MB (RELAX) ([S](https://github.com/NVIDIA-RTX/NRD)). On the laptop at least twice that [E].
- **FSR 2** at Quality: under 0.6 / 1.1 ms on an RX 5700 XT ([S](https://gpuopen.com/fsr2/)). Cheap, but it needs motion vectors and jitter from every pass.

## 4. What our wgpu can do

`Cargo.lock` has wgpu 30.0.1. Read in the crates' own source, not in the documentation, and beside the [changelog](https://raw.githubusercontent.com/gfx-rs/wgpu/v30/CHANGELOG.md). Paths are inside `wgpu-hal-30.0.1/src`, unless another crate is named.

| | Vulkan | D3D12 | Metal | Where |
|---|---|---|---|---|
| Depth textures, arrays of them, comparison samplers, compute, storage textures | yes | yes | yes | base features, no flag |
| Timestamps at a pass | yes | yes | yes, at the pass only; on the M3 nearly all came back invalid [R] | each `adapter.rs`, `BENCHMARKS.md` |
| **Ray query** `EXPERIMENTAL_RAY_QUERY` | with four extensions | ray tier 1.1 **and** shader model 6.5 | macOS 15 and a GPU that traces from the render stage | `vulkan/adapter.rs:951`, `dx12/adapter.rs:611`, `metal/adapter.rs:1157` |
| naga writes it | SPIR-V | HLSL | MSL 2.4 and up | `naga-30.0.1/src/back/{spv,hlsl/ray.rs,msl/ray.rs}` |
| Mesh shaders; multiview | experimental; yes | the same | the same | not needed here |

**Ray queries are young code.** The comment at `wgpu-types/src/features.rs:1049` says Vulkan only, but the code sets the feature on all three. Metal came in v29 (#8071); v30 rewrote its queries (#9304) and repaired the SPIR-V writer (#9731). It is experimental: the device must be asked with an `unsafe` token,
which the game does not do. On D3D12 wgpu falls back to the FXC compiler unless a newer one is shipped (`wgpu-types/src/backend.rs:776`), and FXC has no shader model 6.5. A structure takes `Float32x3` positions, not our packed ones; `ALLOW_UPDATE` is not built, so every change is a rebuild; its limits are 0 by default.

**So shadow maps need nothing new from the device:** no feature, no raised limit. Classic's device stays as it is, and in between can be switched on while playing. Rays are another matter: §13 has the verdict a backend.

## 5. In between: the shadows

### 5.1 The passes

All in `encode_scene`, the only place where a scene pass begins (`check-single-render-path.sh`). `shadow.rs` holds maps, matrices and lists; it begins no pass.

```
shadow-pass x 2, or x 4    depth only     in between, modern
depth-pass                 depth only     modern
ao-pass                    compute        modern
main-pass                  as now, other pipelines
water-pass                 as now, other pipeline
finish-pass                full screen    modern
overlay-pass               as now
```

- **Bind groups.** The base limit is four and all four are in use where nodes dissolve and in the water [R]. So the maps, their comparison sampler and a small `Shadow` uniform join the block textures' group, in a wider layout only the new pipelines know. **The uniform is visible
  to the vertex stage only** (§5.5).
- **Pipelines** are a product. A mode is built on the background thread when it is turned on, never at start-up (⁶¹), and the old mode is drawn until all of it is there. In classic none of these exist.
  In between: a second form of the 13 colour ones (mesh, mesh with lamp, water, both with the eye in water, three late covers, two trees, far land, far trees, figure) and 4 that draw depth from the sun. Modern: a third form of the 13, 8 that draw depth from the eye, 4 full-screen ones.
  A resize builds some of the colour ones synchronously today [R ⁶¹]; the new forms take the viewport from the same constants, so they join that wait. The PR of step 1 measures it.

### 5.2 The light sum

Classic multiplies everything by the sky level. With a real shadow the sun must not be dimmed twice, and it must not end in a line:

```wgsl
// sky: the curve's value, smooth. ambient, sun: face_light's two halves, flat. ao: as classic.
let level = 15.0 + log2(sky) / 0.70823;                         // back from sky_curve, LIGHT.md §6.3
let daylit = smoothstep(0.0, 12.0, level);                     // 1 at 12 and up, 0.74 at 8, 0.26 at 4, 0 at 0
let shade = max(ambient * sky, CAVE_FLOOR * ambient / max3(ambient));
let near  = ao * (shade + sun * daylit * shadow);
let far   = ao * max((ambient + sun * ridge) * sky, CAVE_FLOOR * ambient / max3(ambient));   // classic
let lit   = mix(near, far, smoothstep(0.85, 0.95, m / REACH)); // m: §5.5; REACH: of the last map in use
```

- **One rule for air and for water: `daylit`.** A sealed cave has level 0 and gets no sun, whatever the maps say, and no map is read there. In a hall with one open side the sun's beam fades over the first 14 blocks instead of ending in a line. Under open water the level is
  `15 - depth`, so a lake's floor keeps the sun down to 3 blocks and loses it smoothly by 15. That is brighter than classic at 5 to 10 blocks; a look, so it is in §11.
- **The level stays the truth** for monsters, crops and `light_at`: a shadow at noon is still level 15. **A face turned from the sun** reads no map. **A lamp's light** is added after, as in classic, and casts no sharp shadow in any mode.
- **Tree models keep two values.** `LIGHT.md` §6.3 bakes `mix(ao_floor, 1, open) * sky_curve(sky)` into one number. With that, a sunny trunk would be 2.7 times darker as a model than as blocks. So the model stores the corner shade and the sky apart, and classic multiplies them
  in its vertex stage. A tree model is a few hundred vertices, built once. Best done in step 7 of `LIGHT.md` itself; else in step 3 here. The same for `tree_open` of the far trees.

### 5.3 What throws: the ground, not what the eye sees

**The trap.** The arena holds what the eye could see (`world/src/visibility.rs`: "everything else need not be meshed"), and what it saw before while still in range (`app/src/streaming.rs:1672`). Stand in the shade of a ridge: its sunny side is what is missing. And the same place
would be lit after a jump and dark after a walk.

A small program copied the search on made-up land, 2,048 blocks wide in cells of 8, with the game's rings [C]. "Missed": points the eye sees, which lie in shade, for which nothing in the arena stands in the sun's way.

| Eye | Nodes with ground: seen / all in range | Triangles, all against seen | Missed at 10, 20, 30 degrees, **sunny faces of seen nodes** | Missed, **all faces of seen nodes** |
|---|---|---|---|---|
| Valley floor | 1,606 / 1,861 | +15% | 66, 26, 0% | 0% |
| Foot of its ridge | 1,618 / 1,879 | +16% | 63, 23, 0% | 0% |
| Canyon floor, 400 deep | 1,885 / 2,060 | +11% | 53, 25, 12% | 2, 0, 0% |
| Canyon rim | 1,979 / 1,986 | 0% | 0% | 0% |
| Wooded hills, on the ground | 1,293 / 1,424 | +10% | 0% | 0% |

The repository's own count on the old land agrees in size: all nodes in range, caves and all, against what the search reaches: +25% at the ground eye, +0.2% at the hill, +3% at the peak [R `PHASE3` §9.6.2].

| Way | Nodes, memory, meshing | Triangles in the maps | Right? |
|---|---|---|---|
| **A. All faces of what is seen** | nothing more | **twice** | Nearly. No proof, and it still depends on the way walked: a tower behind your own roof |
| **B. The ground shell besides what is seen** | +0 to 16% nodes; no bigger arena; up to 1.2 s more of a 7.8 s cold start [E] | once, sunny faces only | Yes: a function of the place alone |
| C. The far land's own shape as caster from some distance | nothing in the voxels; a height mesh of its own | some 0.1 to 0.3 million [E] | No: another shape than the ground it falls on, so stripes; and no player's wall in it |

**We build B.** A **shell node** is a node whose box touches a row between the lowest top of its columns and their neighbours, less one, and the highest block that stands on them (`LIGHT.md`'s `sky_tops`: trees and buildings are in it). While shadows are on, the streamer asks for *seen or shell*,
the shell's extra ones after all that is seen.

- **Why it is complete.** Whatever a ray of sun strikes first is a top or an outer wall, and those lie in the shell. What it can miss is a wall inside an overhang, which matters only behind that wall, in the dark.
- **Caves are not in it.** Below the ground the block's level already gives the shade (`daylit`), so cave nodes, some 100,000 triangles under the ground eye [R], are seen and drawn but never throw.
- **No second search.** The program also ran one from the sun's side: it reached every node with ground, at any hour. The shell is that set without the search. **No bigger arena.** Its size is worked out for the whole selection on the steepest ground, seen or not, and a quarter more (`arena_capacity.rs`). In use on the laptop: some 10 MB more [C].
- **When A comes back:** if the count of §9.1 finds more than 25% on the real land, or the cold start grows by more than 20%.

**Who throws, kind by kind:**

| | Throws? |
|---|---|
| A shell node | Yes, the three directions of faces towards the sun |
| A cave node, water, the block outline, things in the hand | No |
| A **veiled** node (uploaded, the far land still stands there) | No: the veil's own test is used |
| A node that **slides** in a swap (off as shipped) | The one at its place throws, the lowered one does not |
| A **late cover** | It receives; its node throws, from where it stands |
| Tree models of a shell node, players | Yes, from step 3 |
| Land beyond 1,024 blocks | Through the horizon texture only. That stores how far the ridge is, so near land takes only ridges from outside the maps, and nothing is dark twice |

### 5.4 The four maps

One array of four, 2,048 x 2,048, `Depth16Unorm`. 34 MB; in classic none.

| Map | Texels a block | Reaches | Filter | Drawn | Triangles in its square, sun at 73 degrees / 10 to 20 [C] |
|---|---|---|---|---|---|
| 0 | 16 | 64 blocks | 5 x 5 | each frame | 40,000 / 60,000 to 150,000 |
| 1 | 6 | 170 | 5 x 5 | each frame | 180,000 to 270,000 / 170,000 to 420,000 |
| 2 | 2 | 512 | 3 x 3 | when stale | 430,000 to 660,000 / 460,000 to 750,000 |
| 3 | 1 | 1,024, the end of the blocks | 3 x 3 | when stale | 660,000 to 890,000 / 680,000 to 900,000 |

These are from the same made-up land, at the old land's triangles a cell (5, 8, 8.5 and 10 for levels 0 to 3, from `PHASE3` §9.6.2), half of them sunny. **They are a model, not a count.** The real one comes first in §9, and needs no GPU. A square is a column along the sun's rays,
so when the sun is low map 0 runs over 550 blocks of ground and map 1 over 1,800.

- **The same nodes, the same level, the same morph**, with `morph.wgsl` and **the eye's** place, not the sun's. Otherwise the land that throws and the land that receives are two shapes, and the ground is striped where levels meet.
- **Maps 0 and 1 are cut to what the camera sees**, stretched towards the sun, as Cyberpunk does: about half is left [E]. Maps 2 and 3 are not, since they are kept while the player turns round.
- **Everything in the way counts, at any height.** All maps span the same depth, 1,792 blocks to each side, which holds the whole cube of the voxels (1,024 x √3 = 1,774). So nothing is clipped, no feature is needed, and 16 bits give 0.055 block a step.
- **The real work in `arena.rs`:** one `prepare` fills one draw list for one frustum today. It becomes a list a view: the eye's, one for each of maps 0 and 1, one for 2 and 3. `faces_facing` works from an eye; the maps need the same from a direction: `[d.x > 0, d.x < 0, d.y > 0, d.y < 0, d.z > 0, d.z < 0]`.

**Kept, but never stale.** Maps 2 and 3 are drawn again, both, whole, in one frame, when one of these holds, and at most ten times a second:

1. the sun has made a step (§5.6);
2. the eye has moved 8 blocks sideways or 4 up or down, since the morph counts height twice (`VERTICAL_LOD_SQUASH`): a quarter of level 0's band, so on ordinary slopes the kept shapes are under the push of §5.5, and a test holds it;
3. a node that throws came, went or was dug in;
4. the anchor jumped: at once, whatever the ten a second.

They are drawn whole and not some nodes a frame: a parent and its children can change places half-way through a list, and the shadow would have a hole of 128 blocks. It is one dearer frame of 0.5 to 1.7 ms.

### 5.5 Reading a map: the text for step 1

**No uniform in the pixel stage.** That alone cost the M3 0.29 ms (⁶⁰ [R]). So all maps share **one rotation**, scale and layer are constants of the pipeline, and the vertex stage does the rest.

```rust
// crates/render/src/shadow.rs
pub const TEXELS: u32 = 2048;
pub const TEXELS_PER_BLOCK: [f32; 4] = [16.0, 6.0, 2.0, 1.0];   // reach = 1024 / this
pub const HALF_SPAN: f32 = 1792.0;                              // depth, blocks to each side of the eye
pub const SUN_STEP_DEG: f32 = 0.14;                             // §5.6
pub const REDRAWS_A_SECOND: f32 = 10.0;
/// `right`, `up`, `toward`: the sun's axes, unit length. `centre`: the eye along them, in WHOLE blocks, relative to the anchor.
pub struct ShadowUniform { right: Vec4, up: Vec4, toward: Vec4, centre: Vec4, far_centre: Vec4 }
```

| Question | Answer |
|---|---|
| Where are the axes from? | `toward` = the direction in use (§5.6). `right` = normalised (world z) x `toward`, which never vanishes: the path leans at most 17 degrees to z. `up` = `toward` x `right` |
| Why whole blocks? | Every map has a whole number of texels in a block, so all four move in whole texels at once. That is the cure for shimmer when walking |
| How is a map drawn? | `c = dot(p, axes) - centre`; `x = c.x / reach`, `y = c.y / reach`, `z = 0.5 - c.z / (2 * HALF_SPAN)`. Cleared to 1, compare `Less`, back faces culled, no bias in the pipeline. Read at `(0.5 + x/2, 0.5 - y/2)`, lit where `z` less the push is `LessEqual` what is stored |
| What goes from the vertex to the pixel? | Smooth: `c` (three) and the sky apart from the corner shade (one). Flat: the sun's colour with the face's slope as a fourth half float (two words), and `centre - far_centre`, whole blocks, 10 bits each (one word) |
| Which map? | `m = max(abs(c.x), abs(c.y), abs(c.z))`; the first map with `m < 0.95 * reach` |
| How do two maps meet? | Over the band 0.85 to 0.95 of the reach both are read and mixed. Elsewhere one is read. After map 3 the same band leads to classic's sum |
| Maps 2 and 3, kept from a while ago? | Add the flat difference of the centres to `c`. Their direction is always today's, since a step redraws them |
| How big is the push? | Along the ray, in depth: `(half + 0.5) / texels_per_block * slope + 0.15` blocks, over `2 * HALF_SPAN` for `z`. `half` is 2.5 for 5 x 5 and 1.5 for 3 x 3. `slope = min(sqrt(1 - d*d) / d, 12)`, `d` = the face's dot with the sun. On flat ground that is a lift of 0.19, 0.5, 1 and 2 blocks at most in maps 0 to 3, whatever the sun's height |
| Which filter? | Hardware compare with linear sampling: 5 x 5 from nine reads, 3 x 3 from four, the weights as published ([MJP](https://therealmjp.github.io/posts/shadow-maps)). `textureSampleCompareLevel`, so it may stand in a branch |
| When is no map read? | `d <= 0`, `daylit == 0`, or the sun's strength 0 (at 03:45 and 20:15): then the pass is not drawn either |
| What does the device need? | Nothing new |

The push of map 1 makes a single slab's shadow start half a block late between 60 and 160 blocks away. That is in §11.

### 5.6 A sun that moves, and shadows that must not

The sun goes 0.087 degrees a second. **The moon goes 0.192**: it has the short part of the day for the same half circle [C `LIGHT.md` §7.1]. From 100 blocks up, an edge on flat ground moves:

| Height above the horizon | Sun, blocks a second | Moon | Steps a second, sun / moon | Edge a step |
|---|---|---|---|---|
| 73 degrees | 0.17 | 0.37 | 0.7 / 1.5 | 0.25 |
| 20 | 1.3 | 2.9 | 5 / 10 | 0.25 / 0.29 |
| 10 | 5 | 11 | 10 / 10 | 0.5 / 1.1 |

- **The direction goes in steps, by angle:** `0.14 degrees x sin²(height)`, at most ten times a second. So a shadow from 100 blocks up never moves more than a quarter block at a time while the cap does not bite, and one from 10 blocks a fortieth.
- **All four maps take the step in the same frame**, so one rotation serves all.
- **A step turns the grid** under the ground, and whole texels do not help against that. The filter hides it, 5 texels wide near by. That it does is reasoned, not seen: the weakest point of the design, and the first picture §9 makes.
- **If it still jumps or crawls:** all four maps every frame. 0.5 to 1.7 ms more, each frame, the levers of §9.4 against it.
- **Below 10 degrees** the cap wins over the quarter block, and only the fading of sun and moon hides it. Some two minutes at each end of the day, one for the moon.

## 6. Modern

**Depth first.** The opaque scene once with the vertex stage only; the main pass then shades each pixel once (`Equal`; late covers stay outside and test as now). Both vertex stages must give the same bits: `@invariant` in both, and a test a pair of pipelines.

**Corner shade.** XeGTAO's published shader (MIT) at Medium, on that depth, rewritten in WGSL. It makes its own normals and works without TAA; its makers have archived it, so it is ours from then on. It darkens **the ambient part only**, never the sun or a lamp: shade under a tree, at the foot
of a cliff, between a player's feet and the ground. The vertex's own corner shade is halved in strength under it, PROVISIONAL. Beyond 1,024 blocks it fades out: the far land's steps would turn into dark lines.

**A picture of its own.** The window's surface can only be drawn to (`render.rs:1077` [R]): a copy of it works in `--screenshot` and is an error in the game. So modern draws the scene into its own `Rgba16Float` texture and ends in the finish-pass. Classic and in between draw straight to the window, as now.

**Water.** The surface is flat and stands at many heights: the sea, lakes, rivers that go down in steps.
- The colour of the main pass is copied when water is in view. In the water's own shader the mirrored ray walks through the depth it already reads: at most 24 growing steps, then 4 to close in.
- How much mirror: the known rule for water (Schlick, 2% straight down, all of it at a grazing look). No denoiser: nothing is random.
- A slight ripple bends the ray, from one small repeating texture moved by the frame's time. It breaks up a mirror that would else look like glass, and hides the march's gaps. A look: §11.
- A miss takes the sky's colour in the ray's direction, faded in over the last tenth of the screen. **The known fault:** look down at a lake and the mountain above the screen's edge is not in the water. Modern lives with that; most games did.
- **The rival is the mirrored second scene.** Elsewhere that is called too dear; here a whole frame of the scene is 0.18 to 0.26 ms on the laptop (¹³⁸). For one sheet of water it may be cheaper and better. It lost on rivers: each step is another height. §9 measures both, and its rule can turn this round.

**The finished picture**, one step of its own, since it is cheap and most of what makes a picture look modern:
- **Smooth edges:** an edge filter on the finished picture (FXAA). The game has none today, and sharp shadows add edges. SMAA is the finer alternative at some three times the passes. Four samples a pixel would leave the textures sharper, but every pipeline, the water's depth and the corner shade would have to know of it.
- **A colour curve.** Ambient 0.42 and sun 0.72 make 1.14: a white top at noon is cut off today. The curve is chosen so that a mid grey at 10:04 stays where it is.
- **Glow** round the sun, lava and lamps: the bright part, five times halved and added back.
- **The sky's colours and its clouds** (`LIGHT.md` §7.3 and §7.4) are on in modern, whatever they cost classic on the M3, and the water has something to mirror.

## 7. Budgets

### 7.1 The laptop, GPU milliseconds a frame

| | 1080p | 1440p | How |
|---|---|---|---|
| Classic, as now | 0.18 to 0.26 | 0.25 to 0.45 | [R ¹³⁸]; 1440p [C], by pixels at most |
| Maps 0 and 1 drawn | 0.1 to 0.6 | the same | [C] 110,000 to 570,000 triangles at 0.4 to 1.0 ns, 0.02 a pass. The rate: the gate's eyes and `--bench 64`, 0.6 to 1.0 ns with everything in [R ¹³⁸]; depth only is less |
| Maps 2 and 3, spread over the frames | up to 0.14 | the same | [C] 1.1 to 1.65 million a time, 0.7 to 10 times a second, at 120 FPS. **In the frame itself: 0.5 to 1.7** |
| Maps read | 0.1 to 0.4 | 0.2 to 0.7 | [E]. MJP gives only a difference, 0.4 ms on a card a quarter as fast; the rest has no source |
| **In between adds** | **0.2 to 1.1** | **0.3 to 1.4** | the middle, 0.5 / 0.75, is what we expect; the top is a low sun over steep land |
| **Budget, in between adds at most** | **0.8** | **1.0** | so the top end breaks it, and §9.4 is for that |
| Depth first | 0.10 | 0.12 | [E] half a valley frame |
| GTAO, Medium | 0.21 | 0.37 | [C] from the RTX 2060's 0.56 at High |
| Colour copied | 0.08 | 0.14 | [E] |
| Water's march, half the screen water | 0.6 | 1.1 | [C] Frostbite's 1.4 ms without its blur, from PS4 by TFLOPS, at full size |
| Finished picture | 0.15 to 0.35 | 0.3 to 0.6 | [E] |
| **Modern, whole frame** | **1.5 to 2.7** | **2.6 to 4.2** | |
| **Budget, modern, whole frame** | **2.5** | **4.0** | At 120 Hz a frame has 8.33 |

- **CPU:** the lists for maps 0 and 1 each frame, 0.03 to 0.06 ms [E]; for 2 and 3 when drawn, as much again. Today a whole frame is 0.13 to 0.15 (¹³⁸). Budget: 0.08 more, in the mean.
- A budget that is broken is a lever pulled, in the order of §9.4; it is not moved.

### 7.2 In between on weaker machines, 1080p

| Machine | Adds | Then | How |
|---|---|---|---|
| **M3** | 0.8 to 2.3 ms | 270 to 640 FPS where classic has 757 to 1,292 [R] | [C] 110,000 to 570,000 triangles at 1.0 to 1.6 ns; four smooth values at 0.13 ms each (⁶⁰); reading 0.1 to 0.5 [E]. The cliff of a uniform in the pixel stage is avoided, not counted. A redraw of maps 2 and 3 is a frame of 1.1 to 2.6 ms more |
| **Built-in graphics of a laptop** | 1.5 to 8.5 ms | 3.5 to 10.5 ms a frame | [C] XeGTAO's own table puts an i7-1195G7 at 4.3 times an RTX 2060, so about 7.7 times the laptop |
| **GTX 1060 Max-Q** | 0.6 to 3.3 ms | over 60 FPS | [C] about three times the laptop |

So in between can be had on all three at 60 Hz, on built-in graphics perhaps with the levers. **The gate of 1,000 FPS stays a matter of classic**, and `--bench` runs classic unless told otherwise.

## 8. Which mode the game picks, and places that ask for care

1. **A new player starts in classic.** The benchmark that already chooses the far quality runs as a child of the game (`settings.rs`, `needs_tuning`). It now also tries the light. **By time, never by the card's name.**
2. **The order:** far quality first, up to Medium. Then in between and modern, on that quality. Far quality above Medium last, with the mode that won. So nobody gives up the far mountains for a mirror.
3. **The rule:** a mode fits when, at the benchmark's eyes and at a lake, at the window's own size and at 04:45, the worst hour for the maps, the mean frame is at most 60% of what the screen's rate allows and the p99 at most 100%. The 40% is for a busier place, a warm laptop, other people's bases.
   On the laptop that is 5.0 ms at 1440p: modern fits, by the estimates.
4. **While playing,** `FrameWatch` steps down when frames are missed: modern, then in between, then the far quality. Never up by itself.
5. **The player** has `Light: Classic / Shadows / Modern / the benchmark chooses` in the options. A choice by hand stands. No sliders for map sizes or filters. **Changing it while playing never freezes the game**: neither mode needs another device, and the old one is drawn until the new pipelines are there.
   Going to `Shadows`, the shell comes in over some seconds, and the maps are switched on when it is complete within 512 blocks.

| Place | What could go wrong | What is done |
|---|---|---|
| A canyon hundreds of blocks deep | The rim is outside map 1 | It is inside its column (§5.4), and in the shell (§5.3) |
| A valley at dusk | A ridge 3 km away throws over it | The horizon texture: soft, and up to 17 degrees off in direction (`LIGHT.md` §8) |
| A cave, a hall | Light through the roof; a beam cut off | `daylit` (§5.2) |

## 9. The throwaway measurement

**It stands on the commit where step 1 of `LIGHT.md` lands**; until then on its branch, `feat/light-1-hour` at `f62aa77`. That has the sun, the moon, `--time` and `--day-seconds`. `main` at `09861ae` has not: its sun is a constant of the pipeline.
A branch `scratch/light-modern`, never merged. It may be ugly; it may not be another scene. Two to three days for one machine [E].

| Can be tested there | Waits for step 7 of `LIGHT.md` (the sky level) | Waits for #348, PR 4c (giant canyons in the game) |
|---|---|---|
| Triangles, time, the moving sun and moon, the shell, trees as casters, corner shade, water, the finish | `daylit` at level 0, caves and halls, a lake's floor, shade under trees not counted twice, the tree model's two values. Level 15 stands for all of it until then | The floor and the rim of a giant canyon. Until then the gate's `pass` is the steepest eye |

What waits is measured in the PRs of steps 1 to 3 by the same rules; the price changes by one smooth value at most, but the looks of caves and lakes are first seen in step 1 itself.

### 9.1 What to build, in this order

| | Switch | What it does |
|---|---|---|
| a | `--bench shadow-count` | **No GPU.** For each eye, at 73, 20 and 10 degrees: nodes and triangles seen, in the shell, and in each map's square; the shell's extra jobs and their time in the pool. An afternoon, and it replaces the tables of §5.3 and §5.4 |
| b | `--light-mode classic / shadows` | The game's new mode. (`--light` is taken by step 7 of `LIGHT.md`) |
| | `--casters shell / all-faces` | §5.3's B and A |
| | `--maps near / all`, `--map-size 1024 / 2048`, `--filter 1 / 3 / 5` | Nodes **and tree models** throw; players do not |
| | `--sun-step angle / frame` | §5.6: steps, or all four maps every frame |
| | `--far-quality medium` | Holds the far land's quality, which `--bench gate` else picks by speed |
| c | `--bench sun --from HH:MM --seconds N --eye X,Y,Z --look X,Y,Z [--walk]` | The clock at its true speed; writes the frames, and two numbers (§9.3). Built on the flight bench, which already writes frames and counts changed pixels |
| d | `--ao off / medium`, `--finish off / on` | Depth first and XeGTAO; own picture, FXAA, curve, glow |
| e | `--water flat / march / mirror` | The march; and one mirrored scene for the largest sheet in view |

Each new pass gets its own pair of timestamps. **a, b and c decide in between; stop there and report before d and e.** Rays are not in it.

### 9.2 Where and how

- **Eyes:** the gate's valley, pass, peak and flight. New, as coordinates in `SHADOW_EYES` in the branch, found once by walking: the foot of a ridge on its shaded side at dusk; a forest floor; a lake shore with water over half the screen; a river going down in steps.
- **Hours:** 10:04; 04:45, the sun 10 degrees up; 21:07, the moon 20 degrees up. **Sizes:** 1920 x 1080 and 2560 x 1440.
- **Runs:** three of each side, in turns, on mains, nothing else running, no agents. All written down, as in `LIGHT.md` §11.3.

```bash
R="cargo run --release --"
$R --bench shadow-count                                                       # a
for run in 1 2 3; do for size in 1920x1080 2560x1440; do for hour in 10:04 04:45 21:07; do
  $R --bench gate --far-quality medium --size $size --time $hour --light-mode classic                    # b
  $R --bench gate --far-quality medium --size $size --time $hour --light-mode shadows --casters shell
  $R --bench gate --far-quality medium --size $size --time $hour --light-mode shadows --casters all-faces
done; done; done
$R --bench gate --far-quality medium --time 04:45 --light-mode shadows --maps near            # then --filter 3, --map-size 1024
for step in angle frame; do for from in 10:04 04:45 20:41; do                                 # c; 20:41: the moon at 10 degrees
  $R --bench sun --light-mode shadows --sun-step $step --from $from --seconds 20 --eye <ridge foot> --look <the plain>
done; done
$R --bench walk --light-mode shadows                                          # cold start and p99, against --light-mode classic
```

- **The M3, when it is free:** the two `gate` lines at 10:04 and 04:45. FPS only, since its timestamps do not work.
- **Write down:** GPU ms a pass; whole frame, mean and p99; the frames with a redraw apart; CPU ms; nodes and triangles a map; MB; cold start.

### 9.3 The rules, written before the numbers

At 1080p on the laptop, the mean of three, at the worst eye and hour that is not named otherwise.

| Compare | Rule |
|---|---|
| In between with classic | At most 0.8 ms more in the mean: built so. Over: §9.4, in that order |
| Shell with all faces | The shell stays unless it is over 25% more triangles resident, or 20% more cold start. Then all faces, if at the ridge's foot a jump and a walk give the same picture. If not either: the shell to 512 blocks |
| A redraw of maps 2 and 3 | The frame it falls in is under 60% of 8.33 ms, everything in: whole, as designed. Over: map 2 in one frame, map 3 in the next |
| `angle` with `frame` | Two numbers from each clip, still camera. **Jump:** pixels that change by more than 8 of 255 between two frames, the worst frame. **Crawl:** pixels that go dark, light, dark within a second. `angle` stays if its jump is under three times `frame`'s and its crawl under 0.01% of the picture. Else `frame`, if the budget holds it; else half the step, and the owner sees the clip |
| GTAO Medium | At most 0.4 ms with its depth-pass: built. Over: Low. Still over: left out |
| Finish | At most 0.5 ms: all of it. Over: without glow |
| Water: `march` with `mirror` | `mirror` wins if it is cheaper at the lake **and** the river's other sheets without a mirror look right to the second opinion. Cheaper but not right: the march stays |
| In between on the M3 | Holds 120 FPS at all eyes: offered. Else maps of 1,024 and the 3 x 3 filter there, measured again |

### 9.4 The levers, in order

In between: 1. the 3 x 3 filter everywhere, 2. map 1 every second frame, 3. maps of 1,024 texels, 4. maps 0 to 2 only, with classic's sum beyond 512 and a shell as small, 5. maps 0 and 1 only. Modern: 1. the march at half size, 2. GTAO at Low, 3. no glow.

## 10. Building it

Each step is one PR with its rows in `BENCHMARKS.md`. In every step the goldens of classic do not move. A choice about looks goes to a second opinion with two to four pictures, as `CLAUDE.md` asks, and into "Choices filled in".

**Step 0. The throwaway** (§9). Sees: nothing. After it: this document gets the numbers, and §2 is corrected by the rules.

### 10.1 In between

**Step 1. Shadows near by.** After `LIGHT.md` step 10. *The first thing he sees.*
- **Sees:** every block, wall and hill within 170 blocks throws a real shadow that moves with the sun and the moon. Only with `--light-mode shadows`.
- **Builds:** §5.2, §5.3, §5.5 and §5.6 for maps 0 and 1; the array has four layers from the start. The shell, to 1,024 blocks, since a ridge far off shades the ground here. Until step 2 the blend to classic sits at map 1's edge (`REACH`).
- **Files:** `world/src/shell.rs` (new: `in_shell`), `app/src/streaming.rs` (seen or shell; says of each mesh whether it throws, as it says of the veil), `render/src/shadow.rs` (new), `shaders/{shadow,shadow_read}.wgsl` (new), `scene.rs`, `render.rs`, `arena.rs` (a list a view), `culling.rs`, `sky.rs`,
  `shaders/{mesh,water,cover}.wgsl`, `app/src/{main,bench}.rs`.
- **Costs:** 0.2 to 1.0 ms [C], 34 MB, up to 16% more nodes. Classic: 0.

**Step 2. Shadows to a kilometre.** After 1. Sees: the canyon's floor lies in the shadow of its rim; no border at 170 blocks. Files: `shadow.rs` (kept maps, the four reasons to redraw), `scene.rs`, `shadow_read.wgsl`. Costs: up to 0.14 ms in the mean, 0.5 to 1.7 in the frame of a redraw.

**Step 3. Trees and players.** After 2. Sees: a tree's shadow has the tree's shape at every distance; his own shadow walks with him; far land goes over into the maps without a line. Files: `render/src/{trees,far_trees,figure,far}.rs`, their shaders (the tree's two values, §5.2). After `LIGHT.md` step 13
the ridges join, one more smooth value; without it the far land has classic's light. Costs: up to 0.1 ms [E].

**Step 4. The game picks.** After 3. Sees: on a good GPU the shadows are on at the first start; `Light` in the options. Files: `app/src/{settings,options,bench,main}.rs`. Costs: some 20 seconds more in the first benchmark [E].

**Here one can stop:** in between is whole.

### 10.2 Modern

**Step 5. The finished picture.** After 4. Sees: smooth edges, a sun and lava that glow, no burnt-out snow. Files: `render/src/finish.rs`, `shaders/finish.wgsl` (new), `scene.rs`, `render.rs`. First, since the other two draw into its texture, and it gives the most for its price. Costs: 0.15 to 0.35 / 0.3 to 0.6 ms.

**Step 6. Soft corners.** After 5. Sees: soft shade under trees, along cliffs, in every room. Files: `render/src/ao.rs`, `shaders/ao.wgsl` (new), `scene.rs`, the scene shaders; `check-single-render-path.sh` learns `begin_compute_pass`, with its fixture. Costs: 0.3 / 0.5 ms.

**Step 7. Water mirrors.** After 5; does not need 6. Sees: mountains, sky and shore in the lake. Files: `water.rs`, `shaders/water.wgsl`, `scene.rs`. Costs: 0.7 / 1.25 ms with water over half the screen, 0 without water in view. `Modern` appears in the options, and the benchmark tries it.

**Here modern is whole.** Then the owner plays it.

### 10.3 Tests, and the mistake each one catches

| Test | Step | Goes red when |
|---|---|---|
| `classic_builds_nothing_of_the_other_modes`: pipelines, textures, bytes, resident nodes, device features | every step | a mode that is off makes or asks for anything |
| All goldens of classic, unchanged | every step | the shared shader changed for everyone |
| `a_shadow_does_not_depend_on_the_way_here`: the ridge's foot, reached by a jump and by a walk over the ridge, through `Streaming`, drawn when at rest | 1 | casters taken from what was seen |
| `the_first_thing_the_sun_strikes_is_in_the_shell`: 20,000 rays into valley, canyon and forest, with a tower and a cave mouth | 1 | the shell's rows are wrong, trees or edits left out |
| `the_shell_fits_the_arena`, beside the capacity test, at every setting | 1 | the arena overflows with shadows on |
| `a_shadow_lies_where_a_ray_to_the_sun_is_blocked`: 2,000 points, the map against a walk through the blocks on the CPU, outside a rim of two texels | 1 | a wrong matrix, sun or map; a push that makes shadows float |
| `a_lit_plain_has_no_stripes`: a flat ground, 5 to 73 degrees, all maps | 1, 2 | the push is less than the filter |
| `no_line_at_level_zero`: a sloping lake bed and a hall with a low sun, neighbours differ by less than a bound; `no_sun_in_a_sealed_cave` under a roof of one block | 1 | the sun is switched off at a level; a leak |
| `the_map_moves_in_whole_texels`: the eye moves 0.01 block a hundred times, the edge stays to the bit | 1 | shimmer when walking |
| `casters_morph_with_the_eye`: in one frame; and with a kept map after 8 blocks at 24 a second | 1, 2 | morphing with the sun's place; a kept map too old |
| `the_pixel_stage_reads_no_uniform`, now also for the new forms | 1 | the M3's cliff comes back |
| `a_step_of_the_sun_moves_an_edge_a_quarter_block`, sun and moon, 10 to 73 degrees | 1 | steps by time: the moon twice as coarse |
| `veiled_and_lowered_nodes_do_not_throw` | 1 | shadows of ground nobody sees |
| `the_rim_throws_onto_the_canyon_floor`: 400 deep, the sun at 45 degrees | 2 | casters above are cut off |
| `a_kept_map_is_drawn_again`: a node arrives, a roof is dug open, the anchor jumps | 2 | a hole or a ghost for ever |
| `nothing_is_dark_twice`: behind a ridge at 850 and at 1,100 blocks | 3 | map and horizon both count |
| `lod_consistency` with shadows on, trees too | 3 | a tree's shadow jumps, or its trunk is dimmed twice |
| `rules_do_not_read_the_picture`: `light_at` and the world's hash after 600 ticks in all modes; the grep that keeps `sim` and `world` from `render` | 4 | the mode changes the game |
| `the_choice_by_hand_stands`, `a_slow_mode_is_not_picked` | 4 | the player is overruled, or p99 ignored |
| `modern_asks_the_window_for_nothing_new`: through `Target::Window`'s usages | 5 | a copy of the surface that only works headless |
| `mid_grey_stays_mid_grey` | 5 | the curve darkens the whole game |
| `ao_leaves_the_sun_alone`; `depth_and_colour_agree`, for each pair of pipelines, in the morph band too | 6 | GTAO darkens the sun; the two stages differ by a bit: holes |
| `a_post_stands_on_its_mirror`: at three heights of water; `no_water_no_copy` | 7 | a wrong plane; the copy is made always |

**Golden pictures**, one a step: noon and dusk at the valley, the ridge's foot, a forest, the canyon's floor when it is there, the lake.

## 11. Choices filled in

What the player notices, chosen by us, to be changed by the owner's word. All PROVISIONAL.

| Question | What we build | Other real choices | Where to change it |
|---|---|---|---|
| How soft is the edge of a shadow? | A little: a third of a block near by, just under one block at 100 blocks away | Hard, true to the blocks; wider with height, like a hazy day | the filter, `shadow_read.wgsl` |
| How close does a shadow start to what throws it? | Within a fifth of a block near by, half a block beyond 60 blocks | Closer, with a harder edge | the push, `shadow_read.wgsl` |
| How far do things throw real shadows? | 1,024 blocks, where the blocks end; mountains beyond it softly | 512, cheaper; 170 on slow machines | `TEXELS_PER_BLOCK`, `shadow.rs` |
| How long do shadows get in the evening? | As long as they truly are, while the sun fades to nothing | Stop at 8 times the height, tidier and less true | `Sky::at`, `sky.rs` |
| How dark is shade by day? | The sky's light only: about 65% of the brightness on screen of the sunny ground beside it | Darker, more drama; lighter, kinder to building | the ambient column in `sky.rs`, shared with classic |
| Does the moon throw shadows? | Yes, faint and blue. The owner on night: *"schaduwen en contouren zijn gaaf"* | No: cheaper at night | `MOON_CASTS`, `shadow.rs` |
| Does he see his own shadow? | Yes | No, as in some first-person games | the figure list, `scene.rs` |
| How far does the sun shine into a hall? | Whole for 3 blocks, half at 9, gone at 15 | As far as it truly does; needs another guard against leaks | `daylit`, `shadow_read.wgsl` |
| A lake's floor in the sun? | The same rule: brighter than classic at 5 to 10 blocks, dark at 15 | As dark as classic, for one bit in the vertex | `daylit` |
| How like a mirror is water? | As real water: clear when looking down, a mirror towards the far shore | Half as strong, calmer | `MIRROR_MIN`, `MIRROR_MAX`, `water.wgsl` |
| Does the mirror ripple? | Slightly, in modern only | Flat as glass; real waves, a design of its own | `RIPPLE`, `water.wgsl` |
| How dark do corners get in modern? | A little more than classic, and softer | Strong | `AO_STRENGTH`, `ao.rs` |
| Smooth edges? | Yes, in modern | Off, for who likes hard pixels; also in between | `finish.rs` |
| How much glow? | Only on the sun, lava and lamps | None; on snow and water too | `GLOW_FROM`, `finish.rs` |
| Which mode at the first start? | The best that leaves 40% of the frame free. Classic until that is known | Always classic, with a hint; the most beautiful that reaches the screen's rate | `ROOM_LEFT`, `settings.rs` |
| What goes first on a slow machine? | The light's mode, then the far sight | Far sight first | `FrameWatch`, `options.rs` |

## 12. Left out, and why

| What | Why |
|---|---|
| Sharp shadows from torches | Six maps a lamp. The level a block already goes round corners softly |
| TAA, FSR 2, DLSS | Motion vectors and jitter from every pass, for pixels we are not short of |
| Traced sun shadows | Traced land does not morph, so stripes beyond 96 blocks; and a denoiser for soft edges |
| ReSTIR GI, radiance cascades, a Lumen of our own, voxel cones | §3.2: too dear for the laptop, or no shipped proof, or a system as big as this whole document |
| Bounce in screen space | About 1 ms and no rays, so the best answer if the owner misses bounced light. But light goes out when its wall leaves the screen, and in a cave that is every turn of the head |
| Our own ray marcher through a grid of blocks | The owner: no reinventing of ray tracing |
| Contact shadows; beams of light, clouds' shadows, shadows in haze | Nothing in the game is finer than map 0's 1/16 block; looks nobody asked for |

## 13. Later: rays

**Not designed further, not in the throwaway, not a step, until modern has been built and the owner has played it.** Modern is whole without them. What is known now:

| Backend | Verdict |
|---|---|
| **Vulkan** | **Possible.** Experimental; the most used and the most repaired |
| **D3D12** | **No.** Needs a compiler we do not ship, for cards Vulkan reaches anyway |
| **Metal** | **Not yet.** The code is there from macOS 15 and nine months old; the M3 has the hardware but not the room |

- **They need another device.** Feature, `unsafe` token and limits are given once, when the device is made, and on Vulkan they change the allocator and every shader for the whole game. So: **the switch `Rays` takes effect after a restart, and the setting says so.** The device is asked for them only when the switch is on; the benchmark never turns it on.
- **What they would add:** one ray a water pixel where the march misses (0.4 / 0.7 ms [E]); and light that bounces, from two grids of 32 x 16 x 32 probes round the eye (DDGI).
- **What the probes cost.** A quarter of them a frame at 64 rays is 524,288 rays: exactly the load of the DDGI paper's 2.6 ms on an RTX 2080 Ti, so **3.0 ms** on the laptop [C], and 0.15 / 0.27 to read them. An eighth a frame: 1.5, and light follows in about a second. Memory 30 to 42 MB [C].
- **And the structures:** 0.5 ms a frame [E], 150 to 300 MB, since our packed vertices cannot be traced and nothing can be refitted.
- **Together 4.1 / 4.5 ms** on top of modern: 5.6 to 6.8 and 7.1 to 8.7 ms. At 1440p that is a whole frame of the laptop's screen. With an eighth of the probes 4.1 to 5.3 and 5.6 to 7.2.
- **To decide it then:** 1 million mirror rays under 1 ms, the probes under 1.5, no driver fault in an hour, and the owner missing what they add. One of the four missing: not built.

## 14. Where this design is weakest

1. **A slow sun over a fixed grid.** Nobody was found who publishes how it looks. The steps of §5.6 are reasoned, not seen.
2. **The estimates.** Most rest on TFLOPS across ten years of cards; the triangles on made-up land; "about half is left" of maps 0 and 1 on nothing. A forest or a town of players can break them.
3. **The M3.** Four more smooth values and a read a pixel is what ⁶⁰ warned for. The sum of single costs may miss a cliff. If it does, classic is what that machine gets.
4. **The shell** was tried on land without caves, arches or trees. Its proof has one gap by name (a wall inside an overhang), and its cost in the cold start is a guess.
5. **The march against the mirror.** By our own numbers the mirrored scene is a serious rival; it lost on rivers, by argument.
6. **Two shades that must meet at 1,024 blocks:** sharp and in the sun's true direction on one side, soft and up to 17 degrees off on the other.
7. **Three forms of each pipeline.** The text stays one, but each change must be tried in all modes; the goldens are the only guard.

**What could not be found or opened:** milliseconds for Cyberpunk's shadows, for Days Gone's, for Unreal 5's and for either Teardown analysis; the whole price of reading a shadow map; the Killzone and Unreal blog pages (too big, or refused); traced sun shadows without their denoiser; anything measured on an RTX 4060 laptop; any block game's hardware rays, by pass.

## 15. The critique, and where it was not followed

Twenty findings were checked; all held in what they saw. In five the repair here is another one:

| Finding | It proposed | Here, and why |
|---|---|---|
| Casters missing | Draw all faces of what is seen | The shell (§5.3): the same triangles as before instead of twice, and an answer that does not depend on the way walked. Theirs is the fallback |
| A line at level 0 | One rule in air, classic's curve under water | One rule for both (`daylit`): the shader does not know what is under water without a bit in the vertex, and those bits are #371's |
| Depth clipping is a feature of the device | Ask for it, for everybody | Not needed: all maps span the whole cube (§5.4) |
| The kept maps | In turn, twice a second each | Both at once, when stale. One rotation for all four needs a redraw at each step of the sun anyway |
| The modern look | Ask the owner about edges, curve, glow and ripples | Built, with pictures and a second opinion, and listed in §11: gaps are filled and shown, not asked |
