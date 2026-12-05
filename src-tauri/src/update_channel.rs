//! Which launcher version to install, given the update channel and the manifests read.
//!
//! Every Alboria launcher has two channels (alboria-notes: release-channels.md):
//!
//! - **release**: what every player gets. Only the product's release manifest is read.
//! - **testing**: builds of the next release (`x.y.z-test.N`), for tester accounts that turned
//!   Testing builds on. Both the release and the testing manifest are read, and the higher version
//!   wins.
//!
//! Versions follow semver, which puts `x.y.z-test.N` above the previous release and below `x.y.z`,
//! so a tester on `0.7.5-test.3` moves to `0.7.5` on its own once it is released. The updater never
//! goes down a version, with one exception: a launcher on the release channel that runs a test
//! build goes to the latest release whenever that differs from the installed version, even if it
//! is lower. That is how a player who turned Testing builds off, or whose account lost the tester
//! flag, comes back to what everyone else plays.
//!
//! This module knows nothing about Tauri, files or the network: the caller reads the manifests and
//! the settings and hands over the versions, so the same file (with its tests) can be copied into
//! any Alboria launcher. Its only dependency is the `semver` crate, which Tauri's updater uses too.

use semver::Version;

/// The prerelease label of a test build: `x.y.z-test.N`.
pub const TEST_LABEL: &str = "test";

/// The channel a launcher updates from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Release,
    Testing,
}

impl Channel {
    /// The channel for a launcher whose player turned Testing builds on or off (`testing_builds`)
    /// and whose signed-in account has the tester flag or not (`tester`). Both are needed: the
    /// setting alone does nothing for an account that is not, or is no longer, a tester.
    pub fn new(testing_builds: bool, tester: bool) -> Self {
        if testing_builds && tester { Channel::Testing } else { Channel::Release }
    }

    /// The manifests this channel reads, in the order to read them.
    pub fn manifests(self) -> &'static [Manifest] {
        match self {
            Channel::Release => &[Manifest::Release],
            Channel::Testing => &[Manifest::Release, Manifest::Testing],
        }
    }
}

/// One of the two manifests a product publishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manifest {
    Release,
    Testing,
}

/// Whether `version` is a test build: its prerelease starts with [`TEST_LABEL`] (`0.7.5-test.2`).
pub fn is_test_build(version: &Version) -> bool {
    version.pre.as_str().split('.').next() == Some(TEST_LABEL)
}

/// The manifest whose version the launcher installs, or `None` to stay on `current`.
///
/// `release` and `testing` are the versions the manifests list, `None` for a manifest that was not
/// read (unreachable, missing, or not this channel's). A testing version on the release channel is
/// ignored, so a caller that read it anyway cannot move a player onto a test build.
///
/// - Testing channel: the higher of both versions when it is above `current`; on a tie the release
///   manifest, since it is the same version and the one everybody has.
/// - Release channel: the release version when it is above `current`, or when `current` is a test
///   build and the release differs from it (the one downgrade allowed).
pub fn choose(channel: Channel, current: &Version, release: Option<&Version>, testing: Option<&Version>) -> Option<Manifest> {
    match channel {
        Channel::Testing => {
            let best = match (release, testing) {
                (Some(release), Some(testing)) if testing > release => Some((Manifest::Testing, testing)),
                (Some(release), _) => Some((Manifest::Release, release)),
                (None, Some(testing)) => Some((Manifest::Testing, testing)),
                (None, None) => None,
            };
            best.filter(|(_, version)| *version > current).map(|(manifest, _)| manifest)
        }
        Channel::Release => {
            let release = release?;
            let newer = release > current;
            let leaves_test_build = is_test_build(current) && release != current;
            (newer || leaves_test_build).then_some(Manifest::Release)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    /// `choose` with versions written as text, `None` for a manifest not read.
    fn pick(channel: Channel, current: &str, release: Option<&str>, testing: Option<&str>) -> Option<Manifest> {
        let release = release.map(v);
        let testing = testing.map(v);
        choose(channel, &v(current), release.as_ref(), testing.as_ref())
    }

    #[test]
    fn the_testing_channel_needs_the_setting_and_the_tester_flag() {
        assert_eq!(Channel::new(true, true), Channel::Testing);
        assert_eq!(Channel::new(true, false), Channel::Release);
        assert_eq!(Channel::new(false, true), Channel::Release);
        assert_eq!(Channel::new(false, false), Channel::Release);
    }

    #[test]
    fn each_channel_reads_its_manifests() {
        assert_eq!(Channel::Release.manifests(), &[Manifest::Release]);
        assert_eq!(Channel::Testing.manifests(), &[Manifest::Release, Manifest::Testing]);
    }

    #[test]
    fn recognises_test_builds() {
        assert!(is_test_build(&v("0.7.5-test.1")));
        assert!(is_test_build(&v("0.7.5-test.12")));
        assert!(is_test_build(&v("0.7.5-test")));
        assert!(!is_test_build(&v("0.7.5")));
        // A kit attempt or any other prerelease is not a test build.
        assert!(!is_test_build(&v("0.7.5-2")));
        assert!(!is_test_build(&v("0.7.5-testing.1")));
        assert!(!is_test_build(&v("0.7.5-rc.1")));
    }

    #[test]
    fn semver_orders_test_builds_between_releases() {
        assert!(v("0.7.4") < v("0.7.5-test.1"));
        assert!(v("0.7.5-test.1") < v("0.7.5-test.2"));
        // Numeric identifiers compare as numbers, not as text.
        assert!(v("0.7.5-test.9") < v("0.7.5-test.10"));
        assert!(v("0.7.5-test.10") < v("0.7.5"));
    }

    #[test]
    fn the_release_channel_takes_a_newer_release_only() {
        use Manifest::Release;
        assert_eq!(pick(Channel::Release, "0.7.4", Some("0.7.5"), None), Some(Release));
        assert_eq!(pick(Channel::Release, "0.7.5", Some("0.7.5"), None), None);
        assert_eq!(pick(Channel::Release, "0.7.5", Some("0.7.4"), None), None);
        // An unreachable manifest is no update.
        assert_eq!(pick(Channel::Release, "0.7.4", None, None), None);
    }

    #[test]
    fn the_release_channel_ignores_the_testing_manifest() {
        assert_eq!(pick(Channel::Release, "0.7.4", Some("0.7.4"), Some("0.7.5-test.1")), None);
        assert_eq!(pick(Channel::Release, "0.7.4", None, Some("0.7.5-test.1")), None);
    }

    #[test]
    fn a_test_build_on_the_release_channel_goes_back_to_the_release() {
        use Manifest::Release;
        // The one downgrade: from a test build to the latest release, even a lower one.
        assert_eq!(pick(Channel::Release, "0.7.5-test.3", Some("0.7.4"), None), Some(Release));
        // And up, as anyone else, when the release is out.
        assert_eq!(pick(Channel::Release, "0.7.5-test.3", Some("0.7.5"), None), Some(Release));
        assert_eq!(pick(Channel::Release, "0.7.5-test.3", Some("0.7.6"), None), Some(Release));
        // Without the release manifest there is nothing to go to.
        assert_eq!(pick(Channel::Release, "0.7.5-test.3", None, None), None);
    }

    #[test]
    fn the_testing_channel_takes_the_higher_version() {
        use Manifest::{Release, Testing};
        assert_eq!(pick(Channel::Testing, "0.7.4", Some("0.7.4"), Some("0.7.5-test.1")), Some(Testing));
        assert_eq!(pick(Channel::Testing, "0.7.5-test.1", Some("0.7.4"), Some("0.7.5-test.2")), Some(Testing));
        // The release of the tested version is above every test build of it.
        assert_eq!(pick(Channel::Testing, "0.7.5-test.3", Some("0.7.5"), Some("0.7.5-test.3")), Some(Release));
        // A testing manifest left behind by a release (0.7.5-test.3 while 0.7.6 is out).
        assert_eq!(pick(Channel::Testing, "0.7.5", Some("0.7.6"), Some("0.7.5-test.3")), Some(Release));
        // The same version in both: the release manifest.
        assert_eq!(pick(Channel::Testing, "0.7.4", Some("0.7.5"), Some("0.7.5")), Some(Release));
    }

    #[test]
    fn the_testing_channel_never_goes_down() {
        assert_eq!(pick(Channel::Testing, "0.7.5-test.3", Some("0.7.4"), Some("0.7.5-test.3")), None);
        assert_eq!(pick(Channel::Testing, "0.7.5-test.3", Some("0.7.4"), Some("0.7.5-test.2")), None);
        // The testing manifest unreachable: a test build stays, it does not fall back to the release.
        assert_eq!(pick(Channel::Testing, "0.7.5-test.3", Some("0.7.4"), None), None);
    }

    #[test]
    fn the_testing_channel_works_with_one_manifest() {
        use Manifest::{Release, Testing};
        assert_eq!(pick(Channel::Testing, "0.7.4", None, Some("0.7.5-test.1")), Some(Testing));
        assert_eq!(pick(Channel::Testing, "0.7.4", Some("0.7.5"), None), Some(Release));
        assert_eq!(pick(Channel::Testing, "0.7.4", None, None), None);
    }
}
