//! The numbers a text states with a unit: sizes, speeds, percentages, versions and amounts of
//! money, in the seven languages of the landing site (ADR-0029 §2). A bare number ("3 steps")
//! says nothing about the computer or our models and is not a fact here.

use crate::Kind;
use crate::fold::fold;
use std::sync::LazyLock;

/// One stated fact, in a form two texts can be compared by.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Fact {
    pub kind: Kind,
    /// The number, with separators and trailing zeros normalised ("1.024 MB" and "1,024 MB"
    /// differ; "8.0" and "8" do not).
    pub value: String,
    /// What it counts, one name for every language ("gb" for GB, Go, جیگابایت, گیگابایت).
    pub unit: &'static str,
}

impl Fact {
    #[cfg(test)]
    pub(crate) fn describe(&self) -> String {
        format!("{} {}", self.value, self.unit)
    }
}

/// Unit words, as written (the table is folded once, below). A space matches any run of
/// spaces. Several spellings of one unit share an id.
const UNITS: &[(&str, &str)] = &[
    // Sizes. French writes octets (Go, Mo), the others bytes.
    ("gb", "gb"),
    ("gigabyte", "gb"),
    ("gigabytes", "gb"),
    ("gigaoctet", "gb"),
    ("gigaoctets", "gb"),
    ("جيجابايت", "gb"),
    ("جيجا بايت", "gb"),
    ("جيجا", "gb"),
    ("غيغابايت", "gb"),
    ("غيغا بايت", "gb"),
    ("غيغا", "gb"),
    ("گیگابایت", "gb"),
    ("گیگا بایت", "gb"),
    ("گیگ", "gb"),
    ("mb", "mb"),
    ("megabyte", "mb"),
    ("megabytes", "mb"),
    ("megaoctet", "mb"),
    ("megaoctets", "mb"),
    ("ميجابايت", "mb"),
    ("ميجا بايت", "mb"),
    ("ميجا", "mb"),
    ("ميغابايت", "mb"),
    ("ميغا بايت", "mb"),
    ("ميغا", "mb"),
    ("مگابایت", "mb"),
    ("مگا بایت", "mb"),
    ("مگ", "mb"),
    ("kb", "kb"),
    ("kilobyte", "kb"),
    ("kilobytes", "kb"),
    ("kilooctet", "kb"),
    ("kilooctets", "kb"),
    ("كيلوبايت", "kb"),
    ("كيلو بايت", "kb"),
    ("کیلوبایت", "kb"),
    ("کیلو بایت", "kb"),
    ("tb", "tb"),
    ("terabyte", "tb"),
    ("terabytes", "tb"),
    ("teraoctet", "tb"),
    ("teraoctets", "tb"),
    ("تيرابايت", "tb"),
    ("ترابايت", "tb"),
    ("تیرابایت", "tb"),
    ("ترابایت", "tb"),
    ("gib", "gib"),
    ("mib", "mib"),
    ("kib", "kib"),
    ("tib", "tib"),
    // Speed.
    ("tokens per second", "tokens/s"),
    ("tokens/second", "tokens/s"),
    ("tokens/sec", "tokens/s"),
    ("tokens/s", "tokens/s"),
    ("token/s", "tokens/s"),
    ("tok/s", "tokens/s"),
    ("t/s", "tokens/s"),
    ("tps", "tokens/s"),
    ("tokens pro sekunde", "tokens/s"),
    ("token pro sekunde", "tokens/s"),
    ("tokens/sekunde", "tokens/s"),
    ("tokens par seconde", "tokens/s"),
    ("token par seconde", "tokens/s"),
    ("tokens/seconde", "tokens/s"),
    ("tokens por segundo", "tokens/s"),
    ("token por segundo", "tokens/s"),
    ("tokens/segundo", "tokens/s"),
    ("tokens al secondo", "tokens/s"),
    ("token al secondo", "tokens/s"),
    ("tokens/secondo", "tokens/s"),
    ("توكن في الثانية", "tokens/s"),
    ("توكن/الثانية", "tokens/s"),
    ("رمز في الثانية", "tokens/s"),
    ("توکن در ثانیه", "tokens/s"),
    ("توکن بر ثانیه", "tokens/s"),
    ("توکن/ثانیه", "tokens/s"),
    // A count of tokens (a context length).
    ("tokens", "tokens"),
    ("token", "tokens"),
    ("jetons", "tokens"),
    ("jeton", "tokens"),
    ("توكن", "tokens"),
    // Percent. The sign itself is "%" after folding.
    ("%", "%"),
    ("percent", "%"),
    ("prozent", "%"),
    ("pour cent", "%"),
    ("por ciento", "%"),
    ("per cento", "%"),
    ("percento", "%"),
    ("درصد", "%"),
    ("في المئة", "%"),
    ("بالمئة", "%"),
    ("في المائة", "%"),
    ("بالمائة", "%"),
];

/// French octet units: the capital first letter tells them from the words "go" and "to".
const UNITS_EXACT_CASE: &[(&str, &str)] = &[("Go", "gb"), ("Mo", "mb"), ("Ko", "kb"), ("To", "tb")];

/// Currency words and signs, before or after the amount.
const CURRENCIES: &[(&str, &str)] = &[
    ("$", "usd"),
    ("us$", "usd"),
    ("usd", "usd"),
    ("dollar", "usd"),
    ("dollars", "usd"),
    ("dollaro", "usd"),
    ("dollari", "usd"),
    ("dólar", "usd"),
    ("dólares", "usd"),
    ("دولار", "usd"),
    ("دلار", "usd"),
    ("€", "eur"),
    ("eur", "eur"),
    ("euro", "eur"),
    ("euros", "eur"),
    ("يورو", "eur"),
    ("یورو", "eur"),
    ("£", "gbp"),
    ("gbp", "gbp"),
    ("pound", "gbp"),
    ("pounds", "gbp"),
    ("chf", "chf"),
    ("¥", "jpy"),
    ("jpy", "jpy"),
    ("yen", "jpy"),
    ("₹", "inr"),
    ("inr", "inr"),
    ("rupee", "inr"),
    ("rupees", "inr"),
    ("﷼", "rial"),
    ("ريال", "rial"),
    ("ریال", "rial"),
    ("تومان", "toman"),
    ("toman", "toman"),
];

/// Words that say a number is a version.
const VERSION_WORDS: &[&str] = &[
    "version",
    "versión",
    "versione",
    "ver",
    "ver.",
    "اصدار",
    "الاصدار",
    "نسخه",
];

struct Form {
    chars: Vec<char>,
    id: &'static str,
    exact_case: bool,
}

fn forms(raw: &[(&str, &'static str)], exact_case: bool) -> Vec<Form> {
    raw.iter()
        .map(|(text, id)| Form {
            chars: fold(text),
            id,
            exact_case,
        })
        .collect()
}

static UNIT_FORMS: LazyLock<Vec<Form>> = LazyLock::new(|| {
    let mut v = forms(UNITS, false);
    v.extend(forms(UNITS_EXACT_CASE, true));
    v
});
static CURRENCY_FORMS: LazyLock<Vec<Form>> = LazyLock::new(|| forms(CURRENCIES, false));

fn is_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\u{00A0}' | '\u{202F}' | '\u{2009}' | '\u{200C}'
    )
}

fn is_group_space(c: char) -> bool {
    matches!(c, '\u{00A0}' | '\u{202F}' | '\u{2009}')
}

fn same(a: char, b: char, exact: bool) -> bool {
    if exact {
        a == b
    } else {
        a.eq_ignore_ascii_case(&b)
    }
}

/// How many characters of `cs` from `at` the form covers, if it is there as a whole word.
fn match_at(cs: &[char], at: usize, form: &Form) -> Option<usize> {
    let mut p = at;
    for &fc in &form.chars {
        if fc == ' ' {
            if !cs.get(p).copied().is_some_and(is_space) {
                return None;
            }
            while cs.get(p).copied().is_some_and(is_space) {
                p += 1;
            }
        } else {
            if !same(*cs.get(p)?, fc, form.exact_case) {
                return None;
            }
            p += 1;
        }
    }
    let last = *form.chars.last()?;
    let blocked = cs.get(p).is_some_and(|n| {
        if last.is_ascii_alphanumeric() {
            n.is_ascii_alphanumeric()
        } else {
            last.is_alphabetic() && n.is_alphabetic()
        }
    });
    (!blocked).then_some(p - at)
}

/// The longest form of `table` at `at`.
fn longest(cs: &[char], at: usize, table: &[Form]) -> Option<&'static str> {
    table
        .iter()
        .filter_map(|f| match_at(cs, at, f).map(|len| (len, f.id)))
        .max_by_key(|(len, _)| *len)
        .map(|(_, id)| id)
}

/// A currency written right before the amount that ends at `end` (spaces skipped).
fn currency_before(cs: &[char], end: usize) -> Option<&'static str> {
    let mut e = end;
    while e > 0 && is_space(cs[e - 1]) {
        e -= 1;
    }
    CURRENCY_FORMS
        .iter()
        .filter_map(|f| {
            let len = f.chars.len();
            let start = e.checked_sub(len)?;
            if !cs[start..e]
                .iter()
                .zip(&f.chars)
                .all(|(a, b)| same(*a, *b, false))
            {
                return None;
            }
            let first = f.chars[0];
            let glued = start > 0
                && if first.is_ascii_alphanumeric() {
                    cs[start - 1].is_ascii_alphanumeric()
                } else {
                    first.is_alphabetic() && cs[start - 1].is_alphabetic()
                };
            (!glued).then_some((len, f.id))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(_, id)| id)
}

fn is_version_word(cs: &[char], start: usize) -> bool {
    // "v2.1": a v glued to the number.
    if start > 0 && matches!(cs[start - 1], 'v' | 'V') {
        return true;
    }
    let mut end = start;
    while end > 0 && is_space(cs[end - 1]) {
        end -= 1;
    }
    if end == start {
        return false;
    }
    let mut p = end;
    while p > 0 && (cs[p - 1].is_alphabetic() || cs[p - 1] == '.') {
        p -= 1;
    }
    let word: String = cs[p..end].iter().collect::<String>().to_lowercase();
    VERSION_WORDS.contains(&word.as_str())
}

/// A number as written: its digits, its separators, and where it ends.
struct Num {
    start: usize,
    end: usize,
    value: String,
    /// "4.1.2" for a number that may be a version (only dots between its digit groups).
    dotted: Option<String>,
}

fn three_digits_then_other(cs: &[char], at: usize) -> bool {
    (0..3).all(|k| cs.get(at + k).is_some_and(char::is_ascii_digit))
        && !cs.get(at + 3).is_some_and(char::is_ascii_digit)
}

fn read_number(cs: &[char], start: usize) -> Num {
    let mut groups: Vec<String> = vec![];
    let mut seps: Vec<char> = vec![];
    let mut p = start;
    loop {
        let from = p;
        while cs.get(p).is_some_and(char::is_ascii_digit) {
            p += 1;
        }
        groups.push(cs[from..p].iter().collect());
        match cs.get(p).copied() {
            Some(c @ ('.' | ',')) if cs.get(p + 1).is_some_and(char::is_ascii_digit) => {
                seps.push(c);
                p += 1;
            }
            Some(c) if is_group_space(c) && three_digits_then_other(cs, p + 1) => {
                seps.push(' ');
                p += 1;
            }
            _ => break,
        }
    }
    let dotted = seps.iter().all(|s| *s == '.').then(|| groups.join("."));
    Num {
        start,
        end: p,
        value: canonical(&groups, &seps),
        dotted,
    }
}

fn trim_zeros(int: &str, frac: &str) -> String {
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        int.to_string()
    } else {
        format!("{int}.{frac}")
    }
}

/// One spelling for "1,024", "1.024", "1 024" (thousands) and "1.5", "1,5" (decimals).
/// Anything it can't read one way stays as written, so it matches only itself.
fn canonical(groups: &[String], seps: &[char]) -> String {
    let as_written = || groups.join(".");
    let thousands = |gs: &[String]| gs.iter().all(|g| g.len() == 3);
    let lead_ok = |g: &str| (1..=3).contains(&g.len()) && !g.starts_with('0');
    match seps {
        [] => trim_zeros(&groups[0], ""),
        [' '] => groups.concat(),
        [_] => {
            if groups[1].len() == 3 && lead_ok(&groups[0]) {
                groups.concat()
            } else {
                trim_zeros(&groups[0], &groups[1])
            }
        }
        _ if seps.iter().all(|s| *s == seps[0]) => {
            if thousands(&groups[1..]) && lead_ok(&groups[0]) {
                groups.concat()
            } else {
                as_written()
            }
        }
        _ => {
            // Mixed: the last separator is the decimal one, the earlier ones group thousands.
            let n = groups.len();
            let last = seps[n - 2];
            if matches!(last, '.' | ',')
                && seps[..n - 2].iter().all(|s| *s != last)
                && thousands(&groups[1..n - 1])
                && lead_ok(&groups[0])
            {
                trim_zeros(&groups[..n - 1].concat(), &groups[n - 1])
            } else {
                as_written()
            }
        }
    }
}

/// What a number stands for, from the words around it.
fn tag(cs: &[char], n: &Num) -> Option<(Kind, &'static str)> {
    if n.dotted.is_some() && is_version_word(cs, n.start) {
        return Some((Kind::Version, "version"));
    }
    if let Some(c) = currency_before(cs, n.start) {
        return Some((Kind::Money, c));
    }
    let mut p = n.end;
    while cs.get(p).copied().is_some_and(is_space) {
        p += 1;
    }
    if let Some(c) = longest(cs, p, &CURRENCY_FORMS) {
        return Some((Kind::Money, c));
    }
    if let Some(u) = longest(cs, p, &UNIT_FORMS) {
        return Some((Kind::Number, u));
    }
    // "350M", "7B", "4k": a letter glued to the number.
    if p == n.end {
        let glued = match cs.get(p)? {
            'b' | 'B' => "b",
            'm' | 'M' => "m",
            'k' | 'K' => "k",
            _ => return None,
        };
        if !cs.get(p + 1).is_some_and(char::is_ascii_alphanumeric) {
            return Some((Kind::Number, glued));
        }
    }
    None
}

/// The word that joins the two ends of a range ("8-16 GB", "de 8 a 16 GB", "von 8 bis 16").
fn is_range_join(between: &[char]) -> bool {
    let text: String = between.iter().collect::<String>().trim().to_lowercase();
    matches!(
        text.as_str(),
        "-" | "–" | "—" | "~" | "to" | "bis" | "à" | "a" | "e" | "تا" | "الی"
    )
}

/// Every fact `cs` (already folded) states, with where it starts.
pub(crate) fn facts(cs: &[char]) -> Vec<(Fact, usize)> {
    let mut found: Vec<(Num, Option<(Kind, &'static str)>)> = vec![];
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        let after_v = i > 0
            && matches!(cs[i - 1], 'v' | 'V')
            && (i < 2 || !cs[i - 2].is_ascii_alphanumeric());
        if c.is_ascii_digit() && (i == 0 || !cs[i - 1].is_ascii_alphanumeric() || after_v) {
            let n = read_number(cs, i);
            i = n.end;
            let t = tag(cs, &n);
            found.push((n, t));
        } else if c.is_ascii_alphabetic() && (i == 0 || !cs[i - 1].is_ascii_alphanumeric()) {
            if matches!(c, 'v' | 'V') && cs.get(i + 1).is_some_and(char::is_ascii_digit) {
                i += 1;
                continue;
            }
            // A name or a code such as "Qwen2.5" or "Q4_K_M": its digits are not numbers.
            i += 1;
            while i < cs.len()
                && (cs[i].is_ascii_alphanumeric()
                    || (matches!(cs[i], '.' | '_')
                        && cs.get(i + 1).is_some_and(char::is_ascii_alphanumeric)))
            {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    // "8-16 GB": the first number takes the unit of the last.
    for k in (0..found.len().saturating_sub(1)).rev() {
        if found[k].1.is_none() && found[k + 1].1.is_some() {
            let between = &cs[found[k].0.end..found[k + 1].0.start];
            // "granite-4.0-350m" is a name, not the range 4.0 to 350M.
            let in_a_name = found[k].0.start > 0 && cs[found[k].0.start - 1] == '-';
            if !in_a_name && is_range_join(between) {
                found[k].1 = found[k + 1].1;
            }
        }
    }
    found
        .into_iter()
        .filter_map(|(n, t)| {
            let (kind, unit) = t?;
            let at = n.start;
            let value = if kind == Kind::Version {
                n.dotted.unwrap_or(n.value)
            } else {
                n.value
            };
            Some((Fact { kind, value, unit }, at))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Vec<String> {
        facts(&fold(text))
            .iter()
            .map(|(f, _)| f.describe())
            .collect()
    }

    #[test]
    fn sizes_in_every_spelling() {
        assert_eq!(of("16 GB, 16GB, 16 Go, 16 gigabytes"), ["16 gb"; 4]);
        assert_eq!(of("491 MB 491 Mo"), ["491 mb"; 2]);
        assert_eq!(of("١٦ جيجابايت ۱۶ گیگابایت ۱۶ گیگ"), ["16 gb"; 3]);
        assert_eq!(of("٤٩١ ميجابايت ۴۹۱ مگابایت"), ["491 mb"; 2]);
    }

    #[test]
    fn the_french_units_need_their_capital() {
        assert_eq!(of("8 Go"), ["8 gb"]);
        assert_eq!(of("from 8 to 16 people, 5 go home"), Vec::<String>::new());
    }

    #[test]
    fn numbers_are_read_one_way() {
        assert_eq!(of("1,024 MB"), ["1024 mb"]);
        assert_eq!(of("1.024 MB"), ["1024 mb"]);
        assert_eq!(of("1\u{202F}024 Mo"), ["1024 mb"]);
        assert_eq!(of("1.5 GB"), ["1.5 gb"]);
        assert_eq!(of("1,5 Go"), ["1.5 gb"]);
        assert_eq!(of("0,500 GB"), ["0.5 gb"]);
        assert_eq!(of("8.0 GB"), ["8 gb"]);
        assert_eq!(of("1,024.5 MB"), ["1024.5 mb"]);
        assert_eq!(of("1.024,5 MB"), ["1024.5 mb"]);
        assert_eq!(of("007 GB"), ["7 gb"]);
    }

    #[test]
    fn speeds_in_every_language() {
        for t in [
            "33 tokens per second",
            "33 tokens/s",
            "33 Tokens pro Sekunde",
            "33 tokens par seconde",
            "33 tokens por segundo",
            "33 token al secondo",
            "٣٣ توكن في الثانية",
            "۳۳ توکن در ثانیه",
        ] {
            assert_eq!(of(t), ["33 tokens/s"], "{t}");
        }
    }

    #[test]
    fn money_before_or_after_the_amount() {
        assert_eq!(of("$5"), ["5 usd"]);
        assert_eq!(of("5 $"), ["5 usd"]);
        assert_eq!(of("5 €, 5 euros, EUR 5"), ["5 eur"; 3]);
        assert_eq!(of("٥ دولار ۵ دلار"), ["5 usd"; 2]);
        assert_eq!(of("۵۰۰۰ تومان"), ["5000 toman"]);
    }

    #[test]
    fn versions_by_their_word() {
        assert_eq!(of("version 4.1, v4.1, Version 4.1"), ["4.1 version"; 3]);
        assert_eq!(of("الإصدار ۴.۱ و نسخه ۴.۱"), ["4.1 version"; 2]);
        // No word, no unit: not a fact.
        assert_eq!(of("macOS 14 and Windows 11"), Vec::<String>::new());
    }

    #[test]
    fn the_digits_of_a_name_are_not_numbers() {
        assert_eq!(of("Qwen2.5-0.5B-Instruct"), ["0.5 b"]);
        assert_eq!(of("granite-4.0-350m-Q4_K_M"), ["350 m"]);
        assert_eq!(of("Q4_K_M and Qwen3-0.6B"), ["0.6 b"]);
    }

    #[test]
    fn a_range_shares_its_unit() {
        assert_eq!(of("8-16 GB"), ["8 gb", "16 gb"]);
        assert_eq!(
            of("de 8 a 16 GB, von 4 bis 8 GB"),
            ["8 gb", "16 gb", "4 gb", "8 gb"]
        );
        assert_eq!(of("از ۸ تا ۱۶ گیگابایت"), ["8 gb", "16 gb"]);
        assert_eq!(of("8 or 16 GB"), ["16 gb"]);
    }

    #[test]
    fn percent_and_counts() {
        assert_eq!(of("90%, 90 ٪, ۹۰ درصد, 90 pour cent"), ["90 %"; 4]);
        assert_eq!(of("4k tokens, 4096 tokens"), ["4 k", "4096 tokens"]);
    }

    #[test]
    fn a_unit_word_that_only_starts_like_one_is_not_one() {
        assert_eq!(of("16 gbit"), Vec::<String>::new());
        assert_eq!(of("16 gigahertz"), Vec::<String>::new());
    }
}
