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
    #[test]
    fn png_is_valid_and_readable() {
        let mut r = Raster::new(3, 2);
        r.set(0, 0, [255, 0, 0]);
        let p = encode_rgb(&r);
        assert!(p.starts_with(b"\x89PNG\r\n\x1a\n"));
        let tmp = std::env::temp_dir().join("inkforge-png-encoder-test.png");
        std::fs::write(&tmp, &p).unwrap();
        // PIL 能解开即证明编码正确
        let chk = std::process::Command::new("python3")
            .args(["-c", &format!("from PIL import Image; im=Image.open('{}'); assert im.size==(3,2) and im.getpixel((0,0))[:3]==(255,0,0)", tmp.display())])
            .status();
        let _ = std::fs::remove_file(&tmp);
        assert!(chk.map(|s| s.success()).unwrap_or(false));
    }
    #[test]
    fn crc_and_adler_known_values() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }
}
