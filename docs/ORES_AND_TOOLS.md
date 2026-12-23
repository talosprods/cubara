# What the ores are for

**Status: the design to build from**, written on 23 December 2026. Nothing of it is in the game yet. The owner wants open gaps filled
logically, not asked (`PHASE3_ARCHITECTURE.md` §12.22.9), so nothing here waits for an answer. A value he did not give is marked
**PROVISIONAL**, stands in one place, and is in the table of §15. He sees the result, and his word replaces ours.

**Two groups, kept apart.** *Now* (§3 to §8): what is built together with the rock layers and makes each new ore useful the day it lies in the
ground. *Later* (§10): automation, magic, trade and the nether, each with a design of its own. Of those this document only keeps the place.

**Labels on numbers.** [R] from this repository. [M] measured, in [`ROCK_LAYERS.md`](ROCK_LAYERS.md). [S] from a source, with the page.
[C] calculated from the others. [E] estimated: nobody measured it. "RL 7" is pull request 7 of `ROCK_LAYERS.md`. An ingot is an ingot of its metal.

## 1. What the owner said

- The ladder: no bronze (*"Brons hoeft niet"*), no lapis (*"kan weg"*), no iron tools. *"Staal maak je door een iron block (9 iron) in een speciale
  furnace te smelten. Daardoor is de stap naar staal tools groter, waardoor koperen tools echt een functie hebben."*
- The price: *"zou zeggen tbh dat ijzer makkelijk te krijgen is, maar dan wel de 9 ratio"*. So the price of steel is in the work, not in the search.
- Iron: *"Voor de rest kijken we waar koper logisch is ipv ijzer. [...] Denk dat we per recept even moeten kijken, maar iron blijft zeker wel bestaan."* §9 does that.
- Copper and the power ore are both automation; rails are made of the two. Gold is magic: potions and enchanting. Coal stays as it is: *"goed en logisch"*.
- Diamond is the *"classic beste overworld tool"*, and the way to the nether and to enchanting. The nether itself: *"laten we nog even liggen voor nu"*.
- Emerald is a currency and *"hoeft niet echt veel voor te komen"*. Quartz is only a building block.
- One day a world after the end: *"daar moeten ook een hogere tier tools inzitten nog, maar dat moet er echt bij komen"*. Room for it, nothing built.
- Finding: *"je graaft gewoon en komt het tegen. prima als dat een half uur graven duurt voordat je iets specifieks hebt"*. How rare an ore is: *"komt later wel. even kijken wat werkt"*.
- The measure for all of it: *"Eigenlijk willen we de meeste van die features ook hebben"*, about what the classic voxel game has today. And carrying several sets of armour is a nuisance nobody should need.

## 2. What the player gets

1. **Seven ores, and each has a job no other ore does.** Coal is fire. Copper is the first metal. Iron becomes steel. The power ore moves things. Gold is
   magic. Diamond is the best there is. Emerald is money.
2. **Five steps, and every step is felt.** Wood, stone, copper, steel, diamond: a block of rock takes 1.1, 0.6, 0.4, 0.3 and 0.2 seconds, a pick lasts 25 metres of tunnel, 75, 200, 1,125 and 2,250, and
   copper, steel and diamond each open what the step before could not win.
3. **Steel is work.** Nine iron make a block, the block goes into a furnace of its own with one coal, and one bar of steel comes out.
4. **A pick for rock, an axe for wood, a shovel for soil.**
5. **One suit of armour, on the body and not in the bag.** It takes its share of a fall, so it is worth having in a land of canyons, before there is anything that attacks.
6. **Things for the house:** a chest, blocks of every metal and gem, smooth stone, a lantern, a compass that points home, a clock that tells the hour under the ground, a bucket.
7. **No step asks more than half an hour of digging.** §5 has the sums, and the one number that had to move to make it so.

## 3. The first ten hours

Told for one player who also builds and looks around. The minutes of digging are §5's [C]; the hours are an estimate that half of an hour is digging [E]. A day lasts 50 minutes and a season four days
[R], so ten hours are a spring, a summer and an autumn.

**The first day.** You start on a spring morning. Three logs by hand, a second and a half each, are a bench, a few sticks and a wooden pick. Three cobble make the first stone tool, and with a stone axe and shovel
wood and soil go four times as fast as by hand. After half an hour it gets dark and it is not nice outside. So you do what this game is about: you dig down through your own floor. Every ten
or twenty blocks the rock changes colour. Your shaft passes some ore every three or four minutes, and the rock around it says which: black is coal, the reddish brown of terracotta is iron, orange is copper.
Coal is what you want tonight: it burns eight times as long as a plank and makes torches.

**The first hour: copper.** You meet a bed of orange rock and follow it down. Near the surface you dig about ten minutes for a cluster of eleven; a hundred blocks in, eight minutes for one of
twenty-eight. The ore melts in the furnace you already have. **Seven copper are a pick, an axe and a shovel**, and the difference is there at once: rock breaks in two thirds of the time, and the pick lasts
200 metres where the stone one lasted 75. Copper opens the ore in the dark red rock and in the yellow: the power ore and gold. Three more copper are a bucket, and the water of the valley comes to your house.

**The second hour: iron, and the first steel.** Terracotta rock is the commonest rock that holds anything, so iron is not hard to find. No tool is made of it. But five iron, a furnace and three smooth stones are
**the blast furnace**, and twenty-seven iron are three blocks, that become three steel. All in all 32 iron, 6 coal and two and a half minutes of fire: with a copper pick a hundred blocks in that is seven
minutes of digging, near the surface it is over twenty. What you hold then digs a third faster than copper and lasts a kilometre of tunnel. It feels like a machine, and you made it in four steps.

**The third to fifth hour: the suit.** An axe and a shovel of steel are 36 iron more. A suit is 24 steel, 216 iron, 38 coal: three or four clusters 200 blocks in, twelve minutes of digging, and a quarter of an hour of fire
that burns while you dig on. You make it piece by piece, the chestplate first. In a full suit a fall of thirty blocks costs about half your hearts, where it used to kill. Your bag is full all the time, so there is a chest, and then a row of
them; there are blocks of iron in the wall because you can, a lantern over the door, and a compass, because by now you have walked a long way.

**The sixth hour: diamond.** Only a steel pick wins it. Going straight down you pass a bed of white-blue rock about every 230 blocks. You follow it down, and five to eight minutes later there are eight to sixteen blue stones in the wall.
Three are a pick that lasts longer than everything you had together. Seven are all three tools, twenty-four the best suit of this world: another seven to twenty-five minutes.

**The tenth hour.** Leaves have fallen, and at the end of the day the first snow reaches the valley. You have the best tools there are. In a chest lies what waits: gold, for magic; the power ore, for
machines; a few emeralds, for the first village; and diamonds you did not spend, for the gate.

**Why iron still matters without iron tools.** Because all steel is iron: whoever wears steel wears 216 of it. And because what is heavy, strong or magnetic is iron itself: the blast furnace, the
compass, the lantern, blocks; later bars, chains, doors, the anvil, the minecart.

**What only diamond opens.** In the rock of this world nothing: a steel pick wins everything there is. Diamond is the end of this world's ladder and the key to what is after it, the nether and enchanting (§10). The first
block that asks for a diamond pick will be the gate's.

## 4. The rules

### 4.1 The ladder

Ticks a block, with the tool that is for it; 60 ticks are a second. `ticks = hardness / speed`, rounded up, as today [R: `PHASE2_ARCHITECTURE.md` §4.3].

| Tier | Made of | Speed | Rock (135) | Ore (210) | Wood (90) | Soil (45) | Uses | The pick opens |
|---|---|---|---|---|---|---|---|---|
| 0 | the bare hand | 1 | 135 | 210 | 90 | 45 | | |
| 1 | wood | 2 | 68 | 105 | 45 | 23 | 50 | every rock, coal |
| 2 | stone | 4 | 34 | 53 | 23 | 12 | 150 | copper, iron |
| 3 | copper | 6 | 23 | 35 | 15 | 8 | 400 | gold, the power ore |
| 4 | steel | 8 | 17 | 27 | 12 | 6 | 2,250 | diamond, emerald |
| 5 | diamond | 10 | 14 | 21 | 9 | 5 | 4,500 | nothing in this world's rock; the gate, later |
| 6 and up | free | | | | | | | for the world after the end |

- **Every step adds two to the speed.** Wood and stone stay as they are [R].
- **Copper takes the place and the numbers of today's iron pick**: tier 3, speed 6, 400 uses, three ingots [R: `assets/items/iron_pick.ron`]. The pick that is the best today becomes the third of five.
- **Steel lasts nine times the classic game's iron pick**, because there is nine times the iron in it: 250 uses there [S: the classic game's wiki, page Pickaxe], 2,250 here. Both dig 83 blocks for one iron. So the
  price of a block stays what a player of that game knows, and what grew is the step: 27 iron before the first block.
- **Diamond lasts twice as long as steel.**
- **There is no iron tool.** §13 says which step takes today's iron pick away and what happens to one somebody has.
- Five is nowhere in the code. A tier is a number in a file and a metal is a set of files, so the tier above diamond is one day added as copper is now.

### 4.2 Every tool its own work

Today a pick digs everything at its own speed, wood and soil too [R: `tick_mining_for`]. That ends. **A block says which tool it is for, an item says which tool it is, and speed and tier count only where the two
agree.** Elsewhere a tool is as good as a hand: it breaks the block slowly, and a steel axe gets no iron out of iron ore.

| For the pick | For the axe | For the shovel | For the hand |
|---|---|---|---|
| Every rock, stone, cobble, basalt, every ore, blocks of metal, gem and coal, both furnaces, the lantern | Logs, planks, the bench, the chest | Grass of every kind, soil, sand, gravel, mud, podzol | Leaves, torches |

A break that yields something costs one use, whatever the tool; a break that yields nothing costs none [R]. A tool that is used up is gone. There is no repair now (§16).

### 4.3 Copper, iron or steel

One rule a player can feel, instead of a list to learn:

- **Copper does not rust, it conducts, and it is light.** What touches water, what carries a signal, what ticks, and the first tools.
- **Iron is heavy, strong and magnetic.** What holds, shuts, weighs or points.
- **Steel is hard.** What cuts and what stops a blow, and nothing else.

§9 goes through the recipes with it. **The bucket is three copper** by this rule: it touches water. That is settled here and changed in `WATER_FLOW.md`, which had three iron.

### 4.4 The suit

Four places: head, chest, legs, feet. A piece has points, and **every point takes 4% off a blow**, as in the classic game [S: its wiki, page Armor]:

`damage taken = damage * (25 - points) / 25`, rounded up, so a blow that hurts always costs something.

**A fall is a blow** (PROVISIONAL). In the classic game armour does nothing in a fall. Here a fall is the only thing that strikes a player [R: `PHASE2_ARCHITECTURE.md` §13.3], so armour that ignored it would be
useless until there are enemies, and this is a land of canyons. Drowning and lava are no blows: no suit helps there.

| Suit | Points | A fall of 10 blocks costs | Of 20 | Of 30 | A fall that kills |
|---|---|---|---|---|---|
| none | 0 | 7 of 20 | 17 | dead | 23 blocks |
| copper | 10 | 5 | 11 | 17 | 35 |
| steel | 15 | 3 | 7 | 11 | 51 |
| diamond | 20 | 2 | 4 | 6 | 99 |

A canyon's rim still kills [C: walls of 100 to 300 blocks]. A blow costs every piece one use for each four points of damage, at least one [S: its wiki, page Durability].

**One suit is enough.** This is a rule for every design that comes after this one: a better suit is better at everything, and whatever magic adds goes on the suit that is worn. No suit may have something the
others lack, because that is the day somebody carries two. The test of step 4 holds it.
