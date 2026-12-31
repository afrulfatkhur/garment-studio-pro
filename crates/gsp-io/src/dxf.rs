//! Reads patterns from DXF, the format that CLO3D and other apparel programs exchange.
//!
//! Covers ASCII DXF as laid down for apparel by AAMA 292 and ASTM D6673: one block per piece and numbered
//! layers (1 cut line, 2 turn points, 4 notches, 6 fold, 7 grain, 8 and 11 inside lines, 14 sewing line).
//! A DXF without that structure still works: its closed shapes become pieces.
//!
//! Points on curves arrive as many short segments. They are turned back into a few editable curves.

use crate::{Error, Result};
use glam::DVec2;
use gsp_core::Piece;
use gsp_core::pattern::{Node, Notch, nearest_on_segment, point_in_polygon, polygon_area};
use std::collections::HashMap;

/// Largest distance between a fitted curve and the drawing, mm.
const FIT: f64 = 0.15;
/// The outline turns at least this much at a corner, in degrees.
const CORNER: f64 = 22.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Millimetre,
    Centimetre,
    Inch,
}

impl Unit {
    pub const ALL: [Unit; 3] = [Unit::Millimetre, Unit::Centimetre, Unit::Inch];

    pub fn mm(self) -> f64 {
        match self {
            Unit::Millimetre => 1.0,
            Unit::Centimetre => 10.0,
            Unit::Inch => 25.4,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Unit::Millimetre => "mm",
            Unit::Centimetre => "cm",
            Unit::Inch => "inch",
        }
    }
}

/// What the file contains, before it is turned into pieces.
pub struct Drawing {
    /// One per block insertion, or a single one for a file without blocks.
    groups: Vec<Group>,
    /// The unit that the file states, if it does.
    pub stated: Option<Unit>,
}

pub struct Imported {
    pub pieces: Vec<Piece>,
    /// Things the user should know, in plain words.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug)]
enum Shape {
    Line { pts: Vec<DVec2>, closed: bool },
    Point(DVec2),
    Text(String, DVec2),
}

#[derive(Clone, Debug)]
struct Mark {
    layer: String,
    shape: Shape,
}

#[derive(Clone, Default)]
struct Group {
    name: String,
    marks: Vec<Mark>,
}

/// One entity as raw (code, value) pairs.
struct Entity<'a> {
    kind: &'a str,
    codes: Vec<(i32, &'a str)>,
}

impl Entity<'_> {
    fn text(&self, code: i32) -> Option<&str> {
        self.codes.iter().find(|c| c.0 == code).map(|c| c.1)
    }
    fn num(&self, code: i32) -> Option<f64> {
        self.text(code)?.trim().parse().ok().filter(|v: &f64| v.is_finite())
    }
    fn point(&self, code: i32) -> DVec2 {
        DVec2::new(self.num(code).unwrap_or(0.0), self.num(code + 10).unwrap_or(0.0))
    }
    fn layer(&self) -> String {
        self.text(8).unwrap_or("0").trim().to_string()
    }
}

struct Insert {
    block: String,
    at: DVec2,
    scale: DVec2,
    turn: DVec2,
}

#[derive(Default)]
struct Block {
    base: DVec2,
    marks: Vec<Mark>,
    inserts: Vec<Insert>,
}

/// Points along an arc, both ends included, close enough that nobody sees the corners.
fn arc(c: DVec2, r: f64, from: f64, sweep: f64) -> Vec<DVec2> {
    let n = ((sweep.abs() / 0.08).ceil() as usize).clamp(2, 400);
    (0..=n).map(|i| c + DVec2::from_angle(from + sweep * i as f64 / n as f64) * r).collect()
}

/// Joins vertices, following the arcs that DXF writes as "bulges".
fn with_bulges(v: &[(DVec2, f64)], closed: bool) -> Vec<DVec2> {
    let mut out = vec![];
    for i in 0..v.len() {
        let (a, bulge) = v[i];
        out.push(a);
        if bulge.abs() < 1e-9 || (i + 1 == v.len() && !closed) {
            continue;
        }
        let b = v[(i + 1) % v.len()].0;
        let sweep = 4.0 * bulge.atan();
        let half = (b - a) * 0.5;
        let c = a + half + half.perp() * ((1.0 - bulge * bulge) / (2.0 * bulge));
        let mut p = arc(c, a.distance(c), (a - c).to_angle(), sweep);
        p.pop();
        out.extend(p.into_iter().skip(1));
    }
    out
}

fn read_block(entities: &[Entity]) -> Block {
    let mut b = Block::default();
    let mut i = 0;
    while i < entities.len() {
        let e = &entities[i];
        i += 1;
        let shape = match e.kind {
            "LINE" => Shape::Line { pts: vec![e.point(10), e.point(11)], closed: false },
            "POINT" => Shape::Point(e.point(10)),
            "TEXT" | "MTEXT" => Shape::Text(e.text(1).unwrap_or("").trim().to_string(), e.point(10)),
            "CIRCLE" => {
                let mut pts = arc(e.point(10), e.num(40).unwrap_or(0.0), 0.0, std::f64::consts::TAU);
                pts.pop();
                Shape::Line { pts, closed: true }
            }
            "ARC" => {
                let (a, z) = (e.num(50).unwrap_or(0.0).to_radians(), e.num(51).unwrap_or(0.0).to_radians());
                Shape::Line { pts: arc(e.point(10), e.num(40).unwrap_or(0.0), a, (z - a).rem_euclid(std::f64::consts::TAU)), closed: false }
            }
            "LWPOLYLINE" => {
                let mut v: Vec<(DVec2, f64)> = vec![];
                for (code, value) in &e.codes {
                    let x = value.trim().parse().unwrap_or(0.0);
                    match code {
                        10 => v.push((DVec2::new(x, 0.0), 0.0)),
                        20 => v.last_mut().into_iter().for_each(|l| l.0.y = x),
                        42 => v.last_mut().into_iter().for_each(|l| l.1 = x),
                        _ => {}
                    }
                }
                let closed = e.num(70).unwrap_or(0.0) as i32 & 1 == 1;
                Shape::Line { pts: with_bulges(&v, closed), closed }
            }
            "POLYLINE" => {
                let mut v = vec![];
                while i < entities.len() && entities[i].kind == "VERTEX" {
                    let q = &entities[i];
                    // Bit 16 marks a spline's control point, which is not on the curve.
                    if q.num(70).unwrap_or(0.0) as i32 & 16 == 0 {
                        v.push((q.point(10), q.num(42).unwrap_or(0.0)));
                    }
                    i += 1;
                }
                let closed = e.num(70).unwrap_or(0.0) as i32 & 1 == 1;
                Shape::Line { pts: with_bulges(&v, closed), closed }
            }
            "INSERT" => {
                let s = DVec2::new(e.num(41).unwrap_or(1.0), e.num(42).unwrap_or(1.0));
                let turn = DVec2::from_angle(e.num(50).unwrap_or(0.0).to_radians());
                b.inserts.push(Insert { block: e.text(2).unwrap_or("").trim().to_string(), at: e.point(10), scale: s, turn });
                continue;
            }
            _ => continue,
        };
        b.marks.push(Mark { layer: e.layer(), shape });
    }
    b
}

/// The marks of a block and of the blocks inside it, in the coordinates of whoever inserts it.
fn expand(name: &str, blocks: &HashMap<String, Block>, depth: u32) -> Vec<Mark> {
    let Some(b) = blocks.get(name) else { return vec![] };
    let mut out = b.marks.clone();
    if depth < 6 {
        for i in &b.inserts {
            out.extend(place(expand(&i.block, blocks, depth + 1), i, blocks));
        }
    }
    out
}

fn place(marks: Vec<Mark>, i: &Insert, blocks: &HashMap<String, Block>) -> Vec<Mark> {
    let base = blocks.get(&i.block).map_or(DVec2::ZERO, |b| b.base);
    let f = |q: DVec2| i.at + i.turn.rotate((q - base) * i.scale);
    marks
        .into_iter()
        .map(|m| Mark {
            shape: match m.shape {
                Shape::Line { pts, closed } => Shape::Line { pts: pts.into_iter().map(f).collect(), closed },
                Shape::Point(p) => Shape::Point(f(p)),
                Shape::Text(t, p) => Shape::Text(t, f(p)),
            },
            ..m
        })
        .collect()
}

/// Value of "Key: value" text, whatever the case.
fn field<'a>(marks: &'a [Mark], key: &str) -> Option<&'a str> {
    marks.iter().find_map(|m| match &m.shape {
        Shape::Text(t, _) => {
            let (k, v) = t.split_once(':')?;
            (k.trim().eq_ignore_ascii_case(key) && !v.trim().is_empty()).then_some(v.trim())
        }
        _ => None,
    })
}

pub fn read(data: &[u8]) -> Result<Drawing> {
    if data.starts_with(b"AutoCAD Binary DXF") {
        return Err(Error::Dxf("this is a binary DXF; export it as ASCII (text) DXF"));
    }
    let text = String::from_utf8_lossy(data);
    let mut lines = text.lines();
    let mut pairs = vec![];
    while let (Some(c), Some(v)) = (lines.next(), lines.next()) {
        let Ok(code) = c.trim_start_matches('\u{feff}').trim().parse::<i32>() else {
            return Err(Error::Dxf("this is not a DXF file, or it is damaged"));
        };
        pairs.push((code, v));
    }
    if !pairs.iter().any(|p| p.0 == 0 && p.1.trim() == "SECTION") {
        return Err(Error::Dxf("this is not a DXF file, or it is damaged"));
    }

    let mut unit = None;
    if let Some(i) = pairs.iter().position(|p| p.0 == 9 && p.1.trim() == "$INSUNITS") {
        unit = match pairs.get(i + 1).map(|p| p.1.trim()) {
            Some("1") => Some(Unit::Inch),
            Some("4") => Some(Unit::Millimetre),
            Some("5") => Some(Unit::Centimetre),
            _ => None,
        };
    }

    // Everything that starts with code 0 is an entity; sections and blocks are markers among them.
    let mut entities: Vec<Entity> = vec![];
    for (c, v) in &pairs {
        if *c == 0 {
            entities.push(Entity { kind: v.trim(), codes: vec![] });
        } else if let Some(e) = entities.last_mut() {
            e.codes.push((*c, v));
        }
    }
    let mut blocks: HashMap<String, Block> = HashMap::new();
    let mut order = vec![];
    let mut top = Block::default();
    let mut section = "";
    let mut i = 0;
    while i < entities.len() {
        let e = &entities[i];
        i += 1;
        match e.kind {
            "SECTION" => section = e.text(2).unwrap_or("").trim(),
            "ENDSEC" => section = "",
            "BLOCK" if section == "BLOCKS" => {
                let end = (i..entities.len()).find(|k| ["ENDBLK", "ENDSEC"].contains(&entities[*k].kind)).unwrap_or(entities.len());
                let name = e.text(2).unwrap_or("").trim().to_string();
                let b = Block { base: e.point(10), ..read_block(&entities[i..end]) };
                // Names with a star are the program's own: model space, dimensions, hatches.
                if !name.starts_with('*') {
                    order.push(name.clone());
                }
                blocks.insert(name, b);
                i = end;
            }
            _ if section == "ENTITIES" => {
                let end = (i..entities.len()).find(|k| entities[*k].kind == "ENDSEC").unwrap_or(entities.len());
                top = read_block(&entities[i - 1..end]);
                i = end;
            }
            _ => {}
        }
    }

    let mut groups = vec![];
    for ins in &top.inserts {
        groups.push(Group { name: ins.block.clone(), marks: place(expand(&ins.block, &blocks, 0), ins, &blocks) });
    }
    if groups.is_empty() {
        groups.extend(order.iter().map(|n| Group { name: n.clone(), marks: expand(n, &blocks, 0) }));
    }
    // Apparel files state their unit in words.
    let said = groups.iter().map(|g| &g.marks).chain([&top.marks]).find_map(|m| field(m, "Units")).map(str::to_ascii_uppercase);
    match said.as_deref() {
        Some(s) if s.starts_with("METRIC") || s.starts_with("MM") => unit = Some(Unit::Millimetre),
        Some(s) if s.starts_with("ENGLISH") || s.starts_with("INCH") => unit = Some(Unit::Inch),
        Some(s) if s.starts_with("CM") => unit = Some(Unit::Centimetre),
        _ => {}
    }
    if top.marks.iter().any(|m| matches!(m.shape, Shape::Line { .. })) {
        groups.push(Group { name: String::new(), marks: top.marks });
    }
    Ok(Drawing { groups, stated: unit })
}

/// Links open lines end to end and returns the closed loops, each without a repeated last point.
fn loops(lines: Vec<(Vec<DVec2>, bool)>) -> Vec<Vec<DVec2>> {
    let near = |a: DVec2, b: DVec2| a.distance(b) < 0.05;
    let mut out = vec![];
    let mut open: Vec<Vec<DVec2>> = vec![];
    for (mut p, closed) in lines {
        p.dedup_by(|a, b| a.distance(*b) < 1e-4);
        if p.len() > 3 && near(p[0], p[p.len() - 1]) {
            p.pop();
            out.push(p);
        } else if closed {
            out.push(p);
        } else if p.len() > 1 {
            open.push(p);
        }
    }
    while let Some(mut chain) = open.pop() {
        loop {
            let end = chain[chain.len() - 1];
            if chain.len() > 3 && near(chain[0], end) {
                chain.pop();
                out.push(chain);
                break;
            }
            let Some(k) = open.iter().position(|o| near(o[0], end) || near(o[o.len() - 1], end)) else { break };
            let mut next = open.swap_remove(k);
            if !near(next[0], end) {
                next.reverse();
            }
            chain.extend(next.into_iter().skip(1));
        }
    }
    out.retain(|p| p.len() > 2 && polygon_area(p).abs() > 100.0);
    for p in &mut out {
        if polygon_area(p) < 0.0 {
            p.reverse();
        }
    }
    out
}

fn distance_to(poly: &[DVec2], q: DVec2) -> f64 {
    (0..poly.len()).map(|i| nearest_on_segment(q, poly[i], poly[(i + 1) % poly.len()]).0.distance(q)).fold(f64::MAX, f64::min)
}

/// Opens a half piece along its fold line. Returns nothing if the line is not on the outline's edge.
fn unfold(poly: &[DVec2], a: DVec2, b: DVec2) -> Option<Vec<DVec2>> {
    let d = (b - a).normalize_or_zero();
    let side = |q: DVec2| d.perp_dot(q - a);
    let (lo, hi) = poly.iter().map(|q| side(*q)).fold((f64::MAX, f64::MIN), |(l, h), s| (l.min(s), h.max(s)));
    if d == DVec2::ZERO || lo.abs().min(hi.abs()) > 0.5 || distance_to(poly, (a + b) * 0.5) > 0.5 {
        return None;
    }
    // Start just after the fold, so that the points off it come in one run.
    let n = poly.len();
    let on = |i: usize| side(poly[i % n]).abs() < 0.5;
    let start = (0..n).find(|i| on(*i) && !on(i + 1))?;
    let half: Vec<DVec2> = (start..start + n).map(|i| poly[i % n]).collect();
    let last = (1..n).find(|i| on(start + i))?;
    let half = &half[..=last];
    let mirror = |q: DVec2| q - d.perp() * (2.0 * side(q));
    Some(half.iter().copied().chain(half.iter().rev().map(|q| mirror(*q)).skip(1).take(half.len() - 2)).collect())
}

/// Indices of the points where the outline turns sharply.
fn corners(p: &[DVec2]) -> Vec<usize> {
    let n = p.len();
    let mut out: Vec<usize> = (0..n)
        .filter(|&i| {
            let (a, b) = (p[i] - p[(i + n - 1) % n], p[(i + 1) % n] - p[i]);
            a.angle_to(b).abs().to_degrees() > CORNER
        })
        .collect();
    // A straight run that flows into a curve is worth a point of its own: seams are made edge by edge.
    let long = |i: usize| p[i % n].distance(p[(i + 1) % n]);
    let typical = (0..n).map(long).sum::<f64>() / n as f64;
    if n > 12 {
        for i in 0..n {
            let (a, b) = (long(i + n - 1), long(i));
            if a.max(b) > typical * 6.0 && a.min(b) < a.max(b) * 0.25 && !out.contains(&i) {
                out.push(i);
            }
        }
    }
    out.sort_unstable();
    if out.len() < 3 {
        // Round shapes have no corners; four points make them editable.
        out.extend((0..4).map(|k| k * n / 4));
        out.sort_unstable();
        out.dedup();
    }
    out
}

/// Fits cubic curves through a run of points and appends the starts of its segments to `out`.
/// Returns the handle that arrives at the last point.
fn fit(p: &[DVec2], leave: DVec2, arrive: DVec2, out: &mut Vec<Node>, depth: u32) -> DVec2 {
    let (a, z) = (p[0], p[p.len() - 1]);
    let node = |p, inn, out| Node { id: 0, p, inn, out };
    let push = |out: &mut Vec<Node>, handle| out.push(node(a, DVec2::ZERO, handle));
    let straight = p.iter().map(|q| nearest_on_segment(*q, a, z).0.distance(*q)).fold(0.0, f64::max);
    if p.len() < 3 || straight < 0.05 {
        push(out, DVec2::ZERO);
        return DVec2::ZERO;
    }
    let mut t = vec![0.0];
    for w in p.windows(2) {
        t.push(t[t.len() - 1] + w[0].distance(w[1]));
    }
    let total = t[t.len() - 1];
    t.iter_mut().for_each(|x| *x /= total);
    let at = |h: [f64; 2], t: f64| {
        let u = 1.0 - t;
        a * (u * u * (u + 3.0 * t)) + z * (t * t * (t + 3.0 * u)) + leave * (3.0 * u * u * t * h[0]) - arrive * (3.0 * u * t * t * h[1])
    };
    let mut h = [total / 3.0; 2];
    let mut worst = (f64::MAX, 0);
    for _ in 0..12 {
        // Least squares for the two handle lengths, then a better guess of where each point lies on the curve.
        let (mut m, mut r) = ([0.0f64; 3], [0.0f64; 2]);
        for (q, &t) in p.iter().zip(&t) {
            let u = 1.0 - t;
            let (l, k) = (leave * (3.0 * u * u * t), -arrive * (3.0 * u * t * t));
            let rest = *q - at([0.0; 2], t);
            m = [m[0] + l.dot(l), m[1] + l.dot(k), m[2] + k.dot(k)];
            r = [r[0] + l.dot(rest), r[1] + k.dot(rest)];
        }
        let det = m[0] * m[2] - m[1] * m[1];
        if det.abs() > 1e-12 {
            h = [(r[0] * m[2] - r[1] * m[1]) / det, (r[1] * m[0] - r[0] * m[1]) / det].map(|x| x.clamp(total * 0.02, total));
        }
        worst = (0.0, 0);
        for (i, q) in p.iter().enumerate().take(p.len() - 1).skip(1) {
            let e = 1e-4;
            let c = at(h, t[i]);
            let d = (at(h, t[i] + e) - at(h, t[i] - e)) / (2.0 * e);
            t[i] = (t[i] + (*q - c).dot(d) / d.length_squared().max(1e-9)).clamp(0.0, 1.0);
            let miss = at(h, t[i]).distance(*q);
            if miss > worst.0 {
                worst = (miss, i);
            }
        }
        if worst.0 < FIT * 0.3 {
            break;
        }
    }
    if worst.0 < FIT || p.len() < 5 || depth > 6 {
        push(out, leave * h[0]);
        return -arrive * h[1];
    }
    let k = worst.1.clamp(2, p.len() - 3);
    let along = (p[k + 1] - p[k - 1]).normalize_or_zero();
    let inn = fit(&p[..=k], leave, along, out, depth + 1);
    let first = out.len();
    let end = fit(&p[k..], along, arrive, out, depth + 1);
    out[first].inn = inn;
    end
}

/// Direction at the start of a run, from a circle through its first three points.
fn tangent(p: &[DVec2]) -> DVec2 {
    let (a, b) = (p[1] - p[0], p[p.len().min(3) - 1] - p[0]);
    let (la, lb) = (a.length(), b.length());
    if p.len() < 3 || (lb - la).abs() < 1e-9 {
        return a.normalize_or_zero();
    }
    // Chord slopes change evenly along a smooth curve, so carry the change back to the start.
    let (da, db) = (a / la, b / lb);
    (da - (db - da) * (la / (lb - la))).normalize_or(da)
}

fn piece_from(poly: &[DVec2]) -> Option<Piece> {
    let n = poly.len();
    let c = corners(poly);
    let mut nodes: Vec<Node> = vec![];
    let mut last = DVec2::ZERO;
    for (k, &i) in c.iter().enumerate() {
        let j = c[(k + 1) % c.len()];
        let len = (j + n - i - 1) % n + 1;
        let run: Vec<DVec2> = (i..=i + len).map(|q| poly[q % n]).collect();
        let back: Vec<DVec2> = run.iter().rev().copied().collect();
        let first = nodes.len();
        let arrives = fit(&run, tangent(&run), -tangent(&back), &mut nodes, 0);
        nodes[first].inn = last;
        last = arrives;
    }
    nodes.first_mut()?.inn = last;
    for (i, n) in nodes.iter_mut().enumerate() {
        n.id = i as u32;
    }
    if nodes.len() < 3 {
        return None;
    }
    let mut p = Piece::polygon(0, "", &[DVec2::ZERO, DVec2::X, DVec2::Y]);
    p.next_node = nodes.len() as u32;
    p.nodes = nodes;
    Some(p)
}

impl Drawing {
    pub fn pieces(&self, unit: Unit) -> Result<Imported> {
        let mut found: Vec<(Piece, String)> = vec![];
        let (mut no_sew, mut folded, mut lost) = (0, 0, 0);
        for g in &self.groups {
            let k = unit.mm();
            let lines = |want: &dyn Fn(&str) -> bool| -> Vec<(Vec<DVec2>, bool)> {
                g.marks
                    .iter()
                    .filter(|m| want(&m.layer))
                    .filter_map(|m| match &m.shape {
                        Shape::Line { pts, closed } => Some((pts.iter().map(|q| *q * k).collect(), *closed)),
                        _ => None,
                    })
                    .collect()
            };
            let mut cuts = loops(lines(&|l| l == "1"));
            let mut outlines = loops(lines(&|l| l == "14"));
            let inside = |a: &[DVec2], b: &[DVec2]| polygon_area(a) < polygon_area(b) && a.iter().all(|q| point_in_polygon(*q, b));
            // Some programs swap the two layers. Cloth is cut outside the stitching, never inside it.
            if !cuts.is_empty() && !outlines.is_empty() && cuts.iter().all(|c| outlines.iter().any(|o| inside(c, o))) {
                std::mem::swap(&mut cuts, &mut outlines);
            }
            let apparel = !cuts.is_empty() || !outlines.is_empty();
            if outlines.is_empty() {
                outlines = cuts.clone();
                no_sew += outlines.len();
            } else {
                // Some pieces may have no sewing line of their own.
                for c in &cuts {
                    if !outlines.iter().any(|o| point_in_polygon(o.iter().sum::<DVec2>() / o.len() as f64, c) || point_in_polygon(o[0], c)) {
                        outlines.push(c.clone());
                        no_sew += 1;
                    }
                }
            }
            if outlines.is_empty() {
                outlines = loops(lines(&|_| true));
            }
            // A shape inside another one is a detail of it, not a piece.
            let (mut inner, mut outer) = (vec![], vec![]);
            for o in &outlines {
                if outlines.iter().any(|b| inside(o, b)) { inner.push(o.clone()) } else { outer.push(o.clone()) }
            }
            if outer.is_empty() && !g.marks.is_empty() && g.marks.iter().any(|m| matches!(m.shape, Shape::Line { .. })) {
                lost += 1;
            }
            let alone = outer.len() == 1;
            for o in outer {
                let mut cut = cuts.iter().find(|c| inside(&o, c)).cloned();
                // Notches and texts may sit outside the sewing line, so a lone piece owns everything.
                let reach = cut.clone().unwrap_or(o.clone());
                let mine = |q: DVec2| alone || point_in_polygon(q, &reach) || distance_to(&reach, q) < 1.0;
                let mut inner: Vec<Vec<DVec2>> = inner.iter().filter(|i| inside(i, &o)).cloned().collect();
                inner.iter_mut().for_each(|i| i.push(i[0]));
                let mut outline = o;
                let mut fold = None;
                for (pts, _) in lines(&|l| l == "6") {
                    if let [a, .., b] = pts[..]
                        && let Some(whole) = unfold(&outline, a, b)
                    {
                        cut = cut.and_then(|c| unfold(&c, a, b));
                        fold = Some((a, (b - a).normalize_or_zero()));
                        outline = whole;
                        folded += 1;
                        break;
                    }
                }
                let Some(mut p) = piece_from(&outline) else { continue };
                if p.self_intersects() {
                    // The drawing's own points are always safe.
                    p = Piece::polygon(0, "", &outline);
                }
                p.seam_allowance = 0.0;
                if let Some(c) = &cut {
                    // The usual allowance: hems are deeper, so the middle value describes the piece best.
                    let mut d: Vec<f64> = outline.iter().map(|q| distance_to(c, *q)).collect();
                    d.sort_by(f64::total_cmp);
                    p.seam_allowance = (d[d.len() / 2] * 10.0).round() / 10.0;
                }
                let mut notches = vec![];
                for m in &g.marks {
                    match (&m.shape, m.layer.as_str()) {
                        (Shape::Line { pts, .. }, "7") if pts.len() > 1 && mine(pts[0] * k) => {
                            p.grain_deg = (pts[1] - pts[0]).to_angle().to_degrees().rem_euclid(360.0);
                        }
                        (Shape::Line { pts, .. }, "8" | "11") if pts.len() > 1 && mine(pts[0] * k) => {
                            inner.push(pts.iter().map(|q| *q * k).collect());
                        }
                        (Shape::Line { pts, .. }, "4" | "80" | "81" | "82" | "83") if !pts.is_empty() && mine(pts[0] * k) => {
                            notches.push(pts[0] * k);
                        }
                        (Shape::Point(q), "4" | "80" | "81" | "82" | "83") if mine(*q * k) => notches.push(*q * k),
                        _ => {}
                    }
                }
                if let Some((a, d)) = fold {
                    let twin = |q: &DVec2| *q - d.perp() * (2.0 * d.perp_dot(*q - a));
                    inner.extend(inner.iter().map(|l| l.iter().map(twin).collect()).collect::<Vec<_>>());
                    notches.extend(notches.iter().map(twin).collect::<Vec<_>>());
                }
                notches.into_iter().for_each(|q| notch(&mut p, q));
                p.internal = inner;
                // The name is stated; failing that, it is a lone label on the piece, or the block's name.
                let label = g.marks.iter().find_map(|m| match &m.shape {
                    Shape::Text(t, q) if !apparel || !t.contains(':') => (mine(*q * k) && !t.is_empty()).then_some(t.as_str()),
                    _ => None,
                });
                let name = field(&g.marks, "Piece Name").filter(|_| alone).or(label.filter(|_| g.name.is_empty())).unwrap_or(&g.name);
                p.name = if name.is_empty() { format!("Piece {}", found.len() + 1) } else { name.chars().take(60).collect() };
                found.push((p, field(&g.marks, "Size").unwrap_or("").to_string()));
            }
        }
        if found.is_empty() {
            return Err(Error::NoShapes);
        }

        let mut notes = vec![];
        let mut sizes: Vec<&str> = found.iter().map(|f| f.1.as_str()).collect();
        sizes.sort_unstable();
        sizes.dedup();
        if sizes.len() > 1 {
            notes.push(format!("The file holds {} sizes. Delete the pieces you do not need.", sizes.len()));
        }
        let many = sizes.len() > 1;
        if no_sew > 0 {
            notes.push(format!("{no_sew} without a sewing line: the cut line was used, so take off any seam allowance."));
        }
        if folded > 0 {
            notes.push(format!("{folded} opened along the fold."));
        }
        if lost > 0 {
            notes.push(format!("{lost} skipped: the outline is not closed."));
        }
        let mut pieces: Vec<Piece> = found
            .into_iter()
            .map(|(mut p, size)| {
                if many && !size.is_empty() {
                    p.name = format!("{} ({size})", p.name);
                }
                let c = p.bounds().0;
                p.transform(|q| q - c);
                p.pos = c;
                p
            })
            .collect();
        spread(&mut pieces);
        Ok(Imported { pieces, notes })
    }
}

fn notch(p: &mut Piece, q: DVec2) {
    if let Some((edge, t, _, d)) = p.nearest_edge(q)
        && d < 30.0
        && (0.001..0.999).contains(&t)
        && !p.notches.iter().any(|n| n.edge == edge && (n.t - t).abs() < 1e-3)
    {
        p.notches.push(Notch { edge, t });
    }
}

/// Apparel files often draw every piece at the same spot. Lays them out in rows if any two overlap.
fn spread(pieces: &mut [Piece]) {
    let area: Vec<(DVec2, DVec2)> = pieces.iter().map(|p| (p.bounds().0 + p.pos, p.bounds().1 + p.pos)).collect();
    let hit = |a: &(DVec2, DVec2), b: &(DVec2, DVec2)| a.0.x < b.1.x && b.0.x < a.1.x && a.0.y < b.1.y && b.0.y < a.1.y;
    if !(0..area.len()).any(|i| (0..i).any(|j| hit(&area[i], &area[j]))) {
        return;
    }
    const GAP: f64 = 40.0;
    let row = (area.iter().map(|a| (a.1.x - a.0.x + GAP) * (a.1.y - a.0.y + GAP)).sum::<f64>() * 2.0).sqrt();
    let (mut at, mut tall) = (DVec2::ZERO, 0.0f64);
    for (p, a) in pieces.iter_mut().zip(&area) {
        let size = a.1 - a.0;
        if at.x > 0.0 && at.x + size.x > row {
            at = DVec2::new(0.0, at.y - tall - GAP);
            tall = 0.0;
        }
        p.pos = DVec2::new(at.x, at.y - size.y);
        at.x += size.x + GAP;
        tall = tall.max(size.y);
    }
}
