use super::*;

/// Coverage texels of the atlas region `uv` (row-major), plus its size in texels.
fn region(icons: &Icons, uv: [f32; 4]) -> (u32, u32, Vec<u8>) {
    let a = icons.atlas();
    let x0 = (uv[0] * a.width as f32).round() as usize;
    let y0 = (uv[1] * a.height as f32).round() as usize;
    let x1 = (uv[2] * a.width as f32).round() as usize;
    let y1 = (uv[3] * a.height as f32).round() as usize;
    let mut out = Vec::new();
    for y in y0..y1 {
        out.extend_from_slice(&a.pixels[y * a.width as usize + x0..y * a.width as usize + x1]);
    }
    ((x1 - x0) as u32, (y1 - y0) as u32, out)
}

fn covered(pixels: &[u8]) -> usize {
    pixels.iter().filter(|&&c| c > 0).count()
}

#[test]
fn every_bundled_icon_parses_and_draws() {
    let mut icons = Icons::with_lucide();
    assert_eq!(icons.len(), lucide::LUCIDE.len());
    assert!(icons.len() >= 80);
    for (name, _) in lucide::LUCIDE {
        let id = icons.get(name).unwrap_or_else(|| panic!("{name} not registered"));
        let uv = icons.rasterize(id, 24, 24).unwrap();
        let (w, h, px) = region(&icons, uv);
        assert_eq!((w, h), (24, 24));
        let n = covered(&px);
        // Stroke icons never cover most of their box; a fill artifact would.
        assert!(n > 10 && n < 24 * 24 * 3 / 4, "{name}: {n} covered texels");
    }
    for (alias, name) in lucide::ALIASES {
        assert_eq!(icons.get(alias), icons.get(name), "{alias}");
    }
    assert_eq!(icons.get("no-such-icon"), None);
}

#[test]
fn search_rasterizes_at_exact_sizes() {
    let mut icons = Icons::with_lucide();
    let search = icons.get("search").unwrap();
    for size in [16, 32] {
        let uv = icons.rasterize(search, size, size).unwrap();
        let (w, h, px) = region(&icons, uv);
        assert_eq!((w, h), (size, size));
        assert!(covered(&px) > size as usize * 2, "size {size}");
        assert!(px.iter().any(|&c| c > 200), "size {size}: no solid stroke texel");
    }
    assert_eq!(icons.rasterize(search, 0, 16), None);
    assert_eq!(icons.rasterize(IconId(9999), 16, 16), None);
}

#[test]
fn cached_rasterize_keeps_generation() {
    let mut icons = Icons::with_lucide();
    let x = icons.get("x").unwrap();
    let g0 = icons.atlas().generation;
    let uv = icons.rasterize(x, 20, 20).unwrap();
    let g1 = icons.atlas().generation;
    assert!(g1 > g0);
    assert_eq!(icons.rasterize(x, 20, 20), Some(uv));
    assert_eq!(icons.atlas().generation, g1);
    // Another size is a new entry.
    icons.rasterize(x, 21, 20).unwrap();
    assert!(icons.atlas().generation > g1);
}

#[test]
fn fill_none_is_respected() {
    let mut icons = Icons::with_lucide();
    for name in ["circle", "square"] {
        let id = icons.get(name).unwrap();
        let uv = icons.rasterize(id, 48, 48).unwrap();
        let (w, _, px) = region(&icons, uv);
        // The middle of an outline shape must be empty.
        for y in 18..30 {
            for x in 18..30 {
                assert_eq!(px[y * w as usize + x], 0, "{name}: interior texel ({x},{y}) covered");
            }
        }
        // The outline itself: at 2 px per unit, the circle's (r=10) stroke spans x 2..6 and
        // the square's (x=3) spans x 4..8 on the middle row; both cover x=4.
        assert!(px[24 * w as usize + 4] > 0, "{name}: no outline");
    }
}

#[test]
fn aspect_fit_centers_icon() {
    let mut icons = Icons::new();
    let id = icons.add_svg("box", r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="red"/></svg>"#).unwrap();
    let uv = icons.rasterize(id, 64, 32).unwrap();
    let (w, h, px) = region(&icons, uv);
    assert_eq!((w, h), (64, 32));
    for y in 0..32 {
        for x in 0..64 {
            let c = px[y * 64 + x];
            if (16..48).contains(&x) {
                assert_eq!(c, 255, "inside ({x},{y})");
            } else {
                assert_eq!(c, 0, "outside ({x},{y})");
            }
        }
    }
    // Tall box: centered vertically.
    let uv = icons.rasterize(id, 10, 30).unwrap();
    let (_, _, px) = region(&icons, uv);
    assert_eq!(px[0], 0);
    assert_eq!(px[15 * 10 + 5], 255);
    assert_eq!(px[29 * 10 + 9], 0);
}

#[test]
fn bad_svg_is_an_error() {
    let mut icons = Icons::new();
    assert!(icons.add_svg("bad", "not svg").is_err());
    assert!(icons.is_empty());
}

#[test]
fn growth_and_clear_bump_epoch_and_rerasterize() {
    let mut icons = Icons::with_lucide();
    let search = icons.get("search").unwrap();
    let star = icons.get("star").unwrap();
    let uv = icons.rasterize(search, 16, 16).unwrap();
    let (_, _, reference) = region(&icons, uv);

    // A big icon does not fit the 512 atlas: it grows, existing texels stay, uvs change.
    let epoch = icons.atlas_epoch();
    icons.rasterize(star, 600, 600).unwrap();
    assert!(icons.atlas().width > INITIAL_ATLAS_SIZE);
    assert!(icons.atlas_epoch() > epoch);
    let uv2 = icons.rasterize(search, 16, 16).unwrap();
    assert_ne!(uv, uv2);
    let (w, h, px) = region(&icons, uv2);
    assert_eq!((w, h), (16, 16));
    assert_eq!(px, reference);

    // Fill the 4096 atlas with ~1500px icons (four fit) until it has to be cleared.
    let mut cleared = false;
    for size in 1500..1510 {
        let (width, epoch) = (icons.atlas().width, icons.atlas_epoch());
        icons.rasterize(star, size, size).unwrap();
        if width == MAX_ATLAS_SIZE && icons.atlas_epoch() != epoch {
            cleared = true;
            break;
        }
    }
    assert!(cleared, "atlas never cleared");
    let uv3 = icons.rasterize(search, 16, 16).unwrap();
    let (w, h, px) = region(&icons, uv3);
    assert_eq!((w, h), (16, 16));
    assert_eq!(px, reference, "re-rasterized after clear");
    assert_eq!(icons.atlas().width, MAX_ATLAS_SIZE);
    // Too large to ever fit.
    assert_eq!(icons.rasterize(star, 5000, 5000), None);
}

#[test]
fn writes_preview_png() {
    // Renders 'search' and 'git-branch' at 64px, dark on white, for visual inspection.
    let mut icons = Icons::with_lucide();
    let size = 64u32;
    let names = ["search", "git-branch", "settings", "circle-check"];
    let (w, h) = (size * names.len() as u32 + 8 * (names.len() as u32 + 1), size + 16);
    let mut rgba = vec![255u8; (w * h * 4) as usize];
    for (i, name) in names.iter().enumerate() {
        let id = icons.get(name).unwrap();
        let uv = icons.rasterize(id, size, size).unwrap();
        let (_, _, px) = region(&icons, uv);
        let ox = 8 + i as u32 * (size + 8);
        for y in 0..size {
            for x in 0..size {
                let c = px[(y * size + x) as usize];
                let o = (((y + 8) * w + ox + x) * 4) as usize;
                // Tint #2050c0 over white by coverage.
                for (k, tint) in [0x20u8, 0x50, 0xc0].into_iter().enumerate() {
                    rgba[o + k] = (255.0 + (tint as f32 - 255.0) * c as f32 / 255.0).round() as u8;
                }
            }
        }
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/icon_test.png");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    let mut enc = png::Encoder::new(file, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&rgba).unwrap();
}

fn encode_png(w: u32, h: u32, color: png::ColorType, depth: png::BitDepth, palette: Option<Vec<u8>>, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(depth);
        if let Some(p) = palette {
            enc.set_palette(p);
        }
        enc.write_header().unwrap().write_image_data(data).unwrap();
    }
    out
}

#[test]
fn png_decodes_to_rgba8() {
    let mut images = Images::new();

    let rgb = encode_png(2, 1, png::ColorType::Rgb, png::BitDepth::Eight, None, &[255, 0, 0, 0, 0, 255]);
    let id = images.add_png(&rgb).unwrap();
    let img = images.get(id).unwrap();
    assert_eq!((img.width, img.height), (2, 1));
    assert_eq!(img.pixels, vec![255, 0, 0, 255, 0, 0, 255, 255]);

    // 16-bit gray + alpha, big endian samples.
    let ga = encode_png(1, 2, png::ColorType::GrayscaleAlpha, png::BitDepth::Sixteen, None, &[0x80, 0x00, 0xff, 0xff, 0x10, 0x00, 0x00, 0x00]);
    let id = images.add_png(&ga).unwrap();
    assert_eq!(images.get(id).unwrap().pixels, vec![0x80, 0x80, 0x80, 0xff, 0x10, 0x10, 0x10, 0x00]);

    // Palette, 2 bits per index.
    let pal = encode_png(3, 1, png::ColorType::Indexed, png::BitDepth::Two, Some(vec![1, 2, 3, 4, 5, 6, 7, 8, 9]), &[0b00_01_10_00]);
    let id = images.add_png(&pal).unwrap();
    assert_eq!(images.get(id).unwrap().pixels, vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]);

    assert!(images.add_png(b"definitely not a png").is_err());
}

#[test]
fn images_update_and_remove() {
    let mut images = Images::new();
    let id = images.add_rgba(1, 1, vec![1, 2, 3, 4]);
    let g = images.get(id).unwrap().generation;
    images.update_rgba(id, 2, 1, vec![0; 8]);
    let img = images.get(id).unwrap();
    assert_eq!((img.width, img.height, img.pixels.len()), (2, 1, 8));
    assert!(img.generation > g);
    images.remove(id);
    assert!(images.get(id).is_none());
    assert!(images.get(ImageId(42)).is_none());
}

#[test]
#[should_panic(expected = "needs 16 bytes")]
fn add_rgba_checks_length() {
    Images::new().add_rgba(2, 2, vec![0; 15]);
}
