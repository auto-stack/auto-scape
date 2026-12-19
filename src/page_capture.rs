//! Full-Page Long Screenshot, Vector Annotations & Pure-Rust Base64 PNG Validation
//! (PLAN-040, Batch 2D).
//!
//! Zero external crate dependencies.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CaptureMode {
    Viewport,
    FullPage,
    Region {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CaptureAnnotation {
    Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        color: String,
    },
    Highlight {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        color: String,
    },
    Arrow {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        color: String,
    },
    TextNote {
        x: f64,
        y: f64,
        text: String,
        color: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureReceipt {
    pub kernel: String,
    pub path: String,
    pub bytes: usize,
    pub cdp_request_id: Option<u64>,
    pub annotation_count: usize,
}

/// Builds CDP `Page.captureScreenshot` parameters from optional `Page.getLayoutMetrics` result.
pub fn build_cdp_full_page_screenshot_params(
    layout_metrics: Option<&Value>,
    mode: &CaptureMode,
) -> Value {
    match mode {
        CaptureMode::Viewport => json!({
            "format": "png",
            "fromSurface": true,
        }),
        CaptureMode::FullPage => {
            let mut params = json!({
                "format": "png",
                "fromSurface": true,
                "captureBeyondViewport": true,
            });
            if let Some(m) = layout_metrics {
                let sz = m
                    .get("cssContentSize")
                    .or_else(|| m.get("contentSize"))
                    .or_else(|| m.get("result").and_then(|r| r.get("cssContentSize").or_else(|| r.get("contentSize"))));
                if let Some(s) = sz {
                    let w = s.get("width").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let h = s.get("height").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    if w > 0.0 && h > 0.0 {
                        params["clip"] = json!({
                            "x": 0.0,
                            "y": 0.0,
                            "width": w,
                            "height": h,
                            "scale": 1.0,
                        });
                    }
                }
            }
            params
        }
        CaptureMode::Region {
            x,
            y,
            width,
            height,
        } => json!({
            "format": "png",
            "fromSurface": true,
            "captureBeyondViewport": true,
            "clip": {
                "x": x,
                "y": y,
                "width": width,
                "height": height,
                "scale": 1.0,
            }
        }),
    }
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode_base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(B64_TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64_TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .collect();
    if clean.len() % 4 != 0 {
        return Err("invalid base64 length".into());
    }
    let val = |b: u8| -> Result<u8, String> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("invalid base64 byte `{}`", b as char)),
        }
    };
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.chunks_exact(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push(((b & 0x0f) << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push(((c & 0x03) << 6) | d);
            }
        }
    }
    Ok(out)
}

pub fn validate_png_bytes(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < PNG_MAGIC.len() || &bytes[..PNG_MAGIC.len()] != PNG_MAGIC {
        return Err("invalid PNG signature".into());
    }
    Ok(())
}

pub fn save_cdp_png_base64(b64: &str, out_path: &Path) -> Result<usize, String> {
    let bytes = decode_base64(b64)?;
    validate_png_bytes(&bytes)?;
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create capture dir: {e}"))?;
    }
    fs::write(out_path, &bytes).map_err(|e| format!("write png: {e}"))?;
    Ok(bytes.len())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn render_annotations_svg_fragment(annotations: &[CaptureAnnotation]) -> String {
    let mut out = String::new();
    for ann in annotations {
        match ann {
            CaptureAnnotation::Rect {
                x,
                y,
                width,
                height,
                color,
            } => {
                out.push_str(&format!(
                    r##"<rect x="{x}" y="{y}" width="{width}" height="{height}" fill="none" stroke="{}" stroke-width="2.5" rx="4"/>"##,
                    xml_escape(color)
                ));
            }
            CaptureAnnotation::Highlight {
                x,
                y,
                width,
                height,
                color,
            } => {
                out.push_str(&format!(
                    r##"<rect x="{x}" y="{y}" width="{width}" height="{height}" fill="{}" fill-opacity="0.28" stroke="none" rx="2"/>"##,
                    xml_escape(color)
                ));
            }
            CaptureAnnotation::Arrow {
                x1,
                y1,
                x2,
                y2,
                color,
            } => {
                out.push_str(&format!(
                    r##"<line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" stroke="{}" stroke-width="2.5" marker-end="url(#as-arrow)"/>"##,
                    xml_escape(color)
                ));
            }
            CaptureAnnotation::TextNote { x, y, text, color } => {
                out.push_str(&format!(
                    r##"<text x="{x}" y="{y}" fill="{}" font-family="sans-serif" font-size="14" font-weight="600">{}</text>"##,
                    xml_escape(color),
                    xml_escape(text)
                ));
            }
        }
        out.push('\n');
    }
    out
}

/// Renders an XML-safe self-contained SVG full-page capture for native `app://` / `add://` tabs.
pub fn render_annotated_svg(
    title: &str,
    url: &str,
    lines: &[String],
    annotations: &[CaptureAnnotation],
    width: u32,
    height: u32,
) -> String {
    let computed_h = height.max(120 + (lines.len() as u32) * 22);
    let mut body = String::new();
    for (i, line) in lines.iter().enumerate() {
        let y = 96 + (i as u32) * 20;
        body.push_str(&format!(
            r##"<text x="24" y="{y}" fill="#1f2937" font-family="sans-serif" font-size="13">{}</text>"##,
            xml_escape(line)
        ));
        body.push('\n');
    }
    let anns = render_annotations_svg_fragment(annotations);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{computed_h}" viewBox="0 0 {width} {computed_h}">
<defs><marker id="as-arrow" markerWidth="10" markerHeight="7" refX="8" refY="3.5" orient="auto"><polygon points="0 0, 10 3.5, 0 7" fill="#ef4444"/></marker></defs>
<rect width="100%" height="100%" fill="#ffffff"/>
<rect width="100%" height="64" fill="#eef2ff"/>
<text x="24" y="28" fill="#1e1b4b" font-family="sans-serif" font-size="18" font-weight="700">{}</text>
<text x="24" y="50" fill="#4338ca" font-family="monospace" font-size="12">{}</text>
{body}{anns}</svg>"##,
        xml_escape(title),
        xml_escape(url),
    )
}

/// Embeds validated PNG bytes as a `data:image/png;base64,...` layer inside an annotated SVG.
pub fn render_png_with_annotations_svg(
    png_bytes: &[u8],
    width: u32,
    height: u32,
    annotations: &[CaptureAnnotation],
) -> Result<String, String> {
    validate_png_bytes(png_bytes)?;
    let b64 = encode_base64(png_bytes);
    let anns = render_annotations_svg_fragment(annotations);
    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">
<defs><marker id="as-arrow" markerWidth="10" markerHeight="7" refX="8" refY="3.5" orient="auto"><polygon points="0 0, 10 3.5, 0 7" fill="#ef4444"/></marker></defs>
<image href="data:image/png;base64,{b64}" width="{width}" height="{height}"/>
{anns}</svg>"##
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip_and_png_magic_check() {
        let mut fake_png = PNG_MAGIC.to_vec();
        fake_png.extend_from_slice(b"IHDR-data-payload");
        let enc = encode_base64(&fake_png);
        let dec = decode_base64(&enc).unwrap();
        assert_eq!(dec, fake_png);
        assert!(validate_png_bytes(&dec).is_ok());
        assert!(validate_png_bytes(b"not-a-png").is_err());
    }

    #[test]
    fn cdp_full_page_params_and_xml_escape() {
        let metrics = json!({ "cssContentSize": { "width": 1280.0, "height": 4200.0 } });
        let p = build_cdp_full_page_screenshot_params(Some(&metrics), &CaptureMode::FullPage);
        assert_eq!(p["captureBeyondViewport"], true);
        assert_eq!(p["clip"]["height"], 4200.0);

        let svg = render_annotated_svg(
            "Title <script>",
            "app://demo/?a=1&b=2",
            &["Line 1".into()],
            &[CaptureAnnotation::TextNote {
                x: 10.0,
                y: 20.0,
                text: "<b>note</b>".into(),
                color: "#ef4444".into(),
            }],
            800,
            200,
        );
        assert!(!svg.contains("<script>"));
        assert!(svg.contains("&lt;script&gt;"));
        assert!(svg.contains("&lt;b&gt;note&lt;/b&gt;"));
    }
}
