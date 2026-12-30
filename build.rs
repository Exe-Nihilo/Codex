//! Draws Grimoire's icon and puts it in the program: a spell book with a star
//! on its cover, between the brackets of code. Drawn like Satchel's icon in
//! the Satchel repository. The linker takes the finished resource file as it
//! is, so no other tool is needed.

type Rgb = [f32; 3];

const DARK: Rgb = [58.0, 44.0, 100.0];
const BODY: Rgb = [92.0, 72.0, 152.0];
const COVER: Rgb = [170.0, 146.0, 232.0];
const COVER_LOW: Rgb = [136.0, 112.0, 204.0];
const LIGHT: Rgb = [246.0, 240.0, 255.0];
const PAGE: Rgb = [206.0, 194.0, 232.0];

/// Everything is in a drawing of 64 by 64.
enum Form {
    /// Left, top, right, bottom, and the size of the corners on the left and
    /// on the right.
    Box(f32, f32, f32, f32, f32, f32),
    /// Middle and size of a star with four points.
    Star(f32, f32, f32),
    /// A bracket: its point, and how far its ends reach across and up.
    Bracket(f32, f32, f32, f32),
}
use Form::*;

/// A form, its colour at the top and at the bottom, and the smallest picture
/// it is in: details would only be specks in a small one.
const SHAPES: [(Form, Rgb, Rgb, usize); 12] = [
    // The back cover, the pages, and lines between them.
    (Box(8.0, 8.0, 56.0, 61.0, 7.0, 4.0), BODY, DARK, 0),
    (Box(15.0, 46.0, 53.0, 56.5, 3.0, 1.0), LIGHT, LIGHT, 0),
    (Box(15.0, 52.6, 53.0, 53.6, 0.0, 0.0), PAGE, PAGE, 64),
    // The shadow of the front cover, the back of the book, and the cover.
    (Box(8.0, 5.0, 56.0, 51.6, 7.0, 4.0), DARK, DARK, 0),
    (Box(8.0, 3.0, 56.0, 49.5, 7.0, 5.0), BODY, BODY, 0),
    (Box(17.0, 3.0, 56.0, 49.5, 0.0, 5.0), COVER, COVER_LOW, 0),
    (Box(18.0, 3.0, 52.0, 4.2, 0.5, 0.5), LIGHT, COVER, 48),
    // A ribbon to find the page.
    (Box(41.0, 49.5, 47.0, 63.0, 0.0, 0.0), COVER_LOW, COVER, 40),
    (Star(36.5, 26.0, 13.0), LIGHT, LIGHT, 0),
    (Star(36.5, 26.0, 4.0), COVER_LOW, COVER_LOW, 64),
    (Bracket(20.3, 26.0, 5.0, 8.5), LIGHT, LIGHT, 64),
    (Bracket(52.7, 26.0, -5.0, 8.5), LIGHT, LIGHT, 64),
];

/// How far down the form a point is, if it is inside.
fn inside(form: &Form, x: f32, y: f32) -> Option<f32> {
    match *form {
        Box(l, t, r, b, left, right) => {
            let round = if x < (l + r) / 2.0 { left } else { right };
            let (dx, dy) = ((l + round - x).max(x - (r - round)), (t + round - y).max(y - (b - round)));
            let corner = dx <= 0.0 || dy <= 0.0 || dx * dx + dy * dy <= round * round;
            (x >= l && x <= r && y >= t && y <= b && corner).then(|| (y - t) / (b - t))
        }
        Star(mx, my, size) => {
            let (dx, dy) = ((x - mx).abs() / size, (y - my).abs() / size);
            (dx.powf(0.6) + dy.powf(0.6) <= 1.0).then_some(0.0)
        }
        Bracket(px, py, across, up) => {
            let along = (y - py).abs() / up;
            (along <= 1.0 && (x - px - across * along).abs() <= 1.5).then_some(0.0)
        }
    }
}

/// Pixels as blue, green, red, alpha; from the top.
fn draw(size: usize) -> Vec<[u8; 4]> {
    const N: usize = 8;
    let mut px = vec![];
    for i in 0..size * size {
        let (mut sum, mut hits) = ([0.0; 3], 0.0);
        for k in 0..N * N {
            let at = |p: usize, sub: usize| (p as f32 + (sub as f32 + 0.5) / N as f32) * 64.0 / size as f32;
            let (x, y) = (at(i % size, k % N), at(i / size, k / N));
            let top = SHAPES.iter().rev().filter(|s| size >= s.3).find_map(|s| Some((s, inside(&s.0, x, y)?)));
            if let Some((s, down)) = top {
                for c in 0..3 {
                    sum[c] += s.1[c] + (s.2[c] - s.1[c]) * down;
                }
                hits += 1.0;
            }
        }
        let c = |n: usize| if hits > 0.0 { (sum[n] / hits) as u8 } else { 0 };
        px.push([c(2), c(1), c(0), (hits * 255.0 / (N * N) as f32) as u8]);
    }
    px
}

/// One picture the way icons store it: upside down, with an empty mask below.
fn picture(size: usize) -> Vec<u8> {
    let mut v = vec![];
    for n in [40, size as u32, size as u32 * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        v.extend(n.to_le_bytes());
    }
    let px = draw(size);
    px.chunks(size).rev().for_each(|row| v.extend(row.concat()));
    v.resize(v.len() + size.div_ceil(32) * 4 * size, 0);
    v
}

fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for n in [0xFFFF, kind, 0xFFFF, id, 0, 0, 0x1030, 0, 0, 0, 0, 0] {
        out.extend(n.to_le_bytes());
    }
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // For the window itself: red, green, blue, alpha.
    let px: Vec<u8> = draw(64).into_iter().flat_map(|[b, g, r, a]| [r, g, b, a]).collect();
    std::fs::write(out.join("icon.rgba"), px).unwrap();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    const SIZES: [usize; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
    let mut res = vec![];
    // The file starts with an empty entry.
    resource(&mut res, 0, 0, &[]);
    let mut group: Vec<u8> = [0u16, 1, SIZES.len() as u16].iter().flat_map(|n| n.to_le_bytes()).collect();
    for (i, size) in SIZES.into_iter().enumerate() {
        let p = picture(size);
        resource(&mut res, 3, i as u16 + 1, &p);
        // 256 is written as 0.
        group.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        group.extend((p.len() as u32).to_le_bytes());
        group.extend((i as u16 + 1).to_le_bytes());
    }
    resource(&mut res, 14, 1, &group);
    let file = out.join("grimoire.res");
    std::fs::write(&file, res).unwrap();
    println!("cargo:rustc-link-arg-bin=grimoire={}", file.display());
}
