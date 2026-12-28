//! 极简 JSON 解析器：零外部依赖，保证离线单二进制可构建。
//! 只用于「命令批次」与「导出元数据」这类小载荷，不追求完整 JSON 规范覆盖。

#[derive(Clone, Debug, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn get(&self, k: &str) -> Option<&J> {
        match self { J::Obj(v) => v.iter().find(|(n, _)| n == k).map(|(_, x)| x), _ => None }
    }
    pub fn str(&self) -> Option<&str> { if let J::Str(s) = self { Some(s) } else { None } }
    pub fn num(&self) -> Option<f64> { if let J::Num(n) = self { Some(*n) } else { None } }
    pub fn arr(&self) -> Option<&[J]> { if let J::Arr(a) = self { Some(a) } else { None } }
    pub fn bool(&self) -> Option<bool> { if let J::Bool(b) = self { Some(*b) } else { None } }
    pub fn obj(&self) -> Option<&[(String, J)]> { if let J::Obj(o) = self { Some(o) } else { None } }
    /// 紧凑序列化（与 parse 互逆）
    pub fn dump(&self) -> String {
        match self {
            J::Null => "null".into(),
            J::Bool(b) => b.to_string(),
            J::Num(n) if n.is_finite() => format!("{}", n),
            J::Num(_) => "null".into(),
            J::Str(s) => quote(s),
            J::Arr(a) => format!("[{}]", a.iter().map(J::dump).collect::<Vec<_>>().join(",")),
            J::Obj(o) => format!("{{{}}}", o.iter().map(|(k, v)| format!("{}:{}", quote(k), v.dump())).collect::<Vec<_>>().join(",")),
        }
    }
}

pub fn parse(s: &str) -> Result<J, String> {
    let mut p = P { b: s.as_bytes(), i: 0 };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i != p.b.len() { return Err(format!("尾随字符 @{}", p.i)); }
    Ok(v)
}

struct P<'a> { b: &'a [u8], i: usize }

impl<'a> P<'a> {
    fn ws(&mut self) { while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() { self.i += 1; } }
    fn value(&mut self) -> Result<J, String> {
        self.ws();
        if self.i >= self.b.len() { return Err("意外结束".into()); }
        match self.b[self.i] {
            b'{' => self.object(), b'[' => self.array(), b'"' => Ok(J::Str(self.string()?)),
            b't' => { self.lit(b"true")?; Ok(J::Bool(true)) }
            b'f' => { self.lit(b"false")?; Ok(J::Bool(false)) }
            b'n' => { self.lit(b"null")?; Ok(J::Null) }
            b'-' | b'0'..=b'9' => self.number(),
            c => Err(format!("非法值起始 '{}' @{}", c as char, self.i)),
        }
    }
    fn lit(&mut self, w: &[u8]) -> Result<(), String> {
        if self.b.get(self.i..self.i + w.len()) == Some(w) { self.i += w.len(); Ok(()) }
        else { Err(format!("字面量不匹配 @{}", self.i)) }
    }
    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // "
        // 按字节累积，保持 UTF-8 原样（中文标签不能逐字节当 char 处理）
        let mut out: Vec<u8> = Vec::new();
        while self.i < self.b.len() {
            let c = self.b[self.i]; self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).map_err(|_| "非法 UTF-8 字符串".into()),
                b'\\' => {
                    if self.i >= self.b.len() { return Err("转义未完成".into()); }
                    let e = self.b[self.i]; self.i += 1;
                    match e {
                        b'"' => out.push(b'"'), b'\\' => out.push(b'\\'), b'/' => out.push(b'/'),
                        b'n' => out.push(b'\n'), b'r' => out.push(b'\r'), b't' => out.push(b'\t'),
                        b'u' => {
                            if self.i + 4 > self.b.len() { return Err("\\u 不完整".into()); }
                            let h = std::str::from_utf8(&self.b[self.i..self.i + 4]).unwrap_or("");
                            if let Ok(cp) = u32::from_str_radix(h, 16) {
                                if let Some(ch) = char::from_u32(cp) {
                                    let mut buf = [0u8; 4];
                                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                                }
                            }
                            self.i += 4;
                        }
                        _ => return Err("未知转义".into()),
                    }
                }
                _ => out.push(c),
            }
        }
        Err("字符串未闭合".into())
    }
    fn number(&mut self) -> Result<J, String> {
        let s = self.i;
        while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') { self.i += 1; }
        std::str::from_utf8(&self.b[s..self.i]).unwrap_or("").parse::<f64>()
            .map(J::Num).map_err(|_| format!("非法数字 @{}", s))
    }
    fn array(&mut self) -> Result<J, String> {
        self.i += 1; let mut a = Vec::new(); self.ws();
        if self.b.get(self.i) == Some(&b']') { self.i += 1; return Ok(J::Arr(a)); }
        loop {
            a.push(self.value()?); self.ws();
            match self.b.get(self.i) {
                Some(b',') => { self.i += 1; }
                Some(b']') => { self.i += 1; break; }
                _ => return Err(format!("数组缺 , 或 ] @{}", self.i)),
            }
        }
        Ok(J::Arr(a))
    }
    fn object(&mut self) -> Result<J, String> {
        self.i += 1; let mut o = Vec::new(); self.ws();
        if self.b.get(self.i) == Some(&b'}') { self.i += 1; return Ok(J::Obj(o)); }
        loop {
            self.ws();
            if self.b.get(self.i) != Some(&b'"') { return Err(format!("对象键应为字符串 @{}", self.i)); }
            let k = self.string()?; self.ws();
            if self.b.get(self.i) != Some(&b':') { return Err(format!("缺 : @{}", self.i)); }
            self.i += 1;
            let v = self.value()?;
            o.push((k, v)); self.ws();
            match self.b.get(self.i) {
                Some(b',') => { self.i += 1; }
                Some(b'}') => { self.i += 1; break; }
                _ => return Err(format!("对象缺 , 或 }} @{}", self.i)),
            }
        }
        Ok(J::Obj(o))
    }
}

/// 转义输出字符串
pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"),
            c if c.is_control() => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"'); o
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_batch() {
        let j = parse(r#"{"op":"add","points":[[1,2],[3.5,-4]],"ok":true}"#).unwrap();
        assert_eq!(j.get("op").unwrap().str(), Some("add"));
        assert_eq!(j.get("points").unwrap().arr().unwrap()[1].arr().unwrap()[0].num(), Some(3.5));
        assert_eq!(j.get("ok").unwrap().bool(), Some(true));
    }
    #[test]
    fn dump_roundtrips() {
        let s = r#"{"rel":"on","a":"毛驴","b":"地\"面","items":[1,2.5,-3e-2],"ok":true,"n":null}"#;
        let j = parse(s).unwrap();
        assert_eq!(parse(&j.dump()).unwrap(), j);
    }
    #[test]
    fn keeps_utf8_labels() {
        let j = parse(r#"{"label":"兔子","escaped":"大山\n树林"}"#).unwrap();
        assert_eq!(j.get("label").unwrap().str(), Some("兔子"));
        assert_eq!(j.get("escaped").unwrap().str(), Some("大山\n树林"));
    }
}
