//! Hot-reload user FX annotations (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §12.2).
//!
//! A user effect is a single `.wgsl` file dropped into the user shader folder.
//! Header comments declare metadata and parameters, one per line:
//!
//! ```text
//! // @fx name="Soft Glow" category="Stylize" kind=filter
//! // @param float blur_radius 0.0..50.0 default=8.0 label="Blur Radius"
//! // @param color tint default=1,0.9,0.8,1
//! // @param bool invert default=false
//! // @param int taps 1..64 default=16
//! // @param vec2 center default=0.5,0.5
//! ```
//!
//! The engine packs parameters into a std140-compatible uniform struct
//! `UserParams` in declaration order (vec4-aligned per entry) and generates
//! keyframeable sliders. A parse error disables only that effect and shows the
//! message in the FX browser — it never crashes the app.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum ParamKind {
    Float { min: f32, max: f32, default: f32 },
    Int { min: i32, max: i32, default: i32 },
    Bool { default: bool },
    Vec2 { default: [f32; 2] },
    Color { default: [f32; 4] },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub label: String,
    pub kind: ParamKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FxKind {
    /// One input image -> one output image.
    #[default]
    Filter,
    /// Two inputs (A, B) + progress -> output.
    Transition,
    /// No input, generates an image.
    Generator,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxManifest {
    pub name: String,
    pub category: String,
    pub kind: FxKind,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FxParseError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for FxParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for FxParseError {}

/// Split on whitespace but keep `"quoted strings"` together.
fn tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in s.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn kv(tok: &str) -> Option<(&str, &str)> {
    tok.split_once('=')
}

fn floats<const N: usize>(s: &str, line: usize) -> Result<[f32; N], FxParseError> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != N {
        return Err(FxParseError {
            line,
            message: format!("expected {N} comma-separated numbers, got '{s}'"),
        });
    }
    let mut a = [0.0; N];
    for (i, p) in parts.iter().enumerate() {
        a[i] = p
            .trim()
            .parse()
            .map_err(|_| FxParseError { line, message: format!("bad number '{p}'") })?;
    }
    Ok(a)
}

fn range<T: std::str::FromStr>(s: &str, line: usize) -> Result<(T, T), FxParseError> {
    let (a, b) = s
        .split_once("..")
        .ok_or_else(|| FxParseError { line, message: format!("expected min..max, got '{s}'") })?;
    let a = a.parse().map_err(|_| FxParseError { line, message: format!("bad min '{a}'") })?;
    let b = b.parse().map_err(|_| FxParseError { line, message: format!("bad max '{b}'") })?;
    Ok((a, b))
}

/// Parse the annotation header of a user FX source.
pub fn parse(source: &str) -> Result<FxManifest, FxParseError> {
    let mut m = FxManifest {
        name: String::new(),
        category: "User".into(),
        kind: FxKind::Filter,
        params: Vec::new(),
    };
    for (i, raw) in source.lines().enumerate() {
        let line = i + 1;
        let Some(body) = raw.trim_start().strip_prefix("//") else { continue };
        let body = body.trim_start();
        if let Some(rest) = body.strip_prefix("@fx") {
            for t in tokens(rest) {
                match kv(&t) {
                    Some(("name", v)) => m.name = v.to_owned(),
                    Some(("category", v)) => m.category = v.to_owned(),
                    Some(("kind", "filter")) => m.kind = FxKind::Filter,
                    Some(("kind", "transition")) => m.kind = FxKind::Transition,
                    Some(("kind", "generator")) => m.kind = FxKind::Generator,
                    _ => {
                        return Err(FxParseError {
                            line,
                            message: format!("unknown @fx attribute '{t}'"),
                        });
                    }
                }
            }
        } else if let Some(rest) = body.strip_prefix("@param") {
            m.params.push(parse_param(&tokens(rest), line)?);
        }
    }
    if m.name.is_empty() {
        return Err(FxParseError {
            line: 1,
            message: "missing '// @fx name=\"...\"' header".into(),
        });
    }
    let mut seen = std::collections::BTreeSet::new();
    for p in &m.params {
        if !seen.insert(p.name.as_str()) {
            return Err(FxParseError {
                line: 1,
                message: format!("duplicate parameter '{}'", p.name),
            });
        }
    }
    Ok(m)
}

fn parse_param(t: &[String], line: usize) -> Result<Param, FxParseError> {
    let err = |m: &str| FxParseError { line, message: m.to_owned() };
    let ty = t.first().ok_or_else(|| err("missing parameter type"))?;
    let name = t.get(1).ok_or_else(|| err("missing parameter name"))?.clone();
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || name.starts_with(|c: char| c.is_ascii_digit())
    {
        return Err(err("parameter name must be a WGSL identifier"));
    }
    let mut label = name.replace('_', " ");
    let mut default: Option<&str> = None;
    let mut rng: Option<&str> = None;
    for tok in &t[2..] {
        match kv(tok) {
            Some(("default", v)) => default = Some(v),
            Some(("label", v)) => label = v.to_owned(),
            Some((k, _)) => return Err(err(&format!("unknown attribute '{k}'"))),
            None if tok.contains("..") => rng = Some(tok),
            None => return Err(err(&format!("unexpected token '{tok}'"))),
        }
    }
    let kind = match ty.as_str() {
        "float" => {
            let (min, max) = rng.map_or(Ok((0.0, 1.0)), |r| range::<f32>(r, line))?;
            let default =
                default.map_or(Ok(min), |d| d.parse().map_err(|_| err("bad float default")))?;
            if min.is_nan() || max.is_nan() || min >= max || default < min || default > max {
                return Err(err("float range must satisfy min < max and min <= default <= max"));
            }
            ParamKind::Float { min, max, default }
        }
        "int" => {
            let (min, max) = rng.map_or(Ok((0, 100)), |r| range::<i32>(r, line))?;
            let default =
                default.map_or(Ok(min), |d| d.parse().map_err(|_| err("bad int default")))?;
            if min >= max || default < min || default > max {
                return Err(err("int range must satisfy min < max and min <= default <= max"));
            }
            ParamKind::Int { min, max, default }
        }
        "bool" => ParamKind::Bool { default: matches!(default, Some("true" | "1")) },
        "vec2" => {
            ParamKind::Vec2 { default: default.map_or(Ok([0.0; 2]), |d| floats::<2>(d, line))? }
        }
        "color" => {
            ParamKind::Color { default: default.map_or(Ok([1.0; 4]), |d| floats::<4>(d, line))? }
        }
        other => return Err(err(&format!("unknown parameter type '{other}'"))),
    };
    Ok(Param { name, label, kind })
}

/// Generate the WGSL uniform struct prepended to the user's source.
/// Each parameter occupies one `vec4<f32>` slot (std140-safe, trivially packable).
#[must_use]
pub fn uniform_struct(m: &FxManifest) -> String {
    let mut s = String::from("struct UserParams {\n");
    for p in &m.params {
        s.push_str(&format!("    {}: vec4<f32>,\n", p.name));
    }
    if m.params.is_empty() {
        s.push_str("    _pad: vec4<f32>,\n");
    }
    s.push_str("};\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"
// @fx name="Soft Glow" category="Stylize" kind=filter
// @param float blur_radius 0.0..50.0 default=8.0 label="Blur Radius"
// @param color tint default=1,0.9,0.8,1
// @param bool invert default=true
// @param int taps 1..64 default=16
fn main() {}
"#;

    #[test]
    fn parses_header() -> Result<(), FxParseError> {
        let m = parse(SRC)?;
        assert_eq!(m.name, "Soft Glow");
        assert_eq!(m.category, "Stylize");
        assert_eq!(m.params.len(), 4);
        assert_eq!(m.params[0].label, "Blur Radius");
        assert_eq!(m.params[0].kind, ParamKind::Float { min: 0.0, max: 50.0, default: 8.0 });
        assert_eq!(m.params[2].kind, ParamKind::Bool { default: true });
        assert!(uniform_struct(&m).contains("blur_radius: vec4<f32>"));
        Ok(())
    }

    #[test]
    fn rejects_bad_default_and_duplicates() {
        assert!(parse("// @fx name=\"x\"\n// @param float a 0..1 default=2").is_err());
        assert!(parse("// @fx name=\"x\"\n// @param float a\n// @param int a").is_err());
        assert!(parse("// @param float a").is_err()); // no @fx
        assert!(parse("// @fx name=\"x\"\n// @param float 9bad").is_err());
    }
}
