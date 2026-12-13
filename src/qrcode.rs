use std::fmt::Write as _;

#[derive(Clone, Copy)]
struct VersionSpec {
    version: usize,
    data_bytes: usize,
    ec_per_block: usize,
    g1_blocks: usize,
    g1_data: usize,
    g2_blocks: usize,
    g2_data: usize,
    max_payload: usize,
    align: &'static [usize],
}

const SPECS: &[VersionSpec] = &[
    VersionSpec { version: 1, data_bytes: 19, ec_per_block: 7, g1_blocks: 1, g1_data: 19, g2_blocks: 0, g2_data: 0, max_payload: 17, align: &[] },
    VersionSpec { version: 2, data_bytes: 34, ec_per_block: 10, g1_blocks: 1, g1_data: 34, g2_blocks: 0, g2_data: 0, max_payload: 32, align: &[6, 18] },
    VersionSpec { version: 3, data_bytes: 55, ec_per_block: 15, g1_blocks: 1, g1_data: 55, g2_blocks: 0, g2_data: 0, max_payload: 53, align: &[6, 22] },
    VersionSpec { version: 4, data_bytes: 80, ec_per_block: 20, g1_blocks: 1, g1_data: 80, g2_blocks: 0, g2_data: 0, max_payload: 78, align: &[6, 26] },
    VersionSpec { version: 5, data_bytes: 108, ec_per_block: 26, g1_blocks: 1, g1_data: 108, g2_blocks: 0, g2_data: 0, max_payload: 106, align: &[6, 30] },
    VersionSpec { version: 6, data_bytes: 136, ec_per_block: 18, g1_blocks: 2, g1_data: 68, g2_blocks: 0, g2_data: 0, max_payload: 134, align: &[6, 34] },
    VersionSpec { version: 7, data_bytes: 156, ec_per_block: 20, g1_blocks: 2, g1_data: 78, g2_blocks: 0, g2_data: 0, max_payload: 154, align: &[6, 22, 38] },
    VersionSpec { version: 8, data_bytes: 194, ec_per_block: 24, g1_blocks: 2, g1_data: 97, g2_blocks: 0, g2_data: 0, max_payload: 192, align: &[6, 24, 42] },
    VersionSpec { version: 9, data_bytes: 232, ec_per_block: 30, g1_blocks: 2, g1_data: 116, g2_blocks: 0, g2_data: 0, max_payload: 230, align: &[6, 26, 46] },
    VersionSpec { version: 10, data_bytes: 274, ec_per_block: 18, g1_blocks: 2, g1_data: 68, g2_blocks: 2, g2_data: 69, max_payload: 271, align: &[6, 28, 50] },
];

pub struct Matrix {
    #[allow(dead_code)]
    pub version: usize,
    pub size: usize,
    pub modules: Vec<Vec<bool>>,
}

pub fn encode(text: &str) -> Result<Matrix, String> {
    let raw = text.as_bytes();
    if raw.is_empty() {
        return Err("qr payload is empty".to_string());
    }
    let Some(spec) = SPECS.iter().find(|s| raw.len() <= s.max_payload) else {
        return Err(format!("qr payload too long ({} bytes, max 271)", raw.len()));
    };

    let codewords = build_codewords(raw, *spec);
    let size = 17 + 4 * spec.version;
    let mut base = vec![vec![false; size]; size];
    let mut fn_mask = vec![vec![false; size]; size];

    place_finders(&mut base, &mut fn_mask, size);
    place_timing(&mut base, &mut fn_mask, size);
    place_alignments(&mut base, &mut fn_mask, spec.align);
    reserve_format_and_version(&mut base, &mut fn_mask, size, spec.version);
    place_data_bits(&mut base, &fn_mask, size, &codewords);

    let mut best_penalty = i32::MAX;
    let mut best_grid = Vec::new();
    for mask in 0..8 {
        let mut cand = base.clone();
        apply_mask(&mut cand, &fn_mask, size, mask);
        write_format_bits(&mut cand, size, mask);
        if spec.version >= 7 {
            write_version_bits(&mut cand, size, spec.version);
        }
        let p = evaluate_penalty(&cand, size);
        if p < best_penalty {
            best_penalty = p;
            best_grid = cand;
        }
    }
    Ok(Matrix {
        version: spec.version,
        size,
        modules: best_grid,
    })
}

pub fn render_svg(text: &str, mut quiet_zone: usize) -> Result<String, String> {
    if quiet_zone < 2 {
        quiet_zone = 4;
    }
    let m = encode(text)?;
    let dim = m.size + quiet_zone * 2;
    let mut path = String::with_capacity(m.size * m.size * 4);
    for r in 0..m.size {
        let mut c = 0;
        while c < m.size {
            if !m.modules[r][c] {
                c += 1;
                continue;
            }
            let run_start = c;
            while c < m.size && m.modules[r][c] {
                c += 1;
            }
            let run_len = c - run_start;
            let _ = write!(
                &mut path,
                "M{},{}h{run_len}v1h-{run_len}z",
                run_start + quiet_zone,
                r + quiet_zone
            );
        }
    }
    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {dim} {dim}" shape-rendering="crispEdges"><rect width="{dim}" height="{dim}" fill="#ffffff" rx="2"/><path d="{path}" fill="#090c14"/></svg>"##
    ))
}

fn build_codewords(raw: &[u8], spec: VersionSpec) -> Vec<u8> {
    let mut bits = Vec::new();
    let mut push_bits = |val: usize, width: usize| {
        for i in (0..width).rev() {
            bits.push(((val >> i) & 1) as u8);
        }
    };
    push_bits(0x4, 4);
    if spec.version <= 9 {
        push_bits(raw.len(), 8);
    } else {
        push_bits(raw.len(), 16);
    }
    for &b in raw {
        push_bits(b as usize, 8);
    }

    let target_bits = spec.data_bytes * 8;
    let term = (target_bits - bits.len()).min(4);
    bits.extend(std::iter::repeat_n(0u8, term));
    while bits.len() % 8 != 0 {
        bits.push(0);
    }

    let mut data = Vec::with_capacity(spec.data_bytes);
    for chunk in bits.chunks(8) {
        let mut v = 0u8;
        for &b in chunk {
            v = (v << 1) | b;
        }
        data.push(v);
    }
    let pad_bytes = [0xECu8, 0x11u8];
    let mut i = 0;
    while data.len() < spec.data_bytes {
        data.push(pad_bytes[i & 1]);
        i += 1;
    }

    let gen = rs_generator(spec.ec_per_block);
    let mut data_blocks: Vec<&[u8]> = Vec::new();
    let mut ec_blocks: Vec<Vec<u8>> = Vec::new();
    let mut offset = 0;
    for _ in 0..spec.g1_blocks {
        let blk = &data[offset..offset + spec.g1_data];
        offset += spec.g1_data;
        data_blocks.push(blk);
        ec_blocks.push(rs_remainder(blk, &gen));
    }
    for _ in 0..spec.g2_blocks {
        let blk = &data[offset..offset + spec.g2_data];
        offset += spec.g2_data;
        data_blocks.push(blk);
        ec_blocks.push(rs_remainder(blk, &gen));
    }

    let max_data_len = spec.g1_data.max(spec.g2_data);
    let mut out =
        Vec::with_capacity(spec.data_bytes + (spec.g1_blocks + spec.g2_blocks) * spec.ec_per_block);
    for col in 0..max_data_len {
        for blk in &data_blocks {
            if col < blk.len() {
                out.push(blk[col]);
            }
        }
    }
    for col in 0..spec.ec_per_block {
        for blk in &ec_blocks {
            out.push(blk[col]);
        }
    }
    out
}

fn gf_mul(x: u8, y: u8) -> u8 {
    let mut z = 0u8;
    for i in (0..8).rev() {
        let msb = (z & 0x80) != 0;
        z <<= 1;
        if msb {
            z ^= 0x1D;
        }
        if ((y >> i) & 1) != 0 {
            z ^= x;
        }
    }
    z
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut res = vec![0u8; degree];
    res[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            res[j] = gf_mul(res[j], root);
            if j + 1 < degree {
                res[j] ^= res[j + 1];
            }
        }
        root = gf_mul(root, 0x02);
    }
    res
}

fn rs_remainder(data: &[u8], gen: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; gen.len()];
    for &b in data {
        let factor = b ^ rem[0];
        rem.copy_within(1.., 0);
        *rem.last_mut().unwrap() = 0;
        for (r, &g) in rem.iter_mut().zip(gen.iter()) {
            *r ^= gf_mul(g, factor);
        }
    }
    rem
}

fn set_fn(grid: &mut [Vec<bool>], fn_mask: &mut [Vec<bool>], r: isize, c: isize, dark: bool) {
    let n = grid.len() as isize;
    if r < 0 || c < 0 || r >= n || c >= n {
        return;
    }
    grid[r as usize][c as usize] = dark;
    fn_mask[r as usize][c as usize] = true;
}

fn place_finders(grid: &mut [Vec<bool>], fn_mask: &mut [Vec<bool>], size: usize) {
    let mut draw = |top: isize, left: isize| {
        for dr in -1isize..=7 {
            for dc in -1isize..=7 {
                let m = (dr - 3).abs().max((dc - 3).abs());
                set_fn(grid, fn_mask, top + dr, left + dc, m != 2 && m != 4);
            }
        }
    };
    let s = size as isize;
    draw(0, 0);
    draw(0, s - 7);
    draw(s - 7, 0);
}

fn place_timing(grid: &mut [Vec<bool>], fn_mask: &mut [Vec<bool>], size: usize) {
    for i in 8..(size - 8) {
        let dark = i % 2 == 0;
        set_fn(grid, fn_mask, 6, i as isize, dark);
        set_fn(grid, fn_mask, i as isize, 6, dark);
    }
}

fn place_alignments(grid: &mut [Vec<bool>], fn_mask: &mut [Vec<bool>], centers: &[usize]) {
    if centers.is_empty() {
        return;
    }
    let last = centers.len() - 1;
    for (i, &cr) in centers.iter().enumerate() {
        for (j, &cc) in centers.iter().enumerate() {
            if (i == 0 && j == 0) || (i == 0 && j == last) || (i == last && j == 0) {
                continue;
            }
            for dr in -2isize..=2 {
                for dc in -2isize..=2 {
                    let m = dr.abs().max(dc.abs());
                    set_fn(grid, fn_mask, cr as isize + dr, cc as isize + dc, m != 1);
                }
            }
        }
    }
}

fn reserve_format_and_version(
    grid: &mut [Vec<bool>],
    fn_mask: &mut [Vec<bool>],
    size: usize,
    ver: usize,
) {
    for i in 0..=8 {
        if i != 6 {
            fn_mask[8][i] = true;
            fn_mask[i][8] = true;
        }
    }
    for i in (size - 8)..size {
        fn_mask[8][i] = true;
        fn_mask[i][8] = true;
    }
    set_fn(grid, fn_mask, (size - 8) as isize, 8, true);
    if ver >= 7 {
        for i in 0..6 {
            for j in 0..3 {
                fn_mask[size - 11 + j][i] = true;
                fn_mask[i][size - 11 + j] = true;
            }
        }
    }
}

fn place_data_bits(grid: &mut [Vec<bool>], fn_mask: &[Vec<bool>], size: usize, codewords: &[u8]) {
    let mut bit_idx = 0;
    let total_bits = codewords.len() * 8;
    let mut up = true;
    let mut right = (size - 1) as isize;
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        for step in 0..size {
            let r = if up { size - 1 - step } else { step };
            for dx in 0..2 {
                let c = (right - dx) as usize;
                if fn_mask[r][c] {
                    continue;
                }
                let mut bit = false;
                if bit_idx < total_bits {
                    bit = ((codewords[bit_idx >> 3] >> (7 - (bit_idx & 7))) & 1) != 0;
                    bit_idx += 1;
                }
                grid[r][c] = bit;
            }
        }
        up = !up;
        right -= 2;
    }
}

fn apply_mask(grid: &mut [Vec<bool>], fn_mask: &[Vec<bool>], size: usize, mask: usize) {
    for r in 0..size {
        for c in 0..size {
            if fn_mask[r][c] {
                continue;
            }
            let inv = match mask {
                0 => (r + c) % 2 == 0,
                1 => r % 2 == 0,
                2 => c % 3 == 0,
                3 => (r + c) % 3 == 0,
                4 => (r / 2 + c / 3) % 2 == 0,
                5 => (r * c) % 2 + (r * c) % 3 == 0,
                6 => ((r * c) % 2 + (r * c) % 3) % 2 == 0,
                _ => ((r + c) % 2 + (r * c) % 3) % 2 == 0,
            };
            if inv {
                grid[r][c] = !grid[r][c];
            }
        }
    }
}

pub fn format_bits_l(mask: usize) -> usize {
    let data = (0x01 << 3) | (mask & 0x07);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    ((data << 10) | rem) ^ 0x5412
}

fn write_format_bits(grid: &mut [Vec<bool>], size: usize, mask: usize) {
    let bits = format_bits_l(mask);
    let bit = |i: usize| ((bits >> i) & 1) != 0;
    grid[8][0] = bit(14);
    grid[8][1] = bit(13);
    grid[8][2] = bit(12);
    grid[8][3] = bit(11);
    grid[8][4] = bit(10);
    grid[8][5] = bit(9);
    grid[8][7] = bit(8);
    grid[8][8] = bit(7);
    grid[7][8] = bit(6);
    grid[5][8] = bit(5);
    grid[4][8] = bit(4);
    grid[3][8] = bit(3);
    grid[2][8] = bit(2);
    grid[1][8] = bit(1);
    grid[0][8] = bit(0);

    for i in 0..7 {
        grid[size - 1 - i][8] = bit(14 - i);
    }
    for i in 0..8 {
        grid[8][size - 8 + i] = bit(7 - i);
    }
    grid[size - 8][8] = true;
}

pub fn version_bits(ver: usize) -> usize {
    let mut rem = ver;
    for _ in 0..12 {
        rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
    }
    (ver << 12) | rem
}

fn write_version_bits(grid: &mut [Vec<bool>], size: usize, ver: usize) {
    let bits = version_bits(ver);
    for i in 0..18 {
        let b = ((bits >> i) & 1) != 0;
        let a = size - 11 + i % 3;
        let c = i / 3;
        grid[a][c] = b;
        grid[c][a] = b;
    }
}

fn evaluate_penalty(grid: &[Vec<bool>], size: usize) -> i32 {
    let mut score = 0i32;
    for r in 0..size {
        let mut run = 1;
        for c in 1..size {
            if grid[r][c] == grid[r][c - 1] {
                run += 1;
                if run == 5 {
                    score += 3;
                } else if run > 5 {
                    score += 1;
                }
            } else {
                run = 1;
            }
        }
    }
    for c in 0..size {
        let mut run = 1;
        for r in 1..size {
            if grid[r][c] == grid[r - 1][c] {
                run += 1;
                if run == 5 {
                    score += 3;
                } else if run > 5 {
                    score += 1;
                }
            } else {
                run = 1;
            }
        }
    }
    for r in 0..(size - 1) {
        for c in 0..(size - 1) {
            let v = grid[r][c];
            if grid[r][c + 1] == v && grid[r + 1][c] == v && grid[r + 1][c + 1] == v {
                score += 3;
            }
        }
    }
    let mut dark = 0usize;
    for row in grid {
        for &cell in row {
            if cell {
                dark += 1;
            }
        }
    }
    let pct = ((dark * 100) / (size * size)) as i32;
    score += ((pct - 50).abs() / 5) * 10;
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_qr_format_and_version_bch_constants() {
        assert_eq!(format_bits_l(0), 0x77C4);
        assert_eq!(format_bits_l(1), 0x72F3);
        assert_eq!(version_bits(7), 0x07C94);
    }

    #[test]
    fn test_qr_encode_and_render_svg_across_lengths() {
        let suffix = "a1b2c3d4".repeat(20);
        let long_url = format!("https://ai.my-personal-workstation.example.com/#key=sk-forge-{suffix}");
        let cases = [
            ("http://192.168.1.42:9940/", 2usize),
            ("https://bright-falcon-delta-studio.trycloudflare.com/#key=sk-forge-a8f3920b1c4d5e6f7a8b9c0d1e2f3a4b", 5),
            (long_url.as_str(), 9),
        ];
        for (payload, min_ver) in cases {
            let m = encode(payload).unwrap();
            assert!(m.version >= min_ver);
            assert_eq!(m.size, 17 + 4 * m.version);
            for (r, c) in [(0, 0), (3, 3), (0, m.size - 1), (3, m.size - 4), (m.size - 1, 0), (m.size - 4, 3)] {
                assert!(m.modules[r][c]);
            }
            assert!(m.modules[m.size - 8][8]);
            let svg = render_svg(payload, 4).unwrap();
            assert!(svg.starts_with("<svg ") && svg.contains("<path d=\"M") && svg.ends_with("</svg>"));
        }
    }

    #[test]
    fn test_reed_solomon_remainder_verification() {
        let data = [0x40u8, 0xD4, 0x86, 0x56, 0xC6, 0xC6, 0xF2, 0x05, 0x76, 0xF7, 0x26, 0xC6, 0x40, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11];
        let gen = rs_generator(7);
        let ec = rs_remainder(&data, &gen);
        assert_eq!(ec.len(), 7);
        let mut full = data.to_vec();
        full.extend_from_slice(&ec);
        let check = rs_remainder(&full, &gen);
        assert!(check.iter().all(|&b| b == 0));
    }
}
