//! A problem report: the relay's rules, kept here.

use proptest::prelude::*;
use serde_json::Value;

use crate::problem::*;

fn report() -> ProblemReport {
    ProblemReport::new("Search stops", "I searched and it stopped", "0.9.0", "linux x86_64", "", Some("### ProjectCraft diagnostics\n"))
}

#[test]
fn the_body_holds_the_parts_and_the_empty_honeypot_and_nothing_else() {
    let mut r = report();
    r.username = Some("octo-cat".into());
    let body: Value = serde_json::from_str(&r.json().unwrap()).unwrap();
    let keys: Vec<&str> = body.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys.len(), 8, "{keys:?}");
    for k in ["title", "text", "version", "platform", "username", "diagnostics", "website"] {
        assert!(keys.contains(&k), "{k}");
    }
    assert_eq!((&body["website"], &body["product"]), (&"".into(), &"projectcraft".into()));
    assert_eq!(body["username"], "octo-cat");
    // Without a username or diagnostics, they are left out rather than sent empty.
    let r = ProblemReport::new("t", "x", "1", "p", "  ", None);
    let body: Value = serde_json::from_str(&r.json().unwrap()).unwrap();
    assert!(body.get("username").is_none() && body.get("diagnostics").is_none());
}

#[test]
fn what_the_window_holds_is_tidied_as_the_relay_reads_it_and_never_cut() {
    let r = ProblemReport::new("  A\ntitle\u{7}  ", "  line one\n\tline two\u{0}\u{1b}  ", " 0.9.0\r\n", "linux", " @octocat ", Some("log\u{8}\n"));
    assert_eq!(r.title, "A title");
    assert_eq!(r.text, "line one\n\tline two");
    assert_eq!(r.version, "0.9.0");
    assert_eq!(r.username.as_deref(), Some("octocat"));
    assert_eq!(r.diagnostics.as_deref(), Some("log\n"));
    assert_eq!(r.check(), Ok(()));
    // A byte-order mark alone is nothing, as the relay trims it.
    assert_eq!(ProblemReport::new("\u{feff}", "x", "1", "p", "", None).check(), Err(Field::Title));
    assert_eq!(ProblemReport::new("t", " \u{feff} ", "1", "p", "", None).check(), Err(Field::Text));
    let long = "x".repeat(MAX_TEXT + 1);
    let r = ProblemReport::new("t", &long, "1", "p", "", None);
    assert_eq!(r.text.len(), MAX_TEXT + 1);
    assert_eq!(r.json(), Err(Field::Text));
}

#[test]
fn each_rule_of_the_relay_is_kept_here() {
    let ok = report();
    assert_eq!(ok.check(), Ok(()));
    let with = |f: fn(&mut ProblemReport)| {
        let mut r = ok.clone();
        f(&mut r);
        r.check()
    };
    assert_eq!(with(|r| r.title.clear()), Err(Field::Title));
    assert_eq!(with(|r| r.title = "a".repeat(MAX_TITLE + 1)), Err(Field::Title));
    // Counted as the relay counts: an emoji is two.
    assert_eq!(with(|r| r.title = "😀".repeat(MAX_TITLE / 2)), Ok(()));
    assert_eq!(with(|r| r.title = "😀".repeat(MAX_TITLE / 2 + 1)), Err(Field::Title));
    assert_eq!(with(|r| r.title = "a\nb".into()), Err(Field::Title));
    assert_eq!(with(|r| r.text = "   ".into()), Err(Field::Text));
    assert_eq!(with(|r| r.text = "a\u{1}".into()), Err(Field::Text));
    assert_eq!(with(|r| r.text = "é".repeat(MAX_TEXT)), Ok(()));
    assert_eq!(with(|r| r.version = String::new()), Err(Field::Version));
    assert_eq!(with(|r| r.platform = "p".repeat(MAX_LINE + 1)), Err(Field::Platform));
    for bad in ["-a", "a-", "a--b", "a_b", "a b", "", &"a".repeat(40)] {
        let bad = bad.to_string();
        let mut r = ok.clone();
        r.username = Some(bad.clone());
        assert_eq!(r.check(), Err(Field::Username), "{bad}");
    }
    for good in ["a", "octo-cat", "A1", "@octocat", &"a".repeat(39)] {
        assert!(is_github_username(good), "{good}");
    }
    assert_eq!(with(|r| r.diagnostics = Some("x".repeat(MAX_DIAGNOSTICS + 1))), Err(Field::Diagnostics));
}

#[test]
fn a_request_over_the_whole_cap_is_refused() {
    let r = ProblemReport { diagnostics: Some("\"".repeat(MAX_DIAGNOSTICS)), ..report() };
    assert_eq!(r.json(), Err(Field::Request));
}

#[test]
fn the_relay_names_its_fields_as_they_are_here() {
    for f in [Field::Title, Field::Text, Field::Version, Field::Platform, Field::Username, Field::Diagnostics, Field::Request] {
        assert_eq!(Field::named(f.name()), Some(f));
    }
    assert_eq!(Field::named("website"), None);
}

proptest! {
    #[test]
    fn whatever_is_typed_the_report_never_panics_and_what_passes_fits(
        title in ".{0,300}", text in ".{0,800}", user in ".{0,50}", diag in proptest::option::of(".{0,2000}")
    ) {
        let r = ProblemReport::new(&title, &text, "0.9.0", "linux", &user, diag.as_deref());
        if let Ok(body) = r.json() {
            prop_assert!(body.len() <= MAX_REQUEST);
            let v: Value = serde_json::from_str(&body).unwrap();
            prop_assert_eq!(v["website"].as_str(), Some(""));
        }
    }
}
