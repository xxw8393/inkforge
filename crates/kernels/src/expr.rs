//! 参数表达式：数字、变量、+ - * /、min/max/sqrt/sin/cos/abs，带单位记录。
//! 不依赖任何解析库。

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum ExprError { Parse(String), UnknownVar(String), DivZero }

#[derive(Clone, Debug)]
pub struct Env { pub vars: HashMap<String, f64> }

impl Env {
    pub fn new() -> Self { Env { vars: HashMap::new() } }
    pub fn set(&mut self, k: &str, v: f64) { self.vars.insert(k.into(), v); }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok { Num(f64), Id(String), Op(char), LParen, RParen, Comma }

fn lex(s: &str) -> Result<Vec<Tok>, ExprError> {
    let mut out = Vec::new(); let b = s.as_bytes(); let mut i = 0;
    while i < b.len() {
        match b[i] {
            c if c.is_ascii_whitespace() => i += 1,
            c if c.is_ascii_digit() || c == b'.' => {
                let st = i;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.' || b[i] == b'e' || b[i] == b'E'
                    || ((b[i] == b'+' || b[i] == b'-') && i > st && (b[i-1] == b'e' || b[i-1] == b'E'))) { i += 1; }
                let n: f64 = std::str::from_utf8(&b[st..i]).unwrap_or("")
                    .parse().map_err(|_| ExprError::Parse(format!("数字 @{}", st)))?;
                out.push(Tok::Num(n));
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let st = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') { i += 1; }
                out.push(Tok::Id(std::str::from_utf8(&b[st..i]).unwrap_or("").into()));
            }
            b'(' => { out.push(Tok::LParen); i += 1; }
            b')' => { out.push(Tok::RParen); i += 1; }
            b',' => { out.push(Tok::Comma); i += 1; }
            b'+' | b'-' | b'*' | b'/' => { out.push(Tok::Op(b[i] as char)); i += 1; }
            c => return Err(ExprError::Parse(format!("非法字符 '{}' @{}", c as char, i))),
        }
    }
    Ok(out)
}

struct P<'a> { t: &'a [Tok], i: usize, env: &'a Env }

impl<'a> P<'a> {
    fn expr(&mut self) -> Result<f64, ExprError> {
        let mut v = self.term()?;
        while let Some(Tok::Op(op)) = self.t.get(self.i) {
            let op = *op;
            if op != '+' && op != '-' { break; }
            self.i += 1; let r = self.term()?;
            v = if op == '+' { v + r } else { v - r };
        }
        Ok(v)
    }
    fn term(&mut self) -> Result<f64, ExprError> {
        let mut v = self.factor()?;
        while let Some(Tok::Op(op)) = self.t.get(self.i) {
            let op = *op;
            if op != '*' && op != '/' { break; }
            self.i += 1; let r = self.factor()?;
            if op == '/' && r.abs() < 1e-12 { return Err(ExprError::DivZero); }
            v = if op == '*' { v * r } else { v / r };
        }
        Ok(v)
    }
    fn factor(&mut self) -> Result<f64, ExprError> {
        match self.t.get(self.i).cloned() {
            Some(Tok::Num(n)) => { self.i += 1; Ok(n) }
            Some(Tok::Op('-')) => { self.i += 1; Ok(-self.factor()?) }
            Some(Tok::Op('+')) => { self.i += 1; self.factor() }
            Some(Tok::LParen) => {
                self.i += 1; let v = self.expr()?;
                if self.t.get(self.i) != Some(&Tok::RParen) { return Err(ExprError::Parse("缺 )".into())); }
                self.i += 1; Ok(v)
            }
            Some(Tok::Id(name)) => {
                self.i += 1;
                if self.t.get(self.i) == Some(&Tok::LParen) {
                    self.i += 1;
                    let mut args = Vec::new();
                    if self.t.get(self.i) != Some(&Tok::RParen) {
                        loop {
                            args.push(self.expr()?);
                            if self.t.get(self.i) == Some(&Tok::Comma) { self.i += 1; continue; }
                            break;
                        }
                    }
                    if self.t.get(self.i) != Some(&Tok::RParen) { return Err(ExprError::Parse("缺 )".into())); }
                    self.i += 1;
                    match (name.as_str(), args.as_slice()) {
                        ("min", [a, b]) => Ok(a.min(*b)), ("max", [a, b]) => Ok(a.max(*b)),
                        ("sqrt", [a]) => Ok(a.sqrt()), ("abs", [a]) => Ok(a.abs()),
                        ("sin", [a]) => Ok(a.sin()), ("cos", [a]) => Ok(a.cos()),
                        _ => Err(ExprError::Parse(format!("未知函数 {}", name))),
                    }
                } else {
                    self.env.vars.get(&name).copied().ok_or(ExprError::UnknownVar(name))
                }
            }
            other => Err(ExprError::Parse(format!("意外 token {:?}", other))),
        }
    }
}

pub fn eval(s: &str, env: &Env) -> Result<f64, ExprError> {
    let t = lex(s)?;
    let mut p = P { t: &t, i: 0, env };
    let v = p.expr()?;
    if p.i != t.len() { return Err(ExprError::Parse("尾随 token".into())); }
    if !v.is_finite() { return Err(ExprError::DivZero); }
    Ok(v)
}

#[derive(Clone, Debug)]
pub struct Parameter { pub expr: String, pub unit: String, pub min: f64, pub max: f64 }

/// 按依赖多次迭代求值（参数可引用参数），返回每个参数的值与错误。
pub fn eval_table(params: &HashMap<String, Parameter>) -> (HashMap<String, f64>, Vec<(String, String)>) {
    let mut env = Env::new(); let mut errors = Vec::new();
    for _ in 0..4 {
        errors.clear();
        for (k, p) in params {
            match eval(&p.expr, &env) {
                Ok(v) if (p.min..=p.max).contains(&v) => { env.set(k, v); }
                Ok(v) => errors.push((k.clone(), format!("越界 {:.3} ∉ [{},{}]", v, p.min, p.max))),
                Err(e) => errors.push((k.clone(), format!("{:?}", e))),
            }
        }
        if errors.is_empty() { break; }
    }
    (env.vars, errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expressions() {
        let mut e = Env::new(); e.set("base", 100.0);
        assert!((eval("base * 1.5 + sqrt(16)", &e).unwrap() - 154.0).abs() < 1e-9);
        assert!((eval("min(base, 20) + max(3, 4)", &e).unwrap() - 24.0).abs() < 1e-9);
        assert!(eval("1/0", &e).is_err());
    }
    #[test]
    fn parameter_chain_recomputes() {
        let mut t = HashMap::new();
        t.insert("base".into(), Parameter { expr: "100".into(), unit: "mm".into(), min: 0.0, max: 1000.0 });
        t.insert("flange".into(), Parameter { expr: "base * 1.5".into(), unit: "mm".into(), min: 0.0, max: 1000.0 });
        let (v, err) = eval_table(&t);
        assert!(err.is_empty());
        assert_eq!(v["flange"], 150.0);
    }
}
