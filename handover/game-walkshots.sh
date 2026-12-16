#!/bin/zsh
S=$LEAD
B=$S/scratch/bench-1216/cubara-speel
O=$S/scratch/frames-1216
for x in 0 60 200 600 1500 4000; do
  $S/gpu-serial $B --screenshot $O/speel-$x.png --stand $x,0 --look 1,-0.05,0 --size 1600x900
done
