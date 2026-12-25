//! Text inside XML and HTML

/// Escapes a value for an attribute in double quotes, or for text (#791, #795, #1423).
///
/// `&` goes first, so that the entities of the other characters are not escaped again.
pub(crate) fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_1423_escape_xml_escapes_each_character_once() {
        assert_eq!(super::xml(r#"a<b>&"c""#), "a&lt;b&gt;&amp;&quot;c&quot;");
        assert_eq!(super::xml("&lt;"), "&amp;lt;");
    }
}
