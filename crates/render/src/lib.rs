//! render: 可插拔渲染后端。**核心几何/命令/证据逻辑一行不改**，这里只读 Document / Raster。
//!
//! 两个闭环各归各：
//! - 渲染闭环（像素一致性）由后端自带；
//! - 几何闭环（数值正确性）由 mesh3d::audit 内建，任何后端都绕不过。
//!
//! 默认后端纯标准库零依赖；`--features skia` 启用 tiny-skia 高质量后端。

pub mod png;
#[cfg(feature = "resvg")]
pub mod resvg;
#[cfg(feature = "skia")]
pub mod skia;
#[cfg(feature = "skia")]
pub mod tri_sphere;

pub use exporters::gates;
pub use exporters::ir;

use evidence::{Raster, Viewport};
use ink_core::Document;

#[derive(Clone, Debug)]
pub struct RenderOptions {
    pub width: u32,
    pub height: u32,
    pub background: [u8; 3],
    pub gradient: bool,   // 渐变填充（skia 后端生效）
    pub clip: bool,       // 按第一个区域蒙版裁剪（skia 后端生效）
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions { width: 512, height: 512, background: [255, 255, 255], gradient: true, clip: false }
    }
}

#[derive(Clone, Debug)]
pub enum RenderOutput {
    Png(Vec<u8>),
    Ppm(Vec<u8>),
}

impl RenderOutput {
    pub fn as_bytes(&self) -> &[u8] {
        match self { RenderOutput::Png(b) | RenderOutput::Ppm(b) => b }
    }
    pub fn extension(&self) -> &'static str {
        match self { RenderOutput::Png(_) => "png", RenderOutput::Ppm(_) => "ppm" }
    }
}

pub trait Renderer {
    fn name(&self) -> &str;
    fn render(&self, doc: &Document, vp: Viewport, opts: &RenderOptions) -> Result<RenderOutput, String>;
}

/// 默认后端：把 evidence 的确定性光栅结果编码成 PNG。零外部 crate、离线、单二进制。
#[derive(Clone, Debug, Default)]
pub struct StdRenderer;

impl Renderer for StdRenderer {
    fn name(&self) -> &str { "std-png" }
    fn render(&self, doc: &Document, vp: Viewport, opts: &RenderOptions) -> Result<RenderOutput, String> {
        let r = evidence::rasterize(doc, vp, opts.width as usize, opts.height as usize);
        Ok(RenderOutput::Png(png::encode_rgb(&r)))
    }
}

/// 按编译期 feature 选择当前后端。
pub fn backend() -> Box<dyn Renderer> {
    #[cfg(feature = "skia")]
    { Box::new(skia::SkiaRenderer) }
    #[cfg(not(feature = "skia"))]
    { Box::new(StdRenderer) }
}

pub fn active_backend_name() -> &'static str {
    #[cfg(feature = "skia")]
    { "tiny-skia" }
    #[cfg(not(feature = "skia"))]
    { "std-png" }
}

/// 一站式：取视口 → 渲染 → 落盘。返回 (文件名, 字节数, 后端名)。
pub fn render_to_file(doc: &Document, opts: &RenderOptions, out: &str, stem: &str)
    -> Result<(String, usize, &'static str), String> {
    let vp = Viewport::of(doc, 20.0);
    let b = backend();
    let img = b.render(doc, vp, opts)?;
    let name = format!("{}/{}.{}", out, stem, img.extension());
    std::fs::write(&name, img.as_bytes()).map_err(|e| e.to_string())?;
    Ok((name, img.as_bytes().len(), active_backend_name()))
}

/// 渲染闭环自检：同一场景同一后端两次渲染必须逐像素一致（确定性契约）。
pub fn determinism_check(doc: &Document, opts: &RenderOptions) -> Result<(bool, &'static str), String> {
    let vp = Viewport::of(doc, 20.0);
    let b = backend();
    let a = b.render(doc, vp, opts)?;
    let c = b.render(doc, vp, opts)?;
    Ok((a.as_bytes() == c.as_bytes(), active_backend_name()))
}

/// PPM 兼容输出（旧链路仍可用）
pub fn to_ppm(r: &Raster) -> Vec<u8> {
    let mut v = format!("P6\n{} {}\n255\n", r.w, r.h).into_bytes();
    for c in &r.px { v.extend_from_slice(c); }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_backend_is_std_png_and_deterministic() {
        let d = Document::new();
        let opts = RenderOptions { width: 64, height: 64, ..RenderOptions::default() };
        let (ok, name) = determinism_check(&d, &opts).unwrap();
        assert!(ok);
        assert!(!name.is_empty());
        let b = StdRenderer;
        assert_eq!(b.name(), "std-png");
        let out = b.render(&d, Viewport::of(&d, 20.0), &opts).unwrap();
        assert!(out.as_bytes().starts_with(b"\x89PNG\r\n\x1a\n"));
    }
    #[test]
    fn ppm_encoder_shape() {
        let r = Raster::new(2, 2);
        assert!(to_ppm(&r).starts_with(b"P6\n2 2\n255\n"));
        assert_eq!(to_ppm(&r).len(), 11 + 12);
    }
}
