//! JSON 小工具
use ink_core::json::J;
pub fn obj(kv: Vec<(&str, J)>) -> J { J::Obj(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect()) }
pub fn s(x: &str) -> J { J::Str(x.into()) }
pub fn n(x: f64) -> J { J::Num((x * 1000.0).round() / 1000.0 + 0.0) }
pub fn txt<'a>(j: &'a J, k: &str) -> &'a str { j.get(k).and_then(J::str).unwrap_or("").trim() }
pub fn arr<'a>(j: &'a J, k: &str) -> &'a [J] { j.get(k).and_then(J::arr).unwrap_or(&[]) }
pub fn num(j: &J, k: &str) -> Option<f64> { j.get(k)?.num() }
pub fn fmt(x: f64) -> String { format!("{}", (x * 100.0).round() / 100.0 + 0.0) }
pub fn strs(v: &[String]) -> J { J::Arr(v.iter().map(|x| s(x)).collect()) }
pub fn set(j: &mut J, k: &str, v: J) {
    if let J::Obj(o) = j { match o.iter_mut().find(|e| e.0 == k) { Some(e) => e.1 = v, None => o.push((k.into(), v)) } }
}
pub fn del(j: &mut J, k: &str) { if let J::Obj(o) = j { o.retain(|e| e.0 != k); } }
pub fn get_mut<'a>(j: &'a mut J, k: &str) -> Option<&'a mut J> { if let J::Obj(o) = j { o.iter_mut().find(|e| e.0 == k).map(|e| &mut e.1) } else { None } }
/// 数值字段的文本形式
pub fn val(j: &J) -> String { match j { J::Num(x) => format!("{}", x), J::Str(s) => s.trim().into(), _ => String::new() } }
pub fn field(j: &J, k: &str) -> String { j.get(k).map(val).unwrap_or_default() }
