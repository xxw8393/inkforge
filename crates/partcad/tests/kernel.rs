use partcad::geom::*;
use partcad::solid::*;
use std::f64::consts::PI;

fn vol(ops: &[Op]) -> (f64, Mesh) {
    let m = build(ops).unwrap();
    m.check().unwrap();
    (m.volume(), m)
}
fn close(a: f64, b: f64) { assert!((a - b).abs() <= b.abs() * 0.005, "{} vs {}", a, b); }
fn plate() -> Op { Op::add(vec![rect(0.0, 0.0, 100.0, 50.0)], 0.0, 10.0) }

#[test]
fn holes_and_cuts() {
    close(vol(&[plate()]).0, 50000.0);
    close(vol(&[plate(), Op::cut(vec![circle((25.0, 25.0), 10.0)], -1.0, 15.0)]).0, 50000.0 - PI * 1000.0);
    // 盲孔、贯通到边上的缺口、与边共线的切除
    close(vol(&[plate(), Op::cut(vec![rect(10.0, 10.0, 10.0, 10.0)], 6.0, 10.0), Op::cut(vec![rect(90.0, 0.0, 10.0, 20.0)], 0.0, 10.0)]).0, 50000.0 - 400.0 - 2000.0);
}

#[test]
fn stacked_and_nested() {
    // 环中有岛
    let ring = vec![rect(10.0, 10.0, 30.0, 30.0), rect(20.0, 20.0, 10.0, 10.0)];
    close(vol(&[plate(), Op::cut(ring, 5.0, 10.0), Op::add(vec![rect(60.0, -10.0, 20.0, 30.0)], 10.0, 14.0)]).0, 50000.0 - 4000.0 + 2400.0);
    // 凹形、多个孔
    let l = vec![(0.0, 0.0), (60.0, 0.0), (60.0, 20.0), (20.0, 20.0), (20.0, 60.0), (0.0, 60.0)];
    let mut ops = vec![Op::add(vec![l], 0.0, 4.0)];
    for i in 0..3 { for j in 0..3 { if i + j < 5 && (i == 0 || j == 0 || (i == 1 && j == 1)) { ops.push(Op::cut(vec![circle((5.0 + 5.0 * i as f64, 5.0 + 5.0 * j as f64), 2.0)], 0.0, 4.0)); } } }
    close(vol(&ops).0, (2000.0 - 6.0 * PI * 4.0) * 4.0);
}

#[test]
fn cones() {
    let cone = |a: f64, b: f64, h: f64| PI * h / 3.0 * (a * a + a * b + b * b);
    close(vol(&[Op::taper(true, (0.0, 0.0), 20.0, 10.0, 0.0, 30.0)]).0, cone(20.0, 10.0, 30.0));
    close(vol(&[Op::taper(true, (0.0, 0.0), 10.0, 20.0, 0.0, 30.0)]).0, cone(20.0, 10.0, 30.0));
    let c = (50.0, 25.0);
    let (v, m) = vol(&[plate(), Op::cut(vec![circle(c, 5.0)], 0.0, 10.0), Op::taper(false, c, 5.0, 10.0, 5.0, 10.0)]);
    close(v, 50000.0 - PI * 250.0 - (cone(5.0, 10.0, 5.0) - PI * 125.0));
    assert!(m.steps == 0);
    // 锥面被别的特征穿过时退成细分台阶
    let (v, m) = vol(&[plate(), Op::taper(false, c, 5.0, 10.0, 5.0, 10.0), Op::cut(vec![rect(50.0, 24.0, 40.0, 2.0)], 8.0, 10.0)]);
    assert!(m.steps > 0 && v < 50000.0);
}

#[test]
fn union_area() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    let b = rect(5.0, 5.0, 10.0, 10.0);
    let r = region(&[vec![a], vec![b]], |in_| in_[0] || in_[1]).unwrap();
    close(area_of(&r), 175.0);
}

#[test]
fn random_plates_stay_closed() {
    let mut s = 12345u64;
    let mut rnd = || { s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((s >> 33) as f64) / (1u64 << 31) as f64 };
    let mut ok = 0;
    for _ in 0..200 {
        let mut ops = vec![plate()];
        for k in 0..12 {
            let c = (rnd() * 100.0, rnd() * 50.0);
            let (z0, z1) = ((rnd() * 3.0).floor() * 3.0, 4.0 + (rnd() * 3.0).floor() * 4.0);
            let z0 = z0.min(z1 - 1.0);
            let r = 2.0 + rnd() * 8.0;
            let sh = match k % 3 { 0 => circle(c, r), 1 => slot(c, r * 3.0, r, rnd() * PI), _ => rect((c.0 / 5.0).round() * 5.0, (c.1 / 5.0).round() * 5.0, 10.0, 5.0 * (1.0 + (rnd() * 3.0).floor())) };
            if k == 3 { ops.push(Op::add(vec![sh], z0, z1)); } else if k == 7 { ops.push(Op::taper(false, c, r / 2.0, r, z0, z1)); } else { ops.push(Op::cut(vec![sh], z0, z1)); }
        }
        match build(&ops) {
            Ok(m) => { m.check().unwrap(); ok += 1; }
            Err(e) => assert!(e.contains("相切"), "{}", e),
        }
    }
    assert!(ok >= 150, "{}", ok);
}

#[test]
fn stl_header() {
    let m = build(&[plate()]).unwrap();
    assert_eq!(m.stl().len(), 84 + 50 * m.tri.len());
}

#[test]
fn stitches_two_blocks() {
    let a = build(&[Op::add(vec![rect(0.0, 0.0, 10.0, 20.0)], 0.0, 2.0), Op::add(vec![rect(0.0, 0.0, 10.0, 20.0)], 2.0, 4.0), Op::cut(vec![circle((5.0, 10.0), 2.0)], 0.0, 2.0)]).unwrap();
    let va = a.volume();
    // 第二块沿 y 方向叠层
    let mut b = build(&[Op::add(vec![rect(10.0, 0.0, 6.0, 4.0)], 0.0, 7.0), Op::add(vec![rect(10.0, 4.0, 6.0, 5.0)], 7.0, 9.0), Op::add(vec![rect(10.0, 0.0, 6.0, 4.0)], 7.0, 20.0)]).unwrap();
    b.map(|[x, z, y]| [x, 20.0 - y, z]);
    let vb = b.volume();
    let m = stitch(vec![a, b], &[Seam { q: [[10.0, 0.0, 0.0], [10.0, 20.0, 0.0], [10.0, 20.0, 4.0], [10.0, 0.0, 4.0]] }]).unwrap();
    close(m.volume(), va + vb);
    assert_eq!(m.shells(), 1);
}
