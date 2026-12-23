# Steel beside iron: three variants

The same scene, eye and size in each picture, rendered by the engine's own
golden harness (`metal_icons_tell_steel_from_iron`): the hotbar shows, left to
right, an iron ingot, a steel ingot, an iron pick, a steel pick, a steel axe, a
steel shovel, a block of iron, the blast furnace and the furnace. The picture is
cropped to the bar and enlarged three times without smoothing. Iron is the same
in all three; only the steel changes.

- `steel_a_colour_only.png`: steel is dark and cool, with the same shapes as iron.
- `steel_b_own_head.png`: dark and cool, and a heavier pick head with a point at each end; a notch in the bar.
- `steel_c_bright_edge.png`: dark and cool, with a bright edge along every lit side. This is the default in the pull request.

## Pick heads, before and after

- `picks_before.png`: the wooden, stone, iron and steel picks (left to right) as they were: two rows along the diagonal, every second pixel empty and taking the outline's dark colour, so the head reads as a checkerboard.
- `picks_after.png`: the same four picks with a closed crescent, three pixels thick in the middle and two at the points. Same order, same 10x scale, no text.
- `picks_after_mirrored.png`: the final heads. One arm is drawn and mirrored over the handle, so both arms are the same shape and the outline is closed on both sides; the first crescent (`picks_after.png`) still had a checkerboard on the upper-left arm. Same order and scale, no text.
