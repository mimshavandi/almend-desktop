//! `DESIGN.md` for an artifact (ADR-0040): a small subset of Google's DESIGN.md format, parsed
//! into a closed structure and compiled into CSS variables for the artifact's frame.
//!
//! Nothing from the file reaches the CSS as text. Every colour is parsed to three bytes and
//! written back as `#rrggbb`; every length is a number we clamp and print; a font is one of
//! three keywords. The prose sections are kept for the model and the person and are never put in
//! CSS.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

/// The whole file, front matter and prose.
pub const MAX_DESIGN_BYTES: usize = 4096;
/// One prose section.
pub const MAX_PROSE_CHARS: usize = 600;
/// The person's overrides, as JSON.
pub const MAX_OVERRIDES_BYTES: usize = 2048;
/// Nesting below the root: `colors` (1), `dark` (2), a token (3).
const MAX_DEPTH: usize = 3;
/// A contrast ratio for text (WCAG AA).
pub const TEXT_CONTRAST: f64 = 4.5;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct DesignError(pub String);

fn err<T>(m: impl Into<String>) -> Result<T, DesignError> {
    Err(DesignError(m.into()))
}

// ---- colour ---------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }
}

fn to_lin(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn from_lin(c: f64) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let e = if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (e * 255.0).round().clamp(0.0, 255.0) as u8
}

fn luminance(c: Rgb) -> f64 {
    0.2126 * to_lin(c.0) + 0.7152 * to_lin(c.1) + 0.0722 * to_lin(c.2)
}

/// WCAG contrast ratio, 1 to 21.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn to_oklab(c: Rgb) -> (f64, f64, f64) {
    let (r, g, b) = (to_lin(c.0), to_lin(c.1), to_lin(c.2));
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    (
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    )
}

fn from_oklab(l: f64, a: f64, b: f64) -> Rgb {
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
    let (l, m, s) = (l_.powi(3), m_.powi(3), s_.powi(3));
    Rgb(
        from_lin(4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s),
        from_lin(-1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s),
        from_lin(-0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s),
    )
}

/// `t` of the way from `a` to `b`, in linear light.
fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let f = |x: u8, y: u8| from_lin(to_lin(x) * (1.0 - t) + to_lin(y) * t);
    Rgb(f(a.0, b.0), f(a.1, b.1), f(a.2, b.2))
}

fn shift_lightness(c: Rgb, dl: f64) -> Rgb {
    let (l, a, b) = to_oklab(c);
    from_oklab((l + dl).clamp(0.0, 1.0), a, b)
}

/// `fg` moved in lightness (down on a light ground, up on a dark one) until it reads on `bg`.
fn readable_on(fg: Rgb, bg: Rgb, min: f64) -> Rgb {
    let dir = if luminance(bg) > 0.4 { -0.02 } else { 0.02 };
    let mut c = fg;
    for _ in 0..60 {
        if contrast(c, bg) >= min {
            return c;
        }
        c = shift_lightness(c, dir);
    }
    c
}

fn black_or_white_on(bg: Rgb) -> Rgb {
    let (w, k) = (Rgb(255, 255, 255), Rgb(0, 0, 0));
    if contrast(w, bg) >= contrast(k, bg) {
        w
    } else {
        k
    }
}

/// `#rgb`, `#rrggbb` or `oklch(L C H)`; nothing else. `oklch` is read as three numbers
/// (L 0 to 1 or a percentage, C 0 to 0.5, H 0 to 360 with an optional `deg`) and never passed on.
pub fn parse_color(s: &str) -> Result<Rgb, DesignError> {
    let t = s.trim();
    if let Some(h) = t.strip_prefix('#') {
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return err(format!("`{t}` is not a colour: use #rrggbb"));
        }
        let d = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
        return match h.len() {
            3 => {
                let n = |i: usize| u8::from_str_radix(&h[i..=i], 16).unwrap_or(0) * 17;
                Ok(Rgb(n(0), n(1), n(2)))
            }
            6 => Ok(Rgb(d(0), d(2), d(4))),
            _ => err(format!("`{t}` is not a colour: use #rrggbb")),
        };
    }
    if let Some(inner) = t.strip_prefix("oklch(").and_then(|r| r.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split_whitespace().collect();
        if parts.len() != 3 {
            return err(format!(
                "`{t}`: oklch takes three numbers, `oklch(62% 0.18 250)`"
            ));
        }
        let num = |p: &str, what: &str| -> Result<f64, DesignError> {
            let (body, pct) = match p.strip_suffix('%') {
                Some(b) => (b, true),
                None => (p.strip_suffix("deg").unwrap_or(p), false),
            };
            if !body
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
            {
                return err(format!("`{t}`: {what} must be a plain number"));
            }
            let v: f64 = body
                .parse()
                .map_err(|_| DesignError(format!("`{t}`: {what} must be a plain number")))?;
            Ok(if pct { v / 100.0 } else { v })
        };
        let l = num(parts[0], "lightness")?;
        let c = num(parts[1], "chroma")?;
        let h = num(parts[2], "hue")?;
        if !(0.0..=1.0).contains(&l) || !(0.0..=0.5).contains(&c) || !(0.0..=360.0).contains(&h) {
            return err(format!(
                "`{t}`: lightness 0 to 100%, chroma 0 to 0.5, hue 0 to 360"
            ));
        }
        let hr = h.to_radians();
        return Ok(from_oklab(l, c * hr.cos(), c * hr.sin()));
    }
    err(format!(
        "`{t}` is not a colour: use #rrggbb (or oklch(62% 0.18 250))"
    ))
}

// ---- the closed structure -------------------------------------------------------------------

/// The ten colour names we read.
pub const COLOR_NAMES: [&str; 10] = [
    "primary",
    "on-primary",
    "background",
    "surface",
    "text",
    "muted",
    "border",
    "danger",
    "success",
    "warning",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Font {
    Sans,
    Serif,
    Mono,
}

impl Font {
    fn parse(s: &str) -> Result<Self, DesignError> {
        match s.trim() {
            "sans" => Ok(Self::Sans),
            "serif" => Ok(Self::Serif),
            "mono" => Ok(Self::Mono),
            o => err(format!("fontFamily `{o}`: use sans, serif or mono")),
        }
    }
    fn stack(self) -> &'static str {
        match self {
            Self::Sans => {
                "-apple-system,BlinkMacSystemFont,\"SF Pro Text\",\"Segoe UI Variable Text\",\"Segoe UI\",system-ui,Ubuntu,\"Noto Sans\",sans-serif"
            }
            Self::Serif => {
                "\"New York\",\"Iowan Old Style\",Charter,Georgia,\"Times New Roman\",serif"
            }
            Self::Mono => {
                "ui-monospace,\"SF Mono\",\"Cascadia Code\",\"JetBrains Mono\",Menlo,Consolas,monospace"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    Default,
    Roomy,
}

impl Density {
    fn parse(s: &str) -> Result<Self, DesignError> {
        match s.trim() {
            "compact" => Ok(Self::Compact),
            "default" => Ok(Self::Default),
            "roomy" => Ok(Self::Roomy),
            o => err(format!("density `{o}`: use compact, default or roomy")),
        }
    }
    /// The spacing unit in tenths of a pixel. `--dn-space-8` is eight units, and it is the
    /// height of a control: 32, 36 and 40 px.
    fn unit_tenths(self) -> u32 {
        match self {
            Self::Compact => 40,
            Self::Default => 45,
            Self::Roomy => 50,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Design {
    pub name: String,
    /// Light (or mode-agnostic) colours the file gave, by name.
    pub light: BTreeMap<String, Rgb>,
    /// The optional `colors.dark` group.
    pub dark: BTreeMap<String, Rgb>,
    pub headline: Font,
    pub body: Font,
    /// Tenths of a pixel for `sm`, `md`, `lg`.
    pub radius: [u32; 3],
    pub density: Density,
    /// An explicit `spacing.unit` in tenths of a pixel, if given.
    pub unit_tenths: Option<u32>,
    pub overview: String,
    pub layout: String,
    pub dos_donts: String,
}

/// The front matter text and the prose after it.
fn split(text: &str) -> Result<(&str, &str), DesignError> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
        .ok_or_else(|| DesignError("DESIGN.md must start with a `---` line".into()))?;
    let mut pos = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Ok((&rest[..pos], &rest[pos + line.len()..]));
        }
        pos += line.len();
    }
    err("the front matter has no closing `---` line")
}

/// Refuse what YAML can hide: anchors, aliases, tags, merge keys, block scalars, single quotes,
/// a quote anywhere but at the start of a value, odd line breaks and document markers. Done on
/// the text before any parser runs, so a 4 KB file cannot expand into a large value. The scan
/// must see the text as the parser will: a double quote opens a quoted string only where YAML
/// would open one (at the start of a value, after `:`, `-`, `[`, `{` or `,`), and the line breaks
/// are only `\n` and `\r\n`. The cost: a plain value with `&`, `*`, `!`, `"` or `'` in it must be
/// put in double quotes.
fn refuse_yaml_tricks(front: &str) -> Result<(), DesignError> {
    if front.contains(['\u{85}', '\u{2028}', '\u{2029}', '\u{FEFF}', '\0']) {
        return err(
            "the front matter holds a line-break or invisible character that YAML reads differently; remove it",
        );
    }
    if front.replace("\r\n", "").contains('\r') {
        return err("a lone carriage return in the front matter; use ordinary line breaks");
    }
    for (i, line) in front.lines().enumerate() {
        let at = |m: &str| DesignError(format!("front matter line {}: {m}", i + 1));
        if line.contains('\t') {
            return Err(at("tabs are not allowed; indent with spaces"));
        }
        if line.starts_with("---") || line.starts_with("...") {
            return Err(at("a document marker inside the front matter"));
        }
        let mut in_quote = false;
        // The last character that was not a space, outside a quote; `None` at the line start.
        let mut last: Option<char> = None;
        let mut prev = ' ';
        for c in line.chars() {
            if in_quote {
                if c == '"' {
                    in_quote = false;
                    last = Some('"');
                }
                prev = c;
                continue;
            }
            match c {
                '"' => {
                    let ok_start = matches!(last, None | Some(':' | '-' | '[' | '{' | ','));
                    let ok_gap = prev == ' ' || matches!(prev, '[' | '{' | ',');
                    if !(ok_start && ok_gap) {
                        return Err(at(
                            "a quote must start a value; put the whole value in double quotes",
                        ));
                    }
                    in_quote = true;
                }
                '\'' => return Err(at("use double quotes, not single quotes")),
                '#' if prev == ' ' => break,
                '&' | '*' | '!' => {
                    return Err(at(
                        "anchors, aliases and tags (`&`, `*`, `!`) are not allowed; put the value in double quotes",
                    ));
                }
                '|' | '>' if prev == ' ' || prev == ':' => {
                    return Err(at("multi-line text blocks are not allowed in the tokens"));
                }
                '<' if line.contains("<<") => return Err(at("merge keys (`<<`) are not allowed")),
                ' ' => {}
                _ => last = Some(c),
            }
            prev = c;
        }
        if in_quote {
            return Err(at("a quoted value must end on the same line"));
        }
    }
    Ok(())
}

fn check_shape(v: &Value, depth: usize) -> Result<(), DesignError> {
    if depth > MAX_DEPTH {
        return err(format!("tokens are nested deeper than {MAX_DEPTH} levels"));
    }
    match v {
        Value::Mapping(m) => {
            for (k, val) in m {
                if !matches!(k, Value::String(_)) {
                    return err("every token name must be text");
                }
                check_shape(val, depth + 1)?;
            }
            Ok(())
        }
        Value::Sequence(s) => {
            for x in s {
                if !matches!(x, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
                    return err("a list may hold only plain values");
                }
            }
            Ok(())
        }
        Value::Tagged(_) => err("YAML tags are not allowed"),
        _ => Ok(()),
    }
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// `4px`, `10px`, `0px`, `4.5px` or a bare number, in tenths of a pixel.
fn px_tenths(v: &Value, what: &str) -> Result<u32, DesignError> {
    let s = scalar(v).ok_or_else(|| DesignError(format!("{what} must be a length like 8px")))?;
    let body = s.trim().strip_suffix("px").unwrap_or(s.trim());
    let n: f64 = body
        .parse()
        .map_err(|_| DesignError(format!("{what} `{s}` must be a length like 8px")))?;
    if !n.is_finite() || !(0.0..=64.0).contains(&n) {
        return err(format!("{what} `{s}` must be between 0 and 64 px"));
    }
    Ok((n * 10.0).round() as u32)
}

fn color_group(
    v: &Value,
    out: &mut BTreeMap<String, Rgb>,
    is_root: bool,
) -> Result<(), DesignError> {
    let Value::Mapping(m) = v else {
        return err("`colors` must be a list of names and values");
    };
    for (k, val) in m {
        let name = k.as_str().unwrap_or_default();
        if is_root && (name == "dark" || name == "light") {
            continue;
        }
        let Some(text) = val.as_str() else {
            if COLOR_NAMES.contains(&name) {
                return err(format!(
                    "colors.{name}: put the colour in double quotes, \"#rrggbb\" (an unquoted # starts a comment)"
                ));
            }
            // Groups other than light and dark are kept in the file and never compiled.
            continue;
        };
        let rgb = parse_color(text).map_err(|e| DesignError(format!("colors.{name}: {}", e.0)))?;
        if COLOR_NAMES.contains(&name) {
            out.insert(name.to_owned(), rgb);
        }
    }
    Ok(())
}

fn prose(body: &str) -> Result<(String, String, String), DesignError> {
    let (mut o, mut l, mut d) = (String::new(), String::new(), String::new());
    let mut cur: Option<&mut String> = None;
    for line in body.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            let h = h.trim().to_lowercase();
            cur = match h.as_str() {
                "overview" => Some(&mut o),
                "layout" | "layout & spacing" => Some(&mut l),
                "do's and don'ts" | "dos and donts" | "do's & don'ts" => Some(&mut d),
                _ => None,
            };
        } else if let Some(s) = cur.as_deref_mut() {
            s.push_str(line);
            s.push('\n');
        }
    }
    let fix = |s: String, what: &str| -> Result<String, DesignError> {
        let s = s.trim().to_owned();
        if s.chars().count() > MAX_PROSE_CHARS {
            return err(format!(
                "`{what}` is longer than {MAX_PROSE_CHARS} characters"
            ));
        }
        Ok(s)
    };
    Ok((
        fix(o, "Overview")?,
        fix(l, "Layout")?,
        fix(d, "Do's and Don'ts")?,
    ))
}

const TOP_KEYS: [&str; 10] = [
    "version",
    "name",
    "description",
    "omitted",
    "colors",
    "typography",
    "rounded",
    "spacing",
    "motion",
    "components",
];

/// Parse a `DESIGN.md`. Errors are written for the model that wrote it.
pub fn parse(text: &str) -> Result<Design, DesignError> {
    if text.len() > MAX_DESIGN_BYTES {
        return err(format!(
            "DESIGN.md is {} bytes; the most is {MAX_DESIGN_BYTES}",
            text.len()
        ));
    }
    let (front, body) = split(text)?;
    refuse_yaml_tricks(front)?;
    let root: Value = serde_yaml_ng::from_str(front)
        .map_err(|e| DesignError(format!("the front matter is not valid YAML: {e}")))?;
    check_shape(&root, 0)?;
    let Value::Mapping(map) = &root else {
        return err("the front matter must be a list of tokens");
    };
    for k in map.keys() {
        let k = k.as_str().unwrap_or_default();
        if !TOP_KEYS.contains(&k) {
            return err(format!(
                "unknown top-level key `{k}`; use name, colors, typography, rounded, spacing"
            ));
        }
    }
    let get = |k: &str| map.get(k);
    let name = get("name").and_then(scalar).unwrap_or_default();
    if name.trim().is_empty() {
        return err("`name` is required");
    }
    if name.chars().count() > 80 {
        return err("`name` is longer than 80 characters");
    }
    let mut light = BTreeMap::new();
    let mut dark = BTreeMap::new();
    if let Some(c) = get("colors") {
        color_group(c, &mut light, true)?;
        if let Some(Value::Mapping(cm)) = Some(c) {
            if let Some(l) = cm.get("light") {
                color_group(l, &mut light, false)?;
            }
            if let Some(d) = cm.get("dark") {
                color_group(d, &mut dark, false)?;
            }
        }
    }
    let font_of = |key: &str| -> Result<Option<Font>, DesignError> {
        let Some(Value::Mapping(t)) = get("typography") else {
            return Ok(None);
        };
        let Some(Value::Mapping(g)) = t.get(key) else {
            return Ok(None);
        };
        g.get("fontFamily")
            .and_then(scalar)
            .map(|s| Font::parse(&s))
            .transpose()
    };
    let headline = font_of("headline")?.unwrap_or(Font::Sans);
    let body_font = font_of("body")?.unwrap_or(Font::Sans);
    let mut radius = [40, 60, 100];
    if let Some(Value::Mapping(r)) = get("rounded") {
        for (i, k) in ["sm", "md", "lg"].iter().enumerate() {
            if let Some(v) = r.get(*k) {
                radius[i] = px_tenths(v, &format!("rounded.{k}"))?;
            }
        }
    }
    let (mut density, mut unit_tenths) = (Density::Default, None);
    if let Some(Value::Mapping(s)) = get("spacing") {
        if let Some(v) = s.get("density") {
            density = Density::parse(&scalar(v).unwrap_or_default())?;
        }
        if let Some(v) = s.get("unit") {
            let u = px_tenths(v, "spacing.unit")?;
            if !(30..=60).contains(&u) {
                return err("spacing.unit must be between 3px and 6px");
            }
            unit_tenths = Some(u);
        }
    }
    let (overview, layout, dos_donts) = prose(body)?;
    Ok(Design {
        name: name.trim().to_owned(),
        light,
        dark,
        headline,
        body: body_font,
        radius,
        density,
        unit_tenths,
        overview,
        layout,
        dos_donts,
    })
}

// ---- the person's overrides -----------------------------------------------------------------

/// What the Design panel saves beside the artifact (ADR-0040 §4). Every field is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<Font>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Font>,
    /// 0 none, 1 small, 2 medium, 3 large.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<Density>,
}

/// Parse and check the saved overrides. Used on write and again on read.
pub fn parse_overrides(json: &str) -> Result<Overrides, DesignError> {
    if json.len() > MAX_OVERRIDES_BYTES {
        return err(format!(
            "overrides are larger than {MAX_OVERRIDES_BYTES} bytes"
        ));
    }
    let o: Overrides = serde_json::from_str(json)
        .map_err(|e| DesignError(format!("the design settings are not valid: {e}")))?;
    if let Some(p) = &o.primary {
        parse_color(p)?;
    }
    if o.corners.is_some_and(|c| c > 3) {
        return err("corners must be 0 to 3");
    }
    Ok(o)
}

impl Design {
    pub fn with_overrides(mut self, o: &Overrides) -> Result<Self, DesignError> {
        if let Some(p) = &o.primary {
            let c = parse_color(p)?;
            self.light.insert("primary".into(), c);
            // The label colour is derived again (the file's was chosen for the old accent), and
            // dark follows the same accent unless the file gave its own.
            self.light.remove("on-primary");
            self.dark.remove("primary");
            self.dark.remove("on-primary");
        }
        if let Some(f) = o.headline {
            self.headline = f;
        }
        if let Some(f) = o.body {
            self.body = f;
        }
        if let Some(c) = o.corners {
            self.radius = match c {
                0 => [0, 0, 0],
                1 => [20, 40, 80],
                2 => [40, 60, 100],
                _ => [60, 120, 160],
            };
        }
        if let Some(d) = o.density {
            self.density = d;
            self.unit_tenths = None;
        }
        Ok(self)
    }
}

// ---- compile --------------------------------------------------------------------------------

/// What the frame is showing the artifact in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
    /// Follow the system: a dark block under `prefers-color-scheme`.
    System,
}

/// The app's own neutrals and signals (`ui/design-tokens/artifact-tokens.css`; a test keeps these
/// equal to it), used for a name the file does not give.
const APP_LIGHT: [(&str, Rgb); 10] = [
    ("primary", Rgb(0x56, 0x58, 0xDD)),
    ("on-primary", Rgb(0xFF, 0xFF, 0xFF)),
    ("background", Rgb(0xFA, 0xFA, 0xFB)),
    ("surface", Rgb(0xFF, 0xFF, 0xFF)),
    ("text", Rgb(0x16, 0x16, 0x1D)),
    ("muted", Rgb(0x4B, 0x4B, 0x58)),
    ("border", Rgb(0xE3, 0xE3, 0xE9)),
    ("danger", Rgb(0xC4, 0x2B, 0x2B)),
    ("success", Rgb(0x17, 0x70, 0x40)),
    ("warning", Rgb(0x97, 0x5A, 0x00)),
];
const APP_DARK: [(&str, Rgb); 10] = [
    ("primary", Rgb(0x5E, 0x61, 0xE6)),
    ("on-primary", Rgb(0xFF, 0xFF, 0xFF)),
    ("background", Rgb(0x11, 0x11, 0x15)),
    ("surface", Rgb(0x18, 0x18, 0x1D)),
    ("text", Rgb(0xED, 0xED, 0xF2)),
    ("muted", Rgb(0xB6, 0xB6, 0xC2)),
    ("border", Rgb(0x2B, 0x2B, 0x34)),
    ("danger", Rgb(0xF4, 0x7A, 0x7A)),
    ("success", Rgb(0x5B, 0xD6, 0x8D)),
    ("warning", Rgb(0xF2, 0xB8, 0x4B)),
];

/// A contrast the compiled colours do not reach.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub mode: &'static str,
    /// For example `text on background`.
    pub pair: String,
    pub ratio: f64,
}

impl Finding {
    pub fn message(&self) -> String {
        format!(
            "{} mode: {} is {:.1}:1, it needs {TEXT_CONTRAST}:1",
            self.mode, self.pair, self.ratio
        )
    }
}

struct Palette {
    c: BTreeMap<&'static str, Rgb>,
}

impl Palette {
    /// The ten given colours (or the app's), and every `--dn-color-*` derived from them.
    fn build(given: &BTreeMap<String, Rgb>, base: &[(&'static str, Rgb); 10], dark: bool) -> Self {
        let g = |k: &str| {
            given
                .get(k)
                .copied()
                .or_else(|| base.iter().find(|(n, _)| *n == k).map(|(_, c)| *c))
                .unwrap_or(Rgb(0, 0, 0))
        };
        let (primary, bg, surface, text, muted, border) = (
            g("primary"),
            g("background"),
            g("surface"),
            g("text"),
            g("muted"),
            g("border"),
        );
        // `on-primary` not given: white or black, whichever reads on the primary.
        let on_primary = given
            .get("on-primary")
            .copied()
            .unwrap_or_else(|| black_or_white_on(primary));
        let hover = {
            let dl = if luminance(on_primary) > luminance(primary) {
                -0.05
            } else {
                0.05
            };
            let h = shift_lightness(primary, dl);
            if contrast(on_primary, h) >= TEXT_CONTRAST {
                h
            } else {
                primary
            }
        };
        let accent_text = readable_on(primary, surface, TEXT_CONTRAST);
        let sunken = mix(bg, text, if dark { 0.10 } else { 0.04 });
        let mut border_strong = mix(border, text, 0.5);
        for _ in 0..10 {
            if contrast(border_strong, surface) >= 3.0 {
                break;
            }
            border_strong = mix(border_strong, text, 0.15);
        }
        let subtle = {
            let s = mix(muted, bg, 0.3);
            if contrast(s, bg) >= TEXT_CONTRAST {
                s
            } else {
                muted
            }
        };
        let (danger, success, warning) = (g("danger"), g("success"), g("warning"));
        let soft = |c: Rgb| mix(surface, c, if dark { 0.18 } else { 0.12 });
        let mut c = BTreeMap::new();
        for (k, v) in [
            ("bg", bg),
            ("surface", surface),
            ("surface-sunken", sunken),
            (
                "surface-raised",
                if dark {
                    mix(surface, text, 0.04)
                } else {
                    surface
                },
            ),
            ("border", border),
            ("border-strong", border_strong),
            ("text", text),
            ("text-muted", muted),
            ("text-subtle", subtle),
            ("text-on-accent", on_primary),
            ("accent", primary),
            ("accent-hover", hover),
            ("accent-soft", soft(primary)),
            ("accent-text", accent_text),
            ("danger", danger),
            ("danger-soft", soft(danger)),
            ("warning", warning),
            ("warning-soft", soft(warning)),
            ("success", success),
            ("success-soft", soft(success)),
            ("focus", accent_text),
            ("code-bg", sunken),
            ("text-on-danger", black_or_white_on(danger)),
        ] {
            c.insert(k, v);
        }
        Self { c }
    }

    fn vars(&self) -> String {
        let mut s = String::new();
        for (k, v) in &self.c {
            let _ = write!(s, "--dn-color-{k}:{};", v.hex());
        }
        s
    }

    fn findings(&self, mode: &'static str) -> Vec<Finding> {
        let p = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let pairs = [
            p("text", "bg"),
            p("text", "surface"),
            p("text-muted", "bg"),
            p("text-on-accent", "accent"),
            p("accent-text", "surface"),
            p("text-on-danger", "danger"),
        ];
        pairs
            .iter()
            .filter_map(|(a, b)| {
                let r = contrast(self.c[a.as_str()], self.c[b.as_str()]);
                (r < TEXT_CONTRAST).then(|| Finding {
                    mode,
                    pair: format!("{a} on {b}"),
                    ratio: r,
                })
            })
            .collect()
    }
}

pub struct Compiled {
    pub css: String,
    pub findings: Vec<Finding>,
}

fn scale_vars(d: &Design) -> String {
    let unit = f64::from(d.unit_tenths.unwrap_or_else(|| d.density.unit_tenths())) / 10.0;
    let mut s = String::new();
    for n in [1u32, 2, 3, 4, 5, 6, 8, 10, 12, 16] {
        let _ = write!(s, "--dn-space-{n}:{}px;", trim(unit * f64::from(n)));
    }
    let [sm, md, lg] = d.radius.map(|t| f64::from(t) / 10.0);
    let _ = write!(
        s,
        "--dn-radius-sm:{}px;--dn-radius-md:{}px;--dn-radius-lg:{}px;--dn-radius-xl:{}px;",
        trim(sm),
        trim(md),
        trim(lg),
        trim(lg * 1.4)
    );
    let _ = write!(s, "--dn-font-sans:{};", d.body.stack());
    s
}

fn trim(x: f64) -> String {
    let t = format!("{x:.1}");
    t.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The CSS for an artifact's frame (the `dn-design` style). Colours that do not reach 4.5:1 are
/// reported, never changed behind the writer's back.
pub fn compile(d: &Design, mode: Mode) -> Compiled {
    let light = Palette::build(&d.light, &APP_LIGHT, false);
    // Dark: the app's dark neutrals and signals, the file's own accent (from the light set),
    // and whatever the file's `dark` group says on top.
    let mut dark_given: BTreeMap<String, Rgb> = d
        .light
        .iter()
        .filter(|(k, _)| matches!(k.as_str(), "primary" | "on-primary"))
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    dark_given.extend(d.dark.iter().map(|(k, v)| (k.clone(), *v)));
    let dark = Palette::build(&dark_given, &APP_DARK, true);
    let mut findings = Vec::new();
    let mut css = String::new();
    let shared = scale_vars(d);
    let aliases = "--background:var(--dn-color-bg);--foreground:var(--dn-color-text);\
--card:var(--dn-color-surface);--card-foreground:var(--dn-color-text);\
--popover:var(--dn-color-surface-raised);--popover-foreground:var(--dn-color-text);\
--primary:var(--dn-color-accent);--primary-foreground:var(--dn-color-text-on-accent);\
--secondary:var(--dn-color-accent-soft);--secondary-foreground:var(--dn-color-accent-text);\
--muted:var(--dn-color-surface-sunken);--muted-foreground:var(--dn-color-text-muted);\
--accent:var(--dn-color-accent-soft);--accent-foreground:var(--dn-color-accent-text);\
--destructive:var(--dn-color-danger);--destructive-foreground:var(--dn-color-text-on-danger);\
--border:var(--dn-color-border);--input:var(--dn-color-border-strong);--ring:var(--dn-color-focus);\
--radius:var(--dn-radius-md);";
    match mode {
        Mode::Light => {
            findings.extend(light.findings("light"));
            let _ = write!(css, ":root{{{}{shared}{aliases}}}", light.vars());
        }
        Mode::Dark => {
            findings.extend(dark.findings("dark"));
            let _ = write!(css, ":root{{{}{shared}{aliases}}}", dark.vars());
        }
        Mode::System => {
            findings.extend(light.findings("light"));
            findings.extend(dark.findings("dark"));
            let _ = write!(
                css,
                ":root{{{}{shared}{aliases}}}@media (prefers-color-scheme:dark){{:root{{{}}}}}",
                light.vars(),
                dark.vars()
            );
        }
    }
    if d.headline != Font::Sans {
        let _ = write!(
            css,
            ":where(h1,h2,h3,h4,h5,h6){{font-family:{}}}",
            d.headline.stack()
        );
    }
    Compiled { css, findings }
}

/// The contrast failures that make a design unusable, which a write refuses: text on the page,
/// the label on the primary button, and muted text. Both modes.
pub fn required_findings(d: &Design) -> Vec<Finding> {
    compile(d, Mode::System)
        .findings
        .into_iter()
        .filter(|f| {
            f.pair == "text on bg"
                || f.pair == "text on surface"
                || f.pair == "text-on-accent on accent"
                || f.pair == "text-muted on bg"
        })
        .collect()
}

// ---- presets --------------------------------------------------------------------------------

pub const PRESET_NAMES: [&str; 4] = ["calm", "warm", "forest", "graphite"];

/// A preset's `DESIGN.md`, by name.
pub fn preset(name: &str) -> Option<&'static str> {
    Some(match name {
        "calm" => CALM,
        "warm" => WARM,
        "forest" => FOREST,
        "graphite" => GRAPHITE,
        _ => return None,
    })
}

const CALM: &str = "---\nversion: alpha\nname: Calm\ncolors:\n  primary: \"#5658DD\"\n  on-primary: \"#FFFFFF\"\ntypography:\n  headline: { fontFamily: sans }\n  body: { fontFamily: sans }\nrounded: { sm: 4px, md: 6px, lg: 10px }\nspacing: { density: default }\n---\n## Overview\nThe app's own look: neutral surfaces, one indigo action colour.\n";
const WARM: &str = "---\nversion: alpha\nname: Warm\ncolors:\n  primary: \"#A8501C\"\n  on-primary: \"#FFFFFF\"\n  background: \"#FBF8F4\"\n  surface: \"#FFFFFF\"\n  text: \"#2A2118\"\n  muted: \"#6B5B4B\"\n  border: \"#E6DCCF\"\ntypography:\n  headline: { fontFamily: serif }\n  body: { fontFamily: sans }\nrounded: { sm: 6px, md: 12px, lg: 16px }\nspacing: { density: roomy }\n---\n## Overview\nWarm paper and one terracotta action colour, for plans, recipes and journals.\n";
const FOREST: &str = "---\nversion: alpha\nname: Forest\ncolors:\n  primary: \"#1F7A4D\"\n  on-primary: \"#FFFFFF\"\n  background: \"#F6FAF7\"\n  surface: \"#FFFFFF\"\ntypography:\n  headline: { fontFamily: sans }\n  body: { fontFamily: sans }\nrounded: { sm: 4px, md: 6px, lg: 10px }\nspacing: { density: default }\n---\n## Overview\nCool greens on a pale ground, for trackers, habits and budgets.\n";
const GRAPHITE: &str = "---\nversion: alpha\nname: Graphite\ncolors:\n  primary: \"#3A3A46\"\n  on-primary: \"#FFFFFF\"\ntypography:\n  headline: { fontFamily: mono }\n  body: { fontFamily: sans }\nrounded: { sm: 0px, md: 0px, lg: 0px }\nspacing: { density: compact }\n---\n## Overview\nGraphite and square corners, tight spacing, for tools and data.\n";

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "---\nversion: alpha\nname: Trip budget\ncolors:\n  primary: \"#A8501C\"\nrounded: { md: 10px }\nspacing: { unit: 5px, density: roomy }\ntypography:\n  headline: { fontFamily: serif }\n---\n## Overview\nWarm.\n";

    fn token_css() -> String {
        std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../ui/design-tokens/artifact-tokens.css"
        ))
        .expect("artifact-tokens.css")
    }

    #[test]
    fn colours_parse_and_are_written_back_as_hex() {
        assert_eq!(parse_color("#abc").unwrap().hex(), "#AABBCC");
        assert_eq!(parse_color(" #A8501C ").unwrap(), Rgb(0xA8, 0x50, 0x1C));
        let o = parse_color("oklch(62% 0.18 250)").unwrap();
        assert!(o.2 > o.0, "a blue: {o:?}");
        for bad in [
            "red",
            "#12",
            "#gggggg",
            "rgb(1,2,3)",
            "oklch(0.5 0.1 200); } body{display:none",
            "oklch(0.5 0.1 200 / 0.5)",
            "oklch(0.5 0.1 url(x))",
            "oklch(1.5 0.1 200)",
            "oklch(50% 0.9 200)",
            "var(--x)",
            "#fff;}",
        ] {
            assert!(parse_color(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_design_parses_into_the_closed_structure() {
        let d = parse(SAMPLE).unwrap();
        assert_eq!(d.name, "Trip budget");
        assert_eq!(d.light["primary"], Rgb(0xA8, 0x50, 0x1C));
        assert_eq!(d.headline, Font::Serif);
        assert_eq!(d.radius[1], 100);
        assert_eq!(d.density, Density::Roomy);
        assert_eq!(d.unit_tenths, Some(50));
        assert_eq!(d.overview, "Warm.");
    }

    #[test]
    fn what_yaml_can_hide_is_refused() {
        let wrap = |front: &str| format!("---\nname: X\n{front}\n---\n");
        for (what, front) in [
            ("an anchor", "colors:\n  primary: &a \"#fff\""),
            ("an alias", "colors:\n  primary: *a"),
            ("a tag", "colors:\n  primary: !!str \"#fff\""),
            ("a merge key", "colors:\n  <<: {primary: \"#fff\"}"),
            ("a flow alias", "colors: {primary: *a}"),
            ("a block scalar", "spacing:\n  density: |\n    roomy"),
            ("a tab", "colors:\n\tprimary: \"#fff\""),
            ("an open quote", "colors:\n  primary: \"#fff"),
            ("too deep", "colors:\n  a:\n    b:\n      c: \"#fff\""),
            ("an unknown key", "evil: 1"),
            (
                "a bad font",
                "typography:\n  headline: { fontFamily: Comic }",
            ),
            ("a bad unit", "spacing: { unit: 40px }"),
        ] {
            assert!(parse(&wrap(front)).is_err(), "{what}");
        }
        // The review's inputs: quote parity, line breaks other than \n, document markers.
        for (what, front) in [
            ("quote parity", "colors: [it's, &x y, 'z', *x, 'q', w's]"),
            (
                "a quote inside a plain value",
                "colors: [a \"s, &x y, z\" , *x]",
            ),
            ("a quote after a word", "colors: [a-\"x, &y z\", *y]"),
            ("a lone CR", "name: x #c\r&a [1]"),
            ("a NEL", "name: x #c\u{85}&a [1]"),
            ("a line separator", "name: x #c\u{2028}&a [1]"),
            ("a bom", "\u{FEFF}name: x"),
            ("a document marker", "name: x\n--- #c\ncolors: {}"),
            ("an end marker", "name: x\n...\n"),
            ("single quotes", "name: 'x'"),
        ] {
            assert!(parse(&wrap(front)).is_err(), "{what}");
        }
        // An unquoted colour is a comment to YAML: say so, don't drop it.
        let e = parse(&wrap("colors:\n  primary: #A8501C")).unwrap_err();
        assert!(e.0.contains("double quotes"), "{e}");
        assert!(parse(&wrap("colors:\n  primary: 123")).is_err());
        // A quoted value may hold the characters.
        assert!(parse("---\nname: \"R&D *1* !x\"\n---\n").is_ok());
        // A comment may too.
        assert!(parse("---\nname: X # &a *b !c\n---\n").is_ok());
    }

    #[test]
    fn size_and_prose_limits_hold() {
        let big = format!(
            "---\nname: X\n---\n## Overview\n{}",
            "a".repeat(MAX_DESIGN_BYTES)
        );
        assert!(parse(&big).unwrap_err().0.contains("bytes"));
        let long = format!(
            "---\nname: X\n---\n## Layout\n{}\n",
            "a".repeat(MAX_PROSE_CHARS + 1)
        );
        assert!(parse(&long).unwrap_err().0.contains("Layout"));
        assert!(parse("name: X").is_err());
        assert!(parse("---\nname: X\n").is_err());
        assert!(parse("---\n---\n").is_err(), "name is required");
        // A second document in the front matter is not a mapping the parser accepts.
        assert!(parse("---\nname: X\n---\nbody\n---\nname: Y\n").is_ok());
    }

    #[test]
    fn the_compiled_css_has_only_our_text() {
        let d = parse(SAMPLE).unwrap();
        let c = compile(&d, Mode::System);
        assert!(c.css.starts_with(":root{"));
        assert!(c.css.contains("--dn-color-accent:#A8501C;"));
        assert!(c.css.contains("--dn-radius-md:10px;"));
        assert!(c.css.contains("--dn-space-8:40px;"), "roomy: 40px controls");
        assert!(c.css.contains("prefers-color-scheme:dark"));
        assert!(c.css.contains("--primary:var(--dn-color-accent)"));
        assert!(
            c.css
                .contains(":where(h1,h2,h3,h4,h5,h6){font-family:\"New York\"")
        );
        for bad in [
            "url(",
            "@import",
            "expression",
            "javascript",
            "<",
            "!important",
        ] {
            assert!(!c.css.contains(bad), "{bad}");
        }
        assert!(c.findings.is_empty(), "{:?}", c.findings);
        // Names are the allowlisted ones.
        let allow = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../ui/design-tokens/artifact-tokens.allowlist"
        ))
        .unwrap();
        for part in c.css.split("--dn-").skip(1) {
            let name = format!("--dn-{}", part.split(':').next().unwrap());
            if name.contains('(') || name.contains(')') {
                continue;
            }
            assert!(
                allow.lines().any(|l| l.trim() == name),
                "{name} is not allowlisted"
            );
        }
    }

    #[test]
    fn density_sets_the_control_height() {
        let h = |dens: &str| {
            let d = parse(&format!(
                "---\nname: X\nspacing: {{ density: {dens} }}\n---\n"
            ))
            .unwrap();
            compile(&d, Mode::Light).css
        };
        assert!(h("compact").contains("--dn-space-8:32px;"));
        assert!(h("default").contains("--dn-space-8:36px;"));
        assert!(h("roomy").contains("--dn-space-8:40px;"));
    }

    #[test]
    fn the_app_constants_equal_the_starter_tokens() {
        let css = token_css();
        let light = css
            .split("@media (prefers-color-scheme:dark)")
            .next()
            .unwrap();
        let dark = css
            .split("@media (prefers-color-scheme:dark)")
            .nth(1)
            .unwrap();
        let find = |block: &str, name: &str| -> String {
            let key = format!("--dn-color-{name}:");
            let i = block.find(&key).unwrap_or_else(|| panic!("{name}"));
            block[i + key.len()..]
                .split(';')
                .next()
                .unwrap()
                .to_uppercase()
        };
        fn map(n: &str) -> &str {
            match n {
                "background" => "bg",
                "muted" => "text-muted",
                "primary" => "accent",
                "on-primary" => "text-on-accent",
                o => o,
            }
        }
        for (block, table) in [(light, &APP_LIGHT), (dark, &APP_DARK)] {
            for (n, c) in table {
                if *n == "on-primary" {
                    continue;
                }
                assert_eq!(find(block, map(n)), c.hex(), "{n}");
            }
        }
    }

    #[test]
    fn the_four_presets_parse_and_read() {
        for name in PRESET_NAMES {
            let d = parse(preset(name).unwrap()).unwrap();
            let c = compile(&d, Mode::System);
            assert!(c.findings.is_empty(), "{name}: {:?}", c.findings);
            assert!(required_findings(&d).is_empty(), "{name}");
        }
        assert!(preset("nope").is_none());
    }

    #[test]
    fn a_design_that_cannot_be_read_is_reported_not_repaired() {
        let d = parse(
            "---\nname: X\ncolors:\n  primary: \"#FFFF00\"\n  on-primary: \"#FFFFFF\"\n  text: \"#CCCCCC\"\n---\n",
        )
        .unwrap();
        let f = required_findings(&d);
        assert!(
            f.iter().any(|f| f.pair == "text-on-accent on accent"),
            "{f:?}"
        );
        assert!(f.iter().any(|f| f.pair == "text on bg"), "{f:?}");
        assert!(f[0].message().contains("needs 4.5:1"));
    }

    #[test]
    fn a_new_accent_gets_its_own_label_colour_in_both_modes() {
        let d = parse("---\nname: X\ncolors:\n  primary: \"#5658DD\"\n  on-primary: \"#FFFFFF\"\n  dark:\n    background: \"#101010\"\n---\n").unwrap();
        let o = parse_overrides(r##"{"primary":"#FFFF00"}"##).unwrap();
        let d = d.with_overrides(&o).unwrap();
        let c = compile(&d, Mode::System);
        assert!(c.findings.is_empty(), "{:?}", c.findings);
        assert!(
            c.css.contains("--dn-color-text-on-accent:#000000;"),
            "dark label on yellow"
        );
        // Dark keeps the chosen accent although the file has a partial `dark` group.
        let dark = c.css.split("prefers-color-scheme:dark").nth(1).unwrap();
        assert!(dark.contains("--dn-color-accent:#FFFF00;"), "{dark}");
        assert!(dark.contains("--dn-color-bg:#101010;"));
    }

    #[test]
    fn a_half_pixel_radius_is_kept() {
        let d = parse("---\nname: X\nrounded: { md: 4.5px }\n---\n").unwrap();
        assert!(
            compile(&d, Mode::Light)
                .css
                .contains("--dn-radius-md:4.5px;")
        );
    }

    #[test]
    fn overrides_are_checked_and_applied() {
        let d = parse(SAMPLE).unwrap();
        let o = parse_overrides(
            r##"{"primary":"#1F7A4D","corners":0,"density":"compact","headline":"sans"}"##,
        )
        .unwrap();
        let d = d.with_overrides(&o).unwrap();
        let css = compile(&d, Mode::Light).css;
        assert!(css.contains("--dn-color-accent:#1F7A4D;"));
        assert!(css.contains("--dn-radius-md:0px;"));
        assert!(css.contains("--dn-space-8:32px;"));
        assert!(!css.contains(":where(h1"));
        for bad in [
            r#"{"primary":"red"}"#,
            r#"{"corners":9}"#,
            r#"{"density":"huge"}"#,
            r#"{"extra":1}"#,
            "not json",
        ] {
            assert!(parse_overrides(bad).is_err(), "{bad}");
        }
        let big = format!(r#"{{"primary":"{}"}}"#, "a".repeat(MAX_OVERRIDES_BYTES));
        assert!(parse_overrides(&big).is_err());
    }
}
