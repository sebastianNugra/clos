//! Reads a web page as plain text.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::chat::Host;
use crate::http::{self, Response};
use crate::tls::{self, Connection};
use crate::wrap::Wrapper;

/// Most bytes of a page that are read.
const MAX_PAGE: usize = 256 * 1024;

/// Shows the page at an address without `https://`, such as `example.com/a`.
pub fn show<H: Host>(
    host: &mut H,
    address: &str,
    extra_root: Option<&'static [u8]>,
) -> Result<(), String> {
    let (name, path) = match address.find('/') {
        Some(slash) => address.split_at(slash),
        None => (address, "/"),
    };
    let name = name.to_ascii_lowercase();
    let time = host
        .unix_time()
        .ok_or("without a clock, the identity of the server cannot be verified")?;
    let config = tls::configuration(time, extra_root).map_err(|error| error.to_string())?;
    let headers = [("Accept", "text/html, text/plain"), ("Connection", "close")];
    let request =
        http::request("GET", &name, path, &headers, b"").ok_or("this is not a valid address")?;
    let transport = host.connect(&name)?;
    let mut connection =
        Connection::open(transport, config, &name).map_err(|error| error.to_string())?;
    connection
        .write_all(&request)
        .map_err(|error| error.to_string())?;

    let mut response = Response::new();
    let mut page = Vec::new();
    while !response.is_complete() && page.len() < MAX_PAGE {
        let data = connection.read().map_err(|error| error.to_string())?;
        let body = if data.is_empty() {
            response.finish().map(|()| Vec::new())
        } else {
            response.push(&data)
        };
        page.extend(body.map_err(|error| error.name().to_string())?);
    }
    host.print(&format!("{name} answered {}.\n\n", response.status));
    if let Some(target) = response.header("location") {
        host.print(&format!("The page has moved to {target}\n"));
    }
    let kind = response.header("content-type").unwrap_or("");
    let text = String::from_utf8_lossy(&page);
    let text = if kind.contains("html") {
        text_of_html(&text)
    } else if kind.starts_with("text/") || kind.contains("json") {
        text.into_owned()
    } else {
        format!("({} bytes of {kind})", page.len())
    };
    let mut wrapper = Wrapper::new(host.columns());
    let mut wrapped = wrapper.push(text.trim());
    wrapped.push_str(&wrapper.finish());
    host.print(&wrapped);
    host.print("\n");
    Ok(())
}

/// Leaves out everything that is not text. This is not a browser: it does not
/// run anything and does not load other files.
pub fn text_of_html(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        add_text(&mut text, &rest[..start]);
        rest = &rest[start..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        let Some(end) = rest.find('>') else {
            return text;
        };
        let tag = rest[1..end].trim_start_matches('/');
        let is_closing = rest[1..end].starts_with('/');
        let name: String = tag
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        rest = &rest[end + 1..];
        match name.as_str() {
            "script" | "style" | "head" | "svg" | "noscript" | "template" if !is_closing => {
                rest = skip_to_end_of(rest, &name);
            }
            "p" | "h1" | "h2" | "h3" | "h4" | "ul" | "ol" | "table" | "section" | "pre" => {
                end_line(&mut text, 2);
            }
            "br" | "div" | "tr" | "li" | "header" | "footer" | "article" | "nav" => {
                end_line(&mut text, 1);
                if name == "li" && !is_closing {
                    text.push_str("- ");
                }
            }
            "td" | "th" => text.push(' '),
            _ => {}
        }
    }
    add_text(&mut text, rest);
    text
}

fn skip_to_end_of<'t>(text: &'t str, name: &str) -> &'t str {
    let end = text.match_indices("</").find(|(index, _)| {
        text.get(index + 2..index + 2 + name.len())
            .is_some_and(|found| found.eq_ignore_ascii_case(name))
    });
    end.map_or("", |(index, _)| &text[index..])
}

/// Adds text with single spaces and without entities.
fn add_text(text: &mut String, part: &str) {
    let mut characters = part.chars();
    while let Some(character) = characters.next() {
        let character = if character == '&' {
            decode_entity(&mut characters)
        } else {
            character
        };
        if !character.is_whitespace() {
            text.push(character);
        } else if !text.is_empty() && !text.ends_with([' ', '\n']) {
            text.push(' ');
        }
    }
}

/// Decodes what follows an ampersand, or leaves the ampersand.
fn decode_entity(characters: &mut core::str::Chars) -> char {
    let rest = characters.as_str();
    let end = rest.bytes().take(10).position(|byte| byte == b';');
    let Some(name) = end.map(|end| &rest[..end]) else {
        return '&';
    };
    let decoded = match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "copy" => Some('©'),
        "mdash" => Some('—'),
        "ndash" => Some('–'),
        _ => name.strip_prefix('#').and_then(|number| {
            let value = match number.strip_prefix(['x', 'X']) {
                Some(digits) => u32::from_str_radix(digits, 16),
                None => number.parse(),
            };
            char::from_u32(value.ok()?)
        }),
    };
    if decoded.is_some() {
        *characters = rest[name.len() + 1..].chars();
    }
    decoded.unwrap_or('&')
}

/// Makes the text end with this many line breaks.
fn end_line(text: &mut String, breaks: usize) {
    text.truncate(text.trim_end_matches(' ').len());
    if text.is_empty() {
        return;
    }
    let existing = text.len() - text.trim_end_matches('\n').len();
    for _ in existing..breaks {
        text.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_become_text() {
        let html = "<!doctype html><html><head><title>T</title></head><body>\n <h1>Big &amp; bold</h1>\
            <script>if (a < b) { alert('</p>') }</script><style>p{}</style><p>One\n  two &lt;3 &#241;</p>\
            <!-- no --><ul><li>a</li><li>b</li></ul></body></html>";
        assert_eq!(
            text_of_html(html).trim(),
            "Big & bold\n\nOne two <3 ñ\n\n- a\n- b"
        );
    }

    #[test]
    fn broken_pages_are_harmless() {
        for html in [
            "",
            "<",
            "<a",
            "a<b>c",
            "&",
            "&;",
            "&#;",
            "&#x110000;",
            "&ñ;",
            "<script>",
            "<!--",
            "</",
            "<ñ>",
            "<script></scr",
            "&amp",
            "ñ</ñ",
        ] {
            text_of_html(html);
        }
        assert_eq!(text_of_html("a & b &unknown; c"), "a & b &unknown; c");
    }
}
