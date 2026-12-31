//! Codex's icon: a closed tome with metal on its corners, a clasp, tabs, a
//! ribbon, and the Trinity knot on its cover. build.rs draws it for the
//! program's file, and Codex draws it again in the colours that were chosen.
//! Both use this file, so it needs nothing but the standard library.

pub type Rgb = [f32; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The cover around its panel, at the top left and the bottom right.
    pub leather: [Rgb; 2],
    pub spine: Rgb,
    pub panel: [Rgb; 2],
    /// Seams and shadows.
    pub dark: Rgb,
    pub knot: Rgb,
    pub metal: [Rgb; 2],
    pub pages: Rgb,
    pub lines: Rgb,
    pub ribbon: Rgb,
    pub tabs: [Rgb; 3],
}

const GREEN: Rgb = [92.0, 204.0, 146.0];
const BLUE: Rgb = [98.0, 170.0, 246.0];
const CORAL: Rgb = [250.0, 118.0, 84.0];

pub const LEATHER: Palette = Palette {
    leather: [[170.0, 112.0, 88.0], [116.0, 70.0, 56.0]],
    spine: [92.0, 54.0, 46.0],
    panel: [[142.0, 104.0, 222.0], [102.0, 66.0, 178.0]],
    dark: [44.0, 26.0, 40.0],
    knot: [255.0, 250.0, 255.0],
    metal: [[206.0, 208.0, 222.0], [128.0, 130.0, 152.0]],
    pages: [250.0, 238.0, 216.0],
    lines: [132.0, 106.0, 92.0],
    ribbon: [214.0, 48.0, 74.0],
    tabs: [GREEN, BLUE, CORAL],
};

pub const PURPLE: Palette = Palette {
    leather: [[112.0, 76.0, 196.0], [74.0, 46.0, 144.0]],
    spine: [60.0, 36.0, 120.0],
    panel: [[158.0, 118.0, 250.0], [112.0, 74.0, 206.0]],
    dark: [36.0, 20.0, 78.0],
    metal: [[232.0, 226.0, 250.0], [158.0, 146.0, 196.0]],
    lines: [128.0, 108.0, 140.0],
    ..LEATHER
};

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0))
}

fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// How far outside of a box with round corners a point is.
fn outside(x: f32, y: f32, [l, t, r, b]: [f32; 4], round: f32) -> f32 {
    let (dx, dy) = ((x - (l + r) / 2.0).abs() - (r - l) / 2.0 + round, (y - (t + b) / 2.0).abs() - (b - t) / 2.0 + round);
    length(dx.max(0.0), dy.max(0.0)) + dx.max(dy).min(0.0) - round
}

/// The Trinity knot around 0, 0: arcs of three circles, each through the
/// middles of the others. With a gap each arc goes over one and under the next.
fn knot(x: f32, y: f32, size: f32, wide: f32, gap: f32) -> bool {
    let away = [90.0f32, 210.0, 330.0].map(|a| length(x - size * 0.5774 * a.to_radians().cos(), y - size * 0.5774 * a.to_radians().sin()));
    let half = wide / 2.0;
    (0..3).any(|i| {
        let (next, other) = (away[(i + 1) % 3], away[(i + 2) % 3]);
        let on = (away[i] - size).abs() < half && next.min(other) < size + half;
        let under = gap > 0.0 && (next - size).abs() < half + gap && length(x, y) < size * 0.8;
        on && !under
    })
}

/// The colour at a point of a drawing of 64 by 64. A picture that is `size`
/// pixels wide has only the details that can be seen in it.
fn colour(p: &Palette, size: usize, x: f32, y: f32) -> Option<Rgb> {
    const RIGHT: f32 = 54.0;
    let (some, all) = (size >= 32, size >= 48);
    let metal = |t: f32| mix(p.metal[0], p.metal[1], t);

    // The clasp, over the cover's edge.
    if size >= 24 {
        let d = outside(x, y, [48.5, 19.2, 61.5, 29.2], 3.0);
        if d < 0.0 {
            return Some(if some && length(x - 54.2, y - 24.2) < 2.1 { p.dark } else { metal((y - 19.0) / 10.5) });
        }
        if some && d < 1.4 && x < 57.0 {
            return Some(p.dark);
        }
    }
    // The ribbon hangs out of the pages near the back, torn at its end.
    if (12.5..20.5).contains(&x) && y > 51.0 {
        const FOLD: f32 = 17.6;
        // One tail is long and wide, the other short.
        let end = if x < FOLD { 64.0 - (x - 12.5) * 0.8 } else { 56.4 + (x - FOLD) * 0.9 };
        if y < end {
            return Some(if x < FOLD || !some { p.ribbon } else { mix(p.ribbon, p.dark, 0.35) });
        }
    }
    // The back is round: light falls on its middle and leaves both sides. Its
    // bands are thicker, so they reach past the edge and throw a shadow.
    let lit = 1.0 - ((x - 7.0) / 5.0).powi(2).min(1.0);
    let bands = [9.0f32, 24.2, 39.5];
    if some && let Some(at) = bands.iter().find(|at| outside(x, y, [2.0, *at - 2.7, 12.6, *at + 2.7], 2.0) <= 0.0) {
        let band = mix(mix(p.spine, p.leather[0], 0.35), mix(p.leather[0], p.knot, 0.28), lit);
        return Some(mix(band, p.dark, ((y - at) / 2.7).max(0.0) * 0.45));
    }
    if outside(x, y, [4.0, 0.0, RIGHT, 48.5], 5.0) <= 0.0 {
        if x < 12.0 {
            let back = mix(mix(p.spine, p.dark, 0.5), mix(p.spine, p.leather[0], 0.6), lit);
            let below = some && bands.iter().any(|at| (2.7..4.3).contains(&(y - at)));
            return Some(if below { mix(back, p.dark, 0.55) } else { back });
        }
        if some && x < 13.4 {
            return Some(p.dark);
        }
        // Metal on the corners, with a round bite and a rivet.
        let left = if some { 13.4 } else { 12.0 };
        let (cx, cy) = ((x - left).min(RIGHT - x), y.min(48.5 - y));
        let reach = if all { 11.0 } else { 10.0 };
        if size >= 20 && cx < reach && cy < reach {
            let bite = length(cx - reach, cy - reach);
            if if some { bite > reach * 0.62 } else { cx + cy < reach * 0.95 } {
                return Some(if all && length(cx - 3.4, cy - 3.4) < 1.3 { p.dark } else { metal((x + y) / 105.0) });
            }
            if all && bite > reach * 0.62 - 1.3 {
                return Some(p.dark);
            }
        }
        let wide = if size < 24 { 4.8 } else if all { 3.6 } else { 4.2 };
        if knot(x - (left + RIGHT) / 2.0 + 0.8, y - 27.8, 12.4, wide, if all { 1.3 } else { 0.0 }) {
            return Some(p.knot);
        }
        let down = (x + y - 12.0) / 90.0;
        let edge = if some { 4.0 } else { 3.0 };
        let d = outside(x, y, [left + edge - 1.0, edge, RIGHT - edge, 48.5 - edge], 1.0);
        if all && d > -0.6 && d < 0.6 {
            return Some(p.dark);
        }
        return Some(if d < 0.0 { mix(p.panel[0], p.panel[1], down) } else { mix(p.leather[0], p.leather[1], down) });
    }
    // Tabs stick out from between the pages.
    let tabs = [(4.0, 11.0, 0), (11.8, 18.0, 1), (32.5, 40.5, 2)];
    let few = [(4.0, 14.5, 0), (33.5, 44.0, 2)];
    for (t, b, n) in if some { &tabs[..] } else { &few[..] } {
        if x > 48.0 && outside(x, y, [46.0, *t, 62.0, *b], 2.0) <= 0.0 {
            return Some(if x < RIGHT + 1.6 && some { mix(p.tabs[*n], p.dark, 0.45) } else { p.tabs[*n] });
        }
    }
    // The shadow of the cover, and the pages with broken lines.
    if some && y < 50.2 && x > 6.0 && x < RIGHT - 1.0 {
        return Some(p.dark);
    }
    if (48.0..59.0).contains(&y) && x > 10.0 && x < RIGHT - 1.5 - if some { ((y * 1.9).sin() * 0.7).abs() } else { 0.0 } {
        let dashes: [(f32, &[(f32, f32)]); 2] = [(53.4, &[(24.5, 39.0), (44.5, 54.0)]), (56.6, &[(24.5, 31.0), (36.0, 47.0)])];
        let line = all && dashes.iter().any(|(at, v)| v.iter().any(|(l, r)| length(x - x.clamp(*l, *r), y - at) < 0.65));
        return Some(if line { p.lines } else if some { mix(p.pages, p.lines, (x - 44.0) / 40.0) } else { p.pages });
    }
    (outside(x, y, [4.0, 38.0, RIGHT, 62.0], 5.0) <= 0.0).then(|| mix(p.spine, p.leather[1], (x - 6.0) / 12.0))
}

/// Pixels as red, green, blue, alpha; from the top.
pub fn draw(p: &Palette, size: usize) -> Vec<[u8; 4]> {
    // Points for each pixel, across and down.
    let n = if size > 128 { 4 } else { 8 };
    let at = |pixel: usize, sub: usize| (pixel as f32 + (sub as f32 + 0.5) / n as f32) * 64.0 / size as f32;
    (0..size * size).map(|i| {
        let (mut sum, mut hits) = ([0.0; 3], 0.0f32);
        for k in 0..n * n {
            if let Some(c) = colour(p, size, at(i % size, k % n), at(i / size, k / n)) {
                sum = [0, 1, 2].map(|j| sum[j] + c[j]);
                hits += 1.0;
            }
        }
        let [r, g, b] = sum.map(|s| (s / hits.max(1.0)) as u8);
        [r, g, b, (hits * 255.0 / (n * n) as f32) as u8]
    }).collect()
}

/// A picture the way Windows keeps icons: upside down, blue first, with an
/// empty mask below.
pub fn picture(p: &Palette, size: usize) -> Vec<u8> {
    let mut v = vec![];
    for n in [40, size as u32, size as u32 * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        v.extend(n.to_le_bytes());
    }
    draw(p, size).chunks(size).rev().for_each(|row| v.extend(row.iter().flat_map(|[r, g, b, a]| [*b, *g, *r, *a])));
    v.resize(v.len() + size.div_ceil(32) * 4 * size, 0);
    v
}
