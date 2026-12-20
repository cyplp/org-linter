use crate::{document::Document, noqa::NoqaMap, violation::Violation};
use super::{Rule, Fixable};

/// ORG003 – No hard tab characters.
pub struct HardTabs;

impl Rule for HardTabs {
    fn id(&self) -> &str { "ORG003" }
    fn description(&self) -> &str { "No hard tab characters" }

    fn check(&self, doc: &Document) -> Vec<Violation> {
        let verbatim_flags = doc.verbatim_line_flags();
        doc.lines
            .iter()
            .enumerate()
            .filter(|(line_idx, _)| !verbatim_flags[*line_idx])
            .filter(|(_, line)| line.contains('\t'))
            .map(|(line_idx, _)| Violation::new(self.id(), line_idx + 1, "Hard tab character found"))
            .collect()
    }
}

impl Fixable for HardTabs {
    fn fix(&self, doc: &mut Document, noqa: &NoqaMap) -> usize {
        let verbatim_flags = doc.verbatim_line_flags();
        let mut count = 0;
        for (line_idx, line) in doc.lines.iter_mut().enumerate() {
            let is_fixable = !verbatim_flags[line_idx] && !noqa.is_disabled(self.id(), Some(line_idx + 1));
            if is_fixable && line.contains('\t') {
                *line = line.replace('\t', "    ");
                count += 1;
            }
        }
        if count > 0 {
            doc.content = doc.to_content();
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use crate::document::Document;

    fn doc(src: &str) -> Document {
        Document::from_content(PathBuf::from("test.org"), src.to_string())
    }

    #[test]
    fn detects_tab() {
        let document = doc("* H\n\tcontent\n");
        let violations = HardTabs.check(&document);
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, Some(2));
    }

    #[test]
    fn fix_replaces_tabs() {
        let mut document = doc("\tindented\n");
        HardTabs.fix(&mut document, &NoqaMap::default());
        assert!(!document.lines[0].contains('\t'));
        assert!(document.lines[0].starts_with("    "));
    }

    #[test]
    fn ignores_tabs_in_src_block() {
        let content = "* H\n\n#+BEGIN_SRC makefile\nall:\n\techo hi\n#+END_SRC\n";
        let mut document = doc(content);

        assert_eq!(HardTabs.check(&document), vec![]);
        assert_eq!(HardTabs.fix(&mut document, &NoqaMap::default()), 0);
        assert_eq!(document.to_content(), content);
    }
}
