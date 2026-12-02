use std::collections::BTreeMap;

use ti_basic::{Access, Routine};

use super::*;

fn make(name: &str, body: &str) -> Routine {
    let mut routine = Routine::new(name);
    routine.params = vec!["x".into()];
    routine.body = body.into();
    routine
}

#[test]
fn create_edit_and_reopen_stored_library_definitions() {
    let mut doc = Document::new();
    let mut one = make("halb", "Return x/2");
    one.access = Access::Public;
    doc.problems[0].add_definition(one).unwrap();
    let mut two = make("privat", "Return x^2");
    two.access = Access::Private;
    doc.problems[0].add_definition(two).unwrap();
    let mut doc = Document::read(doc.encode("formeln").unwrap()).unwrap();
    let problem = &doc.problems[0];
    assert!(problem.definitions.iter().all(|d| !d.read_only));
    assert_eq!(problem.definitions[0].routine.access, Access::Public);
    assert_eq!(problem.definitions[1].routine.access, Access::Private);
    let original = String::from_utf8(doc.entry("Problem1.xml").unwrap()).unwrap();
    assert!(original.contains("<v>Func&#13;:Return x/2&#13;:EndFunc</v>"));
    assert!(original.contains("<pe:laststoredexpr>Define LibPub halb(x)="));
    doc.problems[0].definitions[0].routine.body = "Return (x+1)/(2)^2".into();
    let fresh = Document::read(doc.encode("formeln").unwrap()).unwrap();
    assert_eq!(
        fresh.problems[0].definitions[0].routine.body,
        "Return (x+1)/(2)^2"
    );
    let xml = String::from_utf8(fresh.entry("Problem1.xml").unwrap()).unwrap();
    assert!(xml.contains("<pe:laststoredexpr>Define LibPub halb(x)="));
    assert!(xml.contains("Return (x+1)/(2)^2"));
}

#[test]
fn reads_compact_and_mixed_statement_separators_as_lines() {
    let source = r#"x:=2:Disp "a:""b":© keep: this"#;
    let value = format!("Prgm:{source}\r\n:\r:Disp x:EndPrgm");
    let xml = format!("<e t=\"7\"><n>demo</n><v>{}</v></e>", xml::text(&value));
    let root = xml::parse(&xml).unwrap();
    let routine = program::read(&root, &xml).unwrap().unwrap().routine;
    assert_eq!(
        routine.body,
        "x:=2\nDisp \"a:\"\"b\"\n© keep: this\n\nDisp x"
    );

    let stored = format!("Define demo()=\n {value}");
    let card = format!(
        "<data><dirty>0</dirty><laststoredexpr>{}</laststoredexpr></data>",
        xml::text(&stored)
    );
    let editor = xml::parse(&card).unwrap();
    assert!(program::draft_matches(&editor, &card, &routine));
}

#[test]
fn foreign_card_same_problem_and_second_problem_are_byte_preserved() {
    let notes = "<card clay=\"0\"><wdgt type=\"TI.Notepad\" ver=\"2.0\"><opaque>©&amp; α</opaque></wdgt></card>";
    let p1 = format!(
        "{DECLARATION}<prob xmlns=\"urn:TI.Problem\" ver=\"1.0\" pbname=\"\"><sym><e t=\"6\" f=\"65536\"><n>halb</n><p>x</p><v>Func&#13;:Return x/2&#13;:EndFunc</v></e><e t=\"2\"><n>unberuehrt</n><v>99</v></e></sym>{notes}</prob>"
    );
    let p2 = format!(
        "{DECLARATION}<prob xmlns=\"urn:TI.Problem\" ver=\"1.0\" pbname=\"Zwei\"><sym></sym></prob>"
    );
    let archive_bytes = Archive::empty()
        .write(BTreeMap::from([
            (
                "Document.xml".into(),
                format!("{DECLARATION}<doc ver=\"1.0\"><nps>2</nps></doc>").into_bytes(),
            ),
            ("Problem1.xml".into(), p1.into_bytes()),
            ("Problem2.xml".into(), p2.as_bytes().to_vec()),
        ]))
        .unwrap();
    let mut doc = Document::read(archive_bytes.clone()).unwrap();
    assert_eq!(doc.encode("formeln").unwrap(), archive_bytes);
    doc.problems[0].definitions[0].routine.body = "Return x/3".into();
    let edited = Document::read(doc.encode("formeln").unwrap()).unwrap();
    let first = String::from_utf8(edited.entry("Problem1.xml").unwrap()).unwrap();
    assert!(first.contains(notes));
    assert!(first.contains("<e t=\"2\"><n>unberuehrt</n><v>99</v></e>"));
    assert_eq!(edited.entry("Problem2.xml").unwrap(), p2.as_bytes());
}

#[test]
fn forbids_new_library_objects_outside_first_problem() {
    let mut doc = Document::new();
    let problem = doc.add_problem().unwrap();
    let mut routine = make("halb", "Return x/2");
    routine.access = Access::Public;
    doc.problems[problem].add_definition(routine).unwrap();
    assert!(matches!(
        doc.encode("formeln"),
        Err(Error::Problem { problem: 2, .. })
    ));
}

#[test]
fn unfamiliar_archive_remains_available_as_an_exact_read_only_copy() {
    let bytes = b"*TIMLP9977unfamiliar representation".to_vec();
    assert!(Document::read(bytes.clone()).is_err());
    let document = Document::open(bytes.clone()).unwrap();
    assert!(document.read_only().is_some());
    assert_eq!(document.original(), bytes);
    assert!(document.encode("neu").is_err());
}
