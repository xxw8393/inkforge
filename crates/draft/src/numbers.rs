//! 意图里写出的数值：阿拉伯数字（含全角）和口语里的汉字数字。

const UNITS: [&str; 13] = ["毫米", "厘米", "公分", "分米", "公里", "米", "公尺", "英寸", "英尺", "寸", "像素", "mm", "cm"];

fn digit(c: char) -> Option<f64> {
    Some(match c {
        '零' | '〇' => 0.0, '一' => 1.0, '二' | '两' => 2.0, '三' => 3.0, '四' => 4.0, '五' => 5.0,
        '六' => 6.0, '七' => 7.0, '八' => 8.0, '九' => 9.0, _ => return None,
    })
}
fn place(c: char) -> Option<f64> { match c { '十' => Some(10.0), '百' => Some(100.0), '千' => Some(1000.0), '万' => Some(1e4), _ => None } }
fn numeral(c: char) -> bool { digit(c).is_some() || place(c).is_some() }

pub fn halfwidth(t: &str) -> String {
    t.chars().map(|c| match c { '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8), '．' => '.', _ => c }).collect()
}

/// 意图里是否出现这个数值
pub fn mentions(intent: &str, v: f64) -> bool {
    let t = halfwidth(intent);
    t.split(|c: char| !(c.is_ascii_digit() || c == '.')).filter_map(|x| x.trim_matches('.').parse::<f64>().ok())
        .chain(spoken(&t)).any(|x| (x - v).abs() < 1e-9)
}

fn integer(cs: &[char]) -> Option<f64> {
    if cs.iter().all(|&c| digit(c).is_some()) { return (cs.len() == 1).then(|| digit(cs[0]).unwrap()); }
    let (mut total, mut sect, mut cur, mut last, mut zero) = (0.0, 0.0, None::<f64>, f64::MAX, false);
    for &c in cs {
        if let Some(d) = digit(c) {
            if d == 0.0 { zero = true; continue; }
            if cur.is_some() { return None; }
            cur = Some(d);
        } else {
            let p = place(c)?;
            if p == 1e4 { total += (sect + cur.unwrap_or(0.0)) * p; sect = 0.0; }
            else {
                if p >= last && last != 1e4 { return None; }
                sect += cur.or((p == 10.0).then_some(1.0))? * p;
            }
            cur = None; last = p; zero = false;
        }
    }
    // 口语省略末位：一百五 = 150
    let tail = cur.map_or(0.0, |d| if !zero && last >= 100.0 { d * last / 10.0 } else { d });
    Some(total + sect + tail)
}

/// 前文是否在说尺寸
fn asks_size(before: &str) -> bool {
    let mut b = before.trim_end();
    loop {
        let prev = b;
        for k in ["改成", "改为", "变成", "变为", "设为", "设成", "定为", "调到", "调为", "调成", "大到", "小到", "增加到", "减到", "缩到", "扩到", "拉到", "量到"] {
            if b.ends_with(k) { return true; }
        }
        for k in ["：", ":", "=", "大约", "大概", "约", "为", "是"] { if let Some(x) = b.strip_suffix(k) { b = x.trim_end(); } }
        if b == prev { break; }
    }
    let b = b.strip_suffix('度').filter(|x| x.ends_with(['长', '宽', '高', '厚', '深', '跨'])).unwrap_or(b);
    b.ends_with(['宽', '长', '高', '径', '厚', '深', '距', '跨', '乘', '×']) || ["距离", "间隔", "尺寸", "乘以"].iter().any(|k| b.ends_with(k))
}

/// 只收挨着计量单位或尺寸说法的汉字数字，“一个人”“三座山”不算
pub fn spoken(text: &str) -> Vec<f64> {
    let cs: Vec<char> = text.chars().collect();
    let tail = |k: usize| -> String { cs[k.min(cs.len())..(k + 4).min(cs.len())].iter().collect() };
    let unit_at = |k: usize| { let t = tail(k); UNITS.iter().find(|u| t.starts_with(*u)).copied() };
    let mut out = vec![];
    let mut i = 0;
    while i < cs.len() {
        if !numeral(cs[i]) { i += 1; continue; }
        let st = i;
        while i < cs.len() && numeral(cs[i]) { i += 1; }
        if st > 0 && "第统之".contains(cs[st - 1]) { continue; }
        let Some(mut v) = integer(&cs[st..i]) else { continue };
        if cs.get(i) == Some(&'点') && cs.get(i + 1).and_then(|&c| digit(c)).is_some() {
            i += 1;
            let mut k = 0.1;
            while let Some(d) = cs.get(i).and_then(|&c| digit(c)) { v += d * k; k /= 10.0; i += 1; }
        }
        let after = tail(i);
        let before: String = cs[st.saturating_sub(10)..st].iter().collect();
        if let Some(u) = unit_at(i) {
            i += u.chars().count();
            // 一米二、两米半
            let next = tail(i + 1);
            let ends = next.is_empty() || next.starts_with(['宽', '长', '高', '厚', '深', '，', ',', '。', '；', ';', '、', ' ']) || next.starts_with("左右");
            match cs.get(i) {
                Some('半') => { v += 0.5; i += 1; }
                Some(&c) if ends && (u == "米" || u == "厘米") && v.fract() == 0.0 => if let Some(d) = digit(c) { v += d / 10.0; i += 1; },
                _ => {}
            }
            out.push(v);
            continue;
        }
        let counter = ["个", "座", "人", "头", "只", "些", "下", "起", "样", "般", "致", "块", "点", "次", "倍", "半", "边", "侧", "根", "条"].iter().any(|k| after.starts_with(k));
        let times = after.starts_with(['乘', '×']);
        let implied = v > 10.0 && after.starts_with(['宽', '长', '高', '厚', '深']);
        if (asks_size(&before) && !counter) || times || implied { out.push(v); }
    }
    out
}
