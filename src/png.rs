// png.rs - minimal PNG encoder (RGB8, stored/uncompressed deflate blocks)

pub fn write_png(path: &str, w: usize, h: usize, rgb: &[u8]) {
    use std::io::Write;
    // raw scanlines with filter byte
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for y in 0..h {
        raw.push(0u8);
        raw.extend_from_slice(&rgb[y * w * 3..(y + 1) * w * 3]);
    }
    // zlib stream: header + stored blocks
    let mut idat = vec![0x78, 0x01];
    let mut off = 0;
    if raw.is_empty() {
        idat.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    } else {
        while off < raw.len() {
            let n = (raw.len() - off).min(65535);
            let last = if off + n >= raw.len() { 1 } else { 0 };
            idat.push(last);
            idat.push((n & 0xFF) as u8);
            idat.push((n >> 8) as u8);
            idat.push((!n & 0xFF) as u8);
            idat.push((!n >> 8) as u8);
            idat.extend_from_slice(&raw[off..off + n]);
            off += n;
        }
    }
    // adler32
    let mut a: u32 = 1; let mut b: u32 = 0;
    for &byte in raw.iter() {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    let adler = (b << 16) | a;
    idat.extend_from_slice(&adler.to_be_bytes());

    let mut file = std::fs::File::create(path).expect("cannot create png");
    file.write_all(b"\x89PNG\r\n\x1a\n").unwrap();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(2); // color type RGB
    ihdr.extend_from_slice(&[0, 0, 0]);
    write_chunk(&mut file, b"IHDR", &ihdr);
    write_chunk(&mut file, b"IDAT", &idat);
    write_chunk(&mut file, b"IEND", &[]);
}

fn write_chunk(f: &mut std::fs::File, kind: &[u8; 4], data: &[u8]) {
    use std::io::Write;
    f.write_all(&(data.len() as u32).to_be_bytes()).unwrap();
    let mut body = Vec::new();
    body.extend_from_slice(kind);
    body.extend_from_slice(data);
    f.write_all(&body).unwrap();
    f.write_all(&crc32(&body).to_be_bytes()).unwrap();
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for i in 0..256 {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
        }
        table[i] = c;
    }
    let mut crc = 0xFFFFFFFFu32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFFFFFF
}
