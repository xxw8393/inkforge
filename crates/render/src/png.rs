//! 纯标准库 PNG 编码器（RGB8，zlib stored 块 + CRC32 + Adler32）。
//! 不引 png/flate2，保证默认后端零外部 crate、离线可复现。

use evidence::Raster;

fn crc32(data: &[u8]) -> u32 {
    let mut c: u32 = 0xffff_ffff;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 { c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 }; }
    }
    !c
}
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b): (u32, u32) = (1, 0);
    for &x in data { a = (a + x as u32) % 65521; b = (b + a) % 65521; }
    (b << 16) | a
}
fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut cc = Vec::with_capacity(4 + data.len());
    cc.extend_from_slice(kind); cc.extend_from_slice(data);
    out.extend_from_slice(&crc32(&cc).to_be_bytes());
}

/// 把 Raster 的 RGB 像素编码成 PNG 字节流。
pub fn encode_rgb(r: &Raster) -> Vec<u8> {
    let w = r.w as u32; let h = r.h as u32;
    // 每行前置 filter byte 0（None）
    let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
    for y in 0..r.h {
        raw.push(0u8);
        for x in 0..r.w { raw.extend_from_slice(&r.at(x, y)); }
    }
    // zlib: CMF=0x78 FLG=0x01 (无预设字典，check bits 使 (0x78*256+0x01)%31==0)
    let mut z = vec![0x78u8, 0x01];
    // 单个 stored deflate 块（BFINAL=1, BTYPE=00），LEN 最大 65535，分块
    let mut off = 0usize;
    while off < raw.len() || off == 0 {
        let n = (raw.len() - off).min(65535);
        let final_block = off + n >= raw.len();
        z.push(if final_block { 1 } else { 0 }); // BFINAL + BTYPE(00) + 对齐
        z.extend_from_slice(&(n as u16).to_le_bytes());
        z.extend_from_slice(&(!(n as u16)).to_le_bytes());
        z.extend_from_slice(&raw[off..off + n]);
        off += n;
        if final_block { break; }
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8bit, RGB, deflate, filter, no interlace
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 独立解码：逐 chunk 校验 CRC，解 zlib stored 块并核对 Adler32，还原 RGB 行。
    fn decode(p: &[u8]) -> (u32, u32, Vec<u8>) {
        assert!(p.starts_with(b"\x89PNG\r\n\x1a\n"));
        let (mut i, mut w, mut h, mut idat) = (8usize, 0u32, 0u32, Vec::new());
        while i < p.len() {
            let len = u32::from_be_bytes(p[i..i + 4].try_into().unwrap()) as usize;
            let kind = &p[i + 4..i + 8];
            let data = &p[i + 8..i + 8 + len];
            let crc = u32::from_be_bytes(p[i + 8 + len..i + 12 + len].try_into().unwrap());
            assert_eq!(crc32(&p[i + 4..i + 8 + len]), crc, "chunk CRC");
            match kind {
                b"IHDR" => {
                    w = u32::from_be_bytes(data[0..4].try_into().unwrap());
                    h = u32::from_be_bytes(data[4..8].try_into().unwrap());
                    assert_eq!(&data[8..13], &[8, 2, 0, 0, 0]);
                }
                b"IDAT" => idat.extend_from_slice(data),
                b"IEND" => break,
                _ => {}
            }
            i += 12 + len;
        }
        assert_eq!((u16::from(idat[0]) << 8 | u16::from(idat[1])) % 31, 0, "zlib header check");
        let (mut j, mut raw) = (2usize, Vec::new());
        loop {
            let last = idat[j] & 1 == 1;
            assert_eq!(idat[j] & 0b110, 0, "stored block");
            let n = u16::from_le_bytes([idat[j + 1], idat[j + 2]]);
            let nn = u16::from_le_bytes([idat[j + 3], idat[j + 4]]);
            assert_eq!(n, !nn);
            raw.extend_from_slice(&idat[j + 5..j + 5 + n as usize]);
            j += 5 + n as usize;
            if last { break; }
        }
        assert_eq!(adler32(&raw), u32::from_be_bytes(idat[j..j + 4].try_into().unwrap()));
        let stride = w as usize * 3 + 1;
        assert_eq!(raw.len(), stride * h as usize);
        let mut rgb = Vec::new();
        for row in raw.chunks(stride) { assert_eq!(row[0], 0, "filter None"); rgb.extend_from_slice(&row[1..]); }
        (w, h, rgb)
    }

    #[test]
    fn png_is_valid_and_readable() {
        let mut r = Raster::new(3, 2);
        r.set(0, 0, [255, 0, 0]);
        let (w, h, rgb) = decode(&encode_rgb(&r));
        assert_eq!((w, h), (3, 2));
        assert_eq!(&rgb[0..3], &[255, 0, 0]);
        let expect: Vec<u8> = (0..2).flat_map(|y| (0..3).map(move |x| (x, y)))
            .flat_map(|(x, y)| r.at(x, y)).collect();
        assert_eq!(rgb, expect);
    }

    #[test]
    fn png_splits_large_payload_into_stored_blocks() {
        let r = Raster::new(200, 120); // 72120 字节原始数据 > 单个 stored 块上限 65535
        let (w, h, rgb) = decode(&encode_rgb(&r));
        assert_eq!((w, h, rgb.len()), (200, 120, 200 * 120 * 3));
    }
    #[test]
    fn crc_and_adler_known_values() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }
}
