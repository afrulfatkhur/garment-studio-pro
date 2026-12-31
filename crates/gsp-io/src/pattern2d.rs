//! 1:1 pattern exchange. Every format here writes real millimetres.

use crate::{Error, Result};
use glam::DVec2;
use gsp_core::pattern::{Node, polygon_area};
use gsp_core::{Piece, Project};
use std::fmt::Write;

const MARGIN: f64 = 20.0;

/// A line on the sheet, already in sheet millimetres with y up.
enum Mark {
    /// Closed outline as (start, cubic segments).
    Curve(DVec2, Vec<[DVec2; 3]>),
    Poly(Vec<DVec2>, bool),
}

struct Layout {
    /// (kind, piece id, mark). Kinds: cut, sew, notch, grain, internal.
    marks: Vec<(&'static str, u32, Mark)>,
    labels: Vec<(DVec2, String)>,
    size: DVec2,
}

fn layout(p: &Project) -> Layout {
    let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
    for x in &p.pieces {
        for q in x.cut_line() {
            (lo, hi) = (lo.min(q + x.pos), hi.max(q + x.pos));
        }
    }
    if p.pieces.is_empty() {
        (lo, hi) = (DVec2::ZERO, DVec2::splat(100.0));
    }
    let off = DVec2::splat(MARGIN) - lo;
    let (mut marks, mut labels) = (vec![], vec![]);
    for x in &p.pieces {
        let at = |q: DVec2| q + x.pos + off;
        if x.seam_allowance > 0.0 {
            marks.push(("cut", x.id, Mark::Poly(x.cut_line().into_iter().map(at).collect(), true)));
        }
        let curves = (0..x.nodes.len()).map(|i| x.cubic(i).0).map(|c| [at(c[1]), at(c[2]), at(c[3])]).collect();
        marks.push(("sew", x.id, Mark::Curve(at(x.nodes[0].p), curves)));
        for n in &x.notches {
            if let Some(c) = x.edge(n.edge) {
                let t = c.params_at([n.t])[0];
                let d = (c.at((t + 1e-3).min(1.0)) - c.at((t - 1e-3).max(0.0))).normalize_or_zero();
                let q = c.at(t);
                marks.push(("notch", x.id, Mark::Poly(vec![at(q), at(q + DVec2::new(d.y, -d.x) * x.seam_allowance.max(4.0))], false)));
            }
        }
        for l in &x.internal {
            marks.push(("internal", x.id, Mark::Poly(l.iter().map(|q| at(*q)).collect(), false)));
        }
        let (a, b) = x.bounds();
        let d = DVec2::from_angle(x.grain_deg.to_radians());
        let half = d * ((b - a) * d).length() * 0.3;
        let tip = |s: f64| x.center() + half * s;
        let barb = d * (half.length() * 0.12).min(12.0);
        let grain = vec![tip(-1.0), tip(1.0), tip(1.0) - barb.rotate(DVec2::from_angle(0.4)), tip(1.0), tip(1.0) - barb.rotate(DVec2::from_angle(-0.4))];
        marks.push(("grain", x.id, Mark::Poly(grain.into_iter().map(at).collect(), false)));
        labels.push((at(x.center() + DVec2::new(8.0, 0.0)), x.name.clone()));
    }
    Layout { marks, labels, size: hi - lo + DVec2::splat(2.0 * MARGIN) }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn svg(p: &Project) -> String {
    let l = layout(p);
    let (w, h) = (l.size.x, l.size.y);
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.3}mm\" height=\"{h:.3}mm\" viewBox=\"0 0 {w:.3} {h:.3}\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.3\">\n"
    );
    let xy = |q: DVec2| format!("{:.4} {:.4}", q.x, h - q.y);
    for (kind, id, m) in &l.marks {
        let mut d = String::new();
        match m {
            Mark::Curve(a, c) => {
                let _ = write!(d, "M{}", xy(*a));
                let mut prev = *a;
                for [b, e, f] in c {
                    // A handle resting on its own end point means a straight edge.
                    if *b == prev && e == f {
                        let _ = write!(d, "L{}", xy(*f));
                    } else {
                        let _ = write!(d, "C{} {} {}", xy(*b), xy(*e), xy(*f));
                    }
                    prev = *f;
                }
                d.push('Z');
            }
            Mark::Poly(q, closed) => {
                for (i, q) in q.iter().enumerate() {
                    let _ = write!(d, "{}{}", if i == 0 { "M" } else { "L" }, xy(*q));
                }
                if *closed {
                    d.push('Z');
                }
            }
        }
        let dash = if *kind == "sew" { " stroke-dasharray=\"4 2\"" } else { "" };
        let _ = writeln!(s, "<path id=\"gsp-{kind}-{id}\" class=\"{kind}\"{dash} d=\"{d}\"/>");
    }
    for (q, t) in &l.labels {
        let _ = writeln!(
            s,
            "<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"12\" font-family=\"sans-serif\" fill=\"#000\" stroke=\"none\">{}</text>",
            q.x,
            h - q.y,
            escape(t)
        );
    }
    s.push_str("</svg>\n");
    s
}

/// One page at true size. Print at 100%, on a plotter or tiled by the PDF viewer.
pub fn pdf(p: &Project) -> Vec<u8> {
    let l = layout(p);
    let k = 72.0 / 25.4;
    let mut c = String::from("0.85 w\n");
    let xy = |q: DVec2| format!("{:.3} {:.3}", q.x * k, q.y * k);
    for (kind, _, m) in &l.marks {
        c.push_str(if *kind == "sew" { "[11 6] 0 d\n" } else { "[] 0 d\n" });
        match m {
            Mark::Curve(a, s) => {
                let _ = writeln!(c, "{} m", xy(*a));
                for [b, e, f] in s {
                    let _ = writeln!(c, "{} {} {} c", xy(*b), xy(*e), xy(*f));
                }
                c.push_str("s\n");
            }
            Mark::Poly(q, closed) => {
                for (i, q) in q.iter().enumerate() {
                    let _ = writeln!(c, "{} {}", xy(*q), if i == 0 { "m" } else { "l" });
                }
                c.push_str(if *closed { "s\n" } else { "S\n" });
            }
        }
    }
    for (q, t) in &l.labels {
        // The built-in PDF font only covers Latin-1.
        let t: String = t.chars().map(|c| if (' '..='~').contains(&c) { c } else { '?' }).collect();
        let t = t.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)");
        let _ = writeln!(c, "BT /F1 34 Tf {} Td ({t}) Tj ET", xy(*q));
    }
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.3} {:.3}] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
            l.size.x * k,
            l.size.y * k
        ),
        format!("<< /Length {} >>\nstream\n{c}endstream", c.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut at = vec![];
    for (i, o) in objects.iter().enumerate() {
        at.push(out.len());
        let _ = write!(out, "{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let xref = out.len();
    let _ = write!(out, "xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for a in at {
        let _ = writeln!(out, "{a:010} 00000 n ");
    }
    let _ = write!(out, "trailer << /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1);
    out.into_bytes()
}

/// ASCII DXF R12, millimetres. Layer numbers follow the usual apparel convention
/// (1 cut, 4 notch, 7 grain, 8 internal, 14 sew), but this is not a certified AAMA/ASTM file.
pub fn dxf(p: &Project) -> String {
    let l = layout(p);
    let mut s =
        String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n9\n$MEASUREMENT\n70\n1\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    let mut poly = |layer: &str, pts: &[DVec2], closed: bool| {
        let _ = write!(s, "0\nPOLYLINE\n8\n{layer}\n66\n1\n70\n{}\n", closed as u8);
        for q in pts {
            let _ = write!(s, "0\nVERTEX\n8\n{layer}\n10\n{:.4}\n20\n{:.4}\n", q.x, q.y);
        }
        let _ = write!(s, "0\nSEQEND\n8\n{layer}\n");
    };
    for (kind, _, m) in &l.marks {
        let layer = match *kind {
            "cut" => "1",
            "notch" => "4",
            "grain" => "7",
            "internal" => "8",
            _ => "14",
        };
        match m {
            Mark::Poly(q, closed) => poly(layer, q, *closed),
            Mark::Curve(a, c) => {
                let mut pts = vec![];
                let mut from = *a;
                for [b, e, f] in c {
                    let q = gsp_core::pattern::Cubic([from, *b, *e, *f]);
                    let n = if *b == from && e == f { 1 } else { 64 };
                    let mut part = q.sample(n);
                    part.pop();
                    pts.extend(part);
                    from = *f;
                }
                poly(layer, &pts, true);
            }
        }
    }
    for (q, t) in &l.labels {
        let _ = write!(s, "0\nTEXT\n8\n1\n10\n{:.3}\n20\n{:.3}\n40\n12\n1\n{}\n", q.x, q.y, t.replace('\n', " "));
    }
    s.push_str("0\nENDSEC\n0\nEOF\n");
    s
}

/// Reads every closed shape as a pattern piece, at the size the SVG declares.
/// Files written by [`svg`] give back only their sewing lines, not the cut lines.
pub fn import_svg(data: &[u8]) -> Result<Vec<Piece>> {
    // The SVG standard fixes 96 px to the inch.
    let tree = usvg::Tree::from_data(data, &usvg::Options { dpi: 96.0, ..Default::default() }, &usvg::Resolvers::default())?;
    let mut paths = vec![];
    fn walk<'a>(g: &'a usvg::Group, out: &mut Vec<&'a usvg::Path>) {
        for n in g.children() {
            match n {
                usvg::Node::Group(g) => walk(g, out),
                usvg::Node::Path(p) => out.push(p),
                _ => {}
            }
        }
    }
    walk(tree.root(), &mut paths);
    if paths.iter().any(|p| p.id().starts_with("gsp-sew-")) {
        paths.retain(|p| p.id().starts_with("gsp-sew-"));
    }
    let mut pieces = vec![];
    for path in paths {
        let t = path.abs_transform();
        let map = |p: usvg::tiny_skia_path::Point| {
            let (x, y) = (p.x as f64, p.y as f64);
            let (x, y) = (t.sx as f64 * x + t.kx as f64 * y + t.tx as f64, t.ky as f64 * x + t.sy as f64 * y + t.ty as f64);
            DVec2::new(x, -y) * (25.4 / 96.0)
        };
        let mut nodes: Vec<Node> = vec![];
        let node = |p| Node { id: 0, p, out: DVec2::ZERO, inn: DVec2::ZERO };
        let mut finish = |nodes: &mut Vec<Node>, closed: bool| {
            let mut n = std::mem::take(nodes);
            if n.len() > 1 && n[0].p.distance(n[n.len() - 1].p) < 0.05 {
                n[0].inn = n.pop().unwrap().inn;
            } else if !closed {
                return;
            }
            if n.len() < 3 {
                return;
            }
            let mut p = Piece::polygon(0, "", &[DVec2::ZERO, DVec2::X, DVec2::Y]);
            p.nodes = n;
            if polygon_area(&p.flatten(16)) < 0.0 {
                p.nodes.reverse();
                p.nodes.iter_mut().for_each(|n| std::mem::swap(&mut n.inn, &mut n.out));
            }
            if p.area() < 100.0 {
                return;
            }
            for (i, n) in p.nodes.iter_mut().enumerate() {
                n.id = i as u32;
            }
            p.next_node = p.nodes.len() as u32;
            let c = p.bounds().0;
            p.transform(|q| q - c);
            p.pos = c;
            p.name = format!("Piece {}", pieces.len() + 1);
            pieces.push(p);
        };
        use usvg::tiny_skia_path::PathSegment as S;
        for seg in path.data().segments() {
            match seg {
                S::MoveTo(p) => {
                    finish(&mut nodes, false);
                    nodes.push(node(map(p)));
                }
                S::LineTo(p) => nodes.push(node(map(p))),
                S::QuadTo(c, p) => {
                    let (c, p) = (map(c), map(p));
                    if let Some(l) = nodes.last_mut() {
                        l.out = (c - l.p) * (2.0 / 3.0);
                    }
                    nodes.push(Node { inn: (c - p) * (2.0 / 3.0), ..node(p) });
                }
                S::CubicTo(a, b, p) => {
                    let (a, b, p) = (map(a), map(b), map(p));
                    if let Some(l) = nodes.last_mut() {
                        l.out = a - l.p;
                    }
                    nodes.push(Node { inn: b - p, ..node(p) });
                }
                S::Close => finish(&mut nodes, true),
            }
        }
        finish(&mut nodes, false);
    }
    if pieces.is_empty() { Err(Error::NoShapes) } else { Ok(pieces) }
}
