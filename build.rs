//! Embeds assets/pano360.ico as the program's file icon (Explorer, digiKam "Open With", shortcuts).
//!
//! The GNU toolchain here has no resource compiler (windres), so this writes the small COFF object
//! windres would produce: one `.rsrc` section with RT_ICON entries plus an RT_GROUP_ICON, and
//! passes it to the linker.

use std::path::PathBuf;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const LANG_EN_US: u32 = 0x0409;
const IMAGE_REL_AMD64_ADDR32NB: u16 = 3;

struct IconEntry {
    header: [u8; 12], // width, height, colors, reserved, planes(2), bitcount(2), size(4)
    data: Vec<u8>,
}

fn parse_ico(bytes: &[u8]) -> Vec<IconEntry> {
    let n = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    (0..n)
        .map(|i| {
            let e = &bytes[6 + i * 16..6 + i * 16 + 16];
            let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            let mut header = [0u8; 12];
            header.copy_from_slice(&e[..12]);
            IconEntry { header, data: bytes[off..off + size].to_vec() }
        })
        .collect()
}

fn u16le(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn u32le(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

/// Resource directory table header with `n` id entries.
fn dir_header(v: &mut Vec<u8>, n: u16) {
    u32le(v, 0); // characteristics
    u32le(v, 0); // time stamp
    u16le(v, 0); // major
    u16le(v, 0); // minor
    u16le(v, 0); // named entries
    u16le(v, n); // id entries
}

/// Builds the .rsrc section contents and the offsets of the data-entry RVA fields to relocate.
fn rsrc(icons: &[IconEntry]) -> (Vec<u8>, Vec<u32>) {
    // Leaves: (type, id, data). Icon ids are 1..=n, the group icon is id 1.
    let mut group = Vec::new();
    u16le(&mut group, 0);
    u16le(&mut group, 1);
    u16le(&mut group, icons.len() as u16);
    for (i, ic) in icons.iter().enumerate() {
        group.extend_from_slice(&ic.header);
        u16le(&mut group, (i + 1) as u16);
    }
    let types: Vec<(u32, Vec<(u32, &[u8])>)> = vec![
        (RT_ICON, icons.iter().enumerate().map(|(i, ic)| ((i + 1) as u32, ic.data.as_slice())).collect()),
        (RT_GROUP_ICON, vec![(1, group.as_slice())]),
    ];

    // Layout: root dir, type dirs, name dirs (one language each), data entries, data.
    let dir_size = |n: usize| 16 + 8 * n as u32;
    let root = 0u32;
    let mut off = dir_size(types.len());
    let mut type_off = Vec::new();
    for (_, leaves) in &types {
        type_off.push(off);
        off += dir_size(leaves.len());
    }
    let mut name_off = Vec::new();
    for (_, leaves) in &types {
        let mut v = Vec::new();
        for _ in leaves {
            v.push(off);
            off += dir_size(1);
        }
        name_off.push(v);
    }
    let mut entry_off = Vec::new();
    for (_, leaves) in &types {
        let mut v = Vec::new();
        for _ in leaves {
            v.push(off);
            off += 16;
        }
        entry_off.push(v);
    }
    let mut data_off = Vec::new();
    for (_, leaves) in &types {
        let mut v = Vec::new();
        for (_, d) in leaves {
            off = (off + 7) & !7;
            v.push(off);
            off += d.len() as u32;
        }
        data_off.push(v);
    }

    let mut s = Vec::new();
    let mut relocs = Vec::new();
    assert_eq!(s.len() as u32, root);
    dir_header(&mut s, types.len() as u16);
    for (t, (ty, _)) in types.iter().enumerate() {
        u32le(&mut s, *ty);
        u32le(&mut s, type_off[t] | 0x8000_0000);
    }
    for (t, (_, leaves)) in types.iter().enumerate() {
        dir_header(&mut s, leaves.len() as u16);
        for (l, (id, _)) in leaves.iter().enumerate() {
            u32le(&mut s, *id);
            u32le(&mut s, name_off[t][l] | 0x8000_0000);
        }
    }
    for (t, (_, leaves)) in types.iter().enumerate() {
        for l in 0..leaves.len() {
            dir_header(&mut s, 1);
            u32le(&mut s, LANG_EN_US);
            u32le(&mut s, entry_off[t][l]); // leaf: data entry, high bit clear
        }
    }
    for (t, (_, leaves)) in types.iter().enumerate() {
        for (l, (_, d)) in leaves.iter().enumerate() {
            relocs.push(s.len() as u32);
            u32le(&mut s, data_off[t][l]); // RVA, fixed up by the linker (section start + this)
            u32le(&mut s, d.len() as u32);
            u32le(&mut s, 0); // code page
            u32le(&mut s, 0);
        }
    }
    for (t, (_, leaves)) in types.iter().enumerate() {
        for (l, (_, d)) in leaves.iter().enumerate() {
            while (s.len() as u32) < data_off[t][l] {
                s.push(0);
            }
            s.extend_from_slice(d);
        }
    }
    while s.len() % 8 != 0 {
        s.push(0);
    }
    (s, relocs)
}

fn coff(section: &[u8], relocs: &[u32]) -> Vec<u8> {
    let raw_ptr = 20 + 40;
    let reloc_ptr = raw_ptr + section.len() as u32;
    let sym_ptr = reloc_ptr + 10 * relocs.len() as u32;
    let mut o = Vec::new();
    // File header.
    u16le(&mut o, 0x8664);
    u16le(&mut o, 1);
    u32le(&mut o, 0);
    u32le(&mut o, sym_ptr);
    u32le(&mut o, 1);
    u16le(&mut o, 0);
    u16le(&mut o, 0);
    // Section header.
    o.extend_from_slice(b".rsrc\0\0\0");
    u32le(&mut o, 0);
    u32le(&mut o, 0);
    u32le(&mut o, section.len() as u32);
    u32le(&mut o, raw_ptr);
    u32le(&mut o, reloc_ptr);
    u32le(&mut o, 0);
    u16le(&mut o, relocs.len() as u16);
    u16le(&mut o, 0);
    u32le(&mut o, 0x4000_0040); // initialized data, readable
    o.extend_from_slice(section);
    for r in relocs {
        u32le(&mut o, *r);
        u32le(&mut o, 0); // symbol 0 = the .rsrc section
        u16le(&mut o, IMAGE_REL_AMD64_ADDR32NB);
    }
    // Symbol table: the section symbol.
    o.extend_from_slice(b".rsrc\0\0\0");
    u32le(&mut o, 0);
    o.extend_from_slice(&1i16.to_le_bytes());
    u16le(&mut o, 0);
    o.push(3); // IMAGE_SYM_CLASS_STATIC
    o.push(0);
    // Empty string table.
    u32le(&mut o, 4);
    o
}

fn main() {
    println!("cargo:rerun-if-changed=assets/pano360.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    // Only the x86-64 GNU toolchain is handled (the one this project builds with).
    if target_os != "windows" || target_env != "gnu" || arch != "x86_64" {
        return;
    }
    let ico = std::fs::read("assets/pano360.ico").expect("assets/pano360.ico (run: cargo run --example make_icon)");
    let (section, relocs) = rsrc(&parse_ico(&ico));
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("pano360-icon.o");
    std::fs::write(&out, coff(&section, &relocs)).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
