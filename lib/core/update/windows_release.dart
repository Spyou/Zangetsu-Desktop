/// Which Windows release this build is, and where new ones are published.
///
/// The in-app updater compares [kWindowsAppTag] with the newest GitHub release
/// tag in [kWindowsReleaseRepo]. When publishing a new beta:
///   1. bump [kWindowsAppTag] here (and AppVersion / BetaName in the
///      installer script) BEFORE building,
///   2. create a GitHub release on [kWindowsReleaseRepo] with a tag in the
///      same form (for example `v2.3.7-beta4`),
///   3. attach the installer (`...-setup.exe`) and the portable `.zip`.
/// Installed copies update from the `-setup.exe`, portable copies from the
/// `.zip`.
library;

/// This build's release tag. Betas end in `-betaN`; a final release has no
/// label. Ordered by [UpdateService.compareVersions] (beta4 > beta3, and a
/// final release outranks its betas).
///
/// Testing only: `--dart-define=ZANGETSU_APP_TAG=v2.3.7-beta99` builds a copy
/// that calls itself another version. Normal builds never pass it.
const String kWindowsAppTag = String.fromEnvironment(
  'ZANGETSU_APP_TAG',
  defaultValue: 'v2.3.7-beta3',
);

/// GitHub repository ("owner/name") whose releases carry Windows updates.
///
/// Testing only: `--dart-define=ZANGETSU_UPDATE_REPO=owner/name` points a
/// build at another repository (a fork with a test release). It is fixed at
/// build time, so nothing on a user's PC can change where updates come from.
const String kWindowsReleaseRepo = String.fromEnvironment(
  'ZANGETSU_UPDATE_REPO',
  defaultValue: 'Spyou/Zangetsu-Desktop',
);

/// GitHub API address listing that repository's releases (newest first).
const String kWindowsReleasesApi =
    'https://api.github.com/repos/$kWindowsReleaseRepo/releases?per_page=20';

/// The releases page people can open in a browser.
const String kWindowsReleasesPage =
    'https://github.com/$kWindowsReleaseRepo/releases';

/// Short, friendly name for a tag: `v2.3.7-beta4` → `Beta 4 (2.3.7)`,
/// `v2.4.0` → `2.4.0`.
String friendlyReleaseName(String tag) {
  var s = tag.trim();
  if (s.startsWith('v') || s.startsWith('V')) s = s.substring(1);
  final dash = s.indexOf('-');
  if (dash < 0) return s;
  final core = s.substring(0, dash);
  final label = s.substring(dash + 1);
  final beta = RegExp(
    r'^beta\.?(\d+)$',
    caseSensitive: false,
  ).firstMatch(label);
  if (beta != null) return 'Beta ${beta.group(1)} ($core)';
  return '$core $label';
}
