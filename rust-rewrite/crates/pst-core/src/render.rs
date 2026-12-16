//! HTML and RTF body rendering ported from `backend/app/pst/render.py`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use ammonia::{Builder, UrlRelative};
use regex::Regex;
use scraper::node::Element;
use scraper::{ElementRef, Html, Node};

macro_rules! lazy_regex {
    ($name:ident, $pattern:literal) => {
        fn $name() -> &'static Regex {
            static RE: OnceLock<Regex> = OnceLock::new();
            RE.get_or_init(|| Regex::new($pattern).expect("valid regex"))
        }
    };
}

lazy_regex!(
    sanitize_embedded,
    r"(?is)<style\b[^>]*>.*?</style\s*>|<script\b[^>]*>.*?</script\s*>"
);
lazy_regex!(
    plain_embedded,
    r"(?is)<style[^>]*>.*?</style>|<script[^>]*>.*?</script>"
);
lazy_regex!(plain_breaks, r"(?i)<br\s*/?>");
lazy_regex!(plain_block_ends, r"(?i)</(p|div|tr|li|h[1-6]|table)>");
lazy_regex!(plain_tags, r"(?s)<[^>]+>");
lazy_regex!(horizontal_space, r"[ \t]+");
lazy_regex!(space_around_newlines, r" *\n *");
lazy_regex!(blank_lines, r"\n\s*\n+");
lazy_regex!(any_whitespace, r"\s+");
lazy_regex!(wrote_marker, r"(?im)^on .{4,200}wrote:\s*$");
lazy_regex!(from_block_marker, r"(?im)^from:\s*.+\n(?:sent|date):\s*.+$");
lazy_regex!(rtf_hex, r"\\'([0-9a-fA-F]{2})");
lazy_regex!(rtf_unicode, r"\\u(-?\d+)\??");
lazy_regex!(rtf_escaped_newline, r"\\\n");
lazy_regex!(rtf_control_word, r"\\[a-zA-Z]+-?\d* ?");

const ALLOWED_TAGS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "b",
    "blockquote",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "font",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "mark",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "small",
    "span",
    "strike",
    "strong",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
];

const QUOTE_IDS: &[&str] = &[
    "appendonly",
    "divrplyfwdmsg",
    "mail-editor-reference-message-container",
    "reply-content",
];

const QUOTE_CLASSES: &[&str] = &[
    "gmail_quote",
    "outlookmessageheader",
    "moz-cite-prefix",
    "ms-outlook-quote",
    "yahoo_quoted",
];

const STRONG_MARKERS: &[&str] = &[
    "-----original message-----",
    "-----original appointment-----",
];

const SKIP_RTF_DESTINATIONS: &[&str] = &[
    "*",
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "object",
    "themedata",
    "datastore",
    "latentstyles",
    "listtable",
    "listoverridetable",
    "rsidtbl",
    "generator",
    "xmlnstbl",
    "mmathpr",
    "fldinst",
    "header",
    "footer",
];

const SUMMARIZE_LIMIT: usize = 220;

pub fn sanitize_html(
    markup: &str,
    content_ids: &HashMap<String, String>,
    base_url: &str,
    archive_id: Option<&str>,
) -> String {
    let stripped = replace_all(sanitize_embedded(), markup, " ");
    let stripped = close_children_before_ancestor_end(&stripped);
    let before_head = lxml_gap(&stripped, "<html", "<head");
    let mut doc = Html::parse_document(&stripped);
    decompose_dropped(&mut doc);
    normalize_text_nodes(&mut doc);
    rewrite_images(
        &mut doc,
        &normalized_content_ids(content_ids),
        base_url,
        archive_id,
    );
    // lxml keeps whitespace between <html> and <head> as a text node, while
    // html5ever drops it. Put the normalized run back so the string nh3 sees is
    // the same one Python produces.
    let serialized = doc.html();
    clean_with_ammonia(&restore_before_head(&serialized, before_head.as_deref()))
}

/// libxml2 (and therefore lxml) closes still-open children when an ancestor's
/// end tag arrives. html5ever instead remembers formatting elements and
/// reconstructs them for the next content, which changes malformed Outlook
/// markup (`<id><i>…</id><br>…`) after cleaning. Insert the implicit end tags
/// so the html5ever tree starts from the same shape lxml produces.
fn close_children_before_ancestor_end(markup: &str) -> String {
    const VOID: &[&str] = &[
        "area", "base", "basefont", "bgsound", "br", "col", "command", "embed", "frame", "hr",
        "img", "input", "keygen", "link", "meta", "param", "source", "track", "wbr",
    ];
    let mut out = String::with_capacity(markup.len());
    let mut stack: Vec<String> = Vec::new();
    let bytes = markup.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let Some(offset) = markup[index..].find('<') else {
            out.push_str(&markup[index..]);
            break;
        };
        let start = index + offset;
        out.push_str(&markup[index..start]);
        if markup[start..].starts_with("<!--") {
            let end = markup[start + 4..].find("-->").map_or(markup.len(), |end| start + 4 + end + 3);
            out.push_str(&markup[start..end]);
            index = end;
            continue;
        }
        if markup[start..].starts_with("<!") || markup[start..].starts_with("<?") {
            let end = markup[start..].find('>').map_or(markup.len(), |end| start + end + 1);
            out.push_str(&markup[start..end]);
            index = end;
            continue;
        }
        let Some(close) = find_tag_close(markup, start + 1) else {
            out.push_str(&markup[start..]);
            break;
        };
        let inner = &markup[start + 1..close];
        let end_tag = inner.starts_with('/');
        let name_part = if end_tag { &inner[1..] } else { inner };
        let name: String = name_part
            .chars()
            .take_while(|ch| !ch.is_whitespace() && *ch != '/')
            .collect();
        let lower = name.to_ascii_lowercase();
        if end_tag {
            if let Some(position) = stack.iter().rposition(|open| *open == lower) {
                while stack.len() > position + 1 {
                    let child = stack.pop().unwrap();
                    out.push_str("</");
                    out.push_str(&child);
                    out.push('>');
                }
                stack.pop();
            }
            out.push_str(&markup[start..close + 1]);
        } else {
            out.push_str(&markup[start..close + 1]);
            let self_closing = inner.trim_end().ends_with('/');
            if !self_closing && !VOID.contains(&lower.as_str()) {
                stack.push(lower);
            }
        }
        index = close + 1;
    }
    out
}

fn find_tag_close(markup: &str, from: usize) -> Option<usize> {
    let bytes = markup.as_bytes();
    let mut index = from;
    let mut quote: Option<u8> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(active) => {
                if byte == active {
                    quote = None;
                }
            }
            None => match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'>' => return Some(index),
                _ => {}
            },
        }
        index += 1;
    }
    None
}

fn lxml_gap(markup: &str, start: &str, end: &str) -> Option<String> {
    let lowered = markup.to_ascii_lowercase();
    let start = lowered.find(start)?;
    let open = find_tag_close(markup, start)?;
    let next = open + lowered[open..].find(end)?;
    let gap = &markup[open + 1..next];
    if gap.is_empty() || !gap.chars().all(char::is_whitespace) {
        return None;
    }
    Some(if gap.contains('\n') {
        "\n".to_string()
    } else {
        " ".to_string()
    })
}

fn restore_before_head(html: &str, gap: Option<&str>) -> String {
    let Some(gap) = gap else { return html.to_string() };
    let lowered = html.to_ascii_lowercase();
    let Some(start) = lowered.find("<html") else { return html.to_string() };
    let Some(open) = find_tag_close(html, start) else {
        return html.to_string();
    };
    let mut output = String::with_capacity(html.len() + gap.len());
    output.push_str(&html[..open + 1]);
    output.push_str(gap);
    output.push_str(&html[open + 1..]);
    output
}

fn normalize_text_nodes(doc: &mut Html) {
    // libxml2 (and therefore lxml) condenses whitespace-only text nodes:
    // a run containing a newline becomes "\n", any other run becomes " ".
    // Text with visible content, and whitespace inside <pre>/<textarea>, is
    // left alone.
    let ids: Vec<_> = doc
        .tree
        .nodes()
        .filter(|node| matches!(node.value(), Node::Text(_)))
        .map(|node| node.id())
        .collect();
    for id in ids {
        let preserve = doc
            .tree
            .get(id)
            .map(|node| {
                node.ancestors().any(|ancestor| {
                    matches!(
                        ancestor.value(),
                        Node::Element(element)
                            if matches!(element.name(), "pre" | "textarea")
                    )
                })
            })
            .unwrap_or(true);
        if preserve {
            continue;
        }
        let replacement = match doc.tree.get(id).map(|node| node.value()) {
            Some(Node::Text(text)) if text.chars().all(char::is_whitespace) => {
                Some(if text.contains('\n') { "\n" } else { " " })
            }
            _ => None,
        };
        if let (Some(replacement), Some(mut node)) = (replacement, doc.tree.get_mut(id)) {
            if let Node::Text(text) = node.value() {
                text.text = replacement.into();
            }
        }
    }
}

pub fn to_plain_text(markup: &str) -> String {
    if markup.is_empty() {
        return String::new();
    }
    let text = replace_all(plain_embedded(), markup, " ");
    let text = replace_all(plain_breaks(), &text, "\n");
    let text = replace_all(plain_block_ends(), &text, "\n");
    let text = replace_all(plain_tags(), &text, " ");
    let text = html_unescape(&text).replace('\u{00a0}', " ");
    let text = replace_all(horizontal_space(), &text, " ");
    let text = replace_all(blank_lines(), &text, "\n\n");
    text.trim().to_string()
}

pub fn summarize_limit(text: &str, limit: usize) -> String {
    let collapsed = replace_all(any_whitespace(), text, " ");
    collapsed.trim().chars().take(limit).collect()
}

pub fn summarize(text: &str) -> String {
    summarize_limit(text, SUMMARIZE_LIMIT)
}

pub fn split_quoted_html(markup: &str) -> (String, String) {
    if markup.is_empty() {
        return (String::new(), String::new());
    }
    let markup = close_children_before_ancestor_end(markup);
    let before_head = lxml_gap(&markup, "<html", "<head");
    let mut doc = Html::parse_document(&markup);
    normalize_text_nodes(&mut doc);
    // Paths are child indexes from the document node, in the same order as
    // BeautifulSoup's `find_all` (parents before their children).
    let paths = body_descendant_paths(&doc);
    let chosen = paths
        .iter()
        .find(|path| element_at_path(&doc, path).is_some_and(is_quote_container))
        .or_else(|| {
            paths
                .iter()
                .find(|path| element_at_path(&doc, path).is_some_and(is_quote_marker))
        })
        .or_else(|| {
            paths.iter().rev().find(|path| {
                element_at_path(&doc, path).is_some_and(is_blockquote_quote)
            })
        })
        .cloned();

    if let Some(path) = chosen {
        let quoted = serialize_from(&doc, &path);
        detach_from(&mut doc, &path);
        return (
            restore_before_head(&doc.html(), before_head.as_deref())
                .trim()
                .to_string(),
            quoted.trim().to_string(),
        );
    }
    (
        restore_before_head(&doc.html(), before_head.as_deref())
            .trim()
            .to_string(),
        String::new(),
    )
}

pub fn split_quoted_text(text: &str) -> (String, String) {
    if text.is_empty() {
        return (String::new(), String::new());
    }
    let mut folded = String::with_capacity(text.len());
    let mut char_spans: Vec<(usize, usize)> = Vec::new();
    for (orig_byte, ch) in text.char_indices() {
        char_spans.push((folded.len(), orig_byte));
        crate::push_casefolded_char(ch, &mut folded);
    }
    let mut positions = Vec::new();
    for marker in STRONG_MARKERS {
        if let Some(folded_index) = folded.find(marker) {
            let span_idx = char_spans
                .partition_point(|&(folded_start, _)| folded_start <= folded_index)
                .saturating_sub(1);
            positions.push(char_spans[span_idx].1);
        }
    }
    if let Some(found) = wrote_marker()
        .find(text)
        .or_else(|| from_block_marker().find(text))
    {
        positions.push(found.start());
    }
    let Some(split_at) = positions.into_iter().min() else {
        return (text.to_string(), String::new());
    };
    let split_at = char_boundary(text, split_at);
    (
        text[..split_at].trim_end().to_string(),
        text[split_at..].trim_start().to_string(),
    )
}

/// Turn `\par`, `\line`, and `\tab` into text when they are whole control words.
/// `\pard` stays intact so a later pass can drop it as a normal control word.
fn expand_rtf_breaks(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            let word_start = index + 1;
            let mut word_end = word_start;
            while word_end < bytes.len() && bytes[word_end].is_ascii_alphabetic() {
                word_end += 1;
            }
            if word_end > word_start {
                let word = &text[word_start..word_end];
                let replacement = match word {
                    "par" | "line" => Some("\n"),
                    "tab" => Some("    "),
                    _ => None,
                };
                if let Some(replacement) = replacement {
                    out.push_str(replacement);
                    index = word_end;
                    continue;
                }
            }
        }
        let ch = text[index..].chars().next().unwrap();
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

pub fn rtf_to_text(rtf: &str) -> String {
    if rtf.is_empty() {
        return String::new();
    }
    let text = strip_rtf_groups(rtf);
    let text = replace_rtf_hex(&text);
    let text = replace_rtf_unicode(&text);
    // `\par` must not consume the leading letters of a longer control word.
    let text = expand_rtf_breaks(&text);
    let text = replace_all(rtf_escaped_newline(), &text, "\n");
    let text = replace_all(rtf_control_word(), &text, "");
    let text = text
        .replace("\\{", "{")
        .replace("\\}", "}")
        .replace("\\\\", "\\");
    let text: String = text.chars().filter(|c| *c != '{' && *c != '}').collect();
    let text = html_unescape(&text);
    let text: String = text.chars().filter(|c| !is_rtf_control_char(*c)).collect();
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = replace_all(horizontal_space(), &text, " ");
    let text = replace_all(space_around_newlines(), &text, "\n");
    let text = replace_all(blank_lines(), &text, "\n\n");
    text.trim().to_string()
}

fn clean_with_ammonia(markup: &str) -> String {
    let tags = hash_set(ALLOWED_TAGS);
    let mut tag_attributes: HashMap<&str, HashSet<&str>> = HashMap::new();
    tag_attributes.insert("a", hash_set(&["href", "name", "target", "rel"]));
    tag_attributes.insert(
        "img",
        hash_set(&[
            "alt",
            "height",
            "width",
            "border",
            "hspace",
            "vspace",
            "src",
            "data-remote-src",
            "class",
        ]),
    );
    tag_attributes.insert(
        "table",
        hash_set(&["border", "cellpadding", "cellspacing", "width", "height"]),
    );
    tag_attributes.insert(
        "td",
        hash_set(&["colspan", "rowspan", "width", "height", "nowrap"]),
    );
    tag_attributes.insert(
        "th",
        hash_set(&["colspan", "rowspan", "width", "height", "nowrap", "scope"]),
    );
    tag_attributes.insert("col", hash_set(&["span", "width"]));
    tag_attributes.insert("font", hash_set(&["color", "face", "size"]));

    Builder::new()
        .tags(tags)
        .clean_content_tags(hash_set(&["script", "style", "title", "noscript"]))
        .tag_attributes(tag_attributes)
        .generic_attributes(hash_set(&[
            "dir", "lang", "style", "title", "align", "valign", "bgcolor", "color", "face", "size",
        ]))
        .url_schemes(hash_set(&["http", "https", "mailto"]))
        .url_relative(UrlRelative::PassThrough)
        .link_rel(None)
        .strip_comments(true)
        .attribute_filter(|_element, attribute, value| {
            if attribute == "style" {
                Some(Cow::Owned(sanitize_css(value)))
            } else {
                Some(Cow::Borrowed(value))
            }
        })
        .clean(markup)
        .to_string()
}

fn hash_set(values: &[&'static str]) -> HashSet<&'static str> {
    values.iter().copied().collect()
}

fn decompose_dropped(doc: &mut Html) {
    let ids: Vec<_> = doc
        .root_element()
        .descendent_elements()
        .filter(|element| {
            matches!(
                element.value().name(),
                "style" | "script" | "title" | "noscript"
            )
        })
        .map(|element| element.id())
        .collect();
    for id in ids.into_iter().rev() {
        if doc.tree.get(id).and_then(|node| node.parent()).is_some() {
            if let Some(mut node) = doc.tree.get_mut(id) {
                node.detach();
            }
        }
    }
}

fn rewrite_images(
    doc: &mut Html,
    content_ids: &HashMap<String, String>,
    base_url: &str,
    archive_id: Option<&str>,
) {
    let ids: Vec<_> = doc
        .root_element()
        .descendent_elements()
        .filter(|element| element.value().name() == "img")
        .map(|element| element.id())
        .collect();
    for id in ids {
        if let Some(mut node) = doc.tree.get_mut(id) {
            if let Node::Element(element) = node.value() {
                rewrite_cid_image(element, content_ids, base_url, archive_id);
                block_remote_image(element);
            }
        }
    }
}

fn rewrite_cid_image(
    element: &mut Element,
    content_ids: &HashMap<String, String>,
    base_url: &str,
    archive_id: Option<&str>,
) {
    let Some(source) = attr_value(element, "src") else {
        return;
    };
    let is_cid = starts_with_cid(&source);
    let candidate = if is_cid {
        crate::casefold(strip_angle_brackets(after_cid_prefix(&source)))
    } else {
        crate::casefold(&source)
    };
    if is_cid || content_ids.contains_key(&candidate) {
        if let Some(attachment_id) = content_ids.get(&candidate).filter(|id| !id.is_empty()) {
            let mut rewritten = format!("{base_url}/{attachment_id}/content");
            if let Some(archive_id) = archive_id {
                rewritten.push_str("?archive_id=");
                rewritten.push_str(archive_id);
            }
            set_attr(element, "src", &rewritten);
        } else {
            remove_attr(element, "src");
        }
    }
}

fn block_remote_image(element: &mut Element) {
    remove_attr(element, "data-remote-src");
    let remote = attr_value(element, "src").as_deref().and_then(remote_url);
    if let Some(remote) = remote {
        set_attr(element, "data-remote-src", &remote);
        set_attr(element, "class", "remote-image");
        remove_attr(element, "src");
    } else {
        remove_attr(element, "class");
    }
}

fn remote_url(source: &str) -> Option<String> {
    let mut candidate = String::new();
    for character in source.chars() {
        let code = character as u32;
        if code > 0x20 && code != 0x7f {
            candidate.push(character);
        }
    }
    let candidate = crate::casefold(&candidate.replace('\\', "/"));
    if candidate.starts_with("http:")
        || candidate.starts_with("https:")
        || candidate.starts_with("//")
    {
        Some(source.trim().to_string())
    } else {
        None
    }
}

fn normalized_content_ids(content_ids: &HashMap<String, String>) -> HashMap<String, String> {
    content_ids
        .iter()
        .map(|(key, value)| (normalize_content_key(key), value.clone()))
        .collect()
}

fn normalize_content_key(key: &str) -> String {
    crate::casefold(strip_angle_brackets(key))
}

fn strip_angle_brackets(value: &str) -> &str {
    value.trim_matches(|c| c == '<' || c == '>')
}

fn starts_with_cid(source: &str) -> bool {
    let prefix: String = source.chars().take(4).collect();
    prefix.eq_ignore_ascii_case("cid:")
}

fn after_cid_prefix(source: &str) -> &str {
    let mut end = 0;
    for (index, character) in source.char_indices().take(4) {
        end = index + character.len_utf8();
    }
    &source[end..]
}

fn attr_value(element: &Element, key: &str) -> Option<String> {
    element
        .attrs
        .iter()
        .find(|(name, _)| name.local.as_ref() == key)
        .map(|(_, value)| value.to_string())
}

fn set_attr(element: &mut Element, key: &str, value: &str) {
    let value: scraper::StrTendril = value.into();
    if let Some((_, existing)) = element
        .attrs
        .iter_mut()
        .find(|(name, _)| name.local.as_ref() == key)
    {
        *existing = value;
        return;
    }
    let Some((template, _)) = element.attrs.first() else {
        return;
    };
    let mut name = template.clone();
    name.prefix = None;
    name.local = key.into();
    let index = element
        .attrs
        .iter()
        .position(|(existing, _)| existing > &name)
        .unwrap_or(element.attrs.len());
    element.attrs.insert(index, (name, value));
}

fn remove_attr(element: &mut Element, key: &str) {
    element
        .attrs
        .retain(|(name, _)| name.local.as_ref() != key);
}

/// Keep the declarations bleach's CSS sanitizer would serialize.
/// Disallowed names are dropped. A kept declaration is written with the
/// trailing semicolon tinycss2 adds, so `color: red` becomes `color: red;`.
/// `url()` inside an allowed property is kept; `background: url(...)` goes
/// away because `background` itself is not allowed.
fn sanitize_css(style: &str) -> String {
    let mut out = String::new();
    let mut last = CssKept::None;
    let mut kept_any = false;
    for piece in css_pieces(style) {
        match piece {
            CssPiece::Space(text) => {
                if kept_any && last != CssKept::Space {
                    out.push_str(&text);
                    last = CssKept::Space;
                }
            }
            CssPiece::Comment(text) => {
                if kept_any && last != CssKept::Comment {
                    out.push_str(&text);
                    last = CssKept::Comment;
                }
            }
            CssPiece::Declaration {
                name,
                value,
                important,
            } => {
                if css_property_allowed(&crate::casefold(&name)) {
                    out.push_str(&name);
                    out.push(':');
                    out.push_str(&value);
                    if important {
                        out.push_str("!important");
                    }
                    out.push(';');
                    kept_any = true;
                    last = CssKept::Declaration;
                }
            }
        }
    }
    out.trim().to_string()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CssKept {
    None,
    Space,
    Comment,
    Declaration,
}

enum CssPiece {
    Space(String),
    Comment(String),
    Declaration {
        name: String,
        value: String,
        important: bool,
    },
}

fn css_pieces(style: &str) -> Vec<CssPiece> {
    let mut pieces = Vec::new();
    let mut index = 0;
    while index < style.len() {
        let character = style[index..].chars().next().unwrap();
        if is_css_ws(character) {
            let start = index;
            while index < style.len() {
                let next = style[index..].chars().next().unwrap();
                if !is_css_ws(next) {
                    break;
                }
                index += next.len_utf8();
            }
            pieces.push(CssPiece::Space(style[start..index].to_string()));
            continue;
        }
        if style[index..].starts_with("/*") {
            let start = index;
            index = end_of_comment(style, index);
            pieces.push(CssPiece::Comment(style[start..index].to_string()));
            continue;
        }
        if character == ';' {
            index += 1;
            continue;
        }
        let start = index;
        index = end_of_css_chunk(style, index);
        if index == start {
            break;
        }
        if let Some(declaration) = parse_declaration(&style[start..index]) {
            pieces.push(declaration);
        }
    }
    pieces
}

fn end_of_comment(style: &str, start: usize) -> usize {
    let mut index = start + 2;
    if let Some(relative) = style[index..].find("*/") {
        index += relative + 2;
    } else {
        index = style.len();
    }
    index
}

fn end_of_css_chunk(style: &str, start: usize) -> usize {
    let mut index = start;
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    while index < style.len() {
        if !escaped && quote.is_none() && style[index..].starts_with("/*") {
            index = end_of_comment(style, index);
            continue;
        }
        let character = style[index..].chars().next().unwrap();
        let length = character.len_utf8();
        if escaped {
            escaped = false;
            index += length;
            continue;
        }
        if let Some(active) = quote {
            if character == '\\' {
                escaped = true;
            } else if character == active {
                quote = None;
            }
            index += length;
            continue;
        }
        if character == '\\' {
            escaped = true;
            index += length;
            continue;
        }
        if character == '"' || character == '\'' {
            quote = Some(character);
            index += length;
            continue;
        }
        if matches!(character, '(' | '{' | '[') {
            depth += 1;
            index += length;
            continue;
        }
        if matches!(character, ')' | '}' | ']') {
            if depth > 0 {
                depth -= 1;
            }
            index += length;
            continue;
        }
        if character == ';' && depth == 0 {
            break;
        }
        index += length;
    }
    index
}

fn parse_declaration(chunk: &str) -> Option<CssPiece> {
    let name_start = skip_ws_comments(chunk, 0);
    if chunk[name_start..].starts_with('@') {
        return None;
    }
    let name_end = scan_ident(chunk, name_start)?;
    let mut index = skip_ws_comments(chunk, name_end);
    if index >= chunk.len() || !chunk[index..].starts_with(':') {
        return None;
    }
    index += 1;
    let (value, important) = split_important(&chunk[index..]);
    Some(CssPiece::Declaration {
        name: chunk[name_start..name_end].to_string(),
        value,
        important,
    })
}

fn split_important(value: &str) -> (String, bool) {
    let mut index = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut last_bang: Option<usize> = None;
    while index < value.len() {
        if !escaped && quote.is_none() && value[index..].starts_with("/*") {
            index = end_of_comment(value, index);
            continue;
        }
        let character = value[index..].chars().next().unwrap();
        let length = character.len_utf8();
        if escaped {
            escaped = false;
            index += length;
            continue;
        }
        if let Some(active) = quote {
            if character == '\\' {
                escaped = true;
            } else if character == active {
                quote = None;
            }
            index += length;
            continue;
        }
        if character == '\\' {
            escaped = true;
        } else if character == '"' || character == '\'' {
            quote = Some(character);
        } else if character == '!' {
            last_bang = Some(index);
        }
        index += length;
    }
    if let Some(bang) = last_bang {
        let after_bang = skip_ws_comments(value, bang + 1);
        if value.len() >= after_bang + "important".len()
            && value[after_bang..after_bang + "important".len()].eq_ignore_ascii_case("important")
        {
            let tail = skip_ws_comments(value, after_bang + "important".len());
            if tail == value.len() {
                return (value[..bang].to_string(), true);
            }
        }
    }
    (value.to_string(), false)
}

fn skip_ws_comments(style: &str, mut index: usize) -> usize {
    loop {
        if index >= style.len() {
            return index;
        }
        let character = style[index..].chars().next().unwrap();
        if is_css_ws(character) {
            index += character.len_utf8();
            continue;
        }
        if style[index..].starts_with("/*") {
            index = end_of_comment(style, index);
            continue;
        }
        return index;
    }
}

fn scan_ident(style: &str, mut index: usize) -> Option<usize> {
    if index >= style.len() {
        return None;
    }
    let mut chars = style[index..].chars();
    let first = chars.next()?;
    if first == '-' {
        let second = chars.next()?;
        if second != '-' && !is_css_ident_start(second) {
            return None;
        }
        index += first.len_utf8() + second.len_utf8();
    } else if is_css_ident_start(first) {
        index += first.len_utf8();
    } else {
        return None;
    }
    while index < style.len() {
        let character = style[index..].chars().next().unwrap();
        if !is_css_ident_char(character) {
            break;
        }
        index += character.len_utf8();
    }
    Some(index)
}

fn is_css_ws(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r' | '\u{000c}')
}

fn is_css_ident_start(character: char) -> bool {
    character.is_ascii_alphabetic() || character == '_' || !character.is_ascii()
}

fn is_css_ident_char(character: char) -> bool {
    is_css_ident_start(character) || character.is_ascii_digit() || character == '-'
}

fn css_property_allowed(name: &str) -> bool {
    matches!(
        name,
        "background-color"
            | "border"
            | "border-bottom"
            | "border-collapse"
            | "border-color"
            | "border-left"
            | "border-radius"
            | "border-right"
            | "border-spacing"
            | "border-style"
            | "border-top"
            | "border-width"
            | "box-sizing"
            | "clear"
            | "color"
            | "direction"
            | "display"
            | "float"
            | "font"
            | "font-family"
            | "font-size"
            | "font-style"
            | "font-variant"
            | "font-weight"
            | "height"
            | "letter-spacing"
            | "line-height"
            | "margin"
            | "margin-bottom"
            | "margin-left"
            | "margin-right"
            | "margin-top"
            | "max-height"
            | "max-width"
            | "min-height"
            | "min-width"
            | "mso-table-lspace"
            | "mso-table-rspace"
            | "overflow"
            | "padding"
            | "padding-bottom"
            | "padding-left"
            | "padding-right"
            | "padding-top"
            | "table-layout"
            | "text-align"
            | "text-decoration"
            | "text-indent"
            | "text-transform"
            | "vertical-align"
            | "white-space"
            | "width"
            | "word-break"
            | "word-wrap"
            | "fill"
            | "fill-opacity"
            | "fill-rule"
            | "stroke"
            | "stroke-width"
            | "stroke-linecap"
            | "stroke-linejoin"
            | "stroke-opacity"
    )
}

fn body_element(doc: &Html) -> ElementRef<'_> {
    let root = doc.root_element();
    root.descendent_elements()
        .find(|element| element.value().name() == "body")
        .unwrap_or(root)
}

fn body_descendant_paths(doc: &Html) -> Vec<Vec<usize>> {
    let mut paths = Vec::new();
    let mut path = path_from_root(body_element(doc));
    walk_elements(body_element(doc), &mut path, &mut paths);
    paths
}

fn path_from_root(element: ElementRef<'_>) -> Vec<usize> {
    let mut path = Vec::new();
    let mut child_id = element.id();
    let mut parent = element.parent();
    while let Some(node) = parent {
        let Some(index) = node.children().position(|child| child.id() == child_id) else {
            break;
        };
        path.push(index);
        child_id = node.id();
        parent = node.parent();
    }
    path.reverse();
    path
}

fn walk_elements(element: ElementRef<'_>, path: &mut Vec<usize>, paths: &mut Vec<Vec<usize>>) {
    for (index, child) in element.children().enumerate() {
        if let Some(child_element) = ElementRef::wrap(child) {
            path.push(index);
            paths.push(path.clone());
            walk_elements(child_element, path, paths);
            path.pop();
        }
    }
}

fn element_at_path<'a>(doc: &'a Html, path: &[usize]) -> Option<ElementRef<'a>> {
    let mut node = doc.tree.root();
    for &index in path {
        node = node.children().nth(index)?;
    }
    ElementRef::wrap(node)
}

fn is_quote_container(element: ElementRef<'_>) -> bool {
    if let Some(id) = element.value().id() {
        let folded = crate::casefold(id);
        if QUOTE_IDS.iter().any(|candidate| *candidate == folded) {
            return true;
        }
    }
    element.value().classes().any(|class| {
        let folded = crate::casefold(class);
        QUOTE_CLASSES.iter().any(|candidate| *candidate == folded)
    })
}

fn is_quote_marker(element: ElementRef<'_>) -> bool {
    if !is_marker_tag(element.value().name()) {
        return false;
    }
    let text = element_text(element);
    let lowered = crate::casefold(&text);
    if lowered.is_empty() || text.chars().count() > 500 {
        return false;
    }
    if lowered.contains("-----original message-----")
        || lowered.contains("-----original appointment-----")
    {
        return true;
    }
    if lowered.starts_with("from:") && (lowered.contains("sent:") || lowered.contains("date:")) {
        return true;
    }
    lowered.starts_with("on ") && lowered.contains("wrote:") && text.chars().count() < 320
}

fn is_blockquote_quote(element: ElementRef<'_>) -> bool {
    if element.value().name() != "blockquote" {
        return false;
    }
    let text = element_text(element);
    let lowered = crate::casefold(&text);
    lowered.contains("wrote:") || lowered.starts_with("from:") || text.chars().count() > 400
}

fn is_marker_tag(name: &str) -> bool {
    matches!(name, "div" | "p" | "span" | "hr" | "font" | "b" | "a")
}

fn element_text(element: ElementRef<'_>) -> String {
    let mut parts = Vec::new();
    for node in element.descendants() {
        if let Some(text) = node.value().as_text() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
        }
    }
    parts.join(" ")
}

fn serialize_from(doc: &Html, path: &[usize]) -> String {
    let Some((&start, parent_path)) = path.split_last() else {
        return String::new();
    };
    let Some(parent) = element_at_path(doc, parent_path) else {
        return String::new();
    };
    let mut quoted = String::new();
    for (index, child) in parent.children().enumerate() {
        if index < start {
            continue;
        }
        if let Some(element) = ElementRef::wrap(child) {
            quoted.push_str(&element.html());
            continue;
        }
        if let Some(text) = child.value().as_text() {
            quoted.push_str(&escape_text(text));
            continue;
        }
        if let Some(comment) = child.value().as_comment() {
            quoted.push_str("<!--");
            quoted.push_str(&comment.comment);
            quoted.push_str("-->");
            continue;
        }
        if let Some(doctype) = child.value().as_doctype() {
            quoted.push_str("<!DOCTYPE ");
            quoted.push_str(doctype.name());
            quoted.push('>');
        }
    }
    quoted
}

fn detach_from(doc: &mut Html, path: &[usize]) {
    let Some((&start, parent_path)) = path.split_last() else {
        return;
    };
    let ids: Vec<_> = {
        let Some(parent) = element_at_path(doc, parent_path) else {
            return;
        };
        parent.children().skip(start).map(|child| child.id()).collect()
    };
    for id in ids.into_iter().rev() {
        if let Some(mut node) = doc.tree.get_mut(id) {
            node.detach();
        }
    }
}

fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(character),
        }
    }
    out
}

fn char_boundary(text: &str, mut index: usize) -> usize {
    if index > text.len() {
        return text.len();
    }
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn strip_rtf_groups(rtf: &str) -> String {
    let chars: Vec<char> = rtf.chars().collect();
    let length = chars.len();
    let mut output = String::new();
    let mut stack = Vec::new();
    let mut skip_depth = 0usize;
    let mut index = 0;
    while index < length {
        let character = chars[index];
        if character == '\\' && index + 1 < length && (chars[index + 1] == '{' || chars[index + 1] == '}')
        {
            if skip_depth == 0 {
                output.push(chars[index]);
                output.push(chars[index + 1]);
            }
            index += 2;
            continue;
        }
        if character == '{' {
            let mut cursor = index + 1;
            while cursor < length && matches!(chars[cursor], ' ' | '\t' | '\r' | '\n') {
                cursor += 1;
            }
            let mut destination = String::new();
            if cursor < length && chars[cursor] == '\\' {
                if cursor + 1 < length && chars[cursor + 1] == '*' {
                    destination = "*".to_string();
                } else {
                    let mut end = cursor + 1;
                    while end < length && chars[end].is_alphabetic() {
                        end += 1;
                    }
                    destination = crate::casefold(&chars[cursor + 1..end].iter().collect::<String>());
                }
            }
            let skip = skip_depth > 0
                || SKIP_RTF_DESTINATIONS
                    .iter()
                    .any(|candidate| *candidate == destination);
            stack.push(skip);
            if skip {
                skip_depth += 1;
            }
            index += 1;
            continue;
        }
        if character == '}' {
            if let Some(skipped) = stack.pop() {
                if skipped {
                    skip_depth = skip_depth.saturating_sub(1);
                }
            }
            index += 1;
            continue;
        }
        if skip_depth == 0 {
            output.push(character);
        }
        index += 1;
    }
    output
}

fn replace_rtf_hex(text: &str) -> String {
    replace_captures(rtf_hex(), text, |hex| {
        let byte = u8::from_str_radix(hex, 16).unwrap_or(0);
        decode_cp1252(byte).to_string()
    })
}

fn replace_rtf_unicode(text: &str) -> String {
    replace_captures(rtf_unicode(), text, |spec| rtf_unicode_char(spec).to_string())
}

fn replace_captures(regex: &Regex, text: &str, mut replace: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for captures in regex.captures_iter(text) {
        let whole = captures.get(0).unwrap();
        out.push_str(&text[last..whole.start()]);
        out.push_str(&replace(captures.get(1).map(|group| group.as_str()).unwrap_or("")));
        last = whole.end();
    }
    out.push_str(&text[last..]);
    out
}

fn rtf_unicode_char(spec: &str) -> char {
    let (negative, digits) = if let Some(rest) = spec.strip_prefix('-') {
        (true, rest)
    } else {
        (false, spec)
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return '\u{FFFD}';
    }
    let mut value = 0u32;
    for byte in digits.bytes() {
        value = (value * 10 + u32::from(byte - b'0')) % 65536;
    }
    let code = if negative {
        if value == 0 {
            0
        } else {
            65536 - value
        }
    } else {
        value
    };
    char::from_u32(code).unwrap_or('\u{FFFD}')
}

fn decode_cp1252(byte: u8) -> char {
    match byte {
        0x80 => '\u{20AC}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8E => '\u{017D}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        // Undefined in cp1252; Python's `errors="replace"` yields U+FFFD.
        0x81 | 0x8D | 0x8F | 0x90 | 0x9D => '\u{FFFD}',
        other => char::from_u32(u32::from(other)).unwrap_or('\u{FFFD}'),
    }
}

fn is_rtf_control_char(character: char) -> bool {
    let code = character as u32;
    code <= 0x08 || code == 0x0b || code == 0x0c || (0x0e..=0x1f).contains(&code)
}

fn replace_all(regex: &Regex, text: &str, replacement: &str) -> String {
    regex.replace_all(text, replacement).into_owned()
}

fn html_unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        if let Some((replacement, consumed)) = parse_html_entity(rest) {
            out.push_str(&replacement);
            rest = &rest[consumed..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

fn parse_html_entity(text: &str) -> Option<(String, usize)> {
    let body = text.strip_prefix('&')?;
    if let Some(numeric) = body.strip_prefix('#') {
        return parse_numeric_entity(numeric);
    }
    // Match Python's `html._charref`: `[^\t\n\f <&#;]{1,32};?`.
    let mut char_count = 0usize;
    let mut name_end = 0usize;
    for (index, ch) in body.char_indices() {
        if char_count == 32 || matches!(ch, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';') {
            break;
        }
        name_end = index + ch.len_utf8();
        char_count += 1;
    }
    if char_count == 0 {
        return None;
    }
    let mut total_end = name_end;
    if body.as_bytes().get(name_end) == Some(&b';') {
        total_end += 1;
    }
    let candidate = &body[..total_end];
    if let Some(value) = lookup_html5_entity(candidate) {
        return Some((value.to_string(), 1 + total_end));
    }
    let mut prefix_end = total_end;
    while let Some((prev_idx, _)) = candidate[..prefix_end].char_indices().next_back() {
        prefix_end = prev_idx;
        if prefix_end < 2 {
            break;
        }
        let prefix = &candidate[..prefix_end];
        if let Some(value) = lookup_html5_entity(prefix) {
            let mut out = String::with_capacity(value.len() + (total_end - prefix_end));
            out.push_str(value);
            out.push_str(&candidate[prefix_end..]);
            return Some((out, 1 + total_end));
        }
    }
    Some((format!("&{candidate}"), 1 + total_end))
}

fn parse_numeric_entity(numeric: &str) -> Option<(String, usize)> {
    let (hex, digits_src) = if numeric.starts_with('x') || numeric.starts_with('X') {
        (true, &numeric[1..])
    } else {
        (false, numeric)
    };
    let length = digits_src
        .bytes()
        .take_while(|b| {
            if hex {
                b.is_ascii_hexdigit()
            } else {
                b.is_ascii_digit()
            }
        })
        .count();
    if length == 0 {
        return None;
    }
    let digits = &digits_src[..length];
    let mut consumed = if hex { 3 } else { 2 } + length;
    if digits_src.as_bytes().get(length) == Some(&b';') {
        consumed += 1;
    }
    let code = if hex {
        u32::from_str_radix(digits, 16).unwrap_or(0x110000)
    } else {
        digits.parse::<u32>().unwrap_or(0x110000)
    };
    Some((numeric_entity_char(code), consumed))
}

/// Python's `html.unescape` numeric-reference handling (HTML5 rules).
fn numeric_entity_char(code: u32) -> String {
    match code {
        0 => return "\u{FFFD}".to_string(),
        13 => return "\r".to_string(),
        0x80..=0x9F => {
            // Windows-1252 remapping; undefined slots stay as controls.
            return match code {
                0x80 => "\u{20AC}".to_string(),
                0x81 => "\u{0081}".to_string(),
                0x82 => "\u{201A}".to_string(),
                0x83 => "\u{0192}".to_string(),
                0x84 => "\u{201E}".to_string(),
                0x85 => "\u{2026}".to_string(),
                0x86 => "\u{2020}".to_string(),
                0x87 => "\u{2021}".to_string(),
                0x88 => "\u{02C6}".to_string(),
                0x89 => "\u{2030}".to_string(),
                0x8A => "\u{0160}".to_string(),
                0x8B => "\u{2039}".to_string(),
                0x8C => "\u{0152}".to_string(),
                0x8D => "\u{008D}".to_string(),
                0x8E => "\u{017D}".to_string(),
                0x8F => "\u{008F}".to_string(),
                0x90 => "\u{0090}".to_string(),
                0x91 => "\u{2018}".to_string(),
                0x92 => "\u{2019}".to_string(),
                0x93 => "\u{201C}".to_string(),
                0x94 => "\u{201D}".to_string(),
                0x95 => "\u{2022}".to_string(),
                0x96 => "\u{2013}".to_string(),
                0x97 => "\u{2014}".to_string(),
                0x98 => "\u{02DC}".to_string(),
                0x99 => "\u{2122}".to_string(),
                0x9A => "\u{0161}".to_string(),
                0x9B => "\u{203A}".to_string(),
                0x9C => "\u{0153}".to_string(),
                0x9D => "\u{009D}".to_string(),
                0x9E => "\u{017E}".to_string(),
                _ => "\u{0178}".to_string(),
            };
        }
        _ => {}
    }
    if (0xD800..=0xDFFF).contains(&code) || code > 0x10FFFF {
        return "\u{FFFD}".to_string();
    }
    if (0x1..=0x8).contains(&code)
        || code == 0x0B
        || (0x0E..=0x1F).contains(&code)
        || code == 0x7F
        || (0xFDD0..=0xFDEF).contains(&code)
        || code & 0xFFFF == 0xFFFE
        || code & 0xFFFF == 0xFFFF
    {
        return String::new();
    }
    char::from_u32(code).unwrap_or('\u{FFFD}').to_string()
}

fn lookup_html5_entity(name: &str) -> Option<&'static str> {
    crate::html5_entities::HTML5_ENTITIES
        .binary_search_by_key(&name, |&(key, _)| key)
        .ok()
        .map(|index| crate::html5_entities::HTML5_ENTITIES[index].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaned(markup: &str) -> String {
        sanitize_html(markup, &HashMap::new(), "http://127.0.0.1", None)
    }

    #[test]
    fn test_sanitize_html_drops_css_and_attribute_image_urls() {
        let markup = concat!(
            r#"<div style="background: url(https://tracker.example/bg.png); color: red">x</div>"#,
            r#"<table background="https://tracker.example/table.png"><tr>"#,
            r#"<td background="https://tracker.example/cell.png">y</td></tr></table>"#,
        );
        let cleaned = cleaned(markup);
        assert!(!cleaned.contains("tracker.example"), "{cleaned}");
        assert!(!cleaned.contains("url("), "{cleaned}");
        assert!(cleaned.contains("color: red"), "{cleaned}");
    }

    #[test]
    fn test_sanitize_html_removes_style_and_script_contents() {
        let markup = concat!(
            "<html><head><title>Shared file</title><style>.headerBackgroundMsoTable {",
            " width: 100%; } @font-face { src: url(https://example.com/font.woff2); }",
            "</style></head><body><p>Hello</p><script>alert('x')</script></body></html>",
        );
        let cleaned = cleaned(markup);
        assert!(!cleaned.contains("headerBackgroundMsoTable"), "{cleaned}");
        assert!(!cleaned.contains("@font-face"), "{cleaned}");
        assert!(!cleaned.contains("alert"), "{cleaned}");
        assert!(cleaned.contains("Hello"), "{cleaned}");
    }

    #[test]
    fn test_split_quoted_text_uses_strong_markers_only() {
        let body = "Sounds good.\n\nOn Tue, May 5, 2026 at 10:00 AM, Alice wrote:\n> old text";
        let (main, quoted) = split_quoted_text(body);
        assert_eq!(main, "Sounds good.");
        assert!(quoted.contains("Alice wrote"), "{quoted}");

        let divider = "Regards\n\n________________________________\nJoin the meeting";
        let (main, quoted) = split_quoted_text(divider);
        assert_eq!(quoted, "");
        assert_eq!(main, divider);
    }

    #[test]
    fn test_split_quoted_html_finds_outlook_quote() {
        let markup = concat!(
            "<div>Latest reply</div>",
            r#"<div id="appendonly"><div>From: Alice</div><div>Sent: Monday</div>"#,
            "<div>Older text</div></div>",
        );
        let (main, quoted) = split_quoted_html(markup);
        assert!(main.contains("Latest reply"), "{main}");
        assert!(!main.contains("appendonly"), "{main}");
        assert!(quoted.contains("Older text"), "{quoted}");
    }

    #[test]
    fn test_split_quoted_html_finds_from_block() {
        let markup = concat!(
            "<div><p>Thanks</p></div>",
            "<div><p>From: Bob</p><p>Sent: Tuesday</p><p>Earlier message</p></div>",
        );
        let (main, quoted) = split_quoted_html(markup);
        assert!(main.contains("Thanks"), "{main}");
        assert!(quoted.contains("Earlier message"), "{quoted}");
    }

    #[test]
    fn test_sanitize_html_blocks_remote_images_and_scripts() {
        let markup = concat!(
            r#"<div class="modal-backdrop sidebar"><script>alert(1)</script>"#,
            r#"<img class="evil" src="https://tracker.example/pixel.png">"#,
            r#"<img class="evil" src="cid:logo"></div>"#,
        );
        let ids = HashMap::from([("logo".to_string(), "a0".to_string())]);
        let result = sanitize_html(markup, &ids, "/api/messages/m1/attachments", None);
        assert!(!result.contains("<script"), "{result}");
        assert!(!result.contains("modal-backdrop"), "{result}");
        assert!(!result.contains("evil"), "{result}");
        assert!(result.contains(r#"class="remote-image""#), "{result}");
        assert!(result.contains("tracker.example"), "{result}");
        assert!(
            result.contains(r#"data-remote-src="https://tracker.example/pixel.png""#),
            "{result}"
        );
        assert!(
            result.contains("/api/messages/m1/attachments/a0/content"),
            "{result}"
        );
    }

    #[test]
    fn test_sanitize_html_blocks_disguised_remote_images() {
        let sources = [
            "HTTPS://tracker.example/pixel.png",
            "  https://tracker.example/pixel.png",
            "\n\tHTTP://tracker.example/pixel.png",
            "ht\ntps://tracker.example/pixel.png",
            "http:/tracker.example/pixel.png",
            "https:tracker.example/pixel.png",
            r"\\tracker.example\pixel.png",
            "//tracker.example/pixel.png",
        ];
        for source in sources {
            let markup = format!(r#"<img src="{source}">"#);
            let cleaned = cleaned(&markup);
            assert!(
                cleaned.contains("data-remote-src="),
                "source {source:?} cleaned to {cleaned}"
            );
            assert!(
                !cleaned.contains(" src="),
                "source {source:?} cleaned to {cleaned}"
            );
        }
    }

    #[test]
    fn test_sanitize_html_ignores_message_supplied_remote_hook() {
        let cleaned = cleaned(concat!(
            r#"<img src="https://tracker.example/pixel.png""#,
            r#" data-remote-src="javascript:alert(1)">"#,
        ));
        assert!(!cleaned.to_lowercase().contains("javascript"), "{cleaned}");
        assert!(
            cleaned.contains(r#"data-remote-src="https://tracker.example/pixel.png""#),
            "{cleaned}"
        );
    }

    #[test]
    fn test_sanitize_html_keeps_relative_images() {
        let cleaned = cleaned(r#"<img src="/api/messages/m1/attachments/a0/content">"#);
        assert!(
            cleaned.contains(r#"src="/api/messages/m1/attachments/a0/content""#),
            "{cleaned}"
        );
        assert!(!cleaned.contains("data-remote-src"), "{cleaned}");
    }

    #[test]
    fn test_rtf_to_text_extracts_plain_content() {
        let rtf = r"{\rtf1\ansi Hello\par World\tab End}";
        assert_eq!(rtf_to_text(rtf), "Hello\nWorld End");
    }

    #[test]
    fn test_rtf_to_text_drops_font_and_colour_tables() {
        let rtf = concat!(
            r"{\rtf1\ansi",
            r"{\fonttbl{\f0\fnil\fcharset0 Calibri;}{\f1\fnil Arial;}}",
            r"{\colortbl;\red0\green0\blue0;}",
            r"{\*\generator Riched20 10.0;}",
            r"\f0\fs20 Hello there\par Second line}",
        );
        let text = rtf_to_text(rtf);
        assert_eq!(text, "Hello there\nSecond line");
        assert!(!text.contains("Calibri"));
        assert!(!text.contains("generator"));
    }

    #[test]
    fn test_rtf_to_text_does_not_split_longer_control_words() {
        let rtf = r"{\rtf1\ansi\pard\plain\f0\pararsid9722122 Hello\x00}";
        assert_eq!(rtf_to_text(rtf), "Hello");
    }

    #[test]
    fn test_to_plain_text_strips_markup() {
        let text = to_plain_text("<p>Hello <b>world</b></p><p>Second</p>");
        assert!(text.contains("Hello world"), "{text}");
        assert!(!text.contains('<'), "{text}");
    }

    #[test]
    fn test_html_unescape_full_html5_and_numeric_entities() {
        assert_eq!(html_unescape("Caf&eacute; &uuml;ber &rarr;"), "Café über →");
        assert_eq!(html_unescape("A &amp B &copy"), "A & B ©");
        assert_eq!(html_unescape("&notit; &notin; &not"), "¬it; ∉ ¬");
        assert_eq!(html_unescape("&CounterClockwiseContourIntegral;"), "∳");
        assert_eq!(html_unescape("&amp&lt"), "&<");
        assert_eq!(html_unescape("&a&amp;"), "&a&");
        assert_eq!(html_unescape("&#0; &#13; &#x80; &#x81;"), "\u{FFFD} \r € \u{0081}");
        assert_eq!(html_unescape("&#1;&#xD800;&#x110000;"), "\u{FFFD}\u{FFFD}");
        assert_eq!(html_unescape("&#99999999999999999999;"), "\u{FFFD}");
        assert_eq!(html_unescape("&#; &#x; &;"), "&#; &#x; &;");
        assert_eq!(to_plain_text("<p>R&eacute;sum&eacute; &rarr; 100&percnt;</p>"), "Résumé → 100%");
    }

    #[test]
    fn test_sanitize_css_comments_spacing_and_svg_props() {
        assert_eq!(sanitize_css("/* lead */ color: red"), "color: red;");
        assert_eq!(sanitize_css("color: red; /* mid */ width: 10px"), "color: red; /* mid */ width: 10px;");
        assert_eq!(sanitize_css("color: red; /* c1 *//* c2 */ width: 10px"), "color: red; /* c1 */ width: 10px;");
        assert_eq!(sanitize_css("COLOR : red ! IMPORTANT"), "COLOR: red !important;");
        assert_eq!(sanitize_css("color /* c */ : red !important /* tail */"), "color: red !important;");
        assert_eq!(sanitize_css("fill: red; stroke: blue; stroke-dasharray: 2; position: fixed; color: green"), "fill: red; stroke: blue; color: green;");
    }

    #[test]
    fn test_sanitize_html_handles_quoted_gt_in_attributes() {
        let cleaned_double = cleaned(r#"<a title="a > b" href="https://example.com">link</a>"#);
        assert!(cleaned_double.contains(r#"title="a &gt; b""#), "{cleaned_double}");
        assert!(cleaned_double.contains(">link</a>"), "{cleaned_double}");

        let cleaned_single = cleaned(r#"<div title='x > </div>'><i>text</div>after"#);
        assert!(cleaned_single.contains(r#"title="x &gt; &lt;/div&gt;""#), "{cleaned_single}");
        assert!(cleaned_single.contains("<i>text</i>"), "{cleaned_single}");
        assert!(cleaned_single.contains("after"), "{cleaned_single}");
    }

    #[test]
    fn test_split_quoted_text_unicode_casefold_no_shift() {
        let body = "Straße\n\n-----Original Message-----\nFrom: Alice";
        let (main, quoted) = split_quoted_text(body);
        assert_eq!(main, "Straße");
        assert_eq!(quoted, "-----Original Message-----\nFrom: Alice");

        let appointment = "GROẞE\n\n-----Original Appointment-----\nWhen: Monday";
        let (main, quoted) = split_quoted_text(appointment);
        assert_eq!(main, "GROẞE");
        assert_eq!(quoted, "-----Original Appointment-----\nWhen: Monday");
    }

    #[test]
    fn test_summarize_and_summarize_limit() {
        assert_eq!(summarize_limit("  hello   world \n  again  ", 11), "hello world");
        assert_eq!(summarize_limit("Café", 3), "Caf");
        let long = "a ".repeat(150);
        assert_eq!(summarize(&long).chars().count(), SUMMARIZE_LIMIT);
    }

    #[test]
    fn test_split_quoted_html_blockquote_fallback() {
        let markup = concat!(
            "<div>Top reply</div>",
            "<blockquote>Short note</blockquote>",
            "<blockquote>On Monday Alice wrote: earlier thread</blockquote>",
        );
        let (main, quoted) = split_quoted_html(markup);
        assert!(main.contains("Top reply"), "{main}");
        assert!(main.contains("Short note"), "{main}");
        assert!(!main.contains("Alice wrote"), "{main}");
        assert!(quoted.contains("Alice wrote"), "{quoted}");

        let long_text = "x".repeat(405);
        let long_quote = format!("<div>Main</div><blockquote>{long_text}</blockquote>");
        let (main, quoted) = split_quoted_html(&long_quote);
        assert!(main.contains("Main"), "{main}");
        assert!(quoted.contains(&long_text), "{quoted}");
    }

    #[test]
    fn test_rtf_to_text_cp1252_and_unicode_escapes() {
        let rtf = r"{\rtf1\ansi Caf\'e9 \endash  \'93hello\'94 \'80 \'81 \u233? \u8364? \u-4096?}";
        let out = rtf_to_text(rtf);
        assert!(out.contains("Café"), "{out}");
        assert!(out.contains("“hello”"), "{out}");
        assert!(out.contains("€"), "{out}");
        assert!(out.contains('\u{FFFD}'), "{out}");
        assert!(out.contains("é € \u{F000}"), "{out}");
    }
}
