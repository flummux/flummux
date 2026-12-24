//! The ends of a text's parentheses, found in one pass so that a text of
//! many `#(` that never close is scanned once, not once per `#(`.

/// For each index of `bytes` that holds a `(`, the index of the `)` that
/// closes it, counting nested parentheses; `None` at every other index and
/// for a `(` that nothing closes.
pub(in crate::format) fn ends(bytes: &[u8]) -> Vec<Option<usize>> {
    let mut found = vec![None; bytes.len()];
    let mut open = Vec::new();
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' => open.push(at),
            b')' => {
                if let Some(start) = open.pop() {
                    found[start] = Some(at);
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::closing_paren;
    use super::ends;

    #[test]
    fn each_paren_closes_where_a_scan_from_it_closes() {
        let texts = [
            "",
            "(",
            ")",
            "()",
            "(()",
            ")(",
            "(a(b)c)",
            "#( ( #( )",
            "((()))())(",
            "#(a#(b)",
            "x)(y(z))",
            "#(#(#(#(",
        ];
        for text in texts {
            let bytes = text.as_bytes();
            let found = ends(bytes);
            assert_eq!(found.len(), bytes.len(), "{text:?}");
            for (at, end) in found.into_iter().enumerate() {
                let scanned = (bytes[at] == b'(')
                    .then(|| closing_paren(&bytes[at + 1..]).map(|end| at + 1 + end))
                    .flatten();
                assert_eq!(end, scanned, "{text:?} at {at}");
            }
        }
    }
}
