//! What this launcher version brings, for the "What's new" panel.
//!
//! The notes come from `CHANGELOG.md`, built into the launcher, so a launcher always shows
//! its own version's notes. The release workflows publish the same section as the update's notes
//! (release-tools, from this repository's CHANGELOG.md), so the file is the only place they are
//! written.

use serde::Serialize;

/// The changelog, as the launcher was built with it.
const CHANGELOG: &str = include_str!("../../CHANGELOG.md");

/// One version's notes, sent to the interface as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReleaseNotes {
    pub version: String,
    /// The section's list items, without their `- `.
    pub items: Vec<String>,
}

/// The list items of the `## <version>` section of `changelog`, or `None` when it has no such
/// section or the section has no items. An item may continue on indented lines.
pub fn notes_for(changelog: &str, version: &str) -> Option<ReleaseNotes> {
    let heading = format!("## {version}");
    let section: Vec<&str> = changelog
        .lines()
        .skip_while(|line| line.trim_end() != heading)
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .collect();
    let items = list_items(&section.join("\n"));
    (!items.is_empty()).then(|| ReleaseNotes { version: version.to_owned(), items })
}

/// The list items (`- `) of a changelog section's text, without their `- `: also the notes an
/// update carries, which are its version's section. An item may continue on indented lines.
pub fn list_items(text: &str) -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    for line in text.lines() {
        if let Some(item) = line.strip_prefix("- ") {
            items.push(item.trim().to_owned());
        } else if line.starts_with("  ") && !line.trim().is_empty() {
            if let Some(last) = items.last_mut() {
                last.push(' ');
                last.push_str(line.trim());
            }
        }
    }
    items
}

/// The notes of a launcher build of `version` in `changelog`: its own section for a release
/// (`0.7.5`), and its release's section for a test build (`0.7.5-test.3` shows `## 0.7.5`, as the
/// changelog has no section per test build). The notes keep the build's own version, so each test
/// build shows them once after it is installed, and the release shows them again.
pub fn notes_for_build(changelog: &str, version: &str) -> Option<ReleaseNotes> {
    let release = version.split('-').next().unwrap_or(version);
    notes_for(changelog, release).map(|notes| ReleaseNotes { version: version.to_owned(), ..notes })
}

/// The notes of the running launcher's version (`version`), from the built-in changelog.
pub fn current(version: &str) -> Option<ReleaseNotes> {
    notes_for_build(CHANGELOG, version)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Changelog\n\nIntro.\n\n## 0.2.0\n\n- Controllers drive the launcher.\n- Disc images\n  are read in place.\n\n## 0.1.0\n\n- First release.\n";

    #[test]
    fn reads_the_items_of_a_version() {
        let notes = notes_for(SAMPLE, "0.2.0").unwrap();
        assert_eq!(notes.items, ["Controllers drive the launcher.", "Disc images are read in place."]);
        assert_eq!(notes_for(SAMPLE, "0.1.0").unwrap().items, ["First release."]);
    }

    #[test]
    fn a_version_without_a_section_has_no_notes() {
        assert_eq!(notes_for(SAMPLE, "0.3.0"), None);
        // "0.1" is not "0.1.0".
        assert_eq!(notes_for(SAMPLE, "0.1"), None);
    }

    #[test]
    fn a_test_build_shows_its_releases_notes_under_its_own_version() {
        let notes = notes_for_build(SAMPLE, "0.2.0-test.3").unwrap();
        assert_eq!(notes.version, "0.2.0-test.3");
        assert_eq!(notes.items, notes_for(SAMPLE, "0.2.0").unwrap().items);
        assert_eq!(notes_for_build(SAMPLE, "0.2.0"), notes_for(SAMPLE, "0.2.0"));
        // A test build of a release without a section has no notes.
        assert_eq!(notes_for_build(SAMPLE, "0.3.0-test.1"), None);
    }

    #[test]
    fn the_launchers_own_version_has_notes() {
        // A version bump adds its section; the release scripts refuse a version without one.
        assert!(current(env!("CARGO_PKG_VERSION")).is_some());
    }
}
