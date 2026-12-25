//! A node mesh whose faces of one plane meet without the cracks the seal
//! opened between them (issue #469, `docs/PHASE3_ARCHITECTURE.md` §9.18).
//!
//! The rasterizer closes an edge two triangles share **only when both have
//! the same two corners, bit for bit**: it snaps every corner to its
//! subpixel grid (1/256 px) and decides each pixel centre on the snapped
//! edges, so two triangles on either side of one snapped edge cover every
//! centre once. The greedy mesher's quads met that only by luck:
//!
//! - **one vertex shared by two quads is two copies**, which `mesh.wgsl`'s
//!   crack seal pushes apart: each out of its own quad, along the quad's
//!   axes (`Vertex::with_corner`), and
//! - **a corner of one quad on the edge of another** (a T-junction) is on
//!   that edge only before the snap.
//!
//! The seal pushed the corners over each other by a twentieth of a pixel --
//! across the line of sight. On a face seen almost edge-on every push along
//! the face shows almost only *along* the thin band the face makes on
//! screen: at #469's high eye (a riser 0.37 degrees from edge-on) about
//! 0.0004 px across any of its edges, a tenth of the snap. Four quads met
//! at a vertex there, each pushed its copy a different way, and a pixel
//! centre fell between the snapped copies.
//!
//! [`watertight`] gives the faces of one plane:
//!
//! 1. **One push per plane vertex.** Every copy of a vertex in one plane
//!    gets the same seal direction: out of the plane's faces around it
//!    (where its quadrants are covered on one side only), along `+` where
//!    they are covered on both. Its copies are then one position, bit for
//!    bit, and the plane's outline still moves out of it as the seal moved
//!    each quad out of itself -- which is what overlaps the faces of the
//!    *other* planes at an edge, where one of the two is always seen across.
//! 2. **T-junctions split, as [`Split`] says.** One push per vertex costs a
//!    T-junction the overlap the per-quad push gave it wherever an end of
//!    the long edge is pushed back into the long quad -- out of the plane's
//!    other faces there -- and with both ends back, none at all: the short
//!    quads' corner is on the long edge only before the snap, in any view.
//!    A split point makes the long quad a polygon, drawn as triangles
//!    fanned inside each of its two original triangles, so what it shows --
//!    colour, shade, texture -- is interpolated exactly as before. A vertex
//!    put on an edge carries the shade the quad's ramp has there
//!    ([`Vertex::with_own_openness`]): a point of a ramp is not a whole
//!    third. [`Split::Weakened`] splits exactly the T-junctions one push per
//!    vertex left short of the overlap the mesher's push gave (the rest keep
//!    it, as main draws them); [`Split::Always`] splits every one. Where the
//!    plane leaves an axis free -- both sides covered alike, so the outline
//!    stays where it is either way -- the push goes out of a long quad whose
//!    T-junction edge ends or is split there: that keeps a third of the
//!    short ones whole with no split at all.
//!
//! **At every morph factor, only where the copies stay one position**:
//! faces the distance morph does not move (level 3, every static face of
//! levels 1 and 2). Where two faces of one plane move apart under the
//! morph -- the risers of two columns, each moving with its own top -- no
//! one vertex can follow both; in the morph's band each copy keeps the
//! seal's push out of its own quad (its [`Vertex::corner`]), which is what
//! overlaps them as they part.
//!
//! **At rest, everywhere.** Inside the band's start -- morph factor 0, most
//! of every ring -- those copies are one position too, and pushed apart
//! along a plane seen edge-on they let a pixel centre through as the level-3
//! copies did (#469's third eye, a level-2 riser at rest). So every copy
//! also carries a **rest corner** ([`Vertex::with_rest_corner`]), which
//! `mesh.wgsl` seals toward in a node at rest -- one whose every vertex is
//! at factor exactly 0 (`morph.wgsl`'s `node_at_rest`; per node, not per
//! vertex, or a face that straddles the band's start turns one corner in
//! while its far corners have sunk: #469's low eye): the plane's one
//! push, worked out over every face with area at rest (all but the latent
//! risers, which have none), with the T-junctions judged there as well. A
//! short one on a still quad is split; on a quad the morph moves only where
//! the point stays on the edge at every factor (an edge along a column,
//! the point's delta a whole number of steps: `stays_on_its_edge`) --
//! otherwise the points that leave it short keep their own push at rest
//! too, the residual §9.18 records. A copy turned at rest carries the
//! node's morph level, which `mesh.wgsl` reads the node's level off, so
//! every copy at a point changes direction at once, as the node leaves rest.
//!
//! The quads' corners keep their places in `vertices` (four per quad, in
//! the mesher's order) and the vertices put on edges come after them:
//! [`Mesh::quads`] still reads the mesher's quads off a watertight mesh.

use std::collections::{HashMap, HashSet};

use crate::mesh::{Face, Mesh, Vertex, MORPH_DELTA_STEP};

/// A quadrant around a plane vertex, as a bit: below or above it along the
/// plane's first axis (`a`), then the second (`b`).
const MM: u8 = 1;
const PM: u8 = 2;
const MP: u8 = 4;
const PP: u8 = 8;

/// Where a quad lies: its face, the plane it is in, and its rectangle in
/// the plane's two axes, `(a0, a1, b0, b1)`, in node-local blocks.
#[derive(Clone, Copy)]
struct Quad {
    face: Face,
    plane: i32,
    rect: [i32; 4],
    /// With area where it was meshed (at morph factor 0): every quad but a
    /// latent riser's.
    area: bool,
    /// Neither moved by the morph nor latent, and with area: a face whose
    /// corners are one position at every morph factor.
    fixed: bool,
}

type PlaneKey = (u8, i32);

/// The T-junctions on one quad edge: the quad's index and the edge's first
/// corner `(k, i)`, and the points inside it in order from that corner.
type EdgeJunctions = ((usize, usize), Vec<[i32; 2]>);

/// The plane axes of a face along `d` -- `Vertex::with_corner`'s `u` and
/// `v`, the mesher's sweep axes.
fn axes(face: Face) -> (usize, usize, usize) {
    let d = face as usize / 2;
    (d, (d + 1) % 3, (d + 2) % 3)
}

fn position(v: Vertex) -> [i32; 3] {
    [v.x() as i32, v.y() as i32, v.z() as i32]
}

/// `(a, b)`, a vertex's place in its plane.
fn in_plane(v: Vertex) -> [i32; 2] {
    let (_, ua, va) = axes(v.face());
    let p = position(v);
    [p[ua], p[va]]
}

fn quad_of(corners: &[Vertex]) -> Quad {
    let face = corners[0].face();
    let (d, _, _) = axes(face);
    let pts: Vec<[i32; 2]> = corners.iter().map(|&v| in_plane(v)).collect();
    let rect = [
        pts.iter().map(|p| p[0]).min().unwrap_or(0),
        pts.iter().map(|p| p[0]).max().unwrap_or(0),
        pts.iter().map(|p| p[1]).min().unwrap_or(0),
        pts.iter().map(|p| p[1]).max().unwrap_or(0),
    ];
    let area = rect[0] < rect[1] && rect[2] < rect[3];
    let still = corners
        .iter()
        .all(|v| v.morph_delta() == 0.0 && !v.is_latent());
    Quad {
        face,
        plane: position(corners[0])[d],
        rect,
        area,
        fixed: area && still,
    }
}

/// The quadrants a quad covers at a point `p` on its boundary.
fn covers(rect: [i32; 4], p: [i32; 2]) -> u8 {
    let [a0, a1, b0, b1] = rect;
    let along_a = match p[0] {
        a if a == a0 && a == a1 => 0,
        a if a == a0 => PM | PP,
        a if a == a1 => MM | MP,
        _ => MM | PM | MP | PP,
    };
    let along_b = match p[1] {
        b if b == b0 && b == b1 => 0,
        b if b == b0 => MP | PP,
        b if b == b1 => MM | PM,
        _ => MM | PM | MP | PP,
    };
    along_a & along_b
}

/// Which way a long quad wants a point pushed along one axis, as bits: out
/// of it toward `+`, toward `-`. See [`plane_push`].
const WANT_PLUS: u8 = 1;
const WANT_MINUS: u8 = 2;

/// The seal direction `(u_max, v_max)` every copy of a plane vertex gets,
/// from the quadrants its faces cover there: out of the covered side. An
/// axis along which both sides are covered alike leaves the plane's
/// outline where it is whichever way it goes, so it goes the way `want`
/// asks for it (`WANT_PLUS` / `WANT_MINUS` per axis): out of a long quad
/// whose edge across that axis ends or is split at the vertex and holds a
/// T-junction, so the T-junction keeps its overlap -- and `+` where none
/// or both ask. `None` where two faces only touch at it (two opposite
/// quadrants): they share no edge, so each keeps its own push.
fn plane_push(mask: u8, want: [u8; 2]) -> Option<(bool, bool)> {
    if mask == MM | PP || mask == PM | MP {
        return None;
    }
    let n = |bits: u8| (mask & bits).count_ones();
    // Toward `+` when the `-` side is the more covered, or on a tie unless
    // only `-` is wanted.
    let axis = |minus: u32, plus: u32, want: u8| {
        if minus != plus {
            minus > plus
        } else {
            want != WANT_MINUS
        }
    };
    Some((
        axis(n(MM | MP), n(PM | PP), want[0]),
        axis(n(MM | PM), n(MP | PP), want[1]),
    ))
}

/// The plane's fixed-quad corners along each line, for finding the ones
/// inside an edge: `by_a[a]` the `b`s on the line `a`, `by_b[b]` the `a`s.
#[derive(Default)]
struct Lines {
    by_a: HashMap<i32, Vec<i32>>,
    by_b: HashMap<i32, Vec<i32>>,
}

impl Lines {
    fn inside(list: Option<&Vec<i32>>, lo: i32, hi: i32) -> Vec<i32> {
        list.map(|l| {
            let start = l.partition_point(|&x| x <= lo);
            l[start..].iter().copied().take_while(|&x| x < hi).collect()
        })
        .unwrap_or_default()
    }
}

/// Which T-junctions [`watertight`] splits; every copy of a plane vertex
/// gets one seal direction whichever it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    /// None: each T-junction keeps whatever overlap the one direction per
    /// vertex leaves across its long edge -- none at all where both ends of
    /// the long edge are pushed back into its quad.
    Never,
    /// Those the one direction per vertex left with less overlap across the
    /// long edge than the mesher's own push gave every T-junction: its point
    /// pushed into the long quad and both ends of the long edge -- as drawn,
    /// between the split points either side -- out of it. The rest keep
    /// that overlap, as main draws them.
    Weakened,
    /// Every one: no T-junction left in a plane of still faces.
    Always,
}

/// Whether a T-junction keeps the overlap the mesher's per-quad push gave
/// it across its long edge, in the seal directions the pass gives:
/// the point `p` pushed into the long quad (`into`), and both ends of the
/// edge pushed out of it (`from_out`, `to_out`). Then, to first order, the
/// short quads' corner lies two pushes inside the long quad's edge, as on
/// main; with one end pushed back it lies less, with both none.
fn t_junction_keeps_its_overlap(into: bool, from_out: bool, to_out: bool) -> bool {
    into && from_out && to_out
}

/// `mesh` -- a greedy mesher's quads, four vertices and six indices each,
/// grouped by face ([`Mesh::group_by_face`]) -- with one seal direction for
/// every copy of a plane vertex, and the T-junctions `split` says split:
/// see the module. With [`Split::Never`] the mesh keeps its vertices and
/// indices; only the copies' seal corners change, at rest as well.
pub fn watertight(mesh: &Mesh, split: Split) -> Mesh {
    debug_assert_eq!(mesh.vertices.len() % 4, 0, "a mesh of whole quads");
    debug_assert!(
        mesh.vertices.iter().all(|v| !v.is_inserted()),
        "made watertight twice"
    );
    let quads: Vec<Quad> = mesh.vertices.chunks(4).map(quad_of).collect();
    let splitting = split != Split::Never;

    // Every point on the boundary of a quad that moves or has no area: a
    // fixed corner there is not one position with everything at it at
    // every morph factor, so in the moving view it keeps its own push.
    let mut held: HashMap<PlaneKey, HashSet<[i32; 2]>> = HashMap::new();
    for q in quads.iter().filter(|q| !q.fixed) {
        let h = held.entry((q.face as u8, q.plane)).or_default();
        let [a0, a1, b0, b1] = q.rect;
        for a in a0..=a1 {
            h.insert([a, b0]);
            h.insert([a, b1]);
        }
        for b in b0..=b1 {
            h.insert([a0, b]);
            h.insert([a1, b]);
        }
    }
    let is_held = |key: &PlaneKey, p: [i32; 2]| held.get(key).is_some_and(|h| h.contains(&p));

    // The plane seen two ways. **Moving** (every factor, the morph's band
    // included): the fixed quads, points a moving face touches held. **At
    // rest** (factor 0, where every copy of a vertex is one position): every
    // quad with area there, nothing held. Each with its T-junctions where
    // the pass splits.
    let mut moving = View::of(mesh, &quads, |q| q.fixed, &is_held, splitting);
    let mut resting = View::of(
        mesh,
        &quads,
        |q| q.area,
        &|_: &PlaneKey, _: [i32; 2]| false,
        splitting,
    );
    // Points whose copies are left their moving direction at rest too: a
    // T-junction on a moving quad's edge that the rest direction leaves
    // short and that no split point would stay on.
    let mut dropped: HashSet<(PlaneKey, [i32; 2])> = HashSet::new();

    // The seal direction every copy at `p` in the plane `key` takes, in the
    // moving view and at rest; `None` keeps each copy's own.
    let moving_push = |moving: &View, key: PlaneKey, p: [i32; 2]| {
        if is_held(&key, p) {
            return None;
        }
        moving.push(key, p)
    };
    let rest_push =
        |resting: &View, dropped: &HashSet<(PlaneKey, [i32; 2])>, key: PlaneKey, p: [i32; 2]| {
            if dropped.contains(&(key, p)) {
                return None;
            }
            resting.push(key, p)
        };

    // Whether the T-junction at `points[n]` on the edge (k, i) keeps main's
    // overlap (`t_junction_keeps_its_overlap`) with the copies pushed by
    // `push` (`None`: each its own), the edge as drawn -- between the nearest
    // points split on it either side; and which of its three points fail.
    let judge = |push: &dyn Fn(PlaneKey, [i32; 2]) -> Option<(bool, bool)>,
                 chosen: &HashSet<(usize, usize, [i32; 2])>,
                 (k, i): (usize, usize),
                 points: &[[i32; 2]],
                 n: usize| {
        let q = &quads[k];
        let key = (q.face as u8, q.plane);
        let (fv, tv) = (mesh.vertices[4 * k + i], mesh.vertices[4 * k + (i + 1) % 4]);
        let (from, to) = (in_plane(fv), in_plane(tv));
        let (across, out_plus) = across_of(q, from, to);
        let plus = |dir: (bool, bool)| if across == 0 { dir.0 } else { dir.1 };
        // Whether the edge's end at `at` is pushed out of `q`: a corner with
        // no plane direction keeps its own, out of `q`, and so does a point
        // split on the edge (out of `q` across it).
        let out = |at: [i32; 2], own: (bool, bool)| plus(push(key, at).unwrap_or(own)) == out_plus;
        let inside = (out_plus, out_plus);
        let p = points[n];
        let before = points[..n]
            .iter()
            .rev()
            .find(|&&x| chosen.contains(&(k, i, x)));
        let after = points[n + 1..]
            .iter()
            .find(|&&x| chosen.contains(&(k, i, x)));
        let start = before.map_or((from, out(from, fv.corner())), |&x| (x, out(x, inside)));
        let end = after.map_or((to, out(to, tv.corner())), |&x| (x, out(x, inside)));
        // A point's copies are corners of quads beyond the edge: with no
        // plane direction each is pushed out of its own, into `q`.
        let into = push(key, p).is_none_or(|d| plus(d) != out_plus);
        (
            t_junction_keeps_its_overlap(into, start.1, end.1),
            [(p, !into), (start.0, !start.1), (end.0, !end.1)],
        )
    };

    // The T-junctions split, per quad edge, and both views' cover with the
    // long quads' share of each split point.
    let mut chosen: HashSet<(usize, usize, [i32; 2])> = HashSet::new();
    let choose = |chosen: &mut HashSet<(usize, usize, [i32; 2])>,
                  views: [&mut View; 2],
                  (k, i, p): (usize, usize, [i32; 2])| {
        let q = &quads[k];
        let key = (q.face as u8, q.plane);
        let (from, to) = (
            in_plane(mesh.vertices[4 * k + i]),
            in_plane(mesh.vertices[4 * k + (i + 1) % 4]),
        );
        let (across, out_plus) = across_of(q, from, to);
        for view in views {
            *view.cover.entry((key, p)).or_default() |= covers(q.rect, p);
            view.want.entry((key, p)).or_default()[across] |=
                if out_plus { WANT_PLUS } else { WANT_MINUS };
        }
        chosen.insert((k, i, p));
    };
    if split == Split::Always {
        let fixed_junctions: Vec<(usize, usize, [i32; 2])> = moving
            .junctions
            .iter()
            .chain(
                resting
                    .junctions
                    .iter()
                    .filter(|((k, _), _)| quads[*k].fixed),
            )
            .flat_map(|&((k, i), ref points)| points.iter().map(move |&p| (k, i, p)))
            .collect();
        for t in fixed_junctions {
            choose(&mut chosen, [&mut moving, &mut resting], t);
        }
    }
    // Those the seal directions leave short of main's overlap, until none
    // is: `Weakened` splits the moving view's (a fixed quad's), and both
    // split the rest view's on a fixed quad -- and on a moving one where
    // the point stays on the edge at every factor (`stays_on_its_edge`).
    // Where it would not, the points that fail keep their moving
    // directions at rest too (`dropped`). A T-junction's long
    // edge, as drawn, runs between the nearest split points (or corners)
    // on either side of it, and a split adds the long quad's cover at its
    // point, which can turn directions elsewhere -- so each round judges
    // every T-junction left against the splits made so far, and takes
    // every one short at once: the order is not the answer's.
    if splitting {
        loop {
            let mut short: Vec<(usize, usize, [i32; 2])> = Vec::new();
            let mut fail: Vec<(PlaneKey, [i32; 2])> = Vec::new();
            if split == Split::Weakened {
                let push = |key: PlaneKey, p: [i32; 2]| moving_push(&moving, key, p);
                for &((k, i), ref points) in &moving.junctions {
                    for (n, &p) in points.iter().enumerate() {
                        if !chosen.contains(&(k, i, p))
                            && !judge(&push, &chosen, (k, i), points, n).0
                        {
                            short.push((k, i, p));
                        }
                    }
                }
            }
            let push = |key: PlaneKey, p: [i32; 2]| {
                rest_push(&resting, &dropped, key, p).or_else(|| moving_push(&moving, key, p))
            };
            for &((k, i), ref points) in &resting.junctions {
                let q = &quads[k];
                for (n, &p) in points.iter().enumerate() {
                    if chosen.contains(&(k, i, p)) {
                        continue;
                    }
                    let (keeps, points_of) = judge(&push, &chosen, (k, i), points, n);
                    if keeps {
                        continue;
                    }
                    if q.fixed || stays_on_its_edge(mesh, k, i, p) {
                        short.push((k, i, p));
                    } else {
                        let key = (q.face as u8, q.plane);
                        fail.extend(
                            points_of
                                .iter()
                                .filter(|(_, failed)| *failed)
                                .map(|&(x, _)| (key, x))
                                .filter(|d| !dropped.contains(d)),
                        );
                    }
                }
            }
            if short.is_empty() && fail.is_empty() {
                break;
            }
            for t in short {
                choose(&mut chosen, [&mut moving, &mut resting], t);
            }
            dropped.extend(fail);
        }
    }
    let mut splits: HashMap<(usize, usize), Vec<[i32; 2]>> = HashMap::new();
    for &(k, i, p) in &chosen {
        splits.entry((k, i)).or_default().push(p);
    }
    for (&(k, i), points) in splits.iter_mut() {
        // In order from the edge's first corner.
        let from = in_plane(mesh.vertices[4 * k + i]);
        points.sort_by_key(|&p| (p[0] - from[0]).abs() + (p[1] - from[1]).abs());
    }

    // The level whose band moves this node: a vertex given a rest corner
    // switches when that level's band first reaches the node (`morph.wgsl`'s
    // `node_at_rest`, per node), with every copy it shares a point with (a
    // still face's vertex with no colour morph carries no level of its own).
    let level = mesh
        .vertices
        .iter()
        .filter(|v| v.morph_delta() != 0.0 || v.is_latent())
        .map(|v| v.morph_level())
        .max();
    let at_rest = |v: Vertex, dir: Option<(bool, bool)>| match dir {
        Some((u_max, v_max)) if (u_max, v_max) != v.corner() => {
            let v = level.map_or(v, |l| v.with_morph(l, v.morph_delta()));
            v.with_rest_corner(u_max, v_max)
        }
        _ => v,
    };

    let mut out = Mesh {
        vertices: mesh.vertices.clone(),
        indices: Vec::with_capacity(mesh.indices.len() + 3 * splits.len()),
        face_indices: [0; 6],
        ..Default::default()
    };
    for (k, q) in quads.iter().enumerate() {
        let key = (q.face as u8, q.plane);
        for v in &mut out.vertices[4 * k..4 * k + 4] {
            let p = in_plane(*v);
            if q.fixed {
                if let Some((u_max, v_max)) = moving_push(&moving, key, p) {
                    *v = v.with_corner(u_max, v_max);
                }
            }
            if q.area {
                *v = at_rest(*v, rest_push(&resting, &dropped, key, p));
            }
        }
    }

    // The quads in their grouped order, each quad's triangles fanned with
    // the points on its edges, and the groups' counts again.
    let grouped = mesh.is_grouped_by_face();
    let mut group = 0usize;
    let mut left = mesh.face_indices[0] as usize;
    for six in mesh.indices.chunks(6) {
        while grouped && left == 0 && group + 1 < 6 {
            group += 1;
            left = mesh.face_indices[group] as usize;
        }
        let before = out.indices.len();
        let k = six[0] as usize / 4;
        let base = 4 * k as u32;
        let q = quads[k];
        if (0..4).all(|i| !splits.contains_key(&(k, i))) {
            out.indices.extend_from_slice(six);
        } else {
            let key = (q.face as u8, q.plane);
            // The points on each edge as vertices, made once per quad.
            let mut on_edge: [Vec<u32>; 4] = Default::default();
            for (i, edge) in on_edge.iter_mut().enumerate() {
                let Some(points) = splits.get(&(k, i)) else {
                    continue;
                };
                let (from, to) = (mesh.vertices[4 * k + i], mesh.vertices[4 * k + (i + 1) % 4]);
                for &p in points {
                    let v = inserted(&q, from, to, p, moving_push(&moving, key, p));
                    edge.push(out.vertices.len() as u32);
                    out.vertices
                        .push(at_rest(v, rest_push(&resting, &dropped, key, p)));
                }
            }
            for tri in six.chunks(3) {
                fan(&mut out.indices, tri, six, base, &on_edge);
            }
        }
        if grouped {
            out.face_indices[group] += (out.indices.len() - before) as u32;
            left -= 6;
        }
    }
    out
}

/// One way of seeing a node's planes ([`watertight`]): the quads it takes,
/// the quadrants they cover at each of their corners, the T-junctions on
/// their edges, and which way each edge holding one wants its ends pushed.
#[derive(Default)]
struct View {
    cover: HashMap<(PlaneKey, [i32; 2]), u8>,
    want: HashMap<(PlaneKey, [i32; 2]), [u8; 2]>,
    junctions: Vec<EdgeJunctions>,
}

impl View {
    /// The quads `takes` takes, points `held` says leaves out of the
    /// T-junctions; T-junctions only when `splitting`.
    fn of(
        mesh: &Mesh,
        quads: &[Quad],
        takes: impl Fn(&Quad) -> bool,
        held: &dyn Fn(&PlaneKey, [i32; 2]) -> bool,
        splitting: bool,
    ) -> Self {
        // Per plane: where the quads' corners are.
        let mut lines: HashMap<PlaneKey, Lines> = HashMap::new();
        if splitting {
            for (k, q) in quads.iter().enumerate().filter(|(_, q)| takes(q)) {
                let l = lines.entry((q.face as u8, q.plane)).or_default();
                for v in &mesh.vertices[4 * k..4 * k + 4] {
                    let [a, b] = in_plane(*v);
                    l.by_a.entry(a).or_default().push(b);
                    l.by_b.entry(b).or_default().push(a);
                }
            }
            for l in lines.values_mut() {
                for list in l.by_a.values_mut().chain(l.by_b.values_mut()) {
                    list.sort_unstable();
                    list.dedup();
                }
            }
        }
        // Per plane vertex: the quadrants its quads cover. And per quad and
        // edge (k, from corner i to i + 1 in the quad's own order) the
        // T-junctions on it -- the plane's other corners inside it, in order
        // from corner i -- in the quads' order.
        let mut view = View::default();
        for (k, q) in quads.iter().enumerate() {
            if !takes(q) {
                continue;
            }
            let key = (q.face as u8, q.plane);
            let corners: Vec<[i32; 2]> = mesh.vertices[4 * k..4 * k + 4]
                .iter()
                .map(|&v| in_plane(v))
                .collect();
            for &c in &corners {
                *view.cover.entry((key, c)).or_default() |= covers(q.rect, c);
            }
            if !splitting {
                continue;
            }
            let l = &lines[&key];
            for i in 0..4 {
                let (from, to) = (corners[i], corners[(i + 1) % 4]);
                let mut points: Vec<[i32; 2]> = if from[0] == to[0] {
                    let (lo, hi) = (from[1].min(to[1]), from[1].max(to[1]));
                    Lines::inside(l.by_a.get(&from[0]), lo, hi)
                        .into_iter()
                        .map(|b| [from[0], b])
                        .collect()
                } else {
                    let (lo, hi) = (from[0].min(to[0]), from[0].max(to[0]));
                    Lines::inside(l.by_b.get(&from[1]), lo, hi)
                        .into_iter()
                        .map(|a| [a, from[1]])
                        .collect()
                };
                points.retain(|&p| !held(&key, p));
                if points.is_empty() {
                    continue;
                }
                // In order from `from` to `to`.
                let dist = |p: [i32; 2]| (p[0] - from[0]).abs() + (p[1] - from[1]).abs();
                points.sort_by_key(|&p| dist(p));
                view.junctions.push(((k, i), points));
            }
        }
        // Where the plane leaves an axis free (both sides covered alike), the
        // push goes out of a long quad whose T-junction edge ends or is split
        // there (`plane_push`): from every edge holding one, at its two ends,
        // and from every split point, out of the quad it was put on.
        for &((k, i), _) in &view.junctions {
            let q = &quads[k];
            let key = (q.face as u8, q.plane);
            let (from, to) = (
                in_plane(mesh.vertices[4 * k + i]),
                in_plane(mesh.vertices[4 * k + (i + 1) % 4]),
            );
            let (across, out_plus) = across_of(q, from, to);
            let out = if out_plus { WANT_PLUS } else { WANT_MINUS };
            for end in [from, to] {
                view.want.entry((key, end)).or_default()[across] |= out;
            }
        }
        view
    }

    /// The plane's seal direction at `p`: out of what its quads cover
    /// there ([`plane_push`]); `None` where no quad of this view has a
    /// corner there, or two only touch.
    fn push(&self, key: PlaneKey, p: [i32; 2]) -> Option<(bool, bool)> {
        let mask = *self.cover.get(&(key, p))?;
        plane_push(mask, self.want.get(&(key, p)).copied().unwrap_or_default())
    }
}

/// The axis across a quad edge from `from` to `to`, and whether out of `q`
/// is `+` along it.
fn across_of(q: &Quad, from: [i32; 2], to: [i32; 2]) -> (usize, bool) {
    let across = usize::from(from[0] != to[0]);
    (across, from[across] == q.rect[2 * across + 1])
}

/// Whether a point put at `p` on the edge (k, i) of a quad the morph moves
/// stays on that edge at every morph factor: the edge is vertical -- both
/// its ends one column, so one factor ([`Vertex::with_morph`]'s band is
/// read where a vertex was meshed, its vertical part the node's slab) --
/// and the delta it has there, between its ends' (each corner moves by
/// its own), is one a vertex carries exactly ([`MORPH_DELTA_STEP`]s). A
/// still quad's edge (no delta) always does.
fn stays_on_its_edge(mesh: &Mesh, k: usize, i: usize, p: [i32; 2]) -> bool {
    let (from, to) = (mesh.vertices[4 * k + i], mesh.vertices[4 * k + (i + 1) % 4]);
    if from.morph_delta() == 0.0 && to.morph_delta() == 0.0 {
        return true;
    }
    let (_, ua, va) = axes(from.face());
    let (pa, pb) = (in_plane(from), in_plane(to));
    let along = usize::from(pa[0] == pb[0]);
    if [ua, va][along] != 1 || from.is_latent() || to.is_latent() {
        return false;
    }
    // In steps: d_from + t (d_to - d_from) / len, a whole number of steps.
    let steps = |v: Vertex| (v.morph_delta() / MORPH_DELTA_STEP).round() as i64;
    let len = i64::from((pb[along] - pa[along]).abs());
    let t = i64::from((p[along] - pa[along]).abs());
    (steps(from) * len + t * (steps(to) - steps(from))) % len == 0
}

/// The vertex the pass puts at `p` on the edge from corner `from` to `to`
/// of `q`: everything about the quad interpolated there as the rasterizer
/// interpolates it along that edge, and the plane's seal direction
/// (`push`), or, where the plane has none, out of the quad across the edge.
fn inserted(q: &Quad, from: Vertex, to: Vertex, p: [i32; 2], push: Option<(bool, bool)>) -> Vertex {
    let (d, ua, va) = axes(q.face);
    let (pa, pb) = (in_plane(from), in_plane(to));
    let span = ((pb[0] - pa[0]).abs() + (pb[1] - pa[1]).abs()) as f32;
    let t = ((p[0] - pa[0]).abs() + (p[1] - pa[1]).abs()) as f32 / span;
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    let mut at = [0i32; 3];
    at[d] = q.plane;
    at[ua] = p[0];
    at[va] = p[1];
    let openness = lerp(from.openness(), to.openness());
    let (u_max, v_max) = push.unwrap_or_else(|| {
        // Across the edge, out of the quad; along it, either way.
        let [_, a1, _, b1] = q.rect;
        if pa[0] == pb[0] {
            (pa[0] == a1, false)
        } else {
            (false, pa[1] == b1)
        }
    });
    let mut v = Vertex::new(
        at[0] as u32,
        at[1] as u32,
        at[2] as u32,
        (openness * 3.0).round().clamp(0.0, 3.0) as u32,
        q.face,
        from.tex_layer(),
    )
    .with_corner(u_max, v_max)
    .with_morph(
        from.morph_level(),
        lerp(from.morph_delta(), to.morph_delta()),
    );
    if let (Some((layer, a)), Some((_, b))) = (from.parent(), to.parent()) {
        v = v.with_parent(layer, lerp(a, b));
    }
    // Its daylight, and the level above's: without it the vertex is in full
    // daylight, and a dark wall shows a bright fan at every point it is
    // split at.
    let between = |from: u32, to: u32| crate::face_light::level_between(from, to, t);
    v.with_own_openness(openness).with_sky(
        between(from.sky(), to.sky()),
        between(from.parent_sky(), to.parent_sky()),
    )
}

/// One of a quad's two triangles (`tri`, three of its six indices `six`),
/// fanned with the points on its two quad edges: `A`, `B`, `C` the triangle
/// turned so that `B` is the corner off the diagonal, the edges `A-B` and
/// `B-C` the quad's. Fanned from `A` along `B .. C`, then the first of those
/// from the first point after `B` along `A .. B`: every point an edge of a
/// triangle, none of them flat, the winding kept, and every point inside the
/// one triangle it came from -- so whatever is interpolated over the quad's
/// triangle is interpolated over its pieces alike.
fn fan(out: &mut Vec<u32>, tri: &[u32], six: &[u32], base: u32, on_edge: &[Vec<u32>; 4]) {
    let other: &[u32] = if std::ptr::eq(tri.as_ptr(), six.as_ptr()) {
        &six[3..]
    } else {
        &six[..3]
    };
    // The corner of `tri` not on the diagonal (the two it shares).
    let b_at = (0..3).find(|&i| !other.contains(&tri[i])).unwrap_or(1);
    let (a, b, c) = (tri[(b_at + 2) % 3], tri[b_at], tri[(b_at + 1) % 3]);
    // The points on the quad edge between corners `x` and `y` (local ids,
    // neighbours in the quad's order), from `x` to `y`.
    let along = |x: u32, y: u32| -> Vec<u32> {
        let (x, y) = ((x - base) as usize, (y - base) as usize);
        if (x + 1) % 4 == y {
            on_edge[x].clone()
        } else {
            debug_assert_eq!((y + 1) % 4, x, "not a quad edge");
            on_edge[y].iter().rev().copied().collect()
        }
    };
    let ab = along(a, b);
    let mut bc = vec![b];
    bc.extend(along(b, c));
    bc.push(c);
    // From A along B .. C; the first piece (A, B, bc[1]) is fanned again
    // from bc[1] along A .. B.
    let apex = bc[1];
    let mut chain = vec![a];
    chain.extend(ab);
    chain.push(b);
    for w in chain.windows(2) {
        out.extend_from_slice(&[w[0], w[1], apex]);
    }
    for w in bc[1..].windows(2) {
        out.extend_from_slice(&[a, w[0], w[1]]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A +z face's quad `[a0, a1] x [b0, b1]` on the plane z = 4, as the
    /// mesher pushes one (`push_quad`, sign +1: corners c0..c3 counter-
    /// clockwise from (a0, b0), each marked with its own side), with corner
    /// AO `ao`.
    fn quad(m: &mut Mesh, [a0, a1, b0, b1]: [u32; 4], ao: [u32; 4]) {
        let s = m.vertices.len() as u32;
        let corner = |a, b, k: usize, u_max, v_max| {
            Vertex::new(a, b, 4, ao[k], Face::PosZ, 3).with_corner(u_max, v_max)
        };
        m.vertices.extend([
            corner(a0, b0, 0, false, false),
            corner(a1, b0, 1, true, false),
            corner(a1, b1, 2, true, true),
            corner(a0, b1, 3, false, true),
        ]);
        m.indices
            .extend_from_slice(&[s, s + 1, s + 2, s, s + 2, s + 3]);
    }

    fn at(v: Vertex) -> [u32; 2] {
        [v.x(), v.y()]
    }

    /// Three quads in one plane: `A` = [0, 2] x [0, 2], and beside its
    /// right edge `B` = [2, 4] x [0, 1] and `C` = [2, 4] x [1, 2] -- whose
    /// shared corner (2, 1) lies inside `A`'s edge.
    fn a_t() -> Mesh {
        let mut m = Mesh::default();
        quad(&mut m, [0, 2, 0, 2], [1, 1, 3, 3]);
        quad(&mut m, [2, 4, 0, 1], [3; 4]);
        quad(&mut m, [2, 4, 1, 2], [3; 4]);
        m.group_by_face();
        m
    }

    /// The T-junction is split: `A` gains a vertex at (2, 1), and every copy
    /// of each vertex on the line x = 2 -- from `A`, `B` and `C` -- is pushed
    /// alike, so the triangles on either side of it have the same corners.
    #[test]
    fn a_t_junction_is_split_and_every_copy_pushed_alike() {
        let w = watertight(&a_t(), Split::Always);
        let inserted: Vec<Vertex> = w
            .vertices
            .iter()
            .copied()
            .filter(|v| v.is_inserted())
            .collect();
        assert_eq!(
            inserted.iter().map(|&v| at(v)).collect::<Vec<_>>(),
            vec![[2, 1]]
        );
        assert_eq!(w.triangle_count(), 7, "A: three pieces, B and C two each");
        for p in [[2, 0], [2, 1], [2, 2]] {
            let copies: Vec<(bool, bool)> = w
                .vertices
                .iter()
                .filter(|&&v| at(v) == p)
                .map(|v| v.corner())
                .collect();
            assert!(copies.len() >= 2, "{p:?}: {copies:?}");
            assert!(copies.windows(2).all(|c| c[0] == c[1]), "{p:?}: {copies:?}");
        }
        // Every triangle edge along x = 2 is one segment of the line's
        // vertices, (2, 0)-(2, 1) or (2, 1)-(2, 2): none spans a vertex.
        for t in w.indices.chunks(3) {
            for k in 0..3 {
                let (a, b) = (
                    at(w.vertices[t[k] as usize]),
                    at(w.vertices[t[(k + 1) % 3] as usize]),
                );
                if a[0] == 2 && b[0] == 2 {
                    assert_eq!(a[1].abs_diff(b[1]), 1, "{a:?}-{b:?}");
                }
            }
        }
    }

    /// The push is the plane's: out of what covers a vertex. `A`'s far
    /// corner (0, 0) is pushed out of `A` as the mesher pushed it; (2, 0),
    /// on the plane's bottom edge with `A` and `B` above it, is pushed down
    /// and, along the edge, `+`.
    #[test]
    fn the_plane_pushes_its_outline_out_of_itself() {
        let w = watertight(&a_t(), Split::Always);
        let push = |p: [u32; 2]| w.vertices.iter().find(|&&v| at(v) == p).map(|v| v.corner());
        assert_eq!(push([0, 0]), Some((false, false)));
        assert_eq!(push([2, 0]), Some((true, false)));
        assert_eq!(push([2, 2]), Some((true, true)));
        assert_eq!(push([4, 1]), Some((true, true)));
    }

    /// `A`'s shade ramps from AO 1 at its foot to 3 at its top; the vertex
    /// put at (2, 1) carries the ramp's value there, (1/3 + 1) / 2, and the
    /// tile of where it stands, which is the one between its corners'.
    #[test]
    fn a_point_on_a_ramp_carries_the_ramps_shade() {
        let w = watertight(&a_t(), Split::Always);
        let v = w
            .vertices
            .iter()
            .copied()
            .find(|v| v.is_inserted())
            .expect("one");
        let open = v.own_openness().expect("its own openness");
        assert!((open - 2.0 / 3.0).abs() <= 0.5 / 255.0 + 1e-6, "{open}");
        // A +z wall's tile: along x, and down.
        assert_eq!(v.tile(), (2, -1));
        assert_eq!((v.tex_layer(), v.face()), (3, Face::PosZ));
    }

    /// **A point on a lit edge carries the edge's light** (`docs/LIGHT.md`
    /// §6.2): `A`'s right edge runs from daylight 3 at its foot to 11 at its
    /// top, and from 5 to 15 in the level above's; the vertex put half way
    /// has the levels whose light is nearest the line's there, 10 and
    /// 14, not full daylight -- which on a dark wall is a bright fan at
    /// every split. On a wall of one light it has that light.
    #[test]
    fn a_point_on_a_lit_edge_carries_the_edges_light() {
        let lit = |foot: (u32, u32), top: (u32, u32)| {
            let mut m = a_t();
            for v in &mut m.vertices {
                let (sky, parent) = if v.y() == 0 { foot } else { top };
                *v = v.with_sky(sky, parent);
            }
            let w = watertight(&m, Split::Always);
            let put: Vec<Vertex> = w
                .vertices
                .iter()
                .copied()
                .filter(|v| v.is_inserted())
                .collect();
            assert_eq!(put.len(), 1, "one point is put on `A`'s edge");
            // And no corner the mesher made has another light than it had.
            for v in w.vertices.iter().filter(|v| !v.is_inserted()) {
                let was = if v.y() == 0 { foot } else { top };
                assert!(
                    v.y() == 1 || (v.sky(), v.parent_sky()) == was,
                    "a corner at {:?} changed its light",
                    at(*v)
                );
            }
            (put[0].sky(), put[0].parent_sky())
        };
        assert_eq!(lit((3, 5), (11, 15)), (10, 14));
        assert_eq!(lit((2, 2), (2, 2)), (2, 2));
        assert_eq!(lit((0, 15), (0, 15)), (0, 15));
    }

    /// The pieces of a split quad cover it once, each with the quad's
    /// winding and none flat -- with points on two of its edges, so both
    /// fans are made: `A` = [0, 4] x [0, 4], with `B` [4, 6] x [0, 1] and
    /// `C` [4, 6] x [1, 4] on its right and `D` [0, 3] x [4, 6] and `E`
    /// [3, 4] x [4, 6] on its top.
    #[test]
    fn the_pieces_cover_the_quad_once_with_its_winding() {
        let mut m = Mesh::default();
        quad(&mut m, [0, 4, 0, 4], [0, 3, 2, 1]);
        quad(&mut m, [4, 6, 0, 1], [3; 4]);
        quad(&mut m, [4, 6, 1, 4], [3; 4]);
        quad(&mut m, [0, 3, 4, 6], [3; 4]);
        quad(&mut m, [3, 4, 4, 6], [3; 4]);
        m.group_by_face();
        for diagonal in [false, true] {
            let mut m = Mesh {
                vertices: m.vertices.clone(),
                indices: m.indices.clone(),
                face_indices: m.face_indices,
                ..Default::default()
            };
            if diagonal {
                // The other diagonal, as `push_quad` picks it by the AO.
                m.indices[..6].copy_from_slice(&[1, 2, 3, 1, 3, 0]);
            }
            let w = watertight(&m, Split::Always);
            assert!(w.is_grouped_by_face());
            let pieces: Vec<[[f64; 2]; 3]> = w
                .indices
                .chunks(3)
                .map(|t| {
                    t.iter()
                        .map(|&i| at(w.vertices[i as usize]))
                        .collect::<Vec<_>>()
                })
                .filter(|t| t.iter().all(|p| p[0] <= 4 && p[1] <= 4))
                .map(|t| [0, 1, 2].map(|k| [t[k][0] as f64, t[k][1] as f64]))
                .collect();
            let area = |t: &[[f64; 2]; 3]| {
                ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                    - (t[1][1] - t[0][1]) * (t[2][0] - t[0][0]))
                    / 2.0
            };
            assert_eq!(pieces.len(), 4, "two triangles and two points");
            assert!(
                pieces.iter().all(|t| area(t) > 0.0),
                "a flat or turned piece: {pieces:?}"
            );
            assert_eq!(pieces.iter().map(area).sum::<f64>(), 16.0, "covered once");
        }
    }

    /// A face the morph moves keeps its own push while it moves, and takes
    /// the plane's at rest (issue #469): where a moving quad's corner lies
    /// on a fixed quad's edge, every copy there keeps its quad's push in
    /// the moving view -- the overlap the morph needs when they part -- and
    /// gets one rest corner, the plane's direction where they are one
    /// position. The fixed quad is split there, so at rest its edge has
    /// the point; the moving one has no T-junction to split.
    #[test]
    fn a_vertex_a_moving_face_touches_keeps_its_own_push_and_one_at_rest() {
        let mut m = a_t();
        // `C` moves.
        for v in &mut m.vertices[8..12] {
            *v = v.with_morph(1, 1.0);
        }
        let w = watertight(&m, Split::Always);
        let inserted: Vec<[u32; 2]> = w
            .vertices
            .iter()
            .filter(|v| v.is_inserted())
            .map(|&v| at(v))
            .collect();
        assert_eq!(inserted, vec![[2, 1]], "`A` split at `C`'s corner");
        assert_eq!(w.triangle_count(), 7, "A: three pieces, B and C two each");
        // (2, 1): `B`'s top-left corner, `C`'s bottom-left, `A`'s new
        // vertex -- each out of its own quad while the morph moves `C` ...
        assert_eq!(
            pushes_at(&w, [2, 1]),
            vec![(false, true), (false, false), (true, false)]
        );
        // ... and all one way at rest: every quadrant there is covered,
        // `+` along both axes.
        assert_eq!(rest_at(&w, [2, 1]), vec![(true, true); 3]);
        // (2, 2): `A`'s top-right corner and `C`'s top-left, out of each
        // quad while moving, up and `+` at rest.
        assert_eq!(pushes_at(&w, [2, 2]), vec![(true, true), (false, true)]);
        assert_eq!(rest_at(&w, [2, 2]), vec![(true, true); 2]);
        // The copies turned at rest -- `B`'s and `C`'s at (2, 1), `C`'s at
        // (4, 1) (up, with `B`'s, on the plane's outline) and (2, 2), and
        // `A`'s new vertex -- switch with `C`'s factor, not a still face's
        // level 0.
        let turned: Vec<Vertex> = w
            .vertices
            .iter()
            .copied()
            .filter(|v| v.rest_corner() != v.corner())
            .collect();
        assert_eq!(
            turned.iter().map(|&v| at(v)).collect::<Vec<_>>(),
            vec![[2, 1], [2, 1], [4, 1], [2, 2], [2, 1]]
        );
        assert!(turned.iter().all(|v| v.morph_level() == 1), "{turned:?}");
        // Nothing else changes: a still copy not turned keeps the level it
        // had (none), as the moving view left it.
        let kept: Vec<Vertex> = w
            .vertices
            .iter()
            .copied()
            .filter(|v| v.rest_corner() == v.corner() && v.morph_delta() == 0.0)
            .collect();
        assert_eq!(kept.len(), 7, "A's four corners, B's three: {kept:?}");
        assert!(kept.iter().all(|v| v.morph_level() == 0), "{kept:?}");
        // Without a split the copies are turned alike all the same: at
        // (2, 1) `B`'s and `C`'s one way at rest, out of both (into `A`),
        // the T-junction left as `Never` leaves every one.
        let never = watertight(&m, Split::Never);
        assert!(never.vertices.iter().all(|v| !v.is_inserted()));
        assert_eq!(
            pushes_at(&never, [2, 1]),
            vec![(false, true), (false, false)]
        );
        assert_eq!(rest_at(&never, [2, 1]), vec![(false, true); 2]);
    }

    /// A T-junction on a moving quad's edge that the rest directions leave
    /// short, where a split would not stay on the edge: an edge across the
    /// columns (horizontal here, `x`) parts at its middle under the morph.
    /// The points that fail keep their own push at rest too (as in the
    /// moving view), and then the T-junction keeps main's overlap. #469's
    /// down eye turned on its side: `A` = [1, 3] x [2, 4] moving, with `D`
    /// [0, 1] x [0, 2], `B` [1, 2] x [0, 2] and `C` [2, 3] x [0, 2] under
    /// it. At rest (1, 2) has three quadrants covered and the open one is
    /// above `D`: the plane pushes it up, into `A`.
    #[test]
    fn a_moving_edge_that_would_part_keeps_the_own_pushes_at_its_end() {
        let mut m = plane_of(&[[1, 3, 2, 4], [1, 2, 0, 2], [2, 3, 0, 2], [0, 1, 0, 2]]);
        for v in &mut m.vertices[0..4] {
            *v = v.with_morph(2, 1.0);
        }
        let w = watertight(&m, Split::Always);
        assert!(
            w.vertices.iter().all(|v| !v.is_inserted()),
            "split a moving edge across the columns"
        );
        assert_eq!(w.indices, m.indices);
        // (1, 2): `A`'s, `B`'s and `D`'s corners keep their own push at
        // every factor, the one into `A` among them as main had it.
        let own = vec![(false, false), (false, true), (true, true)];
        assert_eq!(pushes_at(&w, [1, 2]), own);
        assert_eq!(rest_at(&w, [1, 2]), own);
        // (2, 2), the T-junction's point: `B`'s and `C`'s corners one way at
        // rest, up into `A`; (3, 2), the edge's other end, out of `A`.
        assert_eq!(rest_at(&w, [2, 2]), vec![(true, true); 2]);
        assert!(rest_at(&w, [3, 2]).iter().all(|c| !c.1), "out of `A`");
    }

    /// A T-junction on a moving quad's edge along a column (`y`, the
    /// morph's own axis) is split where the point would carry a delta the
    /// vertex holds exactly, so it stays on the edge at every factor; where
    /// it would not, its points keep their own push at rest instead.
    /// #469's down eye with `A` = [2, 4] x [1, 3] moving -- its foot by
    /// `bottom`, its top by 1 -- and `B` [0, 2] x [1, 2], `C` [0, 2] x
    /// [2, 3] and `D` [0, 2] x [0, 1] beside it: at rest (2, 1) is pushed
    /// into `A` (as `weakened_splits_a_t_junction_one_push_leaves_short`
    /// has it for a still `A`), which leaves the T-junction at (2, 2) short.
    #[test]
    fn a_moving_edge_along_a_column_is_split_where_the_split_stays_on_it() {
        let moving = |bottom: f32| {
            let mut m = plane_of(&[[2, 4, 1, 3], [0, 2, 1, 2], [0, 2, 2, 3], [0, 2, 0, 1]]);
            for v in &mut m.vertices[0..4] {
                let delta = if v.y() == 1 { bottom } else { 1.0 };
                *v = v.with_morph(1, delta);
            }
            m
        };
        // (0.5 + 1) / 2 = 0.75, three steps: split.
        let w = watertight(&moving(0.5), Split::Weakened);
        let inserted: Vec<Vertex> = w
            .vertices
            .iter()
            .copied()
            .filter(|v| v.is_inserted())
            .collect();
        assert_eq!(inserted.len(), 1, "{inserted:?}");
        assert_eq!(at(inserted[0]), [2, 2]);
        assert_eq!(inserted[0].morph_delta(), 0.75, "between its ends'");
        assert_eq!(w.triangle_count(), 9, "four quads and one point");
        // Every copy at (2, 2) one way at rest: out of `A` across its edge.
        assert_eq!(rest_at(&w, [2, 2]), vec![(false, true); 3]);
        // (0.25 + 1) / 2 = 0.625, two and a half steps: not split, and
        // (2, 1) -- the end pushed into `A` -- keeps the own pushes at rest.
        let m = moving(0.25);
        let w = watertight(&m, Split::Weakened);
        assert!(w.vertices.iter().all(|v| !v.is_inserted()));
        assert_eq!(w.indices, m.indices);
        // `A`'s, `B`'s and `D`'s own, `A`'s out of it (`-x`).
        let own = vec![(false, false), (true, false), (true, true)];
        assert_eq!(pushes_at(&w, [2, 1]), own);
        assert_eq!(rest_at(&w, [2, 1]), own);
        assert_eq!(rest_at(&w, [2, 2]), vec![(true, true); 2], "into `A`");
    }

    /// The mesher's quads are read off a watertight mesh as they were:
    /// their corners first, four a quad, the points put on edges after.
    #[test]
    fn the_quads_are_still_read_off_a_watertight_mesh() {
        let m = a_t();
        let w = watertight(&m, Split::Always);
        let before: Vec<Vec<[u32; 2]>> = m
            .quads()
            .map(|q| q.iter().map(|&v| at(v)).collect())
            .collect();
        let after: Vec<Vec<[u32; 2]>> = w
            .quads()
            .map(|q| q.iter().map(|&v| at(v)).collect())
            .collect();
        assert_eq!(before, after);
        assert_eq!(w.vertices.len(), m.vertices.len() + 1);
    }

    /// The quads `rects` (`[a0, a1, b0, b1]`) of the plane z = 4, AO open.
    fn plane_of(rects: &[[u32; 4]]) -> Mesh {
        let mut m = Mesh::default();
        for &r in rects {
            quad(&mut m, r, [3; 4]);
        }
        m.group_by_face();
        m
    }

    /// The seal corners of every copy at `p`.
    fn pushes_at(w: &Mesh, p: [u32; 2]) -> Vec<(bool, bool)> {
        w.vertices
            .iter()
            .filter(|&&v| at(v) == p)
            .map(|v| v.corner())
            .collect()
    }

    /// The seal corners of every copy at `p` at rest.
    fn rest_at(w: &Mesh, p: [u32; 2]) -> Vec<(bool, bool)> {
        w.vertices
            .iter()
            .filter(|&&v| at(v) == p)
            .map(|v| v.rest_corner())
            .collect()
    }

    /// One push per vertex, nothing split: the mesh keeps its vertices and
    /// indices, and every copy of a shared vertex is pushed alike.
    #[test]
    fn never_splitting_only_turns_the_copies_alike() {
        let m = a_t();
        let w = watertight(&m, Split::Never);
        assert_eq!(w.indices, m.indices);
        assert_eq!(w.vertices.len(), m.vertices.len());
        for p in [[2, 0], [2, 1], [2, 2]] {
            let copies = pushes_at(&w, p);
            assert!(copies.windows(2).all(|c| c[0] == c[1]), "{p:?}: {copies:?}");
        }
    }

    /// `Weakened` leaves a T-junction whose long edge's ends push out of the
    /// long quad and whose point pushes into it -- as the mesher's own push
    /// had it: `A`'s edge x = 2 in [`a_t`], and its mirror, where `A` is on
    /// the `+` side and its corners' free axis is turned out of it.
    #[test]
    fn weakened_leaves_a_t_junction_that_keeps_mains_overlap() {
        let w = watertight(&a_t(), Split::Weakened);
        assert!(
            w.vertices.iter().all(|v| !v.is_inserted()),
            "split a whole T-junction"
        );
        assert_eq!(w.triangle_count(), 6);
        assert_eq!(
            pushes_at(&w, [2, 1]),
            vec![(false, true); 2],
            "the point into `A`"
        );
        assert!(pushes_at(&w, [2, 0]).iter().all(|c| c.0), "out of `A`");
        assert!(pushes_at(&w, [2, 2]).iter().all(|c| c.0), "out of `A`");
        // The mirror: `A` = [2, 4] x [0, 2] beside `B` [0, 2] x [0, 1] and
        // `C` [0, 2] x [1, 2]. A `+` on the tie at (2, 0) and (2, 2) would
        // push `A`'s corners into it.
        let w = watertight(
            &plane_of(&[[2, 4, 0, 2], [0, 2, 0, 1], [0, 2, 1, 2]]),
            Split::Weakened,
        );
        assert!(
            w.vertices.iter().all(|v| !v.is_inserted()),
            "split a whole T-junction"
        );
        for p in [[2, 0], [2, 2]] {
            assert!(pushes_at(&w, p).iter().all(|c| !c.0), "{p:?} out of `A`");
        }
        assert!(
            pushes_at(&w, [2, 1]).iter().all(|c| c.0),
            "the point into `A`"
        );
    }

    /// `Weakened` splits a T-junction the one push per vertex leaves short:
    /// #469's down eye in small. `A` = [2, 4] x [1, 3] on the `+` side of
    /// x = 2; beside it `B` [0, 2] x [1, 2] and `C` [0, 2] x [2, 3], and
    /// `D` [0, 2] x [0, 1] under `B`. At (2, 1) three quadrants are covered
    /// and the open one is under `A`: the plane's outline pushes the corner
    /// toward it, into `A`, and the T-junction at (2, 2) is left short. Split
    /// there, every copy at (2, 2) -- `A`'s new vertex, `B`'s and `C`'s
    /// corners -- is pushed alike, out of `A` across the edge.
    #[test]
    fn weakened_splits_a_t_junction_one_push_leaves_short() {
        let m = plane_of(&[[2, 4, 1, 3], [0, 2, 1, 2], [0, 2, 2, 3], [0, 2, 0, 1]]);
        let seal = watertight(&m, Split::Never);
        assert!(
            pushes_at(&seal, [2, 1]).iter().all(|c| c.0),
            "pushed into `A`"
        );
        let w = watertight(&m, Split::Weakened);
        let inserted: Vec<[u32; 2]> = w
            .vertices
            .iter()
            .filter(|v| v.is_inserted())
            .map(|&v| at(v))
            .collect();
        assert_eq!(inserted, vec![[2, 2]]);
        assert_eq!(w.triangle_count(), 9, "four quads and one point");
        let copies = pushes_at(&w, [2, 2]);
        assert_eq!(copies, vec![(false, true); 3], "{copies:?}");
    }

    #[test]
    fn a_plane_vertex_is_pushed_out_of_what_covers_it() {
        // One quadrant: out of it, both ways.
        assert_eq!(plane_push(MM, [0; 2]), Some((true, true)));
        assert_eq!(plane_push(PP, [0; 2]), Some((false, false)));
        // Two beside each other: out across, `+` along.
        assert_eq!(plane_push(MM | MP, [0; 2]), Some((true, true)));
        assert_eq!(plane_push(PM | PP, [0; 2]), Some((false, true)));
        assert_eq!(plane_push(MM | PM, [0; 2]), Some((true, true)));
        assert_eq!(plane_push(MP | PP, [0; 2]), Some((true, false)));
        // Three: toward the open one.
        assert_eq!(plane_push(MM | PM | MP, [0; 2]), Some((true, true)));
        assert_eq!(plane_push(PM | MP | PP, [0; 2]), Some((false, false)));
        // All four: `+`.
        assert_eq!(plane_push(MM | PM | MP | PP, [0; 2]), Some((true, true)));
        // Two opposite: each its own.
        assert_eq!(plane_push(MM | PP, [0; 2]), None);
        assert_eq!(plane_push(PM | MP, [0; 2]), None);
        // A free axis goes the way it is wanted; `+` if both ways or none;
        // an axis that is not free ignores it.
        assert_eq!(plane_push(MP | PP, [WANT_MINUS, 0]), Some((false, false)));
        assert_eq!(
            plane_push(MP | PP, [WANT_PLUS | WANT_MINUS, 0]),
            Some((true, false))
        );
        assert_eq!(
            plane_push(MM | PM | MP | PP, [WANT_MINUS; 2]),
            Some((false, false))
        );
        assert_eq!(plane_push(MM, [WANT_MINUS; 2]), Some((true, true)));
    }
}
