//! Read a filament product page for a name, colour and material.
//!
//! This is a best-effort reader, not a shop API. It makes one normal page request
//! when the user asks for it and reads the title and description. Some shops block
//! automated reads, so the caller must always let the user correct the fields.

use std::io::Read;
use std::time::Duration;

const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
    (KHTML, like Gecko) Chrome/120.0 Safari/537.36 SliceBear/1.19";
const MAX_PAGE_BYTES: u64 = 2_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct ProductInfo {
    pub title: String,
    pub color_name: String,
    pub color_hex: String,
    /// A material hint such as `pla` or `petg`. Empty when the page does not name one.
    pub material: String,
    pub weight_g: Option<f64>,
}

pub fn fetch(url: &str) -> Result<ProductInfo, String> {
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("Enter a full http or https product link".to_string());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .user_agent(USER_AGENT)
        .build();
    let response = agent.get(url).call().map_err(|error| match error {
        ureq::Error::Status(code, _) => format!(
            "The shop returned HTTP {code}. It may block automated reads; fill the fields by hand."
        ),
        ureq::Error::Transport(error) => format!("Cannot open the link: {error}"),
    })?;
    let mut body = String::new();
    response
        .into_reader()
        .take(MAX_PAGE_BYTES)
        .read_to_string(&mut body)
        .map_err(|error| format!("Cannot read the page: {error}"))?;
    parse(&body)
}

pub fn parse(html: &str) -> Result<ProductInfo, String> {
    let lower = html.to_ascii_lowercase();
    if lower.contains("robot check")
        || lower.contains("enter the characters you see below")
        || lower.contains("captcha")
    {
        return Err(
            "The shop blocked the automated read. Enter the name, colour and weight by hand."
                .to_string(),
        );
    }
    let raw_title = meta_content(html, "og:title")
        .or_else(|| title_tag(html))
        .unwrap_or_default();
    let title = clean_title(&raw_title);
    if title.is_empty() {
        return Err(
            "The page has no product title. Check the link, or enter the details by hand."
                .to_string(),
        );
    }
    let description = meta_content(html, "og:description")
        .or_else(|| meta_content(html, "description"))
        .unwrap_or_default();
    let text = format!("{title} {description}");
    let (color_name, color_hex) = find_color(&text);
    Ok(ProductInfo {
        title,
        color_name,
        color_hex,
        material: find_material(&text),
        weight_g: find_weight(&text),
    })
}

fn meta_content(html: &str, key: &str) -> Option<String> {
    for tag in html.split('<') {
        let lower = tag.to_ascii_lowercase();
        if !lower.starts_with("meta") {
            continue;
        }
        if lower.contains(&format!("property=\"{key}\""))
            || lower.contains(&format!("name=\"{key}\""))
        {
            if let Some(value) = attribute(tag, "content") {
                return Some(value);
            }
        }
    }
    None
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let start = lower.find(&format!("{name}="))? + name.len() + 1;
    let rest = tag.get(start..)?.trim_start();
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let end = rest[1..].find(quote)?;
        Some(decode_entities(&rest[1..1 + end]))
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>')
            .unwrap_or(rest.len());
        Some(decode_entities(&rest[..end]))
    }
}

fn title_tag(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let open = lower[start..].find('>')? + start + 1;
    let end = lower[open..].find("</title>")? + open;
    html.get(open..end).map(decode_entities)
}

fn clean_title(title: &str) -> String {
    let mut text = title.split_whitespace().collect::<Vec<_>>().join(" ");
    for prefix in ["Amazon.com:", "Amazon.com -", "Amazon.com:"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim().to_string();
        }
        let lower = text.to_ascii_lowercase();
        if let Some(index) = lower.find("amazon.com:") {
            if index == 0 {
                text = text[index + "amazon.com:".len()..].trim().to_string();
            }
        }
    }
    for suffix in [" | Amazon.com", " - Amazon.com", " : Amazon.com"] {
        if let Some(rest) = text.strip_suffix(suffix) {
            text = rest.trim().to_string();
        }
    }
    // Amazon appends a department name after " : ". Drop that tail, but keep a
    // real part of the product name.
    let lower = text.to_ascii_lowercase();
    if let Some(index) = lower.rfind(" : ") {
        let tail = &lower[index + 3..];
        if [
            "industrial",
            "scientific",
            "tools",
            "home",
            "kitchen",
            "office",
            "arts",
            "crafts",
            "electronics",
        ]
        .iter()
        .any(|word| tail.contains(word))
        {
            text = text[..index].trim().to_string();
        }
    }
    text.trim().to_string()
}

fn decode_entities(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

fn find_color(text: &str) -> (String, String) {
    let words = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    for (name, hex) in COLORS {
        if words.iter().any(|word| word.eq_ignore_ascii_case(name)) {
            return (pretty_color(name), hex.to_string());
        }
    }
    (String::new(), String::new())
}

fn pretty_color(name: &str) -> String {
    let mut name = name.to_string();
    if let Some(first) = name.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    name
}

fn find_material(text: &str) -> String {
    let upper = text.to_ascii_uppercase();
    for (needle, id) in [
        ("PETG", "petg"),
        ("PLA+", "pla"),
        ("PLA", "pla"),
        ("ABS", "abs"),
        ("ASA", "asa"),
        ("TPU", "tpu"),
        ("TPE", "tpu"),
        ("NYLON", "nylon"),
        ("PVA", "pva"),
        ("HIPS", "hips"),
    ] {
        if upper.contains(needle) {
            return id.to_string();
        }
    }
    String::new()
}

fn find_weight(text: &str) -> Option<f64> {
    let lower = text.to_ascii_lowercase();
    for unit in ["kg", "g"] {
        for (index, _) in lower.match_indices(unit) {
            if unit == "g" && index > 0 && lower[..index].ends_with('k') {
                continue;
            }
            let after = lower[index + unit.len()..].chars().next();
            if after.is_some_and(|c| c.is_ascii_alphanumeric()) {
                continue;
            }
            let before = lower[..index].trim_end();
            let start = before
                .rfind(|c: char| !(c.is_ascii_digit() || c == '.'))
                .map_or(0, |index| index + 1);
            let Ok(number) = before[start..].parse::<f64>() else {
                continue;
            };
            let grams = if unit == "kg" {
                number * 1000.0
            } else {
                number
            };
            if (50.0..=20_000.0).contains(&grams) {
                return Some(grams);
            }
        }
    }
    None
}

const COLORS: &[(&str, &str)] = &[
    ("black", "#1A1A1A"),
    ("white", "#F2F2F2"),
    ("gray", "#7A7A7A"),
    ("grey", "#7A7A7A"),
    ("silver", "#B8BCC2"),
    ("red", "#C62828"),
    ("blue", "#1565C0"),
    ("green", "#2E7D32"),
    ("yellow", "#F2C200"),
    ("orange", "#EF6C00"),
    ("purple", "#6A1B9A"),
    ("pink", "#D81B60"),
    ("brown", "#6D4C41"),
    ("gold", "#C9A227"),
    ("copper", "#B87333"),
    ("clear", "#D9E2E8"),
    ("transparent", "#D9E2E8"),
    ("natural", "#E8DCC8"),
    ("ivory", "#F5F0E1"),
    ("beige", "#D8C3A5"),
    ("galaxy", "#2B2B3A"),
    ("rainbow", "#E91E63"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_amazon_title_gives_the_color_and_weight() {
        let html = r#"
            <html><head>
            <title>Amazon.com: PRUSAMENT PLA Filament 1.75mm Galaxy Black, 1kg Spool : Industrial &amp; Scientific</title>
            <meta property="og:title" content="PRUSAMENT PLA Filament 1.75mm Galaxy Black, 1kg Spool" />
            </head></html>
        "#;
        let info = parse(html).expect("a product");
        assert_eq!(
            info.title,
            "PRUSAMENT PLA Filament 1.75mm Galaxy Black, 1kg Spool"
        );
        assert_eq!(info.color_name, "Black");
        assert_eq!(info.color_hex, "#1A1A1A");
        assert_eq!(info.material, "pla");
        assert_eq!(info.weight_g, Some(1000.0));
    }

    #[test]
    fn a_department_suffix_is_removed_from_a_plain_title() {
        let html = "<html><head><title>Acme PETG Red 500 g : Industrial &amp; Scientific</title></head></html>";
        let info = parse(html).expect("a product");
        assert_eq!(info.title, "Acme PETG Red 500 g");
        assert_eq!(info.color_name, "Red");
        assert_eq!(info.material, "petg");
        assert_eq!(info.weight_g, Some(500.0));
    }

    #[test]
    fn a_blocked_page_is_an_error() {
        let html = "<html><head><title>Robot Check</title></head><body>Enter the characters you see below</body></html>";
        assert!(parse(html).is_err());
    }

    #[test]
    fn a_page_without_a_title_is_an_error() {
        assert!(parse("<html><body>Hello</body></html>").is_err());
    }

    #[test]
    fn a_description_can_supply_the_color_and_material() {
        let html = r#"
            <html><head><title>ACME Filament 1 kg</title>
            <meta name="description" content="TPU filament in transparent blue" />
            </head></html>
        "#;
        let info = parse(html).expect("a product");
        assert_eq!(info.color_name, "Blue");
        assert_eq!(info.material, "tpu");
        assert_eq!(info.weight_g, Some(1000.0));
    }
}
