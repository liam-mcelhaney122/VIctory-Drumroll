//! What a warm step is to make, worked out from the text of the files beside the library:
//! `warm-done.txt` and `warm-library.txt` (`fingerprint key` a line: made, and saved in the
//! library, under that fingerprint), `warm-bad.txt` (`key why`: one that ended or hung its
//! process) and `early-pipelines.txt` (the keys earlier runs drew with). Nothing here reads a
//! file or starts a process.

use std::collections::{HashMap, HashSet};

/// The keys a list of `fingerprint key` lines holds under `fingerprint`.
pub(crate) fn listed_under<'a>(text: &'a str, fingerprint: &str) -> HashSet<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(of, _)| *of == fingerprint)
        .map(|(_, key)| key.trim_end())
        .collect()
}

/// The keys `warm-bad.txt` names: the first word of each line, under whatever fingerprint.
pub(crate) fn bad_keys(text: &str) -> HashSet<&str> {
    text.lines().filter_map(|l| l.split(' ').next()).collect()
}

/// The keys of the early list: a line each.
pub(crate) fn early_keys(text: &str) -> HashSet<&str> {
    text.lines().collect()
}

/// Under `VICTORY_TITLE_ROOTS`: the keys to add to the early list. A title pipeline an earlier
/// run drew with in one root layout is wanted in the layouts this run binds by (its key there is
/// another), and the run starts it early by that key. `forms` is `known::forms`: per pipeline
/// what the forms of one title pipeline share, and whether it is the fixed layout's form;
/// `both`: both layouts are used. Each key once, none that the list has.
pub(crate) fn other_forms<'a>(
    keys: &'a [String],
    forms: &[(u64, bool)],
    early: &HashSet<&str>,
    both: bool,
) -> Vec<&'a str> {
    if forms.len() != keys.len() {
        return Vec::new();
    }
    let drawn: HashSet<u64> =
        (0..keys.len()).filter(|&n| early.contains(keys[n].as_str())).map(|n| forms[n].0).collect();
    let mut added = HashSet::new();
    (0..keys.len())
        .filter(|&n| (both || forms[n].1) && drawn.contains(&forms[n].0))
        .map(|n| keys[n].as_str())
        .filter(|key| !early.contains(*key) && added.insert(*key))
        .collect()
}

/// The early list as it is written back: the keys sorted, a line each.
pub(crate) fn early_text(early: &HashSet<&str>) -> String {
    let mut lines: Vec<&str> = early.iter().copied().filter(|l| !l.is_empty()).collect();
    lines.sort_unstable();
    lines.join("\n")
}

/// What was asked of the step.
pub(crate) struct Ask<'a> {
    /// The key of every pipeline known, by its number in the book.
    pub keys: &'a [String],
    pub bad: &'a HashSet<&'a str>,
    pub early: &'a HashSet<&'a str>,
    /// `--again`: those made before too.
    pub again: bool,
    /// `--used`: only those of the early list.
    pub used: bool,
    /// `--limit`: at most this many.
    pub limit: Option<usize>,
}

impl Ask<'_> {
    /// The numbers of the pipelines still wanted when `have` holds the keys already there:
    /// none that is bad, with `used` only those of the early list; those earlier runs drew
    /// with first, then by key.
    pub(crate) fn wanted(&self, have: &HashSet<&str>) -> Vec<usize> {
        let keys = self.keys;
        let mut these: Vec<usize> = (0..keys.len())
            .filter(|&n| {
                let key = keys[n].as_str();
                (self.again || !have.contains(key))
                    && !self.bad.contains(key)
                    && (!self.used || self.early.contains(key))
            })
            .collect();
        these.sort_by_key(|&n| (!self.early.contains(keys[n].as_str()), &keys[n]));
        these.truncate(self.limit.unwrap_or(usize::MAX));
        these
    }

    /// Every pipeline the step is about, whatever the lists say of it (as with `--again`) and
    /// without the limit: what a check of the library is asked for.
    pub(crate) fn candidates(&self) -> Vec<usize> {
        Ask { again: true, limit: None, ..*self }.wanted(&HashSet::new())
    }
}

/// The two parts of a step: what the making processes make, and what the library processes put
/// in the library a run loads from.
#[derive(Debug, PartialEq, Default)]
pub(crate) struct Plan {
    pub make: Vec<usize>,
    pub store: Vec<usize>,
}

/// The plan as the lists give it: to make what `done` does not hold, to store what `in_library`
/// does not.
pub(crate) fn from_lists(ask: &Ask, done: &HashSet<&str>, in_library: &HashSet<&str>) -> Plan {
    Plan { make: ask.wanted(done), store: ask.wanted(in_library) }
}

/// What a load-only process found of one pipeline (`known::take_outcome` and whether a host
/// pipeline came of it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The library's file gave it.
    In,
    /// Not in the library: to make.
    Missing,
    /// One form of it loaded and another was missing (a form the host refuses is asked for
    /// first in every run and never stored): taken for missing.
    Mixed,
    /// Never kept in the library (static samplers under `VICTORY_LIBRARY_STATIC_SAMPLERS=0`):
    /// compiled in every run, nothing for this step to do.
    Unkept,
    /// It has no host pipeline and the library was never asked (a shader that does not
    /// translate, a stage the host lacks).
    NoHostPipeline,
}

impl Verdict {
    /// From the bits `known::take_outcome` gave and whether there is a host pipeline. Whatever
    /// is not plainly in the library or plainly nothing to make is missing: a wrong "to make"
    /// costs a compile, a wrong "nothing to make" a run.
    pub(crate) fn of(bits: u8, there: bool, loaded: u8, missing: u8, unkept: u8) -> Verdict {
        if bits & missing != 0 {
            return if bits & loaded != 0 { Verdict::Mixed } else { Verdict::Missing };
        }
        if bits & loaded != 0 {
            return if there { Verdict::In } else { Verdict::Missing };
        }
        if bits & unkept != 0 {
            return Verdict::Unkept;
        }
        if there { Verdict::Missing } else { Verdict::NoHostPipeline }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Verdict::In => "in",
            Verdict::Missing => "missing",
            Verdict::Mixed => "mixed",
            Verdict::Unkept => "unkept",
            Verdict::NoHostPipeline => "none",
        }
    }

    pub(crate) fn from_word(word: &str) -> Option<Verdict> {
        [Verdict::In, Verdict::Missing, Verdict::Mixed, Verdict::Unkept, Verdict::NoHostPipeline]
            .into_iter()
            .find(|v| v.word() == word)
    }

    /// Whether the step has it to make.
    pub(crate) fn to_make(self) -> bool {
        matches!(self, Verdict::Missing | Verdict::Mixed)
    }
}

/// How a check of the library came out, by verdict.
#[derive(Debug, PartialEq, Default)]
pub(crate) struct Checked {
    pub present: usize,
    pub missing: usize,
    pub mixed: usize,
    pub unkept: usize,
    pub no_host_pipeline: usize,
    /// Asked about and not answered (the process ended on it or before it).
    pub unanswered: usize,
}

/// The plan a check of the library gives: of `candidates` (in their order), to make and to
/// store are those not found there; one without a verdict is not known to be there. The lists
/// are not read.
pub(crate) fn from_check(candidates: &[usize], verdicts: &HashMap<usize, Verdict>, limit: Option<usize>) -> (Plan, Checked) {
    let mut checked = Checked::default();
    let mut missing = Vec::new();
    for &n in candidates {
        match verdicts.get(&n) {
            Some(Verdict::In) => checked.present += 1,
            Some(Verdict::Unkept) => checked.unkept += 1,
            Some(Verdict::NoHostPipeline) => checked.no_host_pipeline += 1,
            Some(Verdict::Missing) => checked.missing += 1,
            Some(Verdict::Mixed) => checked.mixed += 1,
            None => checked.unanswered += 1,
        }
        if verdicts.get(&n).is_none_or(|v| v.to_make()) {
            missing.push(n);
        }
    }
    missing.truncate(limit.unwrap_or(usize::MAX));
    (Plan { make: missing.clone(), store: missing }, checked)
}

/// The step's first line, in the words the launcher reads (`play_launcher.rs` `progress`):
/// how many pipelines are known, made before, bad and to make.
pub(crate) fn first_line(known: usize, made_before: usize, fingerprint: &str, bad: usize, to_make: usize, jobs: usize) -> String {
    format!("{known} pipelines known, {made_before} made before ({fingerprint}), {bad} bad; {to_make} to make, {jobs} processes")
}

/// The second line, likewise read by the launcher.
pub(crate) fn store_line(to_store: usize) -> String {
    format!("{to_store} to put in the pipeline library")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(all: &[&str]) -> Vec<String> {
        all.iter().map(|k| (*k).to_owned()).collect()
    }

    fn set<'a>(all: &[&'a str]) -> HashSet<&'a str> {
        all.iter().copied().collect()
    }

    #[test]
    fn the_lists_are_read_by_fingerprint() {
        let text = "aa k1\nbb k2\naa k3 \n\nnot-a-line\n";
        let mut got: Vec<_> = listed_under(text, "aa").into_iter().collect();
        got.sort();
        assert_eq!(got, ["k1", "k3"]);
        assert!(listed_under(text, "cc").is_empty());
    }

    /// A list written under another fingerprint counts for nothing: everything is to make.
    #[test]
    fn another_fingerprint_means_nothing_is_made() {
        let all = keys(&["a", "b", "c"]);
        let (bad, early) = (set(&[]), set(&["a", "b", "c"]));
        let ask = Ask { keys: &all, bad: &bad, early: &early, again: false, used: true, limit: None };
        let text = "old a\nold b\nold c\n";
        let plan = from_lists(&ask, &listed_under(text, "new"), &listed_under(text, "new"));
        assert_eq!(plan, Plan { make: vec![0, 1, 2], store: vec![0, 1, 2] });
        let plan = from_lists(&ask, &listed_under(text, "old"), &listed_under(text, "old"));
        assert_eq!(plan, Plan::default());
    }

    #[test]
    fn bad_keys_are_the_first_word_of_each_line() {
        let bad = bad_keys("k1 hung for 180 s\nk2 exit code: 0xc0000005\n");
        assert!(bad.contains("k1") && bad.contains("k2") && !bad.contains("hung"));
        assert!(bad_keys("").is_empty());
    }

    /// Made is not stored: a pipeline the making processes made and no library process saved is
    /// still to store, and not to make again.
    #[test]
    fn what_is_made_and_not_stored_is_only_to_store() {
        let all = keys(&["a", "b", "c", "d"]);
        let (bad, early) = (set(&["d"]), set(&["a", "b", "c", "d"]));
        let ask = Ask { keys: &all, bad: &bad, early: &early, again: false, used: true, limit: None };
        let plan = from_lists(&ask, &set(&["a", "b"]), &set(&["a"]));
        assert_eq!(plan, Plan { make: vec![2], store: vec![1, 2] });
    }

    #[test]
    fn used_keeps_to_the_early_list_and_again_ignores_what_is_there() {
        let all = keys(&["d", "c", "b", "a"]);
        let (bad, early) = (set(&["b"]), set(&["a", "b", "d"]));
        let have = set(&["a"]);
        let ask = |again, used, limit| Ask { keys: &all, bad: &bad, early: &early, again, used, limit };
        // By number in the book: d 0, c 1, b 2, a 3. The early ones first, by key; b is bad.
        assert_eq!(ask(false, true, None).wanted(&have), [0]);
        assert_eq!(ask(true, true, None).wanted(&have), [3, 0]);
        assert_eq!(ask(false, false, None).wanted(&have), [0, 1]);
        assert_eq!(ask(true, false, None).wanted(&have), [3, 0, 1]);
        assert_eq!(ask(true, false, Some(2)).wanted(&have), [3, 0]);
        assert_eq!(ask(true, false, Some(0)).wanted(&have), [0usize; 0]);
        // What a check is asked for: as with --again, without the limit.
        assert_eq!(ask(false, true, Some(1)).candidates(), [3, 0]);
    }

    #[test]
    fn the_other_layouts_forms_join_the_early_list() {
        // Two title pipelines of two forms each (plain, fixed), and one of one form.
        let all = keys(&["p1", "f1", "p2", "f2", "p3"]);
        let forms = [(1, false), (1, true), (2, false), (2, true), (3, false)];
        // Drawn with: the first in its plain form, the second in its fixed form.
        let early = set(&["p1", "f2"]);
        assert_eq!(other_forms(&all, &forms, &early, false), ["f1"], "the fixed form of what was drawn plain");
        assert_eq!(other_forms(&all, &forms, &early, true), ["f1", "p2"], "both forms when both layouts are used");
        assert!(other_forms(&all, &forms, &set(&[]), true).is_empty(), "nothing drawn, nothing added");
        assert!(other_forms(&all, &forms[..4], &early, true).is_empty(), "the files do not agree");
        // A key the book holds twice is added once.
        let twice = keys(&["p1", "f1", "f1"]);
        assert_eq!(other_forms(&twice, &[(1, false), (1, true), (1, true)], &set(&["p1"]), false), ["f1"]);
    }

    #[test]
    fn the_early_list_is_written_sorted_without_empty_lines() {
        assert_eq!(early_text(&early_keys("b\n\na\nc")), "a\nb\nc");
        assert_eq!(early_text(&early_keys("")), "");
    }

    #[test]
    fn a_verdict_is_missing_unless_it_is_plainly_something_else() {
        const L: u8 = 1;
        const M: u8 = 8;
        const U: u8 = 16;
        let of = |bits, there| Verdict::of(bits, there, L, M, U);
        assert_eq!(of(L, true), Verdict::In);
        assert_eq!(of(M, false), Verdict::Missing);
        assert_eq!(of(L | M, true), Verdict::Mixed);
        assert_eq!(of(L | M, false), Verdict::Mixed);
        assert_eq!(of(U, false), Verdict::Unkept);
        assert_eq!(of(0, false), Verdict::NoHostPipeline);
        // What should not happen is missing: loaded and no pipeline, a pipeline and no call.
        assert_eq!(of(L, false), Verdict::Missing);
        assert_eq!(of(0, true), Verdict::Missing);
        assert_eq!(of(M | U, false), Verdict::Missing);
        for v in [Verdict::In, Verdict::Missing, Verdict::Mixed, Verdict::Unkept, Verdict::NoHostPipeline] {
            assert_eq!(Verdict::from_word(v.word()), Some(v));
        }
        assert_eq!(Verdict::from_word("1"), None);
        assert!(Verdict::Missing.to_make() && Verdict::Mixed.to_make());
        assert!(!Verdict::In.to_make() && !Verdict::Unkept.to_make() && !Verdict::NoHostPipeline.to_make());
    }

    /// The check decides alone: what it did not find is to make and to store, in the order
    /// asked, and what it was not told about is not taken to be there.
    #[test]
    fn a_check_plans_what_it_did_not_find() {
        let candidates = [5, 3, 9, 1, 7, 2];
        let verdicts: HashMap<usize, Verdict> = [
            (5, Verdict::In),
            (3, Verdict::Missing),
            (9, Verdict::Unkept),
            (1, Verdict::Mixed),
            (7, Verdict::NoHostPipeline),
        ]
        .into();
        let (plan, checked) = from_check(&candidates, &verdicts, None);
        assert_eq!(plan, Plan { make: vec![3, 1, 2], store: vec![3, 1, 2] });
        assert_eq!(
            checked,
            Checked { present: 1, missing: 1, mixed: 1, unkept: 1, no_host_pipeline: 1, unanswered: 1 }
        );
        assert_eq!(from_check(&candidates, &verdicts, Some(2)).0.make, [3, 1]);
        // An empty library: everything is to make, whatever any list says.
        let (plan, checked) = from_check(&candidates, &HashMap::new(), None);
        assert_eq!(plan.make, candidates);
        assert_eq!(checked.unanswered, 6);
    }

    /// The lines the launcher reads keep their words (`play_launcher.rs` `progress` and its
    /// test hold the same two).
    #[test]
    fn the_first_lines_keep_the_words_the_launcher_reads() {
        assert_eq!(
            first_line(83603, 2642, "5a9c698bb57471f4", 0, 286, 2),
            "83603 pipelines known, 2642 made before (5a9c698bb57471f4), 0 bad; 286 to make, 2 processes"
        );
        assert_eq!(store_line(2928), "2928 to put in the pipeline library");
    }
}
