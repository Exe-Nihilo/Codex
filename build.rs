//! Puts Codex's icon in the program. The linker takes the finished resource
//! file as it is, so no other tool is needed.

#[allow(dead_code)]
#[path = "src/icon.rs"]
mod icon;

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
    println!("cargo:rerun-if-changed=src/icon.rs");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    const SIZES: [usize; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
    let mut res = vec![];
    // The file starts with an empty entry.
    resource(&mut res, 0, 0, &[]);
    let mut group: Vec<u8> = [0u16, 1, SIZES.len() as u16].iter().flat_map(|n| n.to_le_bytes()).collect();
    for (i, size) in SIZES.into_iter().enumerate() {
        let p = icon::picture(&icon::LEATHER, size);
        resource(&mut res, 3, i as u16 + 1, &p);
        // 256 is written as 0.
        group.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        group.extend((p.len() as u32).to_le_bytes());
        group.extend((i as u16 + 1).to_le_bytes());
    }
    resource(&mut res, 14, 1, &group);
    let file = out.join("codex.res");
    std::fs::write(&file, res).unwrap();
    println!("cargo:rustc-link-arg-bin=codex={}", file.display());
}
