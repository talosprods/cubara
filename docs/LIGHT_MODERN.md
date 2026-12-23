# The light engine: the two modes above classic

**Status: a design with a measurement in front of it.** [`LIGHT.md`](LIGHT.md) is the classic mode and the base of both modes here. No choice below is final until the
throwaway of §9 has run on the RTX 4060. The order of building, the budgets and the rules that decide are written before the numbers, so the numbers can overturn a choice.

**Labels.** [R] from this repository, with the place. [S] from a source that was opened, with the link. [S*] seen only in a search result: the page refused, was too big, or was not opened.
[C] calculated from the others. [E] estimated: nobody has measured it. Nothing here is [M]: **no number in this document was measured for this design.**
"The laptop" is the RTX 4060 Laptop with a 2560 x 1440, 120 Hz screen. "The M3" is the Apple M3 laptop. ¹³⁸ and the like are footnotes of `BENCHMARKS.md`.

## 1. What the owner said, and what follows

> *"voor licht: kijk vooral wat goed werkt qua performance ook. we hoeven niet ray tracing opnieuw uit te vinden. lijkt me ook goed om het op te splisten in twee modi. [...] en de shaders/ray tracing optie die meer
> performance kost, maar er wel uitziet als een moderne game. afhankelijk van de gpu kan je dan een modus kiezen (of wellicht een halve modus ertussen)."*

| Mode | What it adds | When |
|---|---|---|
| **In between** | Real shadows from the sun and the moon | First, after step 10 of `LIGHT.md` (the torch) |
| **Modern** | The same shadows, soft shade in every corner, water that mirrors, and, where the card has it, traced light: what the mirror misses, and sunlight that bounces | After in between |

What holds in both (`LIGHT.md` §1.1): the rules read the level a block, never the picture; one scene path; a mode that is off costs nothing; the game picks and the player may change it.

## 2. The choices in one table

Milliseconds are GPU time on the laptop, 1080p / 1440p, all [C] or [E]; §6 says how each was made.

| Part | In between | Modern | Expected, ms | What lost |
|---|---|---|---|---|
| Sun and moon shadows, to 1,024 blocks | Four shadow maps round the eye; two drawn each frame, two once a second | the same | 0.1 to 0.3 to draw, 0.15 / 0.27 to read | Traced shadows: need a denoiser and an experimental feature |
| Shadows of mountains beyond that | The horizon texture of `LIGHT.md` §8 | the same | 0.02 to 0.05 on the M3 (its [E]) | A fifth map over the far land |
| Soft edge | Fixed 5 x 5 filter, 3 x 3 in the far maps | the same | in the 0.15 / 0.27 | Edges that widen with distance, blurred maps |
| Shade in corners | The corner shade in the vertex, as now | GTAO on top, on the sky's part of the light only | 0.21 / 0.37, and 0.10 / 0.12 for the depth it reads | Nothing at all; bounce in screen space |
| Indirect light | Classic's sky level | with rays: probes round the eye (DDGI) | 1.2 fixed, 0.15 / 0.27 to read | ReSTIR GI, radiance cascades, voxel cones, Lumen's way |
| Water | As now, with shadows falling on it | A march through the picture (SSR); with rays, one ray where that misses | 0.7 / 1.25, rays 0.4 / 0.7 | A mirrored second scene: the closest rival, measured beside it |
| Smoothing over frames | none | none on the screen; only inside the probes | 0 | TAA, FSR 2, NRD |

**The thread through it:** nothing chosen needs last frame's picture. This engine has no motion vectors, no jitter, no history [R `scene.rs`], and every technique that needs them brings all three, plus smear on moving things.

## 3. What others do, and what it costs

To compare cards, times are scaled by TFLOPS. The laptop has 11.6 and is sold at 35 to 115 W ([S](https://www.notebookcheck.net/NVIDIA-GeForce-RTX-4060-Laptop-GPU-Benchmarks-and-Specs.675692.0.html)). The others are the
makers' figures from memory, not looked up for this document: PS4 1.84, HD 7950 2.9, RTX 2060 6.5, RTX 2080 10.1, RTX 2080 Ti 13.4. It is a crude measure: **read every scaled number as "half to twice"**, more so across makers and for rays.

### 3.1 Shadows from the sun

| Who | What | Cost |
|---|---|---|
| Cyberpunk 2077 ([S](https://history.siggraph.org/wp-content/uploads/2022/06/2021-Talks-Dybisz_Shadows-Optimizations-in-Cyberpunk-2077.pdf)) | Up to 4 maps a frame, 4 more for the distance, each 4 times as big, the last over the whole land. The distant ones are drawn spread over several frames and refreshed every few seconds. The map is chosen by a pixel's distance. Casters are cut to the camera's slice, stretched to the light. Sun and moon, a full day | none given |
| Insomniac, PS3 and 360 ([S](https://advances.realtimerendering.com/s2012/insomniac/Acton-CSM_Scrolling(Siggraph2012).pdf)) | Keep the map of what stands still, shift it with the camera, draw only the new edges | about 70% of still geometry not drawn; no ms |
| MJP's test program ([S](https://therealmjp.github.io/posts/shadow-maps)) | HD 7950, 1080p, 4 maps: from a 2 x 2 to a 7 x 7 fixed filter | about 0.4 ms. Blurred (EVSM) maps: 3 to 11.5 ms more |
| Unreal, Radeon 7870, 1080p ([S*](https://docs.unrealengine.com/4.26/BuildingWorlds/LightingAndShadows/RayTracedDistanceFieldShadowing)) | 3 maps to 100 m; 6 maps to 300 m; distance fields for the same | 3.1; 4.9; 2.3 and 2.8 ms |
| Unreal 4, a user, GTX 1080 Ti ([S*](https://forums.unrealengine.com/t/dynamic-shadows-artifacts/82661/324)) | Reading two maps, before and after tuning | 1.51 to 0.47 ms |
| Unreal 5 ([S](https://dev.epicgames.com/documentation/en-us/unreal-engine/virtual-shadow-maps-in-unreal-engine)) | Nested squares centred on the camera, each twice as wide; pages kept until the light moves | none given; any movement of the light throws all pages away |
| Fortnite ([S*](https://www.unrealengine.com/tech-blog/virtual-shadow-maps-in-fortnite-battle-royale-chapter-4)) | A sun that never stops: kept maps given up, made fast to draw instead. Says it is common to "cheat" while the sun moves slowly | not seen |
| Veloren, a voxel game in Rust on wgpu ([S](https://veloren.net/devblog-60)) | Shadow maps near, two horizon angles a chunk for far land | none given |
| Days Gone ([S](https://bendstudio.com/blog/inside-bend-screen-space-shadows)) | Fine contact shadows from the depth of the screen; code is public | none given |

- **The cost of a shadow map is triangles, not pixels** ([Unreal's guide, S*](https://docs.unrealengine.com/4.26/TestingAndOptimization/PerformanceAndProfiling/GPU)). It does not grow from 1080p to 1440p. Reading it does.
- **Against shimmer** the known cure is to move the map in whole texels and keep its size fixed ([S](https://learn.microsoft.com/en-us/windows/win32/dxtecharts/common-techniques-to-improve-shadow-depth-maps)). That cures a moving camera.
- **A moving sun** turns the whole grid, and whole texels do not help there. Fallout 4 has two settings for it, how often the sun's shadow moves and how long it slides
  ([a player's report, S*](https://www.nexusmods.com/fallout4/mods/5277?tab=posts)). **No engine talk was found that explains and measures this.** It is the least certain part of the in-between mode (§5.4).
- **Not found:** a published time for traced sun shadows alone. Only their denoiser: SIGMA, 0.40 ms at 1440p on an RTX 4080 ([S](https://github.com/NVIDIA-RTX/NRD)).

### 3.2 Corner shade and indirect light

| Technique | Cost, as published | Scaled to the laptop, 1080p [C] | Needs |
|---|---|---|---|
| XeGTAO, High ([S](https://github.com/GameTechDev/XeGTAO)) | 0.56 ms, RTX 2060, 1080p; 2.39 on an i7-1195G7's own graphics; 2.2 on a GTX 1050. Medium is about 2/3 of High | 0.31; Medium 0.21 | depth; its own small blur is in the price |
| GTAO as in the paper on visibility bitmasks ([S](https://ar5iv.labs.arxiv.org/html/2301.11376)) | 0.49 to 1.13 ms by samples, RTX 2080, 1080p, and 0.3 for the blur | 0.7 to 1.2 | depth, normals |
| **Bounce in screen space**, same paper | 1.07 at half size to 4.33 ms, RTX 2080, 1080p | 0.9 to 3.8 | also the lit picture; blind to what is off screen |
| **Probes, DDGI** ([paper, S](https://jcgt.org/published/0008/02/01/paper-lowres.pdf)) | 2.6 ms, RTX 2080 Ti, 8,192 probes of 64 rays, all of them every frame | 3.0 | rays |
| Probes, tuned: RTXGI ([S](https://developer.nvidia.com/blog/rtx-global-illumination-part-i)) | 1 to 2 ms, RTX 2080 Ti, 1080p; about 5 MB a grid | 1.2 to 2.3 | rays; a weaker card updates fewer probes and light follows later |
| GI-1.0, AMD ([S](https://ar5iv.labs.arxiv.org/html/2310.19855)) | 1.9 to 3.4 ms, RTX 3080 and RX 6900 XT, 1080p | 4 to 8 [E] | rays, denoiser, motion |
| ReSTIR GI ([S*](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing)) | 8 to 18 ms, RTX 3090, 1080p, no denoiser yet | far over | rays, denoiser |
| Radiance cascades in 3D, July 2026 ([S](https://www.alphaxiv.org/abs/2607.20384)) | 11.5 ms, RTX 3080 Laptop, resolution not stated | over | leaks, by its own account; no shipped game found |
| Lumen ([S*](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)) | 4 to 8 ms, consoles, 1080p | 3 to 6 [E] | a whole system |
| Voxel cones, CryEngine ([S*](https://www.cryengine.com/docs/static/engines/cryengine-5/categories/23756816/pages/25535599)) | 3 to 4 ms on Xbox One, 2 to 3 on an average PC; resolution not stated | 1 to 2 [E] | a filtered voxel tree; thin walls leak |

### 3.3 Water

| Technique | Cost, as published | Weakness |
|---|---|---|
| March through the picture, stochastic, Frostbite ([S](https://www.cse.chalmers.se/edu/year/2018/course/TDA361/Advanced%20Computer%20Graphics/Screen-space%20reflections.pdf)) | 2.19 ms, PS4, 1600 x 900, half size; 0.8 of it is the blur for rough surfaces | Only what is on the screen |
| The same as a ready package, FidelityFX SSSR ([S](https://gpuopen.com/manuals/fidelityfx_sdk/techniques/stochastic-screen-space-reflections/)) | none given | Wants normals, roughness, motion vectors: made for rough surfaces |
| Pixels thrown to their mirror place (SSPR), Ghost Recon Wildlands ([S](https://remi-genin.github.io/posts/screen-space-planar-reflections-in-ghost-recon-wildlands)) | 0.3 to 0.4 ms, consoles, quarter size | A few known heights; holes; a frame late |
| The scene once more, mirrored (Unreal, [S*](https://dev.epicgames.com/documentation/unreal-engine/planar-reflections-in-unreal-engine)) | The scene is drawn twice | One height of water each time |
| Rays, Battlefield V ([S](https://developer.download.nvidia.com/video/gputechconf/gtc/2019/presentation/s91023-it-just-works-ray-traced-reflections-in-battlefield-v.pdf)) | 6.29 ms in all: 1.98 to trace, 2.7 for blur and history. GPU and resolution are not in the slides' text | Building the structure: 64 ms at first, 1.15 after leaving out small far things and refitting |

### 3.4 Rays, and smoothing

- **NVIDIA's guide** asks to keep building within about 2 ms a frame ([S*](https://developer.nvidia.com/blog/rtx-best-practices/)).
- **On wgpu itself**, Bevy's Solari: whole traced light on an RTX 3080, 1600 x 900, 8.2 to 14.6 ms, of which 5.8 to 6.3 is NVIDIA's denoiser ([S](https://jms55.github.io/posts/2025-09-20-solari-bevy-0-17)).
  So ray queries work through wgpu in a real program. The denoiser is most of the bill, which is why §2 has none.
- **Teardown** traces small blocks without ray hardware, through one 3D texture of the whole level, over 200 MB ([S](https://juandiegomontoya.github.io/teardown_breakdown.html)). Its light needs last frame's picture
  ([S](https://acko.net/blog/teardown-frame-teardown/)). Neither page has a time. Our land has no edge and changes level with distance, so that texture would be ours to invent.
- **Denoisers**, NRD on an RTX 4080 at 1440p: 2.55 ms (REBLUR), 3.25 (RELAX), up to 263 MB ([S](https://github.com/NVIDIA-RTX/NRD)). On the laptop at least twice that [E].
- **FSR 2** at Quality: under 0.6 / 1.1 ms on an RX 5700 XT ([S](https://gpuopen.com/fsr2/)). Cheap, but it needs motion vectors and jitter from every pass.
- **Not found:** a block game with hardware rays that publishes milliseconds a pass, on any GPU.

## 4. What our wgpu can do

`Cargo.lock` has wgpu 30.0.1. Read in the crates' own source, not in the documentation, and beside the [changelog](https://raw.githubusercontent.com/gfx-rs/wgpu/v30/CHANGELOG.md). Paths are inside `wgpu-hal-30.0.1/src`, unless another crate is named.

| | Vulkan | D3D12 | Metal | Where |
|---|---|---|---|---|
| Depth textures, arrays of them, comparison samplers, compute, storage textures | yes | yes | yes | base features, no flag |
| `DEPTH_CLIP_CONTROL` (a caster in front of the map is pressed onto it) | if the card has depth clamp | always | on macOS | each `adapter.rs` |
| Timestamps at a pass | yes | yes | yes, at the pass only; on the M3 nearly all came back invalid [R] | each `adapter.rs`, `BENCHMARKS.md` |
| **Ray query** `EXPERIMENTAL_RAY_QUERY` | with four extensions | ray tier 1.1 **and** shader model 6.5 | macOS 15 and a GPU that traces from the render stage | `vulkan/adapter.rs:951`, `dx12/adapter.rs:611`, `metal/adapter.rs:1157` |
| naga writes it | SPIR-V | HLSL | MSL 2.4 and up | `naga-30.0.1/src/back/{spv,hlsl/ray.rs,msl/ray.rs}` |
| Ray tracing pipelines | experimental | no | no | only Vulkan sets the feature |
| Mesh shaders | experimental | experimental | experimental | not needed here |
| Multiview | yes | yes | yes | could draw the maps in one pass; not needed at first |
| Async compute | no: one queue a device | no | no | `wgpu-30.0.1/src/api/adapter.rs`: `request_device` gives one `Queue` |

**About ray queries:**
1. **The comment in the source is out of date.** `wgpu-types/src/features.rs:1049` says Vulkan only; the code sets it on all three. Metal came in v29 (#8071); v30 rewrote its queries (#9304) and repaired the SPIR-V writer (#9731). So this is young code.
2. **It is experimental**: the device must be asked with `ExperimentalFeatures::enabled()`, which is `unsafe`, and the text says it may be undefined behaviour. The game has it disabled today.
3. **D3D12 needs a newer shader compiler.** Without the `static-dxc` feature or a `dxcompiler.dll` beside the game, wgpu falls back to FXC, which has no shader model 6.5 (`wgpu-types/src/backend.rs:776`).
   That would be a new dependency, so it is asked first. We do not need it: the game already picks Vulkan on Windows [R].
4. **Our packed vertices cannot be traced.** A structure takes `Float32x3`, or with one more feature some 16-bit formats, not on Metal. So rays need positions of their own.
5. **No refitting.** `ALLOW_UPDATE` is not built; every change is a rebuild. Compaction is there. The limits for structures are 0 in `Limits::default()` and must be asked for.

| Backend | Verdict on rays |
|---|---|
| **Vulkan** | **Yes, behind the player's switch.** The one with the most use and the most repairs |
| **D3D12** | **Not built.** Works on paper; needs a compiler we do not ship, for cards that Vulkan reaches anyway |
| **Metal** | **Not offered yet.** The code is there from macOS 15; the M3 has the hardware but not the room. Ask again when a stronger Mac is there to test on |

## 5. How it fits this engine

### 5.1 The passes

All in `encode_scene`, the only place where a scene pass begins (`check-single-render-path.sh`):

```
shadow-pass x 2 to 4   depth only              in between, modern
depth-pass             depth only              modern
ao-pass                compute                 modern
probe-pass             compute, rays           modern with rays
main-pass              as now, other pipelines all
water-pass             as now, other pipeline  all
overlay-pass           as now                  all
```

- **Pipelines.** The shader files stay one text each. A mode is a second set of pipelines from it, built on the background thread when the mode is turned on, as ⁶¹ asks: never a table at start-up. In classic they do not exist.
- **Bind groups.** wgpu's base limit is four, and all four are in use where nodes dissolve and in the water [R]. So the maps, their sampler and matrices go into the group of the block textures, in a second, wider layout that only the new pipelines know.
- **Inputs between the stages.** The new pipelines need the sun's part apart from the rest (one flat word), the sky's factor apart from the corner shade (one smooth value) and the place (three). Classic gets none of them: on the M3 one smooth
  value took 1,708 to 1,749 FPS down to 1,390 to 1,408 (⁶⁰ [R]).

### 5.2 The light sum

Classic multiplies everything by the sky level. With a real shadow the sun must not be dimmed twice, so:

```wgsl
let near = ao * (ambient * max(sky, floor) + sun * shadow);         // sun, ambient: face_light's two halves
let far  = ao * (ambient + sun * ridge) * max(sky, floor);          // classic, with the horizon's shade
let lit  = mix(near, far, smoothstep(900.0, 1024.0, distance));
```

- **The level stays the truth.** Monsters, crops and `light_at` read §4 of `LIGHT.md`. A shadow at noon is still level 15.
- **Caves.** Where the sky level is 0 the sun's part is 0 and no map is read. That costs nothing in a cave and stops any leak through a thin roof. In a cave's mouth the evening sun does come in, which classic cannot show.
- **A face turned from the sun** reads no map either.
- **The lamp's light** is added after, as in classic. A torch casts no sharp shadow in any mode.
- **Under water** the sun is no longer dimmed by the level, only by the water's own colour. A sunlit lake floor is brighter than in classic. That is a look, so it is in §11.

### 5.3 What a shadow pass draws

Four squares round the eye, each 2,048 x 2,048 texels, 16 bits deep, in one array.

| Map | Reaches | A texel | Drawn | Triangles, the whole square [C] | Expected a frame [E] |
|---|---|---|---|---|---|
| 0 | 48 blocks | 0.05 block | each frame | 50,000 | 25,000 |
| 1 | 160, the end of level 0 | 0.16 | each frame | 300,000 | 130,000 |
| 2 | 512, the end of level 2 | 0.5 | once a second, spread | 690,000 | 6,000 at 120 FPS |
| 3 | 1,024, the end of the blocks | 1.0 | once a second, spread | 940,000 | 8,000 at 120 FPS |

How the triangles were made: a standing eye has 1.87 million resident, of them 591,866 at level 0 [R `PHASE3` §9.6.2]; three of the six directions of a node face the sun, taken as half. For comparison, the valley draws 174,673 for the eye itself (¹³⁸).

- **The same nodes, the same level, the same morph.** The pass takes the nodes that are resident for the eye and `morph.wgsl` with **the eye's** place, not the sun's. Otherwise the land that throws and the land that receives are two shapes, and the ground
  is covered in stripes exactly where levels meet.
- **Only faces towards the sun**, with the direction runs `arena.rs` already has. A face with its back to the sun is dark by itself.
- **Maps 0 and 1 are cut to what the camera sees**, stretched towards the sun, as Cyberpunk does. Maps 2 and 3 are not, since they must still be right when the player turns round.
- **Everything in the way counts, at any height.** A square is a column along the sun's rays. In a canyon 400 blocks deep the rim is far above map 1's sphere but inside its column, so it is drawn, pressed onto the map's near side (`DEPTH_CLIP_CONTROL`;
  without it the vertex stage clamps). So the depth only has to span twice the reach, and 16 bits are enough: 0.03 block in map 3 [C].
- **Who throws:** blocks, tree models, players. **Who does not:** water, the block outline, things in the hand. A dissolving node throws when it is more than half there.
- **Land beyond 1,024 blocks throws through the horizon texture only.** It stores how far the ridge is, so a pixel near by takes the ridge's shade only when that ridge stands outside the maps. Nothing is dark twice.
- **Memory:** 34 MB, and 17 for the second copy of maps 2 and 3 [C]. In classic: none.
- **No sun and no moon** (strength 0, at 03:45 and 20:15): no pass.

### 5.4 A sun that moves, and shadows that must not

The sun goes 0.087 degrees a second [C]. At noon the edge of a shadow thrown from 10 blocks up moves 0.015 block a second; from 100 blocks up 0.15. When the sun is 10 degrees up it is some 33 times that.

1. **The camera moves:** the square has a fixed size and moves in whole texels. Known cure, done.
2. **The sun moves:** its direction for maps 0 and 1 goes in steps of a quarter second, for maps 2 and 3 of one second. At 300 blocks away and 300 blocks of height, one second is 0.45 block, about 1 pixel at 1080p [C].
3. **The filter** is wider than such a step in all four maps while the sun is high, so an edge slides inside its own soft rim.
   **When the sun is under 20 degrees**, some four minutes at each end of the day, maps 2 and 3 are drawn four times a second. At 10 degrees an edge from 100 blocks up then moves 1.2 blocks a step, in a filter of 1.5;
   from 300 blocks up 3.7, in one of 3. Lower still the steps win, and only the fading sun hides them.
4. **Maps 2 and 3** are drawn into a second copy, some nodes a frame, and change places when whole. Each is read with the matrix it was drawn with. Work is spread so that no frame is heavier than its neighbour.
5. **An edit** inside maps 2 or 3 marks them; the next second has it. A block placed near by is in maps 0 and 1 at once.
6. **Fast flight:** the far maps are drawn again when the eye has moved 1/16 of their reach, at most four times a second.

If the edges still crawl, the next lever is to keep the previous direction's map and slide from one to the other, at the price of a second read. §9 looks at all three forms, in motion.

**Acne and floating shadows:** the point is pushed out along the face's normal by one and a half texels of its map, and a small slope bias in the pipeline. In map 3 that is 1.5 blocks, so a single block's shadow starts late beyond 512 blocks, where a block is
under two pixels.

### 5.5 Modern: depth first, then corner shade

- **The depth-pass** draws the opaque scene once with the vertex stage only. The main pass then shades each pixel once (`Equal`; dissolving nodes stay outside it and test as now). Positions must come out bit for bit the same: `@invariant` in both.
- **GTAO**, XeGTAO's published shader (MIT) at Medium, on that depth, rewritten in WGSL. It makes its own normals and works without TAA, on its own small blur; its makers have archived it, so it is ours from then on. It darkens **the ambient part only**, never the sun or a lamp. It adds what the vertex cannot know: shade under a tree, at the foot of a cliff, between a player's feet and the ground.
- To avoid double dark corners the vertex's corner shade is halved in strength under GTAO. PROVISIONAL, by picture.
- **Beyond 1,024 blocks** it fades out: the far land's steps would turn into dark lines.

### 5.6 Modern: water

The surface is flat, has no waves, and stands at many heights: the sea, lakes, and rivers that go down in steps.

- **The colour of the main pass is copied** when water is in view. In the water's own shader the mirrored ray walks through the depth it already reads: at most 24 growing steps, then 4 to close in.
- **How much mirror:** the known rule for water (Schlick, 2% straight down, all of it at a grazing look). Nothing is invented and nothing is blurred: a flat surface needs no denoiser.
- **A miss** takes the colour of the sky and haze in the ray's direction, faded in over the last tenth of the screen so there is no hard border.
- **Its known fault:** look down at a lake and the mountain above the screen's edge is not in the water. With rays, those pixels send one ray.
- **The rival is the mirrored second scene.** Elsewhere that is called too dear; here a whole frame of the scene is 0.18 to 0.26 ms on the laptop (¹³⁸). For one sheet of water it would be both cheaper and better. It lost on rivers: each step is another height,
  and each height another scene, or else a sheet without a mirror beside one with. §9 measures both, and its rule can turn this round.

### 5.7 Modern with rays

- **The structure:** one per node of levels 0 to 3, from faces the game already meshed, with positions of their own beside the packed vertex: 40 MB at 8 bytes a vertex for 2.5 million triangles, 60 at 12 [C]. The structures themselves: 100 to 250 MB [E]. The laptop has 8 GB.
- **Built** on the frame a mesh arrives, at most 64,000 triangles a frame, near ones first; the top level each frame, 1,267 to 1,536 nodes [R ¹³⁸].
- **It stands still where the picture morphs.** Beyond 96 blocks a drawn vertex may be off from the traced one by up to a step of its level. For bounced light that is nothing. For a mirror beyond 96 blocks the ray's hit can be a block off, on a surface seen at a slant.
  It is why sun shadows are **not** traced: there every such gap is a stripe.
- **Mirror rays:** one for each water pixel the march missed. At a hit: the face's texture at a small level, its light from the vertex, one read of the shadow map.
- **Probes:** two grids round the eye, 32 x 16 x 32, 2 and 8 blocks apart, moving with it in whole steps; 64 rays a probe, a quarter of the probes a frame. The published method: small eight-sided maps of light and of distance, which stop light from passing
  through walls. Block walls are at least a block thick and the finest grid is 2 apart, so leaks should be rare [E].
- **What they replace:** inside a grid, `ambient * max(sky, floor)` becomes the probes' light, with the same floor. Beyond it, classic's sum, over a soft edge. So a white room gets light from its one window, and a canyon's shaded wall glows with the lit wall opposite.
- **A block taken away** lets light in at once in the level and the maps, and over about half a second in the probes. The rules never wait for that.
- **Without rays** none of this exists: no buffer, no structure. Modern is whole without it.

## 6. Budgets

### 6.1 The laptop, GPU milliseconds a frame

| | 1080p | 1440p | How |
|---|---|---|---|
| Classic, as now | 0.18 to 0.26 | 0.25 to 0.45 | [R ¹³⁸]; 1440p [C], by pixels at most |
| Shadow maps drawn | 0.1 to 0.3 | the same | [C] 170,000 triangles, at worst 365,000, at 0.4 to 0.6 ns, and 0.02 a pass. The rate from `--bench 64`: 1.1 million in 0.655 ms with colour [R] |
| Shadow maps read | 0.15 | 0.27 | [C] MJP's 0.4 ms by TFLOPS is 0.1; half more for the place and choice of map |
| **In between adds** | **0.25 to 0.45** | **0.4 to 0.6** | |
| **Budget, in between adds at most** | **0.8** | **1.0** | |
| Depth first | 0.10 | 0.12 | [E] half a valley frame |
| GTAO, Medium | 0.21 | 0.37 | [C] from the RTX 2060's 0.56 at High |
| Colour copied | 0.08 | 0.14 | [E] |
| Water's march, half the screen water | 0.6 | 1.1 | [C] Frostbite's 1.4 ms without its blur, from PS4 by TFLOPS, at full size |
| **Modern without rays, whole frame** | **1.4 to 1.7** | **2.4 to 2.8** | |
| Structures built | 0.5 | 0.5 | [E]; NVIDIA's ceiling is 2 |
| Mirror rays, a quarter of the screen | 0.4 | 0.7 | [E] |
| Probes, fresh light | 1.2 | 1.2 | [C] RTXGI's 1 ms from the RTX 2080 Ti |
| Probes, read | 0.15 | 0.27 | [E] |
| **Modern with rays, whole frame** | **3.7 to 4.0** | **5.1 to 5.5** | |
| **Budget, modern: without rays / with rays** | **2.5 / 4.5** | **4.0 / 6.0** | At 120 Hz a frame has 8.33 |

- **CPU:** the maps need their own culling: the near two each frame, 0.03 to 0.06 ms [E]. Today a whole frame is 0.13 to 0.15 (¹³⁸). Budget: 0.06 more.
- A budget that is broken is a lever pulled, in the order of §9.4; it is not moved.

### 6.2 In between on weaker machines

| Machine | In between adds, 1080p | Then | How |
|---|---|---|---|
| **M3** | 0.8 to 1.2 ms | 400 to 640 FPS where classic has 757 to 1,292 [R] | [C] 155,000 more triangles at 1.0 to 1.6 ns; four more smooth values at up to 0.13 ms each (⁶⁰) and the reads. Its colour stage has a cliff nobody has mapped, so this can be far off |
| **Built-in graphics of a laptop** | 2 to 3.5 ms | some 4 to 5.5 ms a frame | [C] XeGTAO's own table puts an i7-1195G7 at 4.3 times an RTX 2060, so about 7.7 times the laptop |
| **GTX 1060 Max-Q** | 0.8 to 1.5 ms | well over 60 FPS | [C] about three times the laptop. No rays |

So in between is within reach of all three at 60 Hz. **The gate of 1,000 FPS stays a matter of classic**, and `--bench` runs classic unless told otherwise.

## 7. Which mode the game picks

1. **A new player starts in classic.** The benchmark that already chooses the far quality runs as a child of the game (`settings.rs`, `needs_tuning`). It now also tries the light.
2. **By time, never by the card's name.** A list of names is wrong for the next card, and for a laptop card at 35 W.
3. **The order:** far quality first, up to Medium. Then in between, modern, modern with rays, on that quality. The far quality above Medium is tried last, with the mode that won. So nobody gives up the far mountains for a mirror.
4. **The rule:** a mode fits when, at the benchmark's eyes and at a lake, at the window's own size, the mean frame is at most 60% of what the screen's rate allows and the p99 at most 100%. The 40% is for a busier place, a warm laptop and other people's bases.
5. **On the laptop, by the estimates:** 60% of 8.33 is 5.0 ms at 1440p. Modern without rays fits; with rays (5.1 to 5.5) just does not. The player can turn it on.
6. **Rays** are only offered when the adapter says it has them, on Vulkan. **They are never turned on by the game**, however fast it is, while wgpu calls them experimental. That is a switch with one plain sentence beside it.
7. **While playing,** `FrameWatch` steps down when frames are missed: rays, then modern, then in between, then the far quality. Never up by itself.
8. **What the player can change,** in the options: `Light: Classic / Shadows / Modern`, `Rays: off / on` where the card has them, and `the benchmark chooses`. A choice by hand stands. No sliders for map sizes or filters.
9. **Changing it while playing** never freezes the game: the old mode is drawn until the new pipelines are there.

## 8. In valleys, canyons, caves and forests

| Place | What could go wrong | What is done |
|---|---|---|
| A canyon hundreds of blocks deep | The rim is outside the map, and the floor lies in the sun | The column reaches any height (§5.3); a rim farther than 1,024 along the ray: the horizon texture |
| A valley at dusk | A ridge 3 km away throws a shadow over it | The horizon texture. Its edge is soft and, per `LIGHT.md` §8, up to 17 degrees off in direction |
| A forest | Leaves throw thousands of small edges | Maps 0 and 1 hold them; the filter closes gaps under a texel, so far woods are evenly dark |
| Level borders | The tree of blocks becomes a model, and its shadow jumps | The model casts from the same distance the eye sees it; the test is `lod_consistency` with the shadows on |
| A cave | Light leaks through the roof | No sun where the sky level is 0 |
| Night | Black on black | The moon casts at its strength of 0.12. The owner on night: *"schaduwen en contouren zijn gaaf"* |

## 9. The throwaway measurement

A branch `scratch/light-modern`, never merged. It may be ugly; it may not be another scene. One to two days of work for one machine [E].

### 9.1 What to build

| Switch | What it does |
|---|---|
| `--shadows off / near / all` | Maps 0 and 1; and maps 2 and 3, first drawn whole each frame, then spread over a second |
| `--shadow-size 1024 / 2048 / 4096`, `--filter 1 / 3 / 5` | Nodes only: no trees, no players |
| `--sun-steps frame / quarter / slide` | §5.4's three forms |
| `--ao off / medium / high` | The depth-pass and XeGTAO |
| `--water flat / march / mirror` | §5.6: the march; and one mirrored scene for the largest sheet in view |
| `--rays off / sun / water / probes` | Vulkan. Levels 0 to 2, built once at the start and timed. `sun`: one hard ray a pixel. `water`: one ray a water pixel. `probes`: 4,096 probes of 64 rays that write to a buffer nobody reads. It answers "how many rays a millisecond", not "how does it look" |

Each new pass gets its own pair of timestamps.

### 9.2 Where and how

- **Eyes:** the gate's valley, pass, peak and flight; a lake shore with water over half the screen; a river that goes down in steps; a forest floor; the floor of a giant canyon (`PHASE3` §12.21); a cave. The five new ones are written down as coordinates in the branch.
- **Hours:** 10:04, and 05:15 with the sun 16 degrees up; for the shadows also 04:45, 10 degrees, and midnight.
- **Sizes:** 1920 x 1080 and 2560 x 1440.
- **Runs:** three of each side, in turns, on mains, nothing else running, no agents. All written down, as in `LIGHT.md` §11.3.
- **Write down:** GPU ms a pass; whole frame, mean and p99; CPU ms; triangles and nodes a map; MB; build time of structures; and for the shadows a clip of 20 seconds with a still camera while the clock runs at its true speed, at 10:04 and at 04:45, and one walking.
- **The M3, when it is free:** `--shadows` only. FPS on and off, since its timestamps do not work.

### 9.3 The rules, written before the numbers

Times are at 1080p on the laptop, the mean of three, at the worst eye that is not named otherwise.

| Compare | Rule |
|---|---|
| In between as designed, with classic | At most 0.8 ms more: built so. Over: §9.4, in that order |
| Maps 2 and 3 spread, with drawn whole each frame | Whole each frame costs under 0.3 ms: do that, it is simpler and has no second copy. Else spread; and its p99 may be at most 5% above the mode without them |
| The three forms of a moving sun | The first of `quarter`, `frame`, `slide` in whose still-camera clip no edge pixel goes to and fro (dark, light, dark within one second) in more than 0.1% of the frame's pixels. None: `slide`, and the report says so |
| Traced sun with the maps | Traced wins in modern only if it is under half of the maps' whole price **and** shows no stripes beyond 96 blocks. Otherwise it is not spoken of again |
| Water: `march` with `mirror` | `mirror` wins if it is cheaper at the lake **and** the river's other sheets without a mirror look right to the second opinion. Cheaper but not right: the march stays |
| GTAO Medium | At most 0.4 ms with its depth-pass: built. Over: Low. Still over: left out, and modern is shadows and water |
| Rays | 1 million water rays under 1 ms, probes under 1.5 ms, and no driver fault in an hour: §5.7 is built. Any of the three missed: rays wait for the next wgpu, and modern ships without |
| In between on the M3 | Holds 120 FPS at all eyes: offered. Else maps of 1,024 and the 3 x 3 filter on it, measured again |

### 9.4 The levers, in order

1. The 3 x 3 filter. 2. Map 1 every second frame. 3. Map 1 to 128 blocks. 4. Maps of 1,024 texels. 5. Maps 0 and 1 only, with classic's shade beyond 160. For modern: 1. the march at half size, 2. GTAO at Low, 3. one probe grid, 4. an eighth of the probes a frame.

## 10. Building it

Each step is one PR with its rows in `BENCHMARKS.md`. In every step the goldens of classic do not move: that is the test that a mode that is off is off. Pictures of every look go to a second opinion, as `CLAUDE.md` asks.

**Step 0. The throwaway** (§9). Sees: nothing. After it: this document gets the numbers, and §2 is corrected by the rules.

### 10.1 In between

**Step 1. Shadows near by.** *The first thing he sees.*
- **Sees:** every block, wall and hill within 160 blocks throws a real shadow, that moves with the sun. Only with `--light-mode shadows` (`--light` is taken: `LIGHT.md` step 7).
- **Files:** `render/src/shadow.rs` (new: the squares, the snapping, the cut), `shaders/{shadow,shadow_read}.wgsl` (new), `scene.rs`, `render.rs`, `arena.rs`, `culling.rs`, `sky.rs`, `shaders/{mesh,water,face}.wgsl`, `app/src/{main,bench}.rs`.
- **Costs:** 0.2 to 0.35 ms at 1080p [C]; 17 MB. Classic: 0.

**Step 2. Shadows to a kilometre.** After 1.
- **Sees:** the canyon's floor lies in the shadow of its rim; no border at 160 blocks.
- **Files:** `shadow.rs` (the far two, the second copy, the spreading), `scene.rs`, `shaders/shadow_read.wgsl`. Costs: 0.02 to 0.1 ms; 34 MB more.

**Step 3. Trees and players.** After 2.
- **Sees:** a tree's shadow has the tree's shape at every distance; his own shadow walks with him; far land goes over into the maps without a line.
- **Files:** `render/src/{trees,far_trees,figure,far}.rs`, `shaders/{trees,far_trees,figure,far,cover,dissolve}.wgsl`. After `LIGHT.md` step 13 the ridges join; without it the far land has classic's light. Costs: up to 0.1 ms [E].

**Step 4. The game picks.** After 3.
- **Sees:** on a good GPU the shadows are on at the first start; `Light` in the options.
- **Files:** `app/src/{settings,options,bench,caps,main}.rs`. Costs: some 20 seconds more in the first benchmark [E].

**Here one can stop:** in between is whole.

### 10.2 Modern

**Step 5. Soft corners.** Sees: soft shade under trees, along cliffs, in every room. Files: `render/src/ao.rs`, `shaders/ao.wgsl` (new), `scene.rs`, the scene shaders; `check-single-render-path.sh` learns `begin_compute_pass`, with its fixture. After 4. Costs: 0.3 / 0.5 ms.

**Step 6. Water mirrors.** Sees: mountains, sky and shore in the lake. Files: `water.rs`, `shaders/water.wgsl`, `scene.rs`. After 4; does not need 5. Costs: 0.7 / 1.25 ms with water over half the screen, 0 without water in view. `Modern` appears in the options, and the benchmark tries it.

**Step 7. Rays, the ground work.** Sees: `--caps` says whether the card can; nothing else. Files: `render/src/rays.rs` (new), `render/src/{lib,arena}.rs`, `app/src/caps.rs`. The first `unsafe` for this reason, in one function with the reason beside it. After 6. Costs with the switch on: 0.5 ms, 150 to 300 MB.

**Step 8. The mirror's holes.** Sees: looking down at a lake, the mountain behind it is there. Files: `rays.rs`, `shaders/water.wgsl` with a small `ray_hit.wgsl` (new). After 7. Costs: 0.4 / 0.7 ms.

**Step 9. Light that bounces.** Sees: a room with one window is lit softly throughout; a shaded wall opposite a sunny one is warm. Files: `render/src/probes.rs`, `shaders/probes.wgsl` (new), the scene shaders. After 7. Costs: 1.35 / 1.5 ms, about 10 MB.

### 10.3 Tests, and the mistake each one catches

| Test | Step | Goes red when |
|---|---|---|
| `classic_builds_nothing_of_the_other_modes`: a renderer in classic counts its pipelines, textures and bytes | 1, and every step | a mode that is off makes anything |
| All goldens of classic, unchanged | every step | the shared shader changed for everyone |
| `a_shadow_lies_where_a_ray_to_the_sun_is_blocked`: 2,000 points in a world of blocks, the map against a walk through the blocks on the CPU, outside a rim of two texels | 1 | a wrong matrix, sun, or map number; a bias so big that shadows float |
| `a_lit_plain_has_no_stripes`: a flat ground, 5 to 73 degrees of sun, all four maps | 1, 2 | too little bias |
| `the_map_moves_in_whole_texels`: the eye moves 0.01 block a hundred times, the ground's shadow keeps its edge to the bit | 1 | shimmer when walking |
| `casters_morph_with_the_eye`: a pass drawn from the sun and one from the eye give the same vertices for a node in the morph band | 1 | morphing with the sun's place: stripes where levels meet |
| `the_rim_throws_onto_the_canyon_floor`: 400 blocks deep, the sun at 45 degrees | 2 | casters above the sphere are culled |
| `a_far_map_is_never_seen_half_drawn`: stop after every frame of a spread redraw | 2 | the two copies change places too early |
| `an_edit_reaches_every_map`: take a block out of a roof, wait 1.5 seconds | 2 | the far maps forget to redraw |
| `no_frame_draws_the_far_maps_at_once`: triangles a frame over ten seconds | 2 | a spike each second |
| `no_sun_in_a_sealed_cave`: sky level 0, a roof of one block, the sun low | 1 | a leak |
| `nothing_is_dark_twice`: a point behind a ridge at 900 and at 1,100 blocks | 3 | map and horizon both count |
| `lod_consistency` with shadows on | 3 | a tree's shadow jumps between block and model |
| `rules_do_not_read_the_picture`: `light_at` and the world's hash after 600 ticks in all modes; and the grep that keeps `sim` and `world` from `render` | 4 | the mode changes the game |
| `the_choice_by_hand_stands`, `a_slow_mode_is_not_picked`, `rays_are_never_picked` | 4, 7 | the benchmark overrules the player, or p99 is ignored |
| `ao_leaves_the_sun_alone`: a corner in full sun with ambient 0 is the same with and without | 5 | GTAO darkens the sun |
| `depth_and_colour_agree`: the main pass with `Equal` loses no pixel, in the morph band too | 5 | the two vertex stages differ by a bit: holes |
| `a_post_stands_on_its_mirror`: a red post at a lake is mirrored below its foot, at three heights of water | 6 | a wrong plane, or the height fixed to the sea |
| `no_water_no_copy` | 6 | the copy is made always |
| `a_ray_finds_what_the_eye_finds`: 2,000 rays against the drawn depth within 96 blocks | 7 | positions wrong for a node, a level or a direction |
| `no_rays_no_buffers`: a device without the feature | 7 | modern needs the feature |
| `a_dark_room_stays_dark` and `a_white_room_with_a_window`: walls a block thick, after 120 frames | 9 | leaks; or no bounce at all |

Tests that need rays run on a machine that has them and say "skipped, no rays" elsewhere. CI has none, so the PR says on which machine they ran.
**Golden pictures**, one a step: noon and dusk at the valley, the canyon's floor, a forest, the lake.

## 11. Choices filled in

What the player notices, chosen by us, to be changed by the owner's word. All PROVISIONAL.

| Question | What we build | Other real choices | Where to change it |
|---|---|---|---|
| How soft is the edge of a shadow? | A little: a quarter block near by, about one block at 100 blocks away | Hard, true to the blocks (filter 1); wider with height, like a hazy day | `FILTER_TEXELS`, `render/src/shadow.rs` |
| How far do things throw real shadows? | 1,024 blocks, where the blocks end; mountains beyond it softly | 512, cheaper; 160 on slow machines | `MAP_REACH`, `shadow.rs` |
| How long do shadows get in the evening? | As long as they truly are, while the sun fades to nothing | Stop at 8 times the height, tidier and less true | `Sky::at` for the direction, `sky.rs` |
| How dark is shade by day? | The sky's light only: about 65% of the brightness on screen of the sunny ground beside it | Darker, more drama; lighter, kinder to building | the ambient column of the table in `sky.rs`, shared with classic |
| Does the moon throw shadows? | Yes, faint and blue | No: cheaper at night | `MOON_CASTS`, `shadow.rs` |
| Does he see his own shadow? | Yes | No, as in some first-person games | the figure list, `scene.rs` |
| A lake's floor in the sun? | Brighter than in classic: only the water's colour dims it | As dark as classic | the sum of §5.2, `mesh.wgsl` |
| How like a mirror is water? | As real water: clear when looking down, a mirror towards the far shore | Half as strong, calmer; always a bit of mirror | `MIRROR_MIN`, `MIRROR_MAX`, `water.wgsl` |
| Does the mirror ripple? | No, the water is flat as now | Small waves; asks for a design of water's look as a whole | not there |
| How dark do corners get in modern? | A little more than classic, and softer | Strong | `AO_STRENGTH`, `ao.rs` |
| How far does light bounce into a cave? | The published method's own strength, never under `CAVE_FLOOR` | Weaker, so that caves stay frightening | `BOUNCE`, `probes.rs` |
| Which mode at the first start? | The best that leaves 40% of the frame free. Classic until that is known | Always classic, with a hint; always the most beautiful that reaches the screen's rate | `ROOM_LEFT`, `app/src/settings.rs` |
| What goes first on a slow machine? | The light's mode, then the far sight | Far sight first | `FrameWatch`, `app/src/options.rs` |
| Rays by themselves? | Never, only by the player's switch | On when the benchmark allows it | `settings.rs` |
| What are the modes called? | Classic, Shadows, Modern | | `options.rs` |

## 12. Left out, and why

| What | Why |
|---|---|
| Sharp shadows from torches | Six maps a lamp. The level a block already goes round corners softly |
| TAA, FSR 2, DLSS | Motion vectors and jitter from every pass, for pixels we are not short of. Worth its own design if edges bother the owner |
| Traced sun shadows | §5.7: stripes where levels morph, and a denoiser for soft edges. Measured once, in §9 |
| ReSTIR GI, radiance cascades, a Lumen of our own, voxel cones | §3.2: too dear for the laptop, or no shipped proof, or a system as big as this whole document |
| Bounce in screen space | No rays needed, about 1 ms, so it is the best answer for a card without rays. But light goes out when its wall leaves the screen, and in a cave that is every turn of the head. First to look at again if rays fail §9 |
| Our own ray marcher through a grid of blocks | It would work on every card. The owner: no reinventing of ray tracing |
| Contact shadows from the depth | A texel of map 0 is 1/20 of a block; nothing in the game is finer yet |
| Edges that widen with height | Two to four times the reads; the sun is small, 10 blocks up gives a tenth of a block |
| Beams of light, clouds' shadows, bloom, a new colour curve | Looks nobody asked for. Each is easier once the maps are there |
| Shadows in the haze and in the water's depth | The same |

## 13. Where this design is weakest

1. **A slow sun over a fixed grid.** Nobody was found who publishes how it looks at 0.087 degrees a second. The steps of §5.4 are reasoned, not seen. If it flickers, the second read of `slide` comes on top.
2. **The estimates.** Almost all rest on TFLOPS across ten years of cards. The triangles of a map rest on "half face the sun" and "the camera needs less than half of map 1". A forest or a town of players can break both.
3. **The M3.** Four more smooth values and a read a pixel is what ⁶⁰ warned for. The sum of single costs may miss a cliff. If it does, classic is what that machine gets.
4. **Rays through wgpu.** Metal's code is nine months old, the SPIR-V writer was repaired in the version we use, and the feature is `unsafe`. The whole of §5.7 may have to wait.
5. **The march against the mirror.** By our own numbers the mirrored scene is a serious rival; it lost on rivers, by argument.
6. **Two shades that must meet at 1,024 blocks:** sharp and in the sun's true direction on one side, soft and up to 17 degrees off on the other. At dusk, over a long slope, it may show.
7. **Twice the pipelines.** Each scene shader gets a second and a third form. §5.1 keeps the text one, but each change must be tried in all modes; the goldens are the only guard.
8. **The sky level and the sun are now apart.** Two edges can be seen side by side under a roof: the level's soft one and the shadow's sharp one. It is how a lit room looks, but nobody has looked at it here.

**What could not be found or opened:** milliseconds for Cyberpunk's shadows, for Days Gone's, for Unreal 5's and for either Teardown analysis; the Killzone and Unreal blog pages (too big, or refused); traced sun shadows without their denoiser; anything measured on an RTX 4060 laptop; any block game's hardware rays, by pass.
