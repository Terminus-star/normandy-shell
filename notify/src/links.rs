//! Body links (plan S4 gate before S8): the sanitised body markup's `<a href="...">text</a>` spans, parsed the way
//! KDE's Qt rich text reads them, laid out into wrapped lines that keep each piece's link, and hit-tested by the card
//! and the history panel. Pure: no cairo, no GTK; the caller passes a text-width function.
//!
//! The research doc (docs/research-kde-notifications.md 2.5) records only that `a` with `href` survives the body
//! sanitising and that KNotification strips rich text without `body-markup`; it does not enumerate the URL schemes
//! Plasma's label accepts. So the owner's list is used: `http`, `https`, `mailto` and `file` (case-insensitive).
//! Anything else (`javascript:`, `data:`, `ftp:`, relative paths, bare `#anchor`) stays plain text.

/// The URL schemes a body link may use (owner, 2026-11-24; the research doc gives no wider list).
pub const SCHEMES: &[&str] = &["http", "https", "mailto", "file"];

/// One run of body text, with the link it sits inside (if any) and its markup's character styles (b, i, u).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Span {
    pub text: String,
    pub href: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// One drawn run of a laid-out line: `x` and `w` are the piece's place in the line, in pixels.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Piece {
    pub text: String,
    /// Index into `Body::hrefs`; None = plain body text (including the spaces between words and the ellipsis).
    pub link: Option<usize>,
    pub x: f64,
    pub w: f64,
}

/// One wrapped line: its pieces and its full width.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Line {
    pub pieces: Vec<Piece>,
    pub width: f64,
}

/// A body laid out for drawing and hit-testing: the lines and the links they point at.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Body {
    pub lines: Vec<Line>,
    pub hrefs: Vec<String>,
}

/// True for `http:`, `https:`, `mailto:` and `file:` URLs only, case-insensitively (owner, 2026-11-24).
pub fn scheme_allowed(href: &str) -> bool {
    let h = href.trim().to_ascii_lowercase();
    if let Some(rest) = h.strip_prefix("http:") {
        rest.starts_with("//") && rest.len() > 2
    } else if let Some(rest) = h.strip_prefix("https:") {
        rest.starts_with("//") && rest.len() > 2
    } else if let Some(rest) = h.strip_prefix("file:") {
        !rest.is_empty()
    } else if let Some(rest) = h.strip_prefix("mailto:") {
        !rest.is_empty()
    } else {
        false
    }
}

/// The body markup as spans: `<a href="...">` opens a link, `</a>` closes it, `<br>` / `<br/>` is a line break, every
/// other tag (b, i, u, img, table, ...) is dropped as `plain_text` always did. Entities in text and in `href` are
/// decoded. A `<` with no closing `>` is kept as literal text (a malformed tag must not swallow the rest).
pub fn parse(markup: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let mut href: Option<String> = None;
    let (mut bold, mut italic, mut underline) = (false, false, false);
    let mut rest = markup;
    while let Some(i) = rest.find('<') {
        push(&mut spans, &rest[..i], &href, bold, italic, underline);
        let after = &rest[i..];
        let Some(j) = after.find('>') else {
            // malformed: no tag ever ends; keep the rest as text
            push(&mut spans, after, &href, bold, italic, underline);
            return spans;
        };
        let tag = &after[1..j];
        rest = &after[j + 1..];
        let trimmed = tag.trim();
        let lower = trimmed.to_ascii_lowercase();
        let closing = lower.starts_with('/');
        let name = lower.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        match name {
            "br" => push(&mut spans, "\n", &href, bold, italic, underline),
            "a" => href = if closing { None } else { href_value(trimmed).filter(|h| scheme_allowed(h)) },
            // b/i/u survive the sanitiser and are drawn by Pango (common::text): keep their state for the spans.
            "b" | "strong" => bold = !closing,
            "i" | "em" => italic = !closing,
            "u" => underline = !closing,
            _ => {}
        }
    }
    push(&mut spans, rest, &href, bold, italic, underline);
    spans
}

/// The spans as plain text (the card's `plain_text`: `<br>` became '\n' in `parse`).
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// The spans as Pango markup: text escaped, `<b>` / `<i>` / `<u>` around the styled runs, and each link in `link`
/// (r, g, b) and underlined. The layout's text is exactly `plain(spans)`, so `link_targets`' byte offsets index it.
pub fn markup(spans: &[Span], link: (u8, u8, u8)) -> String {
    let mut out = String::new();
    for span in spans {
        let mut text = normandy_common::text::escape(&span.text);
        if span.underline {
            text = format!("<u>{text}</u>");
        }
        if span.italic {
            text = format!("<i>{text}</i>");
        }
        if span.bold {
            text = format!("<b>{text}</b>");
        }
        if span.href.is_some() {
            text = format!("<span foreground=\"#{:02x}{:02x}{:02x}\" underline=\"single\">{text}</span>", link.0, link.1, link.2);
        }
        out.push_str(&text);
    }
    out
}

/// The distinct link URLs in `spans` (in first-seen order, as `Body::hrefs` did) and each link run's byte range in
/// `plain(spans)` with its index into that list. These ranges are what `common::text::Text::link_boxes` measures with
/// Pango's `index_to_pos`.
pub fn link_targets(spans: &[Span]) -> (Vec<String>, Vec<(usize, usize, usize)>) {
    let mut hrefs: Vec<String> = Vec::new();
    let mut ranges = Vec::new();
    let mut offset = 0;
    for span in spans {
        let end = offset + span.text.len();
        if let Some(href) = &span.href {
            let index = match hrefs.iter().position(|h| h == href) {
                Some(i) => i,
                None => {
                    hrefs.push(href.clone());
                    hrefs.len() - 1
                }
            };
            ranges.push((offset, end, index));
        }
        offset = end;
    }
    (hrefs, ranges)
}

/// `markup` laid out into at most `max_lines` lines no wider than `width`, measured by `measure`; a cut last line ends
/// in "…". Words break at whitespace (a word too long is split anywhere), links survive line breaks, and adjacent
/// pieces with different links are split without adding a space (`<a>one</a>two` stays "onetwo").
pub fn layout<F: Fn(&str) -> f64>(spans: &[Span], width: f64, max_lines: usize, measure: F) -> Body {
    let (tokens, hrefs) = tokens(spans);
    let mut lines: Vec<Vec<(String, Option<usize>)>> = Vec::new();
    let mut cur: Vec<(String, Option<usize>)> = Vec::new();
    let mut cur_w = 0.0;
    for token in tokens {
        match token {
            Token::Break => push_line(&mut lines, &mut cur, &mut cur_w),
            Token::Word { text, link, space_before } => {
                let ww = measure(&text);
                let sep = if cur.is_empty() || !space_before { 0.0 } else { measure(" ") };
                if !cur.is_empty() && cur_w + sep + ww > width {
                    push_line(&mut lines, &mut cur, &mut cur_w);
                } else if sep > 0.0 {
                    cur.push((" ".to_string(), None));
                    cur_w += sep;
                }
                if cur.is_empty() && ww > width {
                    // one word wider than the line: split it anywhere, as `wrap` does
                    for ch in text.chars() {
                        let cw = measure(&ch.to_string());
                        if !cur.is_empty() && cur_w + cw > width {
                            push_line(&mut lines, &mut cur, &mut cur_w);
                        }
                        cur.push((ch.to_string(), link));
                        cur_w += cw;
                    }
                } else {
                    cur.push((text, link));
                    cur_w += ww;
                }
            }
        }
    }
    push_line(&mut lines, &mut cur, &mut cur_w);

    let mut out: Vec<Line> = lines
        .into_iter()
        .map(|pieces| {
            let mut line = Line::default();
            for (text, link) in pieces {
                let w = measure(&text);
                line.pieces.push(Piece { text, link, x: line.width, w });
                line.width += w;
            }
            line
        })
        .collect();
    if out.len() > max_lines {
        out.truncate(max_lines);
        if let Some(last) = out.last_mut() {
            let ellipsis = measure("\u{2026}");
            while last.width + ellipsis > width {
                let Some(piece) = last.pieces.last_mut() else { break };
                piece.text.pop();
                if piece.text.is_empty() {
                    last.pieces.pop();
                }
                if last.pieces.is_empty() {
                    break;
                }
                retotal(last, &measure);
            }
            retotal(last, &measure);
            let w = ellipsis;
            last.pieces.push(Piece { text: "\u{2026}".to_string(), link: None, x: last.width, w });
            last.width += w;
        }
    }
    Body { lines: out, hrefs }
}

fn push_line(lines: &mut Vec<Vec<(String, Option<usize>)>>, cur: &mut Vec<(String, Option<usize>)>, cur_w: &mut f64) {
    if cur.is_empty() {
        return;
    }
    lines.push(std::mem::take(cur));
    *cur_w = 0.0;
}

fn retotal<F: Fn(&str) -> f64>(line: &mut Line, measure: F) {
    let mut x = 0.0;
    for piece in &mut line.pieces {
        piece.x = x;
        piece.w = measure(&piece.text);
        x += piece.w;
    }
    line.width = x;
}

#[derive(Debug)]
enum Token {
    Word { text: String, link: Option<usize>, space_before: bool },
    Break,
}

fn tokens(spans: &[Span]) -> (Vec<Token>, Vec<String>) {
    let mut hrefs: Vec<String> = Vec::new();
    let mut out: Vec<Token> = Vec::new();
    let mut word = String::new();
    let mut word_link: Option<usize> = None;
    let mut word_space = false;
    let mut pending_space = false;
    let flush = |out: &mut Vec<Token>, word: &mut String, link: Option<usize>, space: &mut bool| {
        if word.is_empty() {
            return;
        }
        out.push(Token::Word { text: std::mem::take(word), link, space_before: *space });
        *space = false;
    };
    for span in spans {
        let link = span.href.as_ref().map(|h| {
            if let Some(i) = hrefs.iter().position(|x| x == h) {
                i
            } else {
                hrefs.push(h.clone());
                hrefs.len() - 1
            }
        });
        for c in span.text.chars() {
            if c == '\n' {
                flush(&mut out, &mut word, word_link, &mut word_space);
                out.push(Token::Break);
                pending_space = false;
            } else if c.is_whitespace() {
                flush(&mut out, &mut word, word_link, &mut word_space);
                pending_space = true;
            } else {
                if word.is_empty() {
                    word_space = pending_space;
                } else if word_link != link {
                    flush(&mut out, &mut word, word_link, &mut word_space);
                    word_space = pending_space;
                }
                word.push(c);
                word_link = link;
                pending_space = false;
            }
        }
        flush(&mut out, &mut word, word_link, &mut word_space);
    }
    flush(&mut out, &mut word, word_link, &mut word_space);
    (out, hrefs)
}

/// The `href` attribute of a tag: `href="..."`, `href='...'` or `href=...` (entities decoded).
fn href_value(tag: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("href") {
        let start = from + i;
        let before_ok = start == 0 || tag[..start].chars().last().is_some_and(|c| c.is_whitespace());
        let rest = &tag[start + 4..];
        let rest = rest.trim_start();
        if before_ok && rest.starts_with('=') {
            let value = rest[1..].trim_start();
            let raw = match value.chars().next() {
                Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or(""),
                Some(_) => value.split_whitespace().next().unwrap_or(""),
                None => "",
            };
            return (!raw.is_empty()).then(|| decode(raw));
        }
        from = start + 4;
    }
    None
}

fn decode(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&")
}

fn push(spans: &mut Vec<Span>, text: &str, href: &Option<String>, bold: bool, italic: bool, underline: bool) {
    if text.is_empty() {
        return;
    }
    let text = decode(text);
    if let Some(last) = spans
        .last_mut()
        .filter(|s| &s.href == href && s.bold == bold && s.italic == italic && s.underline == underline)
    {
        last.text.push_str(&text);
    } else {
        spans.push(Span { text, href: href.clone(), bold, italic, underline });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono() -> impl Fn(&str) -> f64 {
        |s: &str| s.chars().count() as f64
    }

    fn spans(markup: &str) -> Vec<Span> {
        parse(markup)
    }

    #[test]
    fn a_link_survives_nested_markup_and_entities() {
        let s = spans("Hello <a href=\"https://example.org/?a=1&amp;b=2\"><b>bold</b> &amp; blue</a>!");
        assert_eq!(s[0], Span { text: "Hello ".into(), href: None, ..Default::default() });
        assert_eq!(s[1], Span { text: "bold".into(), href: Some("https://example.org/?a=1&b=2".into()), bold: true, ..Default::default() });
        assert_eq!(s[2], Span { text: " & blue".into(), href: Some("https://example.org/?a=1&b=2".into()), ..Default::default() });
        assert_eq!(s[3], Span { text: "!".into(), href: None, ..Default::default() });
        assert_eq!(plain(&s), "Hello bold & blue!");
    }

    #[test]
    fn a_tag_without_href_or_with_a_refused_scheme_is_not_a_link() {
        assert_eq!(spans("<a>plain</a>"), vec![Span { text: "plain".into(), href: None, ..Default::default() }]);
        assert_eq!(spans("<a href=\"javascript:alert(1)\">x</a>").last().unwrap().href, None);
        assert_eq!(spans("<a href=\"data:text/plain,hi\">x</a>").last().unwrap().href, None);
    }

    #[test]
    fn a_malformed_tag_is_literal_text() {
        assert_eq!(plain(&spans("one < two")), "one < two");
        assert_eq!(plain(&spans("a <b")), "a <b");
        // a well-formed but unknown tag is still dropped, as before
        assert_eq!(plain(&spans("a <foo>x</foo> b")), "a x b");
    }

    #[test]
    fn only_the_owned_schemes_are_allowed_case_insensitively() {
        for ok in ["http://x", "HTTPS://x", "mailto:a@b", "file:///tmp/x", "  https://x  "] {
            assert!(scheme_allowed(ok), "{ok}");
        }
        for no in ["javascript:x", "data:text/plain,x", "ftp://x", "//x", "#x", "x", "https:/x"] {
            assert!(!scheme_allowed(no), "{no}");
        }
    }

    #[test]
    fn wrapping_keeps_each_pieces_link_and_splits_adjacent_runs() {
        let s = spans("aa <a href=\"https://x\">bb cc</a>dd");
        let body = layout(&s, 100.0, 4, mono());
        assert_eq!(body.hrefs, ["https://x"]);
        assert_eq!(body.lines.len(), 1);
        let text: String = body.lines.iter().flat_map(|l| l.pieces.iter().map(|p| p.text.clone())).collect();
        assert_eq!(text, "aa bb ccdd", "adjacent runs keep their text without an invented space");
        let linked: Vec<&Piece> = body.lines.iter().flat_map(|l| l.pieces.iter()).filter(|p| p.link == Some(0)).collect();
        assert_eq!(linked.iter().map(|p| p.text.as_str()).collect::<String>(), "bbcc");
        // a wrap keeps the links; the spaces between words are not links
        let wrapped = layout(&s, 4.0, 4, mono());
        assert!(wrapped.lines.len() > 1);
        let linked: Vec<&Piece> = wrapped.lines.iter().flat_map(|l| l.pieces.iter()).filter(|p| p.link == Some(0)).collect();
        assert_eq!(linked.iter().map(|p| p.text.as_str()).collect::<String>(), "bbcc");
        // x positions are cumulative
        for line in &body.lines {
            let mut x = 0.0;
            for p in &line.pieces {
                assert!((p.x - x).abs() < 1e-9);
                x += p.w;
            }
            assert!((line.width - x).abs() < 1e-9);
        }
    }

    #[test]
    fn a_cut_line_ends_in_a_non_link_ellipsis() {
        let s = spans("one two three four");
        let body = layout(&s, 10.0, 1, mono());
        assert_eq!(body.lines.len(), 1);
        let last = body.lines[0].pieces.last().unwrap();
        assert_eq!(last.text, "\u{2026}");
        assert_eq!(last.link, None);
        assert!(body.lines[0].width <= 20.0);
    }

    #[test]
    fn break_tags_start_a_new_line() {
        let body = layout(&spans("a<br/>b"), 100.0, 5, mono());
        assert_eq!(body.lines.len(), 2);
        assert_eq!(body.lines[0].pieces[0].text, "a");
        assert_eq!(body.lines[1].pieces[0].text, "b");
    }

    // The Pango markup keeps b/i/u, escapes the text, accents and underlines links, and its byte ranges index the
    // layout's own text (that is what `Text::link_boxes` measures).
    #[test]
    fn markup_keeps_styles_and_links_with_byte_ranges() {
        let s = spans("a <b>B</b> <i>i</i> <u>u</u> <a href=\"https://x\">link</a>");
        let m = markup(&s, (255, 156, 91));
        assert!(m.contains("<b>B</b>") && m.contains("<i>i</i>") && m.contains("<u>u</u>"), "{m}");
        assert!(m.contains("foreground=\"#ff9c5b\"") && m.contains("underline=\"single\"") && m.contains("link"), "{m}");
        let (hrefs, ranges) = link_targets(&s);
        assert_eq!(hrefs, ["https://x"]);
        assert_eq!(ranges.len(), 1);
        let (start, end, link) = ranges[0];
        assert_eq!((start, end, link), (plain(&s).len() - 4, plain(&s).len(), 0), "the link's bytes");
        assert_eq!(plain(&s)[start..end].to_string(), "link");
        // escaping: the layout's text (what the offsets index) is the plain text, not the markup
        let escaped = spans("1 < 2 & 3");
        assert_eq!(markup(&escaped, (0, 0, 0)), "1 &lt; 2 &amp; 3");
        assert_eq!(plain(&escaped), "1 < 2 & 3");
    }
}
