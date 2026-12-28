//! 内置模板数据（按查找顺序排列；关键词冲突时先到先得）。

pub const BUILTIN: &[(&str, &str)] = &[
    ("boat.json", include_str!("../assets/boat.json")),
    ("lifebuoy.json", include_str!("../assets/lifebuoy.json")),
    ("rabbit.json", include_str!("../assets/rabbit.json")),
    ("turtle.json", include_str!("../assets/turtle.json")),
    ("cave.json", include_str!("../assets/cave.json")),
    ("chest.json", include_str!("../assets/chest.json")),
    ("sun.json", include_str!("../assets/sun.json")),
    ("cloud.json", include_str!("../assets/cloud.json")),
    ("rock.json", include_str!("../assets/rock.json")),
    ("bush.json", include_str!("../assets/bush.json")),
    ("jar_thief.json", include_str!("../assets/jar_thief.json")),
    ("jar.json", include_str!("../assets/jar.json")),
    ("thief.json", include_str!("../assets/thief.json")),
    ("donkey.json", include_str!("../assets/donkey.json")),
    ("palm.json", include_str!("../assets/palm.json")),
    ("forest.json", include_str!("../assets/forest.json")),
    ("tree.json", include_str!("../assets/tree.json")),
    ("sphere_cap.json", include_str!("../assets/sphere_cap.json")),
    ("mountain.json", include_str!("../assets/mountain.json")),
    ("person.json", include_str!("../assets/person.json")),
];
