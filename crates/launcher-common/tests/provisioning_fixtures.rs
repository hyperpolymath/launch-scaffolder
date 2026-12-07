// SPDX-License-Identifier: MPL-2.0
//! The provisioning fixtures, driven through the real engine.
//!
//! `check/` is a broken repository with exactly three faults. Each repair in
//! `check-repairs/` must remove its own FAIL and no other (kill the mutant),
//! and all three together must bring `provision-check.sh` to rc 0 — the
//! positive control, without which "exactly three FAILs" could be a checker
//! that fails everything.
//!
//! `lang/` holds one small repository per detection case: `langs` must name
//! the right language, the deno leftovers must raise PV-W30 (and stop raising
//! it once removed), and an offline mint must merge each custom Justfile
//! recipe into its `-local` twin.
//!
//! The engine is bash and needs `just` and `git`: a missing tool fails these
//! tests loudly, because a skipped conformance test is not a pass.

use launch_scaffolder_common::provisioning::{
    canon::{Canon, ENGINE_FILES},
    mint::{self, Act, Options},
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/provisioning");

/// The canon engine library, which the `lang/` fixtures do not carry.
const LIB: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../standards/provisioning/templates/build/just/provision-lib.sh"
);

/// The three faults planted in `check/`, as `provision-check.sh` words them.
const CHECK_FAILS: [&str; 3] = [
    "root recipe missing: fmt-check",
    "mise.lock is empty (latest is not concrete; run: mise lock)",
    "guix.scm: no package field: version build-system home-page synopsis description license",
];

/// Copy fixture `rel` to a fresh directory named `tag` under cargo's test
/// tmpdir, and make it a git repository (the engine takes the repo name from
/// git, so an un-initialised copy would report the enclosing checkout).
///
/// The `check` fixture carries no engine of its own: the baked canon engine is
/// written in here, so the test always exercises the engine the binary ships
/// rather than a committed copy that could drift from it.
fn scratch(rel: &str, tag: &str) -> PathBuf {
    let dst = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("provisioning-{tag}"));
    let _ = std::fs::remove_dir_all(&dst);
    let ok = Command::new("cp")
        .arg("-r")
        .arg(Path::new(FIXTURES).join(rel))
        .arg(&dst)
        .status()
        .expect("cp")
        .success();
    assert!(ok, "copying fixture {rel}");
    if rel == "check" {
        for e in ENGINE_FILES {
            let f = dst.join(e);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, Canon::Baked.file(e).unwrap()).unwrap();
        }
    }
    let ok = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dst)
        .status()
        .expect("git is required by the provisioning engine")
        .success();
    assert!(ok, "git init in {}", dst.display());
    dst
}

/// Run the repository's own `provision-check.sh --dev`; return its exit code
/// and the set of FAIL messages it printed.
fn provision_check(repo: &Path) -> (i32, BTreeSet<String>) {
    let out = Command::new("bash")
        .args(["build/just/provision-check.sh", "--dev", "."])
        .current_dir(repo)
        .output()
        .expect("bash");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let fails = stdout
        .lines()
        .filter_map(|l| l.trim().strip_prefix("FAIL"))
        .map(|l| l.trim().to_string())
        .collect();
    let code = out
        .status
        .code()
        .expect("provision-check.sh killed by a signal");
    (code, fails)
}

/// Run a verb of the canon `provision-lib.sh` against `repo`; return stdout
/// and stderr together.
fn lib(repo: &Path, verb: &str) -> String {
    let out = Command::new("bash")
        .arg(LIB)
        .arg(verb)
        .env("PROVISION_ROOT", repo)
        .current_dir(repo)
        .output()
        .expect("bash");
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The FAIL set expected once the faults in `fixed` have been repaired.
fn expected_without(fixed: &[usize]) -> BTreeSet<String> {
    CHECK_FAILS
        .iter()
        .enumerate()
        .filter(|(i, _)| !fixed.contains(i))
        .map(|(_, f)| f.to_string())
        .collect()
}

/// Apply repair `i` (an index into [`CHECK_FAILS`]) to `repo`.
fn repair(repo: &Path, i: usize) {
    let repairs = Path::new(FIXTURES).join("check-repairs");
    match i {
        0 => {
            let jf = repo.join("Justfile");
            let mut s = std::fs::read_to_string(&jf).unwrap();
            s.push_str("fmt-check: provision::fmt-check\n");
            std::fs::write(jf, s).unwrap();
        }
        1 => {
            std::fs::copy(repairs.join("mise.lock"), repo.join("mise.lock")).unwrap();
        }
        2 => {
            std::fs::copy(repairs.join("guix.scm"), repo.join("guix.scm")).unwrap();
        }
        _ => unreachable!(),
    }
}

/// Verify engine language detection for documentation, Idris, and Rust fixtures.
#[test]
fn langs_names_each_fixture_language() {
    for (fixture, lang) in [
        ("docsr", "docs"),
        ("idr", "idris2"),
        ("rustd", "rust"),
        ("rustr", "rust"),
        ("srcc", "docs"),
    ] {
        let repo = scratch(&format!("lang/{fixture}"), &format!("langs-{fixture}"));
        assert_eq!(lib(&repo, "langs").trim(), lang, "{fixture}");
    }
}

/// Verify the Deno-leftover warning disappears when deno.json is removed from Rust fixtures.
#[test]
fn doctor_warns_on_deno_leftovers_and_only_then() {
    for fixture in ["rustd", "rustr"] {
        let repo = scratch(&format!("lang/{fixture}"), &format!("deno-{fixture}"));
        assert!(
            lib(&repo, "doctor").contains("PV-W30 deno.json"),
            "{fixture}"
        );
        std::fs::remove_file(repo.join("deno.json")).unwrap();
        assert!(
            !lib(&repo, "doctor").contains("PV-W30"),
            "{fixture} without deno.json"
        );
    }
}

/// The tests that run `provision-check.sh` or `just --summary`, so need
/// `just` >= 1.42 on PATH. The estate `rust-ci` reusable has no `just` and
/// skips this module by name (`rust-ci.yml`); `launcher-artefacts.yml`
/// installs `just` and runs it.
mod needs_just {
    use super::*;

    /// Verify the broken fixture fails with exactly the three planted conformance faults.
    #[test]
    fn check_fixture_fails_on_exactly_its_three_faults() {
        let repo = scratch("check", "check");
        let (code, fails) = provision_check(&repo);
        assert_eq!(code, 1);
        assert_eq!(fails, expected_without(&[]));
    }

    /// Verify each targeted repair removes its own finding while the other faults still fail.
    #[test]
    fn each_repair_removes_only_its_own_fail() {
        for i in 0..CHECK_FAILS.len() {
            let repo = scratch("check", &format!("check-repair-{i}"));
            repair(&repo, i);
            let (code, fails) = provision_check(&repo);
            assert_eq!(code, 1, "repair {i}: two faults remain");
            assert_eq!(fails, expected_without(&[i]), "repair {i}");
        }
    }

    /// Verify repairing every planted fault yields a successful check with no failures.
    #[test]
    fn all_repairs_together_pass() {
        let repo = scratch("check", "check-repaired");
        for i in 0..CHECK_FAILS.len() {
            repair(&repo, i);
        }
        let (code, fails) = provision_check(&repo);
        assert!(fails.is_empty(), "{fails:?}");
        assert_eq!(code, 0);
    }

    /// Mint `repo` offline, as realign does. Returns the report or the error text.
    fn offline_mint(repo: &Path) -> Result<mint::Report, String> {
        mint::mint(
            repo,
            &Canon::Baked,
            &Options {
                offline: true,
                repo: Some("hyperpolymath/fixture".into()),
                ..Options::default()
            },
        )
        .map_err(|e| format!("{e:#}"))
    }

    /// A scratch repository removed when dropped, so a test leaves nothing behind.
    struct Repo(PathBuf);
    impl std::ops::Deref for Repo {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A licensed scratch copy of `lang/idr`, in a directory unique to this
    /// process so concurrent test runs cannot delete each other's repository.
    fn licensed(tag: &str) -> Repo {
        let repo = scratch("lang/idr", &format!("{tag}-{}", std::process::id()));
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSES/MPL-2.0.txt"),
            repo.join("LICENSE"),
        )
        .unwrap();
        Repo(repo)
    }

    /// The report row for the estate-channel step, with the channels file path.
    fn estate_row(report: &mint::Report) -> (String, String) {
        let (label, act) = report
            .files
            .iter()
            .find(|(p, _)| p.ends_with("(estate channel)"))
            .expect("estate step reported");
        (
            label.trim_end_matches(" (estate channel)").to_string(),
            act.to_string(),
        )
    }

    const ESTATE_URL: &str = "(url \"https://github.com/hyperpolymath/guix-channel.git\")";

    /// The guix-only file every already-minted repository holds today.
    const GUIX_ONLY: &str = ";; kept comment\n(list (channel\n       (name 'guix)\n       (url \"https://codeberg.org/guix/guix.git\")\n       (branch \"master\")\n       (commit \"0123456789abcdef0123456789abcdef01234567\")))\n";

    /// A fresh mint writes the canon channels, which already carry the estate
    /// channel, once; realign is then a no-op.
    #[test]
    fn fresh_mint_carries_the_estate_channel_once_and_realign_is_a_no_op() {
        let repo = licensed("estate-fresh");
        let report = offline_mint(&repo).unwrap();
        let (rel, act) = estate_row(&report);
        assert!(act.contains("already present"), "{act}");
        let first = std::fs::read_to_string(repo.join(&rel)).unwrap();
        assert_eq!(first.matches(ESTATE_URL).count(), 1);
        assert!(first.contains("ae77aeb9543de2661d739104bc4d3803d8c6f38b"));
        let report = offline_mint(&repo).unwrap();
        assert!(estate_row(&report).1.contains("already present"));
        assert_eq!(std::fs::read_to_string(repo.join(&rel)).unwrap(), first);
    }

    /// An already-minted, guix-only repository gains the estate entry on
    /// realign, keeps its own pin and comment, and a second realign is a no-op.
    #[test]
    fn an_already_minted_guix_only_repo_is_upgraded_once() {
        let repo = licensed("estate-upgrade");
        let rel = estate_row(&offline_mint(&repo).unwrap()).0;
        std::fs::write(repo.join(&rel), GUIX_ONLY).unwrap();
        let report = offline_mint(&repo).unwrap();
        assert!(estate_row(&report).1.contains("estate channel added"));
        let got = std::fs::read_to_string(repo.join(&rel)).unwrap();
        assert!(got.starts_with(GUIX_ONLY.trim_end().trim_end_matches(')')));
        assert!(got.contains("0123456789abcdef0123456789abcdef01234567"));
        assert!(got.contains(";; kept comment"));
        assert_eq!(got.matches(ESTATE_URL).count(), 1);
        offline_mint(&repo).unwrap();
        assert_eq!(std::fs::read_to_string(repo.join(&rel)).unwrap(), got);
    }

    /// A repository realigned by the first release of this feature spelled the
    /// estate URL without `.git`; it must not be reported as a conflict.
    #[test]
    fn an_estate_entry_without_dot_git_is_not_a_conflict() {
        let repo = licensed("estate-nogit");
        let rel = estate_row(&offline_mint(&repo).unwrap()).0;
        let canon = std::fs::read_to_string(repo.join(&rel)).unwrap();
        let old = canon.replace("guix-channel.git", "guix-channel");
        std::fs::write(repo.join(&rel), &old).unwrap();
        let report = offline_mint(&repo).unwrap();
        assert!(estate_row(&report).1.contains("already present"));
        assert_eq!(std::fs::read_to_string(repo.join(&rel)).unwrap(), old);
    }

    /// A repository's own pin and its other channels survive mint and realign;
    /// the estate channel is added alongside them, once.
    #[test]
    fn multi_channel_file_survives_and_gains_the_estate_entry() {
        let repo = licensed("estate-multi");
        let rel = estate_row(&offline_mint(&repo).unwrap()).0;
        let own = "(list (channel\n       (name 'guix)\n       (url \"https://codeberg.org/guix/guix.git\")\n       (commit \"0123456789abcdef0123456789abcdef01234567\"))\n      ;; repo-owned extra channel\n      (channel\n       (name 'extra)\n       (url \"https://example.org/extra.git\")\n       (commit \"fedcba9876543210fedcba9876543210fedcba98\")))\n";
        std::fs::write(repo.join(&rel), own).unwrap();
        let report = offline_mint(&repo).unwrap();
        assert!(estate_row(&report).1.contains("estate channel added"));
        let got = std::fs::read_to_string(repo.join(&rel)).unwrap();
        for keep in [
            "0123456789abcdef0123456789abcdef01234567",
            "fedcba9876543210fedcba9876543210fedcba98",
            ";; repo-owned extra channel",
            "(name 'extra)",
        ] {
            assert!(got.contains(keep), "lost {keep}: {got}");
        }
        assert_eq!(got.matches(ESTATE_URL).count(), 1);
        assert!(got.find("(name 'extra)").unwrap() < got.find("(name 'estate)").unwrap());
        offline_mint(&repo).unwrap();
        assert_eq!(std::fs::read_to_string(repo.join(&rel)).unwrap(), got);
    }

    /// A conflicting estate entry, or a file that cannot be parsed, fails
    /// loudly and the file is left exactly as it was.
    #[test]
    fn conflicting_or_unparseable_channels_fail_loudly_and_are_untouched() {
        let repo = licensed("estate-refuse");
        let rel = estate_row(&offline_mint(&repo).unwrap()).0;
        let good = std::fs::read_to_string(repo.join(&rel)).unwrap();
        let stale = good.replace("d4c84bde7a728a4a5bbc6bf865ed45e983d01c6d", &"a".repeat(40));
        assert_ne!(stale, good);
        // Unbalanced, but it names the estate channel with its introduction, so
        // the engine's stub rule does not mark it for replacement: it is the
        // repository's own file, and it is refused rather than overwritten.
        let unbalanced = "(list (channel (name 'estate) (url \"u\") (commit \"0123456789abcdef0123456789abcdef01234567\") (introduction (make-channel-introduction \"4b91d37a4bbb4bc8c16de791eb5bd2241fb26f4b\" (openpgp-fingerprint \"E0B3 6C1B 28F6 E9E0 A460  3F47 FE6E 34E9 F311 0F92\")\n";
        for (what, text, needle) in [
            ("conflict", stale.as_str(), "conflicting estate channel"),
            ("unparseable", unbalanced, "not parseable"),
        ] {
            std::fs::write(repo.join(&rel), text).unwrap();
            let err = offline_mint(&repo).expect_err(what);
            assert!(err.contains(needle), "{what}: {err}");
            assert_eq!(std::fs::read_to_string(repo.join(&rel)).unwrap(), text);
        }
    }

    /// An unparseable file that the engine's stub rule already marks for
    /// replacement (here: an idris2-only repository whose file names no estate
    /// channel) is replaced by the canon's, which carries the estate channel.
    #[test]
    fn an_unparseable_stub_is_replaced_by_the_canon() {
        let repo = licensed("estate-stub");
        let rel = estate_row(&offline_mint(&repo).unwrap()).0;
        std::fs::write(
            repo.join(&rel),
            "(list (channel (name 'guix) (url \"u\") (commit \"0123456789abcdef0123456789abcdef01234567\")\n",
        )
        .unwrap();
        let report = offline_mint(&repo).unwrap();
        assert!(estate_row(&report).1.contains("already present"));
        let got = std::fs::read_to_string(repo.join(&rel)).unwrap();
        assert_eq!(got.matches(ESTATE_URL).count(), 1);
    }

    /// Verify offline mint preserves all mise configs when either contains non-tool settings.
    #[test]
    fn offline_mint_retains_mise_configs_with_non_tool_settings() {
        for (i, (primary, secondary)) in [
            (
                Some("[tools]\nzig = '0.14'\n[env]\nMODE = 'dev'\n"),
                "[tools]\nrust = '1.95'\n",
            ),
            (
                Some("[tools]\nzig = '0.14'\n"),
                "[tools]\nrust = '1.95'\n[tasks.build]\nrun = 'echo build'\n",
            ),
            (None, "[settings]\nexperimental = true\n"),
            (
                Some("[tools]\npython = '3'\n[env]\nMODE = 'dev'\n"),
                "[tools]\nrust = '1.95'\n",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let repo = scratch("lang/idr", &format!("mise-settings-{i}"));
            std::fs::copy(
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSES/MPL-2.0.txt"),
                repo.join("LICENSE"),
            )
            .unwrap();
            if let Some(text) = primary {
                std::fs::write(repo.join("mise.toml"), text).unwrap();
            }
            std::fs::write(repo.join(".mise.toml"), secondary).unwrap();
            std::fs::write(repo.join(".tool-versions"), "just 1.56.0\n").unwrap();
            let report = mint::mint(
                &repo,
                &Canon::Baked,
                &Options {
                    offline: true,
                    repo: Some("hyperpolymath/fixture".into()),
                    ..Options::default()
                },
            )
            .unwrap();
            for file in ["mise.toml", ".mise.toml", ".tool-versions"] {
                assert!(
                    report.files.iter().any(|(p, a)| p == file
                        && matches!(a, Act::Skipped(w) if w.contains("outside [tools]"))),
                    "{file}: {:?}",
                    report.files
                );
            }
            assert_eq!(
                std::fs::read_to_string(repo.join("mise.toml"))
                    .ok()
                    .as_deref(),
                primary
            );
            assert_eq!(
                std::fs::read_to_string(repo.join(".mise.toml")).unwrap(),
                secondary
            );
            assert_eq!(
                std::fs::read_to_string(repo.join(".tool-versions")).unwrap(),
                "just 1.56.0\n"
            );
            std::fs::remove_dir_all(repo).unwrap();
        }
    }

    /// Verify offline mint folds tool-only configs, preserves winning pins, and removes banned tools.
    #[test]
    fn offline_mint_folds_tool_only_configs_and_still_replaces_banned_tools() {
        for (i, (banned, secondary)) in [(false, true), (true, true), (true, false)]
            .into_iter()
            .enumerate()
        {
            let repo = scratch("lang/idr", &format!("mise-tools-{i}"));
            std::fs::copy(
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSES/MPL-2.0.txt"),
                repo.join("LICENSE"),
            )
            .unwrap();
            let primary = if banned {
                "[tools]\npython = '3'\nzig = '0.14'\n"
            } else {
                "[tools]\nzig = '0.14'\n"
            };
            std::fs::write(repo.join("mise.toml"), primary).unwrap();
            if secondary {
                std::fs::write(repo.join(".mise.toml"), "[tools]\nzig = '0.15'\n").unwrap();
            }
            let report = mint::mint(
                &repo,
                &Canon::Baked,
                &Options {
                    offline: true,
                    repo: Some("hyperpolymath/fixture".into()),
                    ..Options::default()
                },
            )
            .unwrap();
            assert!(
                report
                    .files
                    .iter()
                    .any(|(p, a)| p == "mise.toml" && matches!(a, Act::Replaced(_))),
                "{:?}",
                report.files
            );
            let text = std::fs::read_to_string(repo.join("mise.toml")).unwrap();
            let config: toml::Table = toml::from_str(&text).unwrap();
            let tools = config["tools"].as_table().unwrap();
            assert!(!tools.contains_key("python"));
            assert_eq!(
                tools["zig"].as_str(),
                Some(if secondary { "0.15" } else { "0.14" })
            );
            if secondary {
                assert!(
                    report
                        .files
                        .iter()
                        .any(|(p, a)| p == ".mise.toml" && matches!(a, Act::Removed(_))),
                    "{:?}",
                    report.files
                );
                assert!(!repo.join(".mise.toml").exists());
            }
            std::fs::remove_dir_all(repo).unwrap();
        }
    }

    /// An estate that cannot be computed is refused before any file changes, and
    /// a launcher minted with one parses back through the metadata reader.
    #[test]
    fn estate_is_validated_before_writes_and_the_launcher_parses_back() {
        let canon = Canon::resolve(None).unwrap();
        let repo = scratch("lang/idr", "estate-early");
        let licence = concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSES/MPL-2.0.txt");
        std::fs::copy(licence, repo.join("LICENSE")).unwrap();
        let refused = mint::mint(
            &repo,
            &canon,
            &Options {
                repo: Some("bad--owner/fixture".into()),
                offline: true,
                ..Options::default()
            },
        );
        let why = format!("{:#}", refused.as_ref().unwrap_err());
        assert!(
            why.contains("not a GitHub owner"),
            "refused for the wrong reason: {why}"
        );
        for rel in ENGINE_FILES {
            assert!(!repo.join(rel).exists(), "{rel} written before the refusal");
        }
        mint::mint(
            &repo,
            &canon,
            &Options {
                repo: Some("hyperpolymath/fixture".into()),
                year: Some(2026),
                offline: true,
                ..Options::default()
            },
        )
        .unwrap();
        let launcher = std::fs::read_to_string(repo.join("launcher.sh")).unwrap();
        assert!(
            launcher.contains(":beholding-chora #uuid\"0889b37b-defb-831f-973c-e119500db00e\""),
            "launcher.sh must carry the computed estate id"
        );
        assert!(!launcher.contains("__ESTATE_UUID__"));
        launch_scaffolder_common::metadata_block::parse_from_text(&launcher)
            .expect("the minted launcher parses")
            .expect("it carries a metadata block");
        std::fs::remove_dir_all(repo).unwrap();
    }

    /// A deed inherited from another repo (an `app` deed whose `:repo` differs
    /// from this slug) is ignored when the archetype is chosen, so an invalid
    /// owner must still be refused before any engine file is written.
    #[test]
    fn an_inherited_app_deed_does_not_skip_the_early_estate_check() {
        let canon = Canon::resolve(None).unwrap();
        let licence = concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSES/MPL-2.0.txt");
        let repo = scratch("lang/idr", "estate-inherited");
        std::fs::copy(licence, repo.join("LICENSE")).unwrap();
        let deed = repo.join(".machine_readable/descriptiles/provisioning_praxis.deed");
        std::fs::create_dir_all(deed.parent().unwrap()).unwrap();
        std::fs::write(
            &deed,
            "(praxis-deed\n  :repo \"someone/else\"\n  :archetype \"app\"\n)\n",
        )
        .unwrap();
        let refused = mint::mint(
            &repo,
            &canon,
            &Options {
                repo: Some("bad--owner/project".into()),
                offline: true,
                ..Options::default()
            },
        );
        let why = format!("{:#}", refused.unwrap_err());
        assert!(why.contains("not a GitHub owner"), "wrong refusal: {why}");
        for rel in ENGINE_FILES {
            assert!(!repo.join(rel).exists(), "{rel} written before the refusal");
        }
        std::fs::remove_dir_all(repo).unwrap();
    }

    /// Verify offline mint preserves custom recipes as local twins and reports the skipped mise lock.
    #[test]
    fn offline_mint_keeps_custom_recipes_as_local_twins() {
        let canon = Canon::resolve(None).unwrap();
        let licence = concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSES/MPL-2.0.txt");
        for (fixture, verb) in [("idr", "doctor"), ("rustd", "setup"), ("rustr", "doctor")] {
            let repo = scratch(&format!("lang/{fixture}"), &format!("mint-{fixture}"));
            std::fs::copy(licence, repo.join("LICENSE")).unwrap();
            let opts = Options {
                repo: Some(format!("hyperpolymath/{fixture}")),
                year: Some(2026),
                offline: true,
                ..Options::default()
            };
            let report = mint::mint(&repo, &canon, &opts).unwrap();
            let act = |path: &str| {
                report
                    .files
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, a)| a.clone())
                    .unwrap_or_else(|| panic!("{fixture}: no report line for {path}"))
            };
            assert!(
                matches!(act("Justfile"), Act::Replaced(ref w) if w.contains(&format!("{verb}-local"))),
                "{fixture}: {}",
                act("Justfile")
            );
            assert!(matches!(act("mise.lock"), Act::Skipped(_)), "{fixture}");
            let jf = std::fs::read_to_string(repo.join("Justfile")).unwrap();
            assert!(jf.contains(&format!("{verb}-local")), "{fixture}");
            assert!(
                jf.contains(&format!("{verb}: provision::{verb}")),
                "{fixture}"
            );
        }
    }
}
