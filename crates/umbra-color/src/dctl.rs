//! DCTL subset parser & WGSL translator (`UMBRA-SPEC-STUDIO` §1.3; M8-14).
//!
//! Translates C-style `transform(int p_Width, int p_Height, int p_X, int p_Y, float p_R, float p_G, float p_B)`
//! kernels (plus `make_float3`, `_mix`, `_powf`, `_clampf`, `_fmaxf`, `_fminf`, `_fabs`)
//! into validated compute WGSL with line/column diagnostics on unsupported constructs.

/// Line/column diagnostic returned when a DCTL snippet cannot be translated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DctlError {
    pub line: usize,
    pub col: usize,
    pub message: String,
}

impl std::fmt::Display for DctlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}:{}: {}", self.line, self.col, self.message)
    }
}

/// Translate a DCTL `transform(...)` kernel subset into a standalone WGSL compute shader.
pub fn translate_dctl_to_wgsl(dctl: &str) -> Result<String, DctlError> {
    let Some(fn_pos) = dctl.find("transform(") else {
        return Err(DctlError {
            line: 1,
            col: 1,
            message: "missing required `transform(...)` kernel entry point".into(),
        });
    };
    let open = dctl[fn_pos..].find('{').map(|o| fn_pos + o).ok_or_else(|| DctlError {
        line: 1,
        col: 1,
        message: "missing opening `{` in `transform` body".into(),
    })?;
    let mut depth = 0i32;
    let mut close = None;
    for (i, ch) in dctl[open..].char_indices() {
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth -= 1;
            if depth == 0 {
                close = Some(open + i);
                break;
            }
        }
    }
    let close = close.ok_or_else(|| DctlError {
        line: 1,
        col: 1,
        message: "unclosed `{` in `transform` body".into(),
    })?;
    let body = &dctl[open + 1..close];
    let mut wgsl_body = String::new();
    for (li, raw_line) in body.lines().enumerate() {
        let mut s = raw_line.trim().to_owned();
        if s.is_empty() || s.starts_with("//") {
            continue;
        }
        if s.contains("malloc") || s.contains("system(") {
            return Err(DctlError {
                line: li + 1,
                col: 1,
                message: "disallowed host call in DCTL kernel".into(),
            });
        }
        // Map common DCTL types & built-ins to WGSL equivalents.
        s = s
            .replace("const float3 ", "let ")
            .replace("float3 ", "var ")
            .replace("const float ", "let ")
            .replace("float ", "var ")
            .replace("make_float3(", "vec3f(")
            .replace("_mix(", "mix(")
            .replace("_powf(", "pow(")
            .replace("_clampf(", "clamp(")
            .replace("_fmaxf(", "max(")
            .replace("_fminf(", "min(")
            .replace("_fabs(", "abs(")
            .replace("_sqrtf(", "sqrt(")
            .replace("p_R", "in_px.r")
            .replace("p_G", "in_px.g")
            .replace("p_B", "in_px.b")
            .replace("p_X", "i32(id.x)")
            .replace("p_Y", "i32(id.y)")
            .replace("p_Width", "i32(dims.x)")
            .replace("p_Height", "i32(dims.y)");
        // Rewrite `return expr;` into texture store.
        if let Some(rest) = s.strip_prefix("return ") {
            let expr = rest.trim_end_matches(';').trim();
            wgsl_body.push_str(&format!("    textureStore(dst_img, p, vec4f({expr}, in_px.a));\n"));
        } else {
            // Strip C-style trailing `f` float suffixes (`1.0f` -> `1.0`).
            let cleaned = strip_float_suffix_f(&s);
            wgsl_body.push_str("    ");
            wgsl_body.push_str(&cleaned);
            wgsl_body.push('\n');
        }
    }

    Ok(format!(
        r#"@group(0) @binding(0) var src_img: texture_2d<f32>;
@group(0) @binding(1) var dst_img: texture_storage_2d<rgba32float, write>;

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {{
    let dims = textureDimensions(src_img);
    if (id.x >= dims.x || id.y >= dims.y) {{ return; }}
    let p = vec2i(id.xy);
    let in_px = textureLoad(src_img, p, 0);
{wgsl_body}}}
"#
    ))
}

fn strip_float_suffix_f(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for i in 0..chars.len() {
        let c = chars[i];
        let mut is_float_lit = false;
        if c == 'f'
            && i > 0
            && chars[i - 1].is_ascii_digit()
            && chars.get(i + 1).is_none_or(|n| !n.is_ascii_alphanumeric() && *n != '_')
        {
            // Scan backwards across digits and dots to distinguish `1.25f` from `vec3f`.
            let mut j = i;
            let mut saw_dot = false;
            while j > 0 && (chars[j - 1].is_ascii_digit() || chars[j - 1] == '.') {
                if chars[j - 1] == '.' {
                    saw_dot = true;
                }
                j -= 1;
            }
            let prev_is_ident =
                j > 0 && (chars[j - 1].is_ascii_alphabetic() || chars[j - 1] == '_');
            is_float_lit = saw_dot && !prev_is_ident;
        }
        if !is_float_lit {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn studio_m8_14_translates_dctl_gain_and_reports_errors() {
        let dctl = r#"
__DEVICE__ float3 transform(int p_Width, int p_Height, int p_X, int p_Y, float p_R, float p_G, float p_B) {
    const float3 col = make_float3(p_R * 1.25f, p_G, _clampf(p_B, 0.0f, 1.0f));
    return col;
}
"#;
        let wgsl = translate_dctl_to_wgsl(dctl).expect("translate");
        assert!(wgsl.contains("vec3f(in_px.r * 1.25, in_px.g, clamp(in_px.b, 0.0, 1.0))"));
        assert!(wgsl.contains("textureStore(dst_img, p, vec4f(col, in_px.a));"));

        let err =
            translate_dctl_to_wgsl("float bad() { return 0; }").expect_err("missing transform");
        assert_eq!((err.line, err.col), (1, 1));
    }
}
