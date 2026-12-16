use std::collections::BTreeMap;

use ti_basic::{Access, Routine};

use super::*;

#[test]
fn reads_saved_scratchpad_rows_in_order_and_leaves_pending_entries_out() {
    let problem_xml = r#"<prob xmlns="urn:TI.Problem" ver="1.0"><card>
        <wdgt type="TI.Notepad"/>
        <wdgt type="TI.Scratchpad" ver="1.0" xmlns:sp="urn:TI.Scratchpad">
          <sp:erow><sp:entr>14+3</sp:entr><sp:rslt><sp:disp>17</sp:disp></sp:rslt><sp:ctxt ang="1" comp="1"/></sp:erow>
          <sp:erow><sp:entr>ans*2</sp:entr><sp:rslt><sp:disp>34</sp:disp><sp:full>34</sp:full></sp:rslt></sp:erow>
          <sp:erow><sp:entr>sin(</sp:entr></sp:erow>
          <sp:erow><sp:entr>&quot;x&amp;y&quot;</sp:entr><sp:rslt><sp:disp>&quot;x&amp;y&quot;</sp:disp></sp:rslt></sp:erow>
        </wdgt>
      </card></prob>"#;
    let bytes = Archive::empty()
        .write(BTreeMap::from([
            (
                "Document.xml".into(),
                format!("{DECLARATION}<doc ver=\"1.0\"><nps>1</nps></doc>").into_bytes(),
            ),
            (
                "Problem1.xml".into(),
                format!("{DECLARATION}{problem_xml}").into_bytes(),
            ),
        ]))
        .unwrap();
    let document = Document::read(bytes.clone()).unwrap();

    let rows = document.saved_scratchpad_calculations().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].problem, 1);
    assert_eq!(rows[0].widget, 2);
    assert_eq!(rows[0].input, "14+3");
    assert_eq!(rows[0].display_result.as_deref(), Some("17"));
    assert_eq!(rows[0].full_result, None);
    assert_eq!(rows[0].context["ang"], "1");
    assert_eq!(rows[1].input, "ans*2");
    assert_eq!(rows[1].full_result.as_deref(), Some("34"));
    assert_eq!(rows[2].input, "\"x&y\"");
    assert_eq!(document.original(), bytes);
    assert!(
        Document::new()
            .saved_scratchpad_calculations()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn parse_r2dtotree_and_calculator_snapshot_extract_pending_rows_and_settings() {
    let auth = r#"<r2dtotree version="1"><formatManager tableSize="1" capacity="1"><formatEntry entryIndex="0" fn0="TI-Nspire">ignored</formatEntry></formatManager><node name="0el"><leaf name="0text">2+</leaf><node name="0fraction">((<node name="0el"><leaf name="0text">x<cursor index="1"/></leaf></node>)/(<node name="0el"><leaf name="0text">3</leaf></node>))</node></node></r2dtotree>"#;
    let (expr, cursor) = parse_r2dtotree(auth);
    assert_eq!(expr, "2+((x)/(3))");
    assert_eq!(cursor, Some(5));

    let auth_esc = xml::text(auth);
    let intr_esc = xml::text(
        r#"<r2dtotree><node name="1doc"><node name="1para"><node name="1rtline"><leaf name="1word">v= </leaf><node name="0el"><leaf name="0text">1.5&#xF000;3</leaf></node></node></node><node name="1para"><node name="1rtline"><leaf name="1word">ok</leaf></node></node></node></r2dtotree>"#,
    );
    let problem_xml = format!(
        r#"<prob xmlns="urn:TI.Problem" ver="1.0"><card>
        <wdgt type="TI.Scratchpad" ver="1.0" xmlns:sp="urn:TI.Scratchpad">
          <sp:auth>{auth_esc}</sp:auth>
          <sp:erow><sp:entr>1.5&#xF000;3+2</sp:entr><sp:exct>1.5&#xF000;3+2</sp:exct><sp:rslt><sp:disp>1502</sp:disp><sp:full>1502.</sp:full></sp:rslt><sp:ctxt ang="2" comp="3" cplx="2"/></sp:erow>
          <sp:erow><sp:entr>test()</sp:entr><sp:intr>{intr_esc}</sp:intr><sp:ctxt ang="2" comp="1" cplx="1"/></sp:erow>
          <sp:erow><sp:entr>pending_only</sp:entr></sp:erow>
        </wdgt>
      </card></prob>"#
    );
    let bytes = Archive::empty()
        .write(BTreeMap::from([
            (
                "Document.xml".into(),
                format!("{DECLARATION}<doc ver=\"1.0\"><settings><angf>1</angf><exapp>1</exapp><cplxf>1</cplxf></settings><nps>1</nps></doc>").into_bytes(),
            ),
            (
                "Problem1.xml".into(),
                format!("{DECLARATION}{problem_xml}").into_bytes(),
            ),
        ]))
        .unwrap();
    let document = Document::read(bytes).unwrap();
    let snap = document.calculator_snapshot().unwrap();

    assert_eq!(
        snap.document_settings.angle_mode,
        Some(ti_basic::AngleMode::Radian)
    );
    assert_eq!(
        snap.effective_settings.angle_mode,
        Some(ti_basic::AngleMode::Degree)
    );
    assert_eq!(
        snap.effective_settings.calc_mode,
        Some(ti_basic::CalcMode::Auto)
    );
    assert_eq!(snap.pending_expression, "2+((x)/(3))");
    assert_eq!(snap.pending_cursor, Some(5));
    assert_eq!(snap.rows.len(), 2);
    assert_eq!(snap.rows[0].input, "1.5E3+2");
    assert_eq!(snap.rows[0].display_result.as_deref(), Some("1502"));
    assert_eq!(snap.rows[0].full_result.as_deref(), Some("1502."));
    assert_eq!(snap.rows[1].input, "test()");
    assert_eq!(snap.rows[1].interactive_output, vec!["v= 1.5E3", "ok"]);
}

#[test]
fn new_calculator_tns_roundtrips_cleanly() {
    let bytes = Document::new_calculator_tns().unwrap();
    let doc = Document::read(bytes).unwrap();
    assert!(doc.read_only().is_none());
    let snap = doc.calculator_snapshot().unwrap();
    assert_eq!(
        snap.effective_settings.angle_mode,
        Some(ti_basic::AngleMode::Degree)
    );
    assert!(snap.pending_expression.is_empty());
    assert!(snap.rows.is_empty());
}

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

#[test]
fn ti_2d_editor_parentheses_and_empty_visibility_remain_editable() {
    let p1 = format!(
        concat!(
            "{}<prob xmlns=\"urn:TI.Problem\" ver=\"1.0\" pbname=\"\">",
            "<sym><e t=\"7\" f=\"65536\" c=\"0\"><n>tropo</n><p></p>",
            "<v>Prgm&#13;:Disp p/p0,√(2*mg/(roh*s)),sin\u{f005}(1),\u{f03f}^(−x)&#13;:EndPrgm</v></e></sym>",
            "<card clay=\"0\"><isDummyCard>0</isDummyCard><flag>0</flag>",
            "<wdgt xmlns:pe=\"urn:TI.ProgramEditor\" type=\"TI.ProgramEditor\" ver=\"1.0\">",
            "<pe:data><pe:dirty>0</pe:dirty><pe:visibility/><pe:name>tropo</pe:name><pe:type>Prgm</pe:type>",
            "<pe:laststoredexpr>Define LibPub tropo()=\n Prgm&#13;:Disp ((p)/(p0)),√(((2*mg)/(roh*s))),sin\u{f005}(1),\u{f03f}^(−x)&#13;:EndPrgm</pe:laststoredexpr>",
            "<pe:editor>old</pe:editor></pe:data><pe:mFlags>1024</pe:mFlags><pe:value>6</pe:value></wdgt></card>",
            "</prob>"
        ),
        DECLARATION
    );
    let archive_bytes = Archive::empty()
        .write(BTreeMap::from([
            (
                "Document.xml".into(),
                format!("{DECLARATION}<doc ver=\"1.0\"><nps>1</nps></doc>").into_bytes(),
            ),
            ("Problem1.xml".into(), p1.into_bytes()),
        ]))
        .unwrap();
    let mut doc = Document::read(archive_bytes).unwrap();
    assert!(!doc.problems[0].definitions[0].read_only);
    doc.problems[0].definitions[0].routine.body = "Disp 42".into();
    let saved = Document::read(doc.encode("luft").unwrap()).unwrap();
    assert_eq!(saved.problems[0].definitions[0].routine.body, "Disp 42");
    assert!(!saved.problems[0].definitions[0].read_only);
}

#[test]
fn divergent_or_dirty_program_editor_draft_remains_read_only() {
    let sym = "<e t=\"7\" f=\"65536\"><n>diff</n><p></p><v>Prgm&#13;:Disp a/b*c&#13;:EndPrgm</v></e>";
    let p_sem = format!(
        "{DECLARATION}<prob xmlns=\"urn:TI.Problem\" ver=\"1.0\" pbname=\"\"><sym>{sym}</sym>\
        <card><wdgt type=\"TI.ProgramEditor\"><pe:data><pe:dirty>0</pe:dirty><pe:name>diff</pe:name>\
        <pe:laststoredexpr>Define LibPub diff()=\n Prgm&#13;:Disp a/(b*c)&#13;:EndPrgm</pe:laststoredexpr>\
        </pe:data></wdgt></card></prob>"
    );
    let bytes_sem = Archive::empty()
        .write(BTreeMap::from([
            (
                "Document.xml".into(),
                format!("{DECLARATION}<doc ver=\"1.0\"><nps>1</nps></doc>").into_bytes(),
            ),
            ("Problem1.xml".into(), p_sem.into_bytes()),
        ]))
        .unwrap();
    assert!(Document::read(bytes_sem).unwrap().problems[0].definitions[0].read_only);

    let p_dirty = format!(
        "{DECLARATION}<prob xmlns=\"urn:TI.Problem\" ver=\"1.0\" pbname=\"\"><sym>{sym}</sym>\
        <card><wdgt type=\"TI.ProgramEditor\"><pe:data><pe:dirty>1</pe:dirty><pe:name>diff</pe:name>\
        <pe:laststoredexpr>Define LibPub diff()=\n Prgm&#13;:Disp a/b*c&#13;:EndPrgm</pe:laststoredexpr>\
        </pe:data></wdgt></card></prob>"
    );
    let bytes_dirty = Archive::empty()
        .write(BTreeMap::from([
            (
                "Document.xml".into(),
                format!("{DECLARATION}<doc ver=\"1.0\"><nps>1</nps></doc>").into_bytes(),
            ),
            ("Problem1.xml".into(), p_dirty.into_bytes()),
        ]))
        .unwrap();
    assert!(Document::read(bytes_dirty).unwrap().problems[0].definitions[0].read_only);
}

#[test]
fn reads_stored_variables_and_expression_functions_while_preserving_bytes() {
    let prob = format!(
        "{DECLARATION}<prob xmlns=\"urn:TI.Problem\" ver=\"1.0\" pbname=\"\"><sym>\
        <e t=\"3\" f=\"196608\"><n>lib_strings_ge</n><v>[[\"row\",\"Matrix erwartet\"]]</v></e>\
        <e t=\"6\" f=\"65536\"><n>dn_order</n><p>m</p><v>rowDim(m)</v></e>\
        <e t=\"7\" f=\"65536\"><n>empty_prgm</n><p></p><v>Prgm&#13;:&#13;:EndPrgm</v></e>\
        </sym></prob>"
    );
    let archive_bytes = Archive::empty()
        .write(BTreeMap::from([
            (
                "Document.xml".into(),
                format!("{DECLARATION}<doc ver=\"1.0\"><nps>1</nps></doc>").into_bytes(),
            ),
            ("Problem1.xml".into(), prob.into_bytes()),
        ]))
        .unwrap();
    let doc = Document::read(archive_bytes.clone()).unwrap();
    assert_eq!(doc.problems[0].definitions.len(), 1);
    assert_eq!(doc.problems[0].definitions[0].routine.name, "empty_prgm");
    assert_eq!(doc.problems[0].symbols.len(), 2);
    assert_eq!(doc.problems[0].symbols[0].name, "lib_strings_ge");
    assert_eq!(doc.problems[0].symbols[0].access, Access::Private);
    assert_eq!(doc.problems[0].symbols[0].kind, StoredSymbolKind::Value);
    assert_eq!(doc.problems[0].symbols[1].name, "dn_order");
    assert_eq!(doc.problems[0].symbols[1].access, Access::Public);
    assert_eq!(
        doc.problems[0].symbols[1].kind,
        StoredSymbolKind::ExpressionFunction(vec!["m".into()])
    );
    assert_eq!(doc.encode("test").unwrap(), archive_bytes);
}

#[test]
fn encode_selected_compiles_only_requested_definition_and_preserves_uncompiled_edits() {
    let mut doc = Document::new();
    let mut r1 = make("eins", "Return x+1");
    r1.access = Access::Public;
    let mut r2 = make("zwei", "Return x+2");
    r2.access = Access::Public;
    doc.problems[0].add_definition(r1).unwrap();
    doc.problems[0].add_definition(r2).unwrap();

    // Brand-new document: compile only routine #1 (zwei), while #0 (eins) has invalid syntax!
    doc.problems[0].definitions[0].routine.body = "Return (□)".into();
    let bytes_first = doc
        .encode_selected("demo", |p, d| p == 0 && d == 1)
        .unwrap();
    let mut saved_first = Document::read(bytes_first).unwrap();
    assert_eq!(saved_first.problems[0].definitions.len(), 1);
    assert_eq!(saved_first.problems[0].definitions[0].routine.name, "zwei");

    saved_first
        .merge_uncompiled_from(&doc, &[vec![false, true]])
        .unwrap();
    assert_eq!(saved_first.problems[0].definitions.len(), 2);
    assert_eq!(saved_first.problems[0].definitions[0].routine.name, "eins");
    assert_eq!(
        saved_first.problems[0].definitions[0].routine.body,
        "Return (□)"
    );
    assert_eq!(saved_first.problems[0].definitions[1].routine.name, "zwei");

    // Fix eins and compile both
    saved_first.problems[0].definitions[0].routine.body = "Return x*10".into();
    let bytes_both = saved_first.encode("demo").unwrap();
    let mut reopened = Document::read(bytes_both).unwrap();
    assert_eq!(reopened.problems[0].definitions.len(), 2);

    let eins_idx = reopened.problems[0]
        .definitions
        .iter()
        .position(|d| d.routine.name == "eins")
        .unwrap();
    let zwei_idx = reopened.problems[0]
        .definitions
        .iter()
        .position(|d| d.routine.name == "zwei")
        .unwrap();

    // Edit both: break eins again, update zwei, compile ONLY zwei
    reopened.problems[0].definitions[eins_idx].routine.body = "Return (□)".into();
    reopened.problems[0].definitions[zwei_idx].routine.body = "Return x+20".into();
    let bytes_partial = reopened
        .encode_selected("demo", |p, d| p == 0 && d == zwei_idx)
        .unwrap();
    let mut after_partial = Document::read(bytes_partial).unwrap();
    let disk_eins = after_partial.problems[0]
        .definitions
        .iter()
        .find(|d| d.routine.name == "eins")
        .unwrap();
    let disk_zwei = after_partial.problems[0]
        .definitions
        .iter()
        .find(|d| d.routine.name == "zwei")
        .unwrap();
    // On disk, eins still has the last compiled version while zwei has the new version
    assert_eq!(disk_eins.routine.body, "Return x*10");
    assert_eq!(disk_zwei.routine.body, "Return x+20");

    let mut m = vec![false, false];
    m[zwei_idx] = true;
    after_partial
        .merge_uncompiled_from(&reopened, &[m])
        .unwrap();
    assert_eq!(
        after_partial.problems[0].definitions[eins_idx].routine.body,
        "Return (□)"
    );
    assert_eq!(
        after_partial.problems[0].definitions[zwei_idx].routine.body,
        "Return x+20"
    );
}

#[test]
fn delete_and_reorder_definitions_preserve_foreign_cards_and_symbols() {
    let mut base_doc = Document::new();
    for (name, body) in [
        ("alpha", "Return 1"),
        ("beta", "Return 2"),
        ("gamma", "Return 3"),
    ] {
        base_doc.problems[0]
            .add_definition(Routine {
                name: name.into(),
                params: vec![],
                kind: ti_basic::Kind::Function,
                access: Access::Public,
                body: body.into(),
            })
            .unwrap();
    }
    let encoded_base = base_doc.encode("libtest").unwrap();

    // Inject a non-program symbol and a foreign card into Problem1.xml
    let archive = crate::container::Archive::read(Arc::from(encoded_base)).unwrap();
    let idx = archive.path("Problem1.xml").unwrap();
    let p1_xml = String::from_utf8(archive.payload(idx).unwrap()).unwrap();
    let foreign_card = r#"<card clay="0" h1="10000" h2="10000" w1="10000" w2="10000"><isDummyCard>0</isDummyCard><flag>0</flag><wdgt type="TI.Calculator" ver="1.0"><note>keep-me</note></wdgt></card>"#;
    let stored_var = r#"<e t="1" f="65536"><n>const1</n><v>42</v></e>"#;
    let patched_xml = p1_xml
        .replace("<sym>", &format!("<sym>{stored_var}"))
        .replace("</prob>", &format!("{foreign_card}</prob>"));
    let mut map = std::collections::BTreeMap::new();
    map.insert("Problem1.xml".to_owned(), patched_xml.into_bytes());
    let enriched_bytes = archive.write(map).unwrap();

    let mut doc = Document::open(enriched_bytes).unwrap();
    assert_eq!(doc.problems[0].definitions.len(), 3);
    assert_eq!(doc.problems[0].symbols.len(), 1);
    assert_eq!(doc.problems[0].foreign_pages, 1);

    // Reorder: gamma, alpha, beta
    doc.problems[0].reorder_definitions(&[2, 0, 1]).unwrap();
    let reordered_bytes = doc.encode("libtest").unwrap();
    let mut reopened = Document::open(reordered_bytes).unwrap();
    let names: Vec<_> = reopened.problems[0]
        .definitions
        .iter()
        .map(|d| d.routine.name.as_str())
        .collect();
    assert_eq!(names, vec!["gamma", "alpha", "beta"]);
    assert_eq!(reopened.problems[0].symbols.len(), 1);
    assert_eq!(reopened.problems[0].symbols[0].name, "const1");
    assert_eq!(reopened.problems[0].foreign_pages, 1);

    // Delete middle definition ("alpha")
    let removed = reopened.problems[0].remove_definition(1).unwrap();
    assert_eq!(removed.routine.name, "alpha");
    let deleted_bytes = reopened.encode("libtest").unwrap();
    let final_doc = Document::open(deleted_bytes).unwrap();
    let final_names: Vec<_> = final_doc.problems[0]
        .definitions
        .iter()
        .map(|d| d.routine.name.as_str())
        .collect();
    assert_eq!(final_names, vec!["gamma", "beta"]);
    assert_eq!(final_doc.problems[0].symbols.len(), 1);
    assert_eq!(final_doc.problems[0].symbols[0].name, "const1");
    assert_eq!(final_doc.problems[0].foreign_pages, 1);
    let final_p1 = String::from_utf8(final_doc.entry("Problem1.xml").unwrap()).unwrap();
    assert!(final_p1.contains("keep-me"));
    assert!(!final_p1.contains("<n>alpha</n>"));
}
