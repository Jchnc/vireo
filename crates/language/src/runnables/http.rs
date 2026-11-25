//! HTTP files: each request of a `.http` or `.rest` file, which the send button starts.

use ropey::Rope;
use tree_sitter as ts;

use super::{Runnable, RunnableKind, line_of, text};

pub(super) fn find(root: ts::Node<'_>, rope: &Rope) -> Vec<Runnable> {
    let mut out = Vec::new();
    let mut cursor = root.walk();
    for section in root.children(&mut cursor) {
        if section.kind() != "section" {
            continue;
        }
        let mut inner = section.walk();
        let mut title = None;
        for node in section.children(&mut inner) {
            match node.kind() {
                "request_separator" => {
                    let mut parts = node.walk();
                    title = node
                        .children(&mut parts)
                        .find(|part| part.kind() == "value")
                        .map(|part| text(rope, part).trim().to_owned())
                        .filter(|title| !title.is_empty());
                }
                "request" => {
                    let name = title.clone().unwrap_or_else(|| {
                        text(rope, node)
                            .lines()
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_owned()
                    });
                    out.push(Runnable {
                        kind: RunnableKind::Request,
                        line: line_of(node),
                        path: vec![name],
                    });
                }
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;
    use super::RunnableKind::Request;

    #[test]
    fn every_request_is_sendable_and_named_by_its_title_or_its_line() {
        let source = "@host = http://x\n\n### List\nGET {{host}}/a\n\n###\nPOST {{host}}/b\nContent-Type: text/plain\n\nhi\n";
        assert_eq!(
            found("HTTP", source),
            [
                (Request, 3, "List".to_owned()),
                (Request, 6, "POST {{host}}/b".to_owned()),
            ]
        );
    }

    #[test]
    fn a_file_without_requests_has_nothing_to_send() {
        assert_eq!(found("HTTP", "# nothing\n@a = 1\n"), []);
    }
}
