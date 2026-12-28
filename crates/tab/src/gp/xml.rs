//! As much of XML as a `score.gpif` needs, read in place: an element is a piece of the text, and
//! what is in it is looked at when it is asked for. So a large file costs no memory for a tree,
//! and a deep one no stack. What is not right in the text is taken as it comes.

use std::borrow::Cow;

#[derive(Clone, Copy, Debug)]
pub(super) struct Node<'a> {
    pub name: &'a str,
    /// The start tag behind the name.
    attributes: &'a str,
    /// From the start tag to the end tag.
    inner: &'a str,
}

/// A tag or something like one, from its `<` on.
enum Tag<'a> {
    Start {
        name: &'a str,
        attributes: &'a str,
        /// It is its own end.
        empty: bool,
    },
    End(&'a str),
    /// A comment, an instruction, characters as they are.
    Other,
}

/// The tag that `text` begins with, and how long it is.
fn tag(text: &str) -> (Tag<'_>, usize) {
    let until = |start: usize, mark: &str| {
        let end = text.get(start..).and_then(|t| t.find(mark));
        end.map_or(text.len(), |i| start + i + mark.len())
    };
    if text.starts_with("<!--") {
        return (Tag::Other, until(4, "-->"));
    }
    if text.starts_with("<![CDATA[") {
        return (Tag::Other, until(9, "]]>"));
    }
    if text.starts_with("<?") || text.starts_with("<!") {
        return (Tag::Other, until(2, ">"));
    }
    // A `>` in quotes does not end it.
    let mut quote = None;
    let end = text.bytes().position(|b| match quote {
        Some(q) => {
            if b == q {
                quote = None;
            }
            false
        }
        None => {
            if b == b'"' || b == b'\'' {
                quote = Some(b);
            }
            b == b'>'
        }
    });
    let (body, len) = match end {
        Some(end) => (&text[1..end], end + 1),
        None => (&text[1..], text.len()),
    };
    if let Some(name) = body.strip_prefix('/') {
        return (Tag::End(name.trim()), len);
    }
    let (body, empty) = match body.strip_suffix('/') {
        Some(body) => (body, true),
        None => (body, false),
    };
    let name = body.split(|c: char| c.is_ascii_whitespace()).next();
    let name = name.unwrap_or("");
    let start = Tag::Start {
        name,
        attributes: &body[name.len()..],
        empty,
    };
    (start, len)
}

impl<'a> Node<'a> {
    /// The outermost element of a text.
    pub fn root(text: &'a str) -> Option<Node<'a>> {
        Children { rest: text }.next()
    }

    pub fn children(&self) -> Children<'a> {
        Children { rest: self.inner }
    }

    pub fn child(&self, name: &str) -> Option<Node<'a>> {
        self.children().find(|c| c.name == name)
    }

    /// The text of a child, empty where there is none.
    pub fn text_of(&self, name: &str) -> String {
        self.child(name).map_or(String::new(), |c| c.text())
    }

    pub fn attribute(&self, name: &str) -> Option<&'a str> {
        let mut rest = self.attributes;
        loop {
            let (key, after) = rest.split_once('=')?;
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, next) = after[1..].split_once(quote)?;
            if key.trim() == name {
                return Some(value);
            }
            rest = next;
        }
    }

    /// The words between tags, for lists of numbers and names of things.
    pub fn words(&self) -> impl Iterator<Item = &'a str> {
        self.plain().split_ascii_whitespace()
    }

    /// The characters of an element that has nothing in it but them.
    pub fn plain(&self) -> &'a str {
        let text = self.inner.trim();
        // (Some files have an empty piece before the one that says something.)
        pieces(text)
            .map(|(text, _)| text.trim())
            .find(|t| !t.is_empty())
            .unwrap_or("")
    }

    /// The same, as they are meant, of all pieces.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (text, is_raw) in pieces(self.inner) {
            match is_raw {
                true => out.push_str(text),
                false => out.push_str(&meant(text)),
            }
        }
        out.trim().to_owned()
    }
}

/// A text in its pieces: each, and whether it is one of those that are taken as they are
/// (`<![CDATA[..]]>`).
fn pieces(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        if let Some(raw) = rest.strip_prefix("<![CDATA[") {
            let (piece, more) = raw.split_once("]]>").unwrap_or((raw, ""));
            rest = more;
            return Some((piece, true));
        }
        let (piece, more) = rest.split_at(rest.find("<![CDATA[").unwrap_or(rest.len()));
        rest = more;
        Some((piece, false))
    })
}

/// `&amp;` and its like as what they stand for.
fn meant(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // (No name of a character is longer.)
        let end = rest.bytes().take(12).position(|b| b == b';');
        let letter = end.and_then(|end| {
            let name = &rest[1..end];
            let code = |digits: &str, base| u32::from_str_radix(digits, base).ok();
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => match name.strip_prefix("#x") {
                    Some(hex) => code(hex, 16),
                    None => name.strip_prefix('#').and_then(|d| code(d, 10)),
                }
                .and_then(char::from_u32),
            }
        });
        match (letter, end) {
            (Some(letter), Some(end)) => {
                out.push(letter);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.into()
}

/// The elements in an element, one after another.
pub(super) struct Children<'a> {
    rest: &'a str,
}

impl<'a> Iterator for Children<'a> {
    type Item = Node<'a>;

    fn next(&mut self) -> Option<Node<'a>> {
        loop {
            self.rest = &self.rest[self.rest.find('<')?..];
            let (start, len) = tag(self.rest);
            self.rest = &self.rest[len..];
            let Tag::Start {
                name,
                attributes,
                empty,
            } = start
            else {
                continue;
            };
            if empty {
                return Some(Node {
                    name,
                    attributes,
                    inner: "",
                });
            }
            // Its end is the end tag with its name that no other start tag has taken.
            let (mut at, mut open) = (0, 1);
            while let Some(i) = self.rest[at..].find('<') {
                at += i;
                let (tag, len) = tag(&self.rest[at..]);
                match tag {
                    Tag::Start { name: n, empty, .. } if n == name && !empty => open += 1,
                    Tag::End(n) if n == name => open -= 1,
                    _ => {}
                }
                if open == 0 {
                    let inner = &self.rest[..at];
                    self.rest = &self.rest[at + len..];
                    return Some(Node {
                        name,
                        attributes,
                        inner,
                    });
                }
                at += len;
            }
            // It has none: all that is left is in it.
            let inner = std::mem::take(&mut self.rest);
            return Some(Node {
                name,
                attributes,
                inner,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_are_found_in_their_places() {
        let text = "<?xml version='1.0'?><!-- <No/> --><A x='1' y = \"a>b\"><B>1 2 &lt;3</B>\
                    <B><![CDATA[</B> & so]]></B><C/><A><B>in</B></A></A>";
        let a = Node::root(text).unwrap();
        assert_eq!(
            (a.name, a.attribute("x"), a.attribute("y")),
            ("A", Some("1"), Some("a>b"))
        );
        assert_eq!(a.attribute("z"), None);
        let names: Vec<_> = a.children().map(|c| c.name).collect();
        assert_eq!(names, ["B", "B", "C", "A"]);
        let texts: Vec<_> = a.children().map(|c| c.text()).collect();
        assert_eq!(texts[..3], ["1 2 <3", "</B> & so", ""]);
        assert_eq!(a.child("A").unwrap().text_of("B"), "in");
        assert_eq!(a.child("B").unwrap().words().count(), 3);
        let title = |text| Node::root(text).unwrap().text();
        assert_eq!(
            title("<A><![CDATA[]]><![CDATA[Two & one]]></A>"),
            "Two & one"
        );
        assert_eq!(title("<A>\n 1 &amp; <![CDATA[2]]>, 3</A>"), "1 & 2, 3");
        let words = Node::root("<A><![CDATA[]]>\n<![CDATA[1 2]]></A>").unwrap();
        assert_eq!(words.words().count(), 2);
        assert_eq!(meant("a &nix; &#65;&#x42; &"), "a &nix; AB &");
    }

    #[test]
    fn a_damaged_text_ends_somewhere() {
        for text in [
            "",
            "<",
            "<A",
            "<A><B><A>",
            "<A x=>",
            "</A><!--",
            "<A x='",
            "<![CDATA[",
        ] {
            if let Some(a) = Node::root(text) {
                a.attribute("x");
                assert!(a.children().count() < 3);
            }
        }
        let deep = "<A>".repeat(100_000);
        assert_eq!(Node::root(&deep).unwrap().children().count(), 1);
    }
}
