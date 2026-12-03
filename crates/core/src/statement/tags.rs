//! A small reader for OFX markup, both flavours:
//! - OFX 1.x is SGML: values are not closed (`<TRNAMT>-54.98<FITID>…`), aggregates are;
//! - OFX 2.x is XML: everything is closed.
//!
//! A tag followed by text is a value (closed or not). A tag followed by another tag is an
//! aggregate when it is a known OFX aggregate, closed by `</NAME>`; otherwise an empty value.

/// An element: a value (`text`) or an aggregate (`children`).
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub name: String,
    pub text: Option<String>,
    pub children: Vec<Node>,
    /// Line of the opening tag (from 1).
    pub line: usize,
}

impl Node {
    fn new(name: &str, line: usize) -> Node {
        Node {
            name: name.to_string(),
            text: None,
            children: Vec::new(),
            line,
        }
    }

    /// The first child with this name.
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == name)
    }

    /// The text of the first child with this name, trimmed, if not empty.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.child(name)
            .and_then(|child| child.text.as_deref())
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    /// Every element with this name, at any depth (not inside another match).
    pub fn find_all<'a>(&'a self, name: &str, found: &mut Vec<&'a Node>) {
        for child in &self.children {
            if child.name == name {
                found.push(child);
            } else {
                child.find_all(name, found);
            }
        }
    }
}

/// OFX aggregates that may contain no text: anything else followed by a tag is an empty value.
fn is_aggregate(name: &str) -> bool {
    const AGGREGATES: &[&str] = &[
        "OFX",
        "SONRS",
        "STATUS",
        "FI",
        "STMTRS",
        "CCSTMTRS",
        "INVSTMTRS",
        "BANKACCTFROM",
        "CCACCTFROM",
        "INVACCTFROM",
        "BANKACCTTO",
        "CCACCTTO",
        "BANKTRANLIST",
        "INVTRANLIST",
        "STMTTRN",
        "LEDGERBAL",
        "AVAILBAL",
        "BALLIST",
        "BAL",
        "PAYEE",
        "CURRENCY",
        "ORIGCURRENCY",
        "INVPOSLIST",
        "INVBAL",
    ];
    AGGREGATES.contains(&name)
        || name.ends_with("MSGSRSV1")
        || name.ends_with("MSGSRSV2")
        || name.ends_with("TRNRS")
}

enum Token<'a> {
    Open(&'a str),
    Close(&'a str),
    /// `<NAME/>`
    Empty(&'a str),
    Text(&'a str),
}

/// Tokens with the line where they start. Comments, `<?…?>` and `<!…>` are skipped.
fn tokens(text: &str) -> Vec<(Token<'_>, usize)> {
    let mut out = Vec::new();
    let mut line = 1;
    let mut rest = text;
    while !rest.is_empty() {
        match rest.find('<') {
            Some(0) => {
                let end = if rest.starts_with("<!--") {
                    rest.find("-->").map(|i| i + 3)
                } else {
                    rest.find('>').map(|i| i + 1)
                };
                let end = end.unwrap_or(rest.len());
                let tag = &rest[..end];
                let inner = tag.trim_start_matches('<').trim_end_matches('>').trim();
                if let Some(name) = inner.strip_prefix('/') {
                    out.push((Token::Close(name.trim()), line));
                } else if inner.starts_with('?') || inner.starts_with('!') {
                    // Declaration, processing instruction or comment.
                } else if let Some(name) = inner.strip_suffix('/') {
                    out.push((Token::Empty(first_word(name)), line));
                } else if !inner.is_empty() {
                    out.push((Token::Open(first_word(inner)), line));
                }
                line += tag.matches('\n').count();
                rest = &rest[end..];
            }
            found => {
                let end = found.unwrap_or(rest.len());
                let text = &rest[..end];
                if !text.trim().is_empty() {
                    out.push((Token::Text(text), line));
                }
                line += text.matches('\n').count();
                rest = &rest[end..];
            }
        }
    }
    out
}

/// The tag name, without attributes.
fn first_word(inner: &str) -> &str {
    inner.split_whitespace().next().unwrap_or(inner)
}

/// The document as a tree under a nameless root. Lenient: an unknown closing tag is ignored,
/// an unclosed aggregate ends with its parent.
pub fn read(text: &str) -> Node {
    let tokens = tokens(text);
    let mut stack: Vec<Node> = vec![Node::new("", 0)];
    let mut i = 0;
    while i < tokens.len() {
        let (token, line) = (&tokens[i].0, tokens[i].1);
        match token {
            Token::Open(name) => {
                let name = name.to_ascii_uppercase();
                let next_text = match tokens.get(i + 1) {
                    Some((Token::Text(text), _)) => Some(*text),
                    _ => None,
                };
                if let Some(text) = next_text {
                    let mut node = Node::new(&name, line);
                    node.text = Some(unescape(text.trim()));
                    stack.last_mut().expect("root").children.push(node);
                    i += 1;
                    // XML: the value is closed.
                    if matches!(tokens.get(i + 1), Some((Token::Close(close), _)) if close.eq_ignore_ascii_case(&name))
                    {
                        i += 1;
                    }
                } else if matches!(tokens.get(i + 1), Some((Token::Close(close), _)) if close.eq_ignore_ascii_case(&name))
                {
                    // <NAME></NAME>: an empty value.
                    let mut node = Node::new(&name, line);
                    node.text = Some(String::new());
                    stack.last_mut().expect("root").children.push(node);
                    i += 1;
                } else if is_aggregate(&name) {
                    stack.push(Node::new(&name, line));
                } else {
                    let mut node = Node::new(&name, line);
                    node.text = Some(String::new());
                    stack.last_mut().expect("root").children.push(node);
                }
            }
            Token::Empty(name) => {
                let mut node = Node::new(&name.to_ascii_uppercase(), line);
                node.text = Some(String::new());
                stack.last_mut().expect("root").children.push(node);
            }
            Token::Close(name) => {
                let name = name.to_ascii_uppercase();
                if stack[1..].iter().any(|node| node.name == name) {
                    // Closes it, and any aggregate left open inside it.
                    while let Some(node) = stack.pop() {
                        let done = node.name == name;
                        stack.last_mut().expect("root").children.push(node);
                        if done {
                            break;
                        }
                    }
                }
            }
            Token::Text(_) => {}
        }
        i += 1;
    }
    while stack.len() > 1 {
        let node = stack.pop().expect("not root");
        stack.last_mut().expect("root").children.push(node);
    }
    stack.pop().expect("root")
}

/// `&amp;` `&lt;` `&gt;` `&quot;` `&apos;` `&#nn;` `&#xhh;`.
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end) = after.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let entity = &after[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgml_values_are_not_closed() {
        let root = read(
            "<OFX>\n<STMTTRN>\n<TRNAMT>-5.00\n<NAME>A &amp; B\n<MEMO>\n</STMTTRN>\n\
             <STMTTRN><TRNAMT>2</STMTTRN></OFX>",
        );
        let ofx = root.child("OFX").unwrap();
        let mut found = Vec::new();
        ofx.find_all("STMTTRN", &mut found);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].value("TRNAMT"), Some("-5.00"));
        assert_eq!(found[0].value("NAME"), Some("A & B"));
        assert_eq!(found[0].value("MEMO"), None);
        assert_eq!(found[0].line, 2);
        assert_eq!(found[1].value("TRNAMT"), Some("2"));
    }

    #[test]
    fn xml_values_are_closed() {
        let root = read(
            "<?xml version=\"1.0\"?><?OFX OFXHEADER=\"200\"?>\n<OFX><LEDGERBAL><BALAMT>12.5</BALAMT>\
             <DTASOF>20261130</DTASOF></LEDGERBAL><MEMO></MEMO><X/></OFX>",
        );
        let ofx = root.child("OFX").unwrap();
        assert_eq!(
            ofx.child("LEDGERBAL").unwrap().value("BALAMT"),
            Some("12.5")
        );
        assert_eq!(ofx.value("MEMO"), None);
        assert!(ofx.child("X").is_some());
    }

    #[test]
    fn unclosed_aggregates_end_with_their_parent() {
        let root =
            read("<OFX><BANKTRANLIST><STMTTRN><FITID>1</BANKTRANLIST><LEDGERBAL><BALAMT>3</OFX>");
        let ofx = root.child("OFX").unwrap();
        let list = ofx.child("BANKTRANLIST").unwrap();
        assert_eq!(list.child("STMTTRN").unwrap().value("FITID"), Some("1"));
        assert_eq!(ofx.child("LEDGERBAL").unwrap().value("BALAMT"), Some("3"));
    }

    #[test]
    fn entities() {
        assert_eq!(
            unescape("A&lt;B&#233;&#xE9; &unknown; R&D"),
            "A<Béé &unknown; R&D"
        );
    }
}
