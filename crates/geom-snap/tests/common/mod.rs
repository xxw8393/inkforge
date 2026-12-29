#![allow(dead_code)]
use std::f64::consts::PI;
pub type P = (f64, f64);

pub struct Rng(pub u64);
impl Rng {
    pub fn f(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f64) / ((1u64 << 31) as f64)
    }
    pub fn r(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.f() }
}

pub fn seg(v: &[P]) -> Vec<P> {
    let mut o = vec![];
    for w in v.windows(2) {
        for i in 0..30 { let t = i as f64 / 30.0; o.push((w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t)); }
    }
    o.push(*v.last().unwrap());
    o
}

pub fn ell(c: P, a: f64, b: f64, rot: f64, from: f64, sweep: f64) -> Vec<P> {
    (0..=100).map(|i| {
        let t = (from + sweep * i as f64 / 100.0) * PI / 180.0;
        let (x, y) = (a * t.cos(), b * t.sin());
        let q = rot * PI / 180.0;
        (c.0 + x * q.cos() - y * q.sin(), c.1 + x * q.sin() + y * q.cos())
    }).collect()
}

/// 沿闭合多边形画一圈：从周长比例 s 处起笔，画 span 圈。
pub fn loop_of(v: &[P], s: f64, span: f64) -> Vec<P> {
    let mut ring: Vec<P> = v.to_vec(); ring.push(v[0]);
    let dense = seg(&ring);
    let m = dense.len() - 1;
    let k = (s * m as f64) as usize;
    (0..=((span * m as f64) as usize)).map(|i| dense[(k + i) % m]).collect()
}

pub fn rotate(v: &[P], deg: f64) -> Vec<P> {
    let q = deg * PI / 180.0;
    v.iter().map(|&(x, y)| (300.0 + x * q.cos() - y * q.sin(), 300.0 + x * q.sin() + y * q.cos())).collect()
}

/// 低频手抖
pub fn wobble(v: &[P], amp: f64, rng: &mut Rng) -> Vec<P> {
    let (p1, p2, f) = (rng.r(0.0, 6.0), rng.r(0.0, 6.0), rng.r(1.5, 3.5));
    let n = v.len() as f64;
    v.iter().enumerate().map(|(i, &(x, y))| {
        let t = i as f64 / n * 2.0 * PI;
        (x + amp * (f * t + p1).sin() + rng.r(-0.2, 0.2) * amp, y + amp * (f * 1.3 * t + p2).cos() + rng.r(-0.2, 0.2) * amp)
    }).collect()
}

pub fn scribble(rng: &mut Rng) -> Vec<P> {
    let (a, b, c, d) = (rng.r(5.0, 11.0), rng.r(13.0, 23.0), rng.r(3.0, 7.0), rng.r(9.0, 15.0));
    (0..200).map(|i| {
        let t = i as f64 / 200.0;
        (300.0 + t * 200.0 + 30.0 * (c * 3.0 * t).cos() * (t * 7.0).sin(), 300.0 + (t * b).sin() * 40.0 + (t * a).cos() * 30.0 + (t * d).sin() * 10.0)
    }).collect()
}
