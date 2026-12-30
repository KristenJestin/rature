//! Formatting on the user's own save (`Ctrl-s`), never on a change made from outside.

use std::path::Path;

use crate::document;

/// `text` formatted as its file's kind says: Markdown by dprint, JSON pretty-printed. Unchanged
/// for any other kind, when the text does not parse, or when it nests deeper than a page draws:
/// dprint, as the reader, calls itself a level down.
pub fn format(path: &Path, text: &str) -> String {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let formatted = match ext.as_str() {
        "md" | "markdown" | "mdown" if !document::too_deep(text) => markdown(text),
        "json" => serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .and_then(|value| serde_json::to_string_pretty(&value).ok())
            .map(|pretty| pretty + "\n"),
        _ => None,
    };
    formatted.unwrap_or_else(|| text.to_string())
}

fn markdown(text: &str) -> Option<String> {
    use dprint_plugin_markdown::configuration::{ConfigurationBuilder, TextWrap};
    let config = ConfigurationBuilder::new()
        .text_wrap(TextWrap::Maintain)
        .build();
    match dprint_plugin_markdown::format_text(text, &config, |_, _, _| Ok(None)) {
        Ok(Some(formatted)) => Some(formatted),
        Ok(None) => Some(text.to_string()),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line_break;
    use crate::nesting::samples;

    #[test]
    fn a_note_nested_deep_is_left_as_it_is() {
        for text in [
            samples::list(300),
            samples::quote(5000),
            samples::hidden_quote(2000),
            samples::marks(500),
        ] {
            assert_eq!(format(Path::new("a.md"), &text), text);
        }
        // Down to the bound, a list is formatted.
        let list = samples::list(crate::nesting::MOST);
        let formatted = format(Path::new("a.md"), &list.replace("- ", "* "));
        assert_eq!(formatted, list);
    }

    #[test]
    fn the_line_breaks_typed_are_kept_and_a_second_format_changes_nothing() {
        let path = Path::new("a.md");
        for text in [
            "First\\\nSecond\n",
            "First\\\nSecond\\\nThird\n\nFourth\n",
            "> First\\\n> Second\n>\n> Third\n",
            "First\\\n\\\nSecond\n",
        ] {
            assert_eq!(format(path, text), text);
        }
        // At the start of a paragraph, after a space, after an address: as many are left.
        for text in [
            "\\\nFirst\n",
            "First \\\nSecond\n",
            "See https://example.org/a \\\nSecond\n",
        ] {
            let once = format(path, text);
            assert_eq!(line_break::marks(&once).len(), 1, "{once}");
            assert_eq!(format(path, &once), once);
        }
        // Why the mark is a `\`: two spaces would be made one.
        assert_eq!(format(path, "First  \nSecond\n"), "First\\\nSecond\n");
    }

    #[test]
    fn markdown_and_json_are_formatted_and_the_rest_left_alone() {
        let md = format(Path::new("a.md"), "#  Title\n* one\n* two\n");
        assert_eq!(md, "# Title\n\n- one\n- two\n");
        assert_eq!(
            format(Path::new("a.json"), "{\"a\":1}"),
            "{\n  \"a\": 1\n}\n"
        );
        assert_eq!(format(Path::new("a.json"), "{bad"), "{bad");
        assert_eq!(format(Path::new("a.rs"), "fn  x(){}"), "fn  x(){}");
    }
}
