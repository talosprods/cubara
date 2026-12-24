//! The beds, as one list of boundaries from the bottom up
//! (`docs/ROCK_LAYERS.md` §1.1).
//!
//! In the middle lies **the table**: the bands of the canyons' [`Stack`], read
//! and never made again. Above and below it lie **pages** of 78 beds, without
//! end, each a pure function of the seed and its number. In a thick bed lie
//! lenses of another rock. Which rock a bed is, a shuffled deck of 26 says.
//!
//! [`Stack`]: crate::map::rock::Stack

use std::collections::BTreeMap;
use std::sync::Arc;

use cubara_voxel::rock::{DECK, ROCKS};

use super::winding::Corner;
use super::{Bed, NUMBERS};
use crate::worldgen::canyon::calm::WHOLE;
use crate::worldgen::canyon::keep::Keep;
use crate::worldgen::map::hashing::hash;
use crate::worldgen::map::rock::{Stack, THICKNESS};
use crate::worldgen::salts::{BED_ROCK, LENS_COUNT, LENS_PLACE, LENS_ROCK, PAGE_ORDER, WEIGHTS};

/// One lens per this much of a bed's thickness, 1/256 block. Set by measuring
/// straight down, not derived: at 40 blocks the rock is visibly busier, with
/// none only 14% of the beds end somewhere.
const LENS_EVERY: i64 = 60 * 256;
/// The most lenses in one bed.
const LENS_MOST: i64 = 3;
/// A lens's thickness where nothing thins it, blocks.
const LENS_THICK: (i64, i64) = (6, 32);

/// Beds of a page.
const PAGE_BEDS: usize = 3 * DECK;
/// The thickness of a page's beds, blocks.
const PAGE_THICK: (i64, i64) = (8, 44);
/// Pages kept: 96,000 blocks of height, and some 7 KB each.
const KEEP_PAGES: usize = 64;

/// The farthest a boundary's weights move it from its place, 1/256 block: 40
/// blocks.
const MOVE: i32 = 40 * 256;
/// The farthest a boundary ever lies from [`Boundary::at`], 1/256 block. A
/// weight is rounded down, so three of them can weigh 3 in 1,024 more than one;
/// a lens's boundary opens by half the lens besides.
pub(super) const REACH: i64 = MOVE as i64 * 1027 / 1024 + 1 + LENS_THICK.1 * 256 / 2;

/// Thickness `k` of the table of thicknesses, its spread of 12 to 150 blocks
/// laid over `blocks` instead, 1/256 block.
fn thickness((least, most): (i64, i64), k: usize) -> i64 {
    let (from, to) = (THICKNESS[0], THICKNESS[THICKNESS.len() - 1]);
    least * 256 + (THICKNESS[k] - from) * (most - least) * 256 / (to - from)
}

/// The thicknesses of a page's beds, each three times in a page.
fn page_thicknesses() -> [i64; DECK] {
    std::array::from_fn(|j| thickness(PAGE_THICK, (2 * j + 1) * THICKNESS.len() / (2 * DECK)))
}

/// Where a bed, or a lens in one, begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Boundary {
    /// What lies on it, up to the next boundary.
    pub(super) bed: Bed,
    /// How much each of the three noises moves it, in 1/1024.
    weights: [i32; 3],
    /// Its place in the stack, 1/256 block: what the list is in order of.
    pub(super) at: i64,
    /// A lens's boundary: half the lens's thickness, down (negative) or up.
    open: i64,
}

impl Boundary {
    /// Its height in the stack at `corner`.
    #[inline]
    pub(super) fn edge(&self, corner: &Corner) -> i64 {
        let [a, b, c] = self.weights;
        let shifts = &corner.shifts;
        let sum = a * shifts[0] + b * shifts[1] + c * shifts[2];
        let open = (self.open * i64::from(corner.open)) >> WHOLE.trailing_zeros();
        self.at + open + i64::from(((sum >> 10) * MOVE) >> 10)
    }
}

/// A shuffled deck of the rocks for every [`DECK`] beds, as indices into
/// [`ROCKS`]: any three in a row differ, also across two decks.
struct Decks {
    /// The seed, with the salt of what is dealt.
    salt: u64,
    made: BTreeMap<i64, [u8; DECK]>,
}

impl Decks {
    fn new(seed: u64, salt: u64) -> Self {
        Self {
            salt: seed.wrapping_add(salt),
            made: BTreeMap::new(),
        }
    }

    /// Card `i` of all decks laid end to end.
    fn card(&mut self, i: i64) -> u8 {
        let decks = DECK as i64;
        let (deck, card) = (i.div_euclid(decks), i.rem_euclid(decks));
        let salt = self.salt;
        self.made
            .entry(deck)
            .or_insert_with(|| Self::deal(salt, deck))[card as usize]
    }

    /// Deck number `deck`: put in order alone, then again after the last two
    /// cards of the deck below. Its own last two stay as they were, so the deck
    /// above can go by them without asking for this one.
    ///
    /// Alone, twice through is enough: what is left goes right the second time,
    /// which goes on for as long as a card finds a swap.
    fn deal(salt: u64, deck: i64) -> [u8; DECK] {
        let below = Self::shuffled(salt, deck - 1);
        let mut cards = Self::shuffled(salt, deck);
        Self::mend_all(&mut cards, &below[DECK - 2..], DECK - 2);
        cards
    }

    /// A deck shuffled and put in order alone.
    fn shuffled(salt: u64, deck: i64) -> [u8; DECK] {
        let sorted: Vec<u8> = ROCKS
            .iter()
            .enumerate()
            .flat_map(|(rock, r)| std::iter::repeat_n(rock as u8, r.cards))
            .collect();
        let mut order: [usize; DECK] = std::array::from_fn(|q| q);
        order.sort_by_key(|&q| (hash(salt, DECK as i64 * deck + q as i64, 11), q));
        let mut cards = order.map(|q| sorted[q]);
        for _ in 0..2 {
            Self::mend(&mut cards, &[], DECK);
        }
        cards
    }

    /// [`mend`](Self::mend) for as long as it finds a swap.
    fn mend_all(cards: &mut [u8; DECK], below: &[u8], free: usize) {
        while Self::mend(cards, below, free) {}
    }

    /// Swap each card that equals one of the two before it with the first card
    /// that leaves both places in order. `below` lies under the first card, and
    /// only the first `free` cards may move.
    ///
    /// Whether any were swapped: some cards find a swap only once others have
    /// found theirs. Every swap leaves fewer cards out of order, so asking again
    /// comes to an end.
    fn mend(cards: &mut [u8; DECK], below: &[u8], free: usize) -> bool {
        let in_order = |cards: &[u8; DECK], k: usize| {
            (1..=2).all(|back| {
                let before = if back <= k {
                    Some(cards[k - back])
                } else {
                    (below.len() + k).checked_sub(back).map(|q| below[q])
                };
                before != Some(cards[k])
            })
        };
        // A card counts in its own place and in the two after it.
        let around = |k: usize| k..(k + 3).min(DECK);
        let mut swapped = false;
        for i in 0..free {
            if in_order(cards, i) {
                continue;
            }
            for j in 0..free {
                cards.swap(i, j);
                if around(i).chain(around(j)).all(|k| in_order(cards, k)) {
                    swapped = true;
                    break;
                }
                cards.swap(i, j);
            }
        }
        swapped
    }
}

/// The boundaries of the beds between `edges`, the lowest being bed `first`.
fn lay(seed: u64, first: i64, edges: &[i64]) -> Vec<Boundary> {
    let salted = |salt: u64| seed.wrapping_add(salt);
    let (mut rocks, mut lens_rocks) = (Decks::new(seed, BED_ROCK), Decks::new(seed, LENS_ROCK));
    let boundary = |number: i64, rock: u8, at: i64, open: i64| {
        let h = hash(salted(WEIGHTS), number, 3);
        let w = [0, 12, 24].map(|bit| ((h >> bit) & 0xfff) as i32 - 2048);
        let sum = w.iter().map(|w| w.abs()).sum::<i32>().max(1);
        Boundary {
            bed: Bed {
                boundary: i32::try_from(number).expect("a bed of a block's height"),
                rock,
            },
            weights: w.map(|w| (w * 1024).div_euclid(sum)),
            at,
            open,
        }
    };
    let mut out = Vec::with_capacity(2 * edges.len());
    for (bed, edge) in (first..).zip(edges.windows(2)) {
        let (from, thick) = (edge[0], edge[1] - edge[0]);
        let rock = rocks.card(bed);
        let own = i64::from(NUMBERS) * bed;
        out.push(boundary(own, rock, from, 0));
        // A bed of `LENS_EVERY` holds one lens, one of half that every other time.
        let chance = (hash(salted(LENS_COUNT), bed, 9) & 0xffff) as i64;
        let lenses = ((thick + ((chance * LENS_EVERY) >> 16)) / LENS_EVERY).min(LENS_MOST);
        for m in 0..lenses {
            let other = [m, 3]
                .map(|card| lens_rocks.card(4 * bed + card))
                .into_iter()
                .find(|&other| other != rock);
            let Some(other) = other else { continue };
            // In the middle half of the lens's own share of the bed.
            let h = hash(salted(LENS_PLACE), 4 * bed + m, 9);
            let at = from
                + thick * (4 * m + 1) / (4 * lenses)
                + ((thick * 2 / (4 * lenses) * (h & 0xffff) as i64) >> 16);
            let half = thickness(LENS_THICK, (h >> 16) as usize & 63) / 2;
            let number = own + 2 * m + 1;
            out.push(boundary(number, other, at, -half));
            out.push(boundary(number + 1, rock, at, half));
        }
    }
    out
}

/// Every boundary of a seed.
pub(super) struct Beds {
    seed: u64,
    table: Vec<Boundary>,
    /// Where the table begins and ends, 1/256 block.
    span: (i64, i64),
    /// How many beds the table has. Bed 0 is its lowest.
    beds: i64,
    /// The thicknesses of a page's beds, and of a page.
    thicknesses: [i64; DECK],
    page_height: i64,
    pages: Keep<i64, Vec<Boundary>>,
}

impl Beds {
    pub(super) fn new(stack: &Stack, seed: u64) -> Self {
        let edges = stack.band_edges();
        let thicknesses = page_thicknesses();
        Self {
            seed,
            table: lay(seed, 0, edges),
            span: (edges[0], edges[edges.len() - 1]),
            beds: edges.len() as i64 - 1,
            thicknesses,
            page_height: thicknesses.iter().sum::<i64>() * (PAGE_BEDS / DECK) as i64,
            pages: Keep::new(KEEP_PAGES),
        }
    }

    /// The section holding the place `at` in the stack: 0 is the table, 1 and up
    /// the pages above it, -1 and down those below.
    fn section_of(&self, at: i64) -> i64 {
        let (from, to) = self.span;
        if at < from {
            (at - from).div_euclid(self.page_height)
        } else if at >= to {
            1 + (at - to).div_euclid(self.page_height)
        } else {
            0
        }
    }

    fn section(&self, section: i64) -> Section<'_> {
        if section == 0 {
            return Section::Table(&self.table);
        }
        Section::Page(self.pages.get(section, || self.page(section)).0)
    }

    /// The boundaries of a section that is not the table.
    fn page(&self, section: i64) -> Vec<Boundary> {
        // Page 0 lies on the table, page -1 right under it.
        let (page, from, first) = if section > 0 {
            (section - 1, self.span.1, self.beds)
        } else {
            (section, self.span.0, 0)
        };
        let number = page * PAGE_BEDS as i64;
        let salt = self.seed.wrapping_add(PAGE_ORDER);
        let mut order: [usize; PAGE_BEDS] = std::array::from_fn(|q| q);
        order.sort_by_key(|&q| (hash(salt, number + q as i64, 7), q));
        let mut edges = vec![from + page * self.page_height];
        for q in order {
            edges.push(edges[edges.len() - 1] + self.thicknesses[q % DECK]);
        }
        lay(self.seed, first + number, &edges)
    }

    /// Every boundary from the highest whose place is at or under `at`, down
    /// without end.
    pub(super) fn down_from(&self, at: i64) -> Down<'_> {
        let number = self.section_of(at);
        let section = self.section(number);
        let left = section.boundaries().partition_point(|b| b.at <= at);
        Down {
            beds: self,
            number,
            section,
            left,
        }
    }
}

/// The boundaries of the table or of one page, from the bottom up.
enum Section<'a> {
    Table(&'a [Boundary]),
    Page(Arc<Vec<Boundary>>),
}

impl Section<'_> {
    #[inline]
    fn boundaries(&self) -> &[Boundary] {
        match self {
            Section::Table(b) => b,
            Section::Page(b) => b,
        }
    }
}

/// See [`Beds::down_from`].
pub(super) struct Down<'a> {
    beds: &'a Beds,
    number: i64,
    section: Section<'a>,
    /// How many boundaries of the section are still to come.
    left: usize,
}

impl Iterator for Down<'_> {
    type Item = Boundary;

    #[inline]
    fn next(&mut self) -> Option<Boundary> {
        if self.left == 0 {
            self.number -= 1;
            self.section = self.beds.section(self.number);
            self.left = self.section.boundaries().len();
        }
        self.left -= 1;
        Some(self.section.boundaries()[self.left])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The deck unshuffled, but for iron's rock and coal's lying in turn at its
    /// start: far worse than a shuffle leaves one.
    fn iron_and_coal() -> [u8; DECK] {
        let (iron, coal) = (1u8, 8u8);
        let start = [iron, coal].repeat(4);
        let rest = ROCKS.iter().enumerate().flat_map(|(rock, r)| {
            let rock = rock as u8;
            let left = r.cards - start.iter().filter(|&&s| s == rock).count();
            std::iter::repeat_n(rock, left)
        });
        let cards: Vec<u8> = start.iter().copied().chain(rest).collect();
        cards.try_into().expect("a deck")
    }

    /// **A deck is mended until it is right**, however often that is through, and
    /// one that cannot be made right comes to an end too.
    #[test]
    fn mending_goes_on_for_as_long_as_it_helps() {
        let below = [1, 8];
        let wrong = |cards: &[u8]| {
            let all = [&below, cards].concat();
            let alike = |three: &&[u8]| three[2] == three[0] || three[2] == three[1];
            all.windows(3).filter(alike).count()
        };
        let mut cards = iron_and_coal();
        for _ in 0..4 {
            Decks::mend(&mut cards, &below, DECK);
            assert!(wrong(&cards) > 0, "{cards:?}");
        }
        let mut cards = iron_and_coal();
        Decks::mend_all(&mut cards, &below, DECK);
        assert_eq!(wrong(&cards), 0, "{cards:?}");
        let sorted = |mut cards: [u8; DECK]| {
            cards.sort_unstable();
            cards
        };
        assert_eq!(sorted(cards), sorted(iron_and_coal()), "the same cards");

        // Its last two cards are alike and may not move.
        let mut stuck = iron_and_coal();
        Decks::mend_all(&mut stuck, &below, DECK - 2);
        assert!(wrong(&stuck) > 0);
        assert_eq!(stuck[DECK - 2..], iron_and_coal()[DECK - 2..]);
    }

    /// **No boundary is ever farther from its place than the list is read
    /// ahead**: with the noises at their most, and hardly farther than that.
    #[test]
    fn the_farthest_a_boundary_reaches_is_pinned() {
        let beds = Beds::new(&Stack::new(1000, false), 1000);
        let far = |b: &Boundary| {
            let moved = [-1, 1].map(|sign: i32| {
                let corner = Corner {
                    drop: 0,
                    shifts: b.weights.map(|w| sign * 1024 * w.signum()),
                    open: WHOLE,
                    calm: false,
                };
                (b.edge(&corner) - b.at).abs()
            });
            moved[0].max(moved[1])
        };
        let all = beds.down_from(20_000 * 256).take(40_000);
        let most = all.map(|b| far(&b)).max().expect("boundaries");
        assert!(most <= REACH, "{most} of {REACH}");
        assert_eq!(most, 14_356);
    }
}
