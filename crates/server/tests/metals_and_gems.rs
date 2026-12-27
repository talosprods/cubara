//! Steps 5 and 6 of `docs/ORES_AND_TOOLS.md` (copper; gold, gems and coal), on the
//! files the game ships.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cubara_server::Server;
use cubara_voxel::rock::{LOOSE, ROCKS};
use cubara_voxel::{
    BlockRegistry, DropRule, ItemId, ItemRegistry, RecipeBook, SmeltBook, Station, ToolKind,
};

/// Everything the four folders of `assets` say.
struct Data {
    blocks: BlockRegistry,
    items: ItemRegistry,
    recipes: RecipeBook,
    smelting: SmeltBook,
}

fn shipped() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

fn load(assets: &Path) -> Data {
    let blocks = BlockRegistry::load(&assets.join("blocks")).expect("blocks");
    let items = ItemRegistry::load(&assets.join("items")).expect("items");
    let recipes = RecipeBook::load(&assets.join("recipes"), &items).expect("recipes");
    let smelting = SmeltBook::load(&assets.join("smelting"), &items).expect("smelting");
    Data {
        blocks,
        items,
        recipes,
        smelting,
    }
}

/// What lies in the world or grows in it: today's ground, what lies loose on a
/// canyon's floor (`LOOSE`), and the rocks and ores of the layers (`ROCKS`), which
/// RL 7 switches on.
fn ground() -> Vec<&'static str> {
    let mut ground = vec![
        "cubara:stone",
        "cubara:grass",
        "cubara:soil",
        "cubara:oak_log",
        "cubara:oak_leaves",
        // The lands' own (`docs/BIOMES.md` §7.4), in a world with biomes.
        "cubara:alpine_flowers",
        "cubara:alpine_grass",
        "cubara:dry_grass",
        "cubara:forest_moss",
        "cubara:jungle_grass",
        "cubara:mud",
        "cubara:podzol",
        "cubara:savanna_grass",
        "cubara:tundra_heath",
        "cubara:tundra_lichen",
    ];
    ground.extend(LOOSE.iter().map(|loose| loose.block));
    ground.extend(ROCKS.iter().map(|rock| rock.block));
    ground.extend(ROCKS.iter().filter_map(|rock| rock.ore));
    ground
}

/// Every item a player who starts with a bare hand can come by, each with the
/// round it is first had in: a round breaks, crafts and melts whatever the
/// rounds before it allow. `never` is left out, as if nothing made it.
fn reach(data: &Data, ground: &[&str], never: &[&str]) -> Vec<(String, u32)> {
    let Data {
        blocks,
        items,
        recipes,
        smelting,
    } = data;
    let item = |name: &str| items.id_of(name);
    let never: BTreeSet<ItemId> = never.iter().filter_map(|n| item(n)).collect();
    let mut had: Vec<(ItemId, u32)> = Vec::new();
    let mut have: BTreeSet<ItemId> = BTreeSet::new();
    for round in 1.. {
        let mut new: BTreeSet<ItemId> = BTreeSet::new();
        for name in ground {
            let block = blocks
                .id_of(name)
                .unwrap_or_else(|| panic!("no block {name}"));
            let held = std::iter::once(None).chain(have.iter().map(|&i| Some(i)));
            let needs = blocks.requires_tier(block);
            if !held
                .map(|h| items.work(h, blocks.tool(block)).1)
                .any(|tier| tier >= needs)
            {
                continue;
            }
            let drop = match blocks.drops(block) {
                DropRule::SameName => item(name),
                DropRule::Nothing => None,
                DropRule::Item(d) | DropRule::Chance { item: d, .. } => item(&d.item),
            };
            new.extend(drop);
        }
        let has = |name: &str| item(name).is_some_and(|i| have.contains(&i));
        for recipe in recipes.iter() {
            let bench = recipe.width().max(recipe.height()) <= 2 || has("cubara:crafting_bench");
            if bench
                && recipe
                    .inputs()
                    .all(|any| any.iter().any(|i| have.contains(i)))
            {
                new.insert(recipe.output.item);
            }
        }
        let fire = have.iter().any(|&i| items.burn_ticks(i).is_some());
        for (station, furnace) in [
            (Station::Furnace, "cubara:furnace"),
            (Station::BlastFurnace, "cubara:blast_furnace"),
        ] {
            if fire && has(furnace) {
                new.extend(
                    have.iter()
                        .filter_map(|&i| smelting.for_input(station, i))
                        .map(|r| r.output),
                );
            }
        }
        new.retain(|i| !have.contains(i) && !never.contains(i));
        if new.is_empty() {
            break;
        }
        had.extend(new.iter().map(|&i| (i, round)));
        have.extend(new);
    }
    had.into_iter()
        .map(|(i, round)| (items.name_of(i).expect("a name").to_string(), round))
        .collect()
}

fn round_of(reached: &[(String, u32)], name: &str) -> Option<u32> {
    reached.iter().find(|(n, _)| n == name).map(|&(_, r)| r)
}

/// **Everything can be made from nothing** (`ORES_AND_TOOLS.md` step 6): an ingot
/// nobody can melt, or an ore whose own tool needs what it gives, shows here.
#[test]
fn everything_can_be_made_from_nothing() {
    let data = load(&shipped());
    let reached = reach(&data, &ground(), &[]);
    let missing: BTreeSet<&str> = data
        .items
        .ids()
        .filter(|&i| i != ItemId::NONE)
        .filter_map(|i| data.items.name_of(i))
        .filter(|n| round_of(&reached, n).is_none())
        .collect();
    // The trees that stand in no land yet (`BIOMES.md` step 5): of each its log, its
    // planks, its leaves and its sapling. When they grow, this list goes.
    // By their whole names: the rainforest's turf starts like a jungle tree's.
    let kinds = ["acacia", "birch", "giant", "jungle", "spruce"];
    let of_a_tree: BTreeSet<String> = kinds
        .iter()
        .flat_map(|k| ["log", "plank", "leaves", "sapling"].map(|w| format!("cubara:{k}_{w}")))
        .collect();
    let (to_come, missing): (BTreeSet<&str>, BTreeSet<&str>) =
        missing.into_iter().partition(|n| of_a_tree.contains(*n));
    assert_eq!(to_come.len(), of_a_tree.len(), "{to_come:?}");
    // What nobody comes by, and why: a block that gives something else when
    // broken, and the iron pick, which only worlds of before still hold (§12.3).
    let never = BTreeSet::from([
        "cubara:alpine_flowers",
        "cubara:alpine_grass",
        "cubara:coal_ore",
        "cubara:copper_ore",
        "cubara:diamond_ore",
        "cubara:dry_grass",
        "cubara:emerald_ore",
        "cubara:forest_moss",
        "cubara:gold_ore",
        "cubara:grass",
        "cubara:iron_ore",
        "cubara:iron_pick",
        "cubara:jungle_grass",
        "cubara:oak_leaves",
        "cubara:podzol",
        "cubara:power_ore",
        "cubara:savanna_grass",
        "cubara:tundra_heath",
        "cubara:tundra_lichen",
    ]);
    assert_eq!(missing, never);

    let at = |n: &str| round_of(&reached, n).unwrap_or_else(|| panic!("no {n}"));
    assert!(at("cubara:copper_pick") < at("cubara:steel_pick"));
    assert!(at("cubara:steel_pick") < at("cubara:diamond_pick"));
    // Diamond and emerald wait for steel, gold for copper or better.
    let no_steel = reach(&data, &ground(), &["cubara:steel_pick"]);
    for gem in ["cubara:diamond", "cubara:emerald"] {
        assert_eq!(round_of(&no_steel, gem), None, "{gem} without steel");
    }
    assert!(round_of(&no_steel, "cubara:gold_ingot").is_some());
    let neither = reach(
        &data,
        &ground(),
        &["cubara:steel_pick", "cubara:copper_pick"],
    );
    assert_eq!(round_of(&neither, "cubara:raw_gold"), None);
}

/// **Nine to a block and back, nothing lost** (§8): every block of the shipped
/// files that is made of one thing.
#[test]
fn a_block_gives_back_what_it_took() {
    let data = load(&shipped());
    let id = |n: &str| data.items.id_of(n).unwrap_or_else(|| panic!("no item {n}"));
    let pairs = [
        ("cubara:coal_block", "cubara:coal"),
        ("cubara:copper_block", "cubara:copper_ingot"),
        ("cubara:diamond_block", "cubara:diamond"),
        ("cubara:emerald_block", "cubara:emerald"),
        ("cubara:gold_block", "cubara:gold_ingot"),
        ("cubara:iron_block", "cubara:iron_ingot"),
    ];
    let named: Vec<_> = data
        .items
        .ids()
        .filter_map(|i| data.items.name_of(i))
        .filter(|n| n.ends_with("_block"))
        .collect();
    assert_eq!(named.len(), pairs.len(), "{named:?}");
    for (block, piece) in pairs {
        let nine = vec![Some(id(piece)); 9];
        let made = data.recipes.find(&nine, 3).map(|r| r.output);
        assert_eq!(
            made.map(|o| (o.item, o.count)),
            Some((id(block), 1)),
            "nine {piece}"
        );
        let one = [Some(id(block)), None, None, None];
        let back = data.recipes.find(&one, 2).map(|r| r.output);
        assert_eq!(
            back.map(|o| (o.item, o.count)),
            Some((id(piece), 9)),
            "{block} back"
        );
    }
}

/// **A block of coal burns as nine** (§7.5), in the server's own furnace.
#[test]
fn a_block_of_coal_burns_as_nine() {
    let mut s = Server::new();
    s.open(Path::new("cubara-nonexistent-coal-block-fixture"));
    let items = s.items.as_ref().expect("assets").clone();
    let id = |n: &str| items.id_of(n).unwrap_or_else(|| panic!("no item {n}"));
    let nine = 9 * items.burn_ticks(id("cubara:coal")).expect("coal burns");
    // Beside the player the world runs round, so that it ticks.
    let p = s.sim.player(s.local.expect("a local client")).pos;
    let at = [p.x.floor_block() + 2, p.y.floor_block(), p.z.floor_block()];
    s.add_furnace(at);
    let mut furnace = *s.world.furnace_at(at).expect("just added");
    furnace.input = Some((id("cubara:raw_copper"), 1));
    furnace.fuel = Some((id("cubara:coal_block"), 1));
    s.set_furnace(at, furnace);
    s.tick_furnaces();
    let burning = s.world.furnace_at(at).expect("still there").burning;
    assert!(
        burning == nine || burning + 1 == nine,
        "{burning} ticks alight, nine coal are {nine}"
    );
}

/// **A metal above diamond is files and nothing else** (§4.1): a made-up one of
/// tier 6, with its ore, its tool and one rock only that tool opens.
#[test]
fn a_tier_above_diamond_needs_no_code() {
    let dir = std::env::temp_dir().join(format!("cubara-star-metal-{}", std::process::id()));
    for folder in ["blocks", "items", "recipes", "smelting"] {
        std::fs::create_dir_all(dir.join(folder)).expect("a folder");
        for file in std::fs::read_dir(shipped().join(folder)).expect("assets") {
            let file = file.expect("a file").path();
            let to = dir.join(folder).join(file.file_name().expect("a name"));
            std::fs::copy(&file, to).expect("copied");
        }
    }
    let write = |file: &str, text: String| std::fs::write(dir.join(file), text).expect("written");
    for (block, tier, drop) in [("star_ore", 5, "raw_star"), ("star_rock", 6, "star_shard")] {
        write(
            &format!("blocks/{block}.ron"),
            format!(
                "Material(name: \"cubara:{block}\", solid: true, faces: All(\"stone\"), \
                 shapes: [Full], drops: Item((item: \"cubara:{drop}\", count: 1)), \
                 requires_tier: {tier}, hardness: Some(420), tool: Some(Pick))"
            ),
        );
    }
    for item in ["raw_star", "star_ingot", "star_shard"] {
        write(
            &format!("items/{item}.ron"),
            format!("ItemDef(name: \"cubara:{item}\", max_stack: 64, durability: None)"),
        );
    }
    write(
        "items/star_pick.ron",
        "ItemDef(name: \"cubara:star_pick\", max_stack: 1, durability: Some(9000), \
         tier: 6, speed: Some(12), tool: Some(Pick))"
            .to_string(),
    );
    write(
        "smelting/star_ingot.ron",
        "SmeltRecipe(name: \"cubara:star_ingot\", input: \"cubara:raw_star\", \
         output: (item: \"cubara:star_ingot\", count: 1), ticks: 200)"
            .to_string(),
    );
    write(
        "recipes/star_pick.ron",
        "Recipe(name: \"cubara:star_pick\", pattern: [\"MMM\", \" S \", \" S \"], \
         key: {'M': \"cubara:star_ingot\", 'S': \"cubara:stick\"}, \
         output: (item: \"cubara:star_pick\", count: 1))"
            .to_string(),
    );

    let data = load(&dir);
    std::fs::remove_dir_all(&dir).ok();
    let mut ground = ground();
    ground.extend(["cubara:star_ore", "cubara:star_rock"]);
    let reached = reach(&data, &ground, &[]);
    assert!(round_of(&reached, "cubara:star_pick").is_some());
    assert!(round_of(&reached, "cubara:star_shard").is_some());
    let without = reach(&data, &ground, &["cubara:star_pick"]);
    assert_eq!(round_of(&without, "cubara:star_shard"), None);
    let pick = data.items.id_of("cubara:star_pick");
    assert_eq!(data.items.work(pick, Some(ToolKind::Pick)), (12, 6));
}
