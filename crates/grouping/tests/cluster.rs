use grouping::cluster::{cluster, Item};

fn sq(x: f64, y: f64, s: f64, t: u64) -> Item {
    Item { path: vec![(x, y), (x + s, y), (x + s, y + s), (x, y + s), (x, y)], closed: true, t0: t, t1: t + 200 }
}
fn ln(a: (f64, f64), b: (f64, f64), t: u64) -> Item { Item { path: vec![a, b], closed: false, t0: t, t1: t + 200 } }

#[test]
fn nearby_parts_group_and_groups_run_left_to_right() {
    // 右边先画的小人：头 + 身；左边一个方块；中间隔得远
    let items = vec![
        ln((0.0, 400.0), (800.0, 400.0), 0),
        sq(600.0, 200.0, 60.0, 500),
        ln((630.0, 260.0), (630.0, 400.0), 900),
        sq(100.0, 280.0, 120.0, 1300),
        ln((140.0, 340.0), (180.0, 340.0), 9000),
    ];
    let g = cluster(&items);
    assert_eq!(g.len(), 3, "{:?}", g);
    assert!(g.contains(&vec![0]), "地平线单独成组");
    assert!(g.contains(&vec![3, 4]), "内部图元同组");
    let pos = |x: usize| g.iter().position(|v| v.contains(&x)).unwrap();
    assert!(pos(3) < pos(1));
    assert_eq!(g, cluster(&items));
}

#[test]
fn connector_between_two_shapes_stands_alone() {
    let items = vec![sq(0.0, 0.0, 100.0, 0), sq(300.0, 0.0, 100.0, 500), ln((100.0, 50.0), (300.0, 50.0), 1000)];
    assert_eq!(cluster(&items), vec![vec![0], vec![2], vec![1]]);
}

#[test]
fn a_character_with_two_closed_parts_stays_whole() {
    // 上下叠放：头、短颈、躯干
    let items = vec![sq(0.0, 0.0, 60.0, 0), ln((30.0, 60.0), (30.0, 70.0), 300), sq(-10.0, 70.0, 80.0, 600), sq(600.0, 0.0, 50.0, 5000)];
    assert_eq!(cluster(&items), vec![vec![0, 1, 2], vec![3]]);
}

#[test]
fn things_standing_on_a_wide_platform_are_separate() {
    let base = Item { path: vec![(0.0, 300.0), (600.0, 300.0), (600.0, 400.0), (0.0, 400.0), (0.0, 300.0)], closed: true, t0: 0, t1: 100 };
    let items = vec![base.clone(), sq(50.0, 330.0, 40.0, 500), sq(100.0, 200.0, 100.0, 3000), sq(400.0, 220.0, 80.0, 6000)];
    assert_eq!(cluster(&items), vec![vec![2], vec![0, 1], vec![3]]);
    // 只叠了一件的仍算一个整体（房子 + 屋顶、头 + 身）
    assert_eq!(cluster(&[base, sq(100.0, 200.0, 100.0, 300)]), vec![vec![0, 1]]);
}
