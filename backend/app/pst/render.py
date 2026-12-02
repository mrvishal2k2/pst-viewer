from __future__ import annotations

import html as html_module
import re

import nh3
from bleach.css_sanitizer import CSSSanitizer
from bs4 import BeautifulSoup

ALLOWED_TAGS = {
    "a", "abbr", "address", "b", "blockquote", "br", "caption", "center", "cite",
    "code", "col", "colgroup", "dd", "del", "dfn", "div", "dl", "dt", "em", "font",
    "h1", "h2", "h3", "h4", "h5", "h6", "hr", "i", "img", "ins", "kbd", "li", "mark",
    "ol", "p", "pre", "q", "s", "samp", "small", "span", "strike", "strong", "sub",
    "sup", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "tt", "u", "ul", "var",
}

ALLOWED_ATTRIBUTES = {
    "*": ["dir", "lang", "style", "title", "align", "valign", "bgcolor", "color", "face", "size"],
    "a": ["href", "name", "target", "rel"],
    "img": ["alt", "height", "width", "border", "hspace", "vspace", "src", "data-remote-src", "class"],
    "table": ["border", "cellpadding", "cellspacing", "width", "height"],
    "td": ["colspan", "rowspan", "width", "height", "nowrap"],
    "th": ["colspan", "rowspan", "width", "height", "nowrap", "scope"],
    "col": ["span", "width"],
    "font": ["color", "face", "size"],
}

CSS = CSSSanitizer(allowed_css_properties={
    "background-color", "border", "border-bottom", "border-collapse",
    "border-color", "border-left", "border-radius", "border-right", "border-spacing",
    "border-style", "border-top", "border-width", "box-sizing", "clear", "color",
    "direction", "display", "float", "font", "font-family", "font-size", "font-style",
    "font-variant", "font-weight", "height", "letter-spacing", "line-height", "margin",
    "margin-bottom", "margin-left", "margin-right", "margin-top", "max-height",
    "max-width", "min-height", "min-width", "mso-table-lspace", "mso-table-rspace",
    "overflow", "padding", "padding-bottom", "padding-left", "padding-right",
    "padding-top", "table-layout", "text-align", "text-decoration", "text-indent",
    "text-transform", "vertical-align", "white-space", "width", "word-break",
    "word-wrap",
})

PARSER = "lxml"
NH3_ATTRIBUTES = {tag: set(values) for tag, values in ALLOWED_ATTRIBUTES.items()}
NH3_PROTOCOLS = {"http", "https", "mailto"}
NH3_DROP_CONTENT = {"script", "style", "title", "noscript"}

QUOTE_IDS = {"appendonly", "divrplyfwdmsg", "mail-editor-reference-message-container", "reply-content"}
QUOTE_CLASSES = {"gmail_quote", "outlookmessageheader", "moz-cite-prefix", "ms-outlook-quote", "yahoo_quoted"}
QUOTE_MARKERS = (
    "-----original message-----",
    "-----original appointment-----",
    "________________________________",
    "on writing:",
    "wrote:",
)


URL_NOISE = re.compile(r"[\x00-\x20\x7f]+")


def _remote_url(source: str) -> str | None:
    """Return the URL to remember when ``src`` points off the machine.

    Browsers ignore leading/trailing whitespace and embedded tabs/newlines in a
    URL, and scheme matching is case-insensitive, so ``  HTTPS://…`` loads just
    like ``https://…``. Normalize before deciding, or tracking pixels slip past
    the privacy block.
    """
    candidate = URL_NOISE.sub("", source).replace("\\", "/").casefold()
    # Any http/https form counts: browsers resolve ``http:host`` and ``http:/host``
    # as remote even without the double slash.
    if candidate.startswith(("http:", "https:", "//")):
        return source.strip()
    return None


def _block_remote_images(soup: BeautifulSoup) -> None:
    for image in soup.find_all("img"):
        # Never trust a data-remote-src supplied by the message itself; this
        # attribute is the UI's "Show images" switch.
        image.attrs.pop("data-remote-src", None)
        source = image.get("src")
        remote = _remote_url(source) if isinstance(source, str) else None
        if remote is not None:
            image["data-remote-src"] = remote
            image["class"] = "remote-image"
            del image["src"]
        else:
            image.attrs.pop("class", None)


def rewrite_cid_images(soup: BeautifulSoup, content_ids: dict[str, str], base_url: str, archive_id: str | None = None) -> None:
    normalized = {key.strip("<>").casefold(): value for key, value in content_ids.items()}
    for image in soup.find_all("img"):
        source = image.get("src")
        if not isinstance(source, str):
            continue
        is_cid = source.casefold().startswith("cid:")
        candidate = (source[4:].strip("<>") if is_cid else source).casefold()
        if is_cid or candidate in normalized:
            attachment_id = normalized.get(candidate)
            if attachment_id:
                suffix = f"?archive_id={archive_id}" if archive_id else ""
                image["src"] = f"{base_url}/{attachment_id}/content{suffix}"
            else:
                del image["src"]


def _sanitize_style(tag: str, attribute: str, value: str) -> str:
    if attribute != "style":
        return value
    return CSS.sanitize_css(value) or ""


def sanitize_html(markup: str, content_ids: dict[str, str], base_url: str, archive_id: str | None = None) -> str:
    # Strip style/script elements and their contents before converting, or raw
    # CSS shows up in the reader.
    markup = re.sub(r"(?is)<(style|script)\b[^>]*>.*?</\1\s*>", " ", markup or "")
    soup = BeautifulSoup(markup, PARSER)
    for element in soup.find_all(["style", "script", "title", "noscript"]):
        element.decompose()
    rewrite_cid_images(soup, content_ids, base_url, archive_id)
    _block_remote_images(soup)
    return nh3.clean(
        str(soup),
        tags=ALLOWED_TAGS,
        attributes=NH3_ATTRIBUTES,
        url_schemes=NH3_PROTOCOLS,
        clean_content_tags=NH3_DROP_CONTENT,
        strip_comments=True,
        link_rel=None,
        attribute_filter=_sanitize_style,
    )


def to_plain_text(markup: str) -> str:
    if not markup:
        return ""
    text = re.sub(r"(?is)<(script|style)[^>]*>.*?</\1>", " ", markup)
    text = re.sub(r"(?i)<br\s*/?>", "\n", text)
    text = re.sub(r"(?i)</(p|div|tr|li|h[1-6]|table)>", "\n", text)
    text = re.sub(r"(?s)<[^>]+>", " ", text)
    text = html_module.unescape(text)
    text = text.replace("\xa0", " ")
    text = re.sub(r"[ \t]+", " ", text)
    text = re.sub(r"\n\s*\n+", "\n\n", text)
    return text.strip()


def summarize(text: str, limit: int = 220) -> str:
    collapsed = re.sub(r"\s+", " ", text).strip()
    return collapsed[:limit]


def _is_quote_container(element) -> bool:
    element_id = (element.get("id") or "").casefold()
    classes = {str(value).casefold() for value in (element.get("class") or [])}
    return element_id in QUOTE_IDS or bool(classes & QUOTE_CLASSES)


def _is_quote_marker(element) -> bool:
    text = element.get_text(" ", strip=True)
    lowered = text.casefold()
    if not lowered or len(text) > 500:
        return False
    if "-----original message-----" in lowered or "-----original appointment-----" in lowered:
        return True
    if lowered.startswith("from:") and ("sent:" in lowered or "date:" in lowered):
        return True
    return lowered.startswith("on ") and "wrote:" in lowered and len(text) < 320


def _extract_from(element) -> str:
    """Return element plus every following sibling, and detach them from the tree."""
    parent = element.parent
    if parent is None:
        return ""
    siblings = list(parent.children)
    try:
        start = siblings.index(element)
    except ValueError:
        return ""
    tail = siblings[start:]
    for node in tail:
        if getattr(node, "extract", None):
            node.extract()
    return "".join(str(node) for node in tail)


def split_quoted_html(markup: str) -> tuple[str, str]:
    """Split an email body at the quoted-reply boundary so the UI can collapse it."""
    if not markup:
        return "", ""
    soup = BeautifulSoup(markup, PARSER)
    root = soup.body or soup

    for element in root.find_all(True):
        if _is_quote_container(element):
            quoted = _extract_from(element)
            return str(soup).strip(), quoted.strip()

    for element in root.find_all(["div", "p", "span", "hr", "font", "b", "a"]):
        if _is_quote_marker(element):
            quoted = _extract_from(element)
            return str(soup).strip(), quoted.strip()

    for blockquote in reversed(root.find_all("blockquote")):
        text = blockquote.get_text(" ", strip=True)
        lowered = text.casefold()
        if "wrote:" in lowered or lowered.startswith("from:") or len(text) > 400:
            quoted = _extract_from(blockquote)
            return str(soup).strip(), quoted.strip()

    return str(soup).strip(), ""


STRONG_MARKERS = (
    "-----original message-----",
    "-----original appointment-----",
)
WROTE = re.compile(r"(?im)^on .{4,200}wrote:\s*$")
FROM_BLOCK = re.compile(r"(?im)^from:\s*.+\n(?:sent|date):\s*.+$")


def split_quoted_text(text: str) -> tuple[str, str]:
    if not text:
        return "", ""
    lowered = text.casefold()
    positions = [lowered.find(marker) for marker in STRONG_MARKERS if marker in lowered]
    match = WROTE.search(text) or FROM_BLOCK.search(text)
    if match:
        positions.append(match.start())
    if not positions:
        return text, ""
    split_at = min(positions)
    return text[:split_at].rstrip(), text[split_at:].lstrip()


SKIP_RTF_DESTINATIONS = {
    "*", "fonttbl", "colortbl", "stylesheet", "info", "pict", "object",
    "themedata", "datastore", "latentstyles", "listtable", "listoverridetable",
    "rsidtbl", "generator", "xmlnstbl", "mmathpr", "fldinst", "header", "footer",
}


def _strip_rtf_groups(rtf: str) -> str:
    """Drop RTF destination groups that contain metadata rather than body text."""
    output: list[str] = []
    stack: list[bool] = []
    skip_depth = 0
    index = 0
    length = len(rtf)
    while index < length:
        character = rtf[index]
        if character == "\\" and index + 1 < length and rtf[index + 1] in "{}":
            if skip_depth == 0:
                output.append(rtf[index : index + 2])
            index += 2
            continue
        if character == "{":
            cursor = index + 1
            while cursor < length and rtf[cursor] in " \t\r\n":
                cursor += 1
            destination = ""
            if cursor < length and rtf[cursor] == "\\":
                if cursor + 1 < length and rtf[cursor + 1] == "*":
                    destination = "*"
                else:
                    end = cursor + 1
                    while end < length and rtf[end].isalpha():
                        end += 1
                    destination = rtf[cursor + 1 : end].casefold()
            skip = skip_depth > 0 or destination in SKIP_RTF_DESTINATIONS
            stack.append(skip)
            if skip:
                skip_depth += 1
            index += 1
            continue
        if character == "}":
            if stack and stack.pop():
                skip_depth = max(0, skip_depth - 1)
            index += 1
            continue
        if skip_depth == 0:
            output.append(character)
        index += 1
    return "".join(output)


def rtf_to_text(rtf: str | bytes) -> str:
    """Best-effort RTF body reader for messages that carry no HTML part."""
    if isinstance(rtf, bytes):
        rtf = rtf.decode("latin-1", errors="replace")
    if not rtf:
        return ""

    text = _strip_rtf_groups(rtf)
    text = re.sub(r"\\'([0-9a-fA-F]{2})", lambda m: bytes.fromhex(m.group(1)).decode("cp1252", errors="replace"), text)
    text = re.sub(r"\\u(-?\d+)\??", lambda m: chr(int(m.group(1)) % 65536), text)
    # Control words need a non-letter boundary, or \pard becomes \par + "d".
    text = re.sub(r"\\par(?![a-zA-Z])", "\n", text)
    text = re.sub(r"\\line(?![a-zA-Z])", "\n", text)
    text = re.sub(r"\\tab(?![a-zA-Z])", "    ", text)
    text = re.sub(r"\\\n", "\n", text)
    text = re.sub(r"\\[a-zA-Z]+-?\d* ?", "", text)
    text = text.replace("\\{", "{").replace("\\}", "}").replace("\\\\", "\\")
    text = re.sub(r"[{}]", "", text)
    text = html_module.unescape(text)
    text = text.replace("\x00", "")
    text = re.sub(r"[\x00-\x08\x0b\x0c\x0e-\x1f]", "", text)
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    text = re.sub(r"[ \t]+", " ", text)
    text = re.sub(r" *\n *", "\n", text)
    text = re.sub(r"\n\s*\n+", "\n\n", text)
    return text.strip()
