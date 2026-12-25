//! #4753: a `CTAB` field that comes in with an xref (a title block kept in a file of its own)
//! shows the name of the layout it is drawn on, as one of the host drawing does (#2412).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
use cadcraft_engine::doc::{Attrib, Block, Common, Drawing, Entity, EntityKind, Handle, Insert, Layout, MText, RawTag, Space, Text};
use cadcraft_engine::geom::Vec3;
use cadcraft_render::{Options, build_plot};
use serde_json::{Value, json};

use crate::refedit_xref::hooks;
use crate::temp_dir::TempDir;

const SHEETS: [&str; 2] = ["SHEET-01", "SHEET-02"];

fn text(value: &str, y: f64) -> Text {
    Text {
        insert: Vec3::new(10.0, y, 0.0),
        align_pt: None,
        height: 5.0,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    }
}

fn insert(block: &str) -> Insert {
    Insert {
        block: block.into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    }
}

/// An extension dictionary owned by `owner` with a CTAB field that cached `MODEL`.
fn field(d: &mut Drawing, owner: Handle) -> ForeignExtra {
    let (dict, fields, field) = (d.new_handle(), d.new_handle(), d.new_handle());
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    let object = |handle: Handle, kind: &str, owner: Handle, mut tags: Vec<RawTag>| {
        tags.splice(0..0, [tag(5, &handle.hex()), tag(330, &owner.hex())]);
        ForeignObject { handle, kind: kind.into(), tags }
    };
    let f = Arc::make_mut(&mut d.foreign);
    f.objects.push(object(dict, "DICTIONARY", owner, vec![tag(3, "ACAD_FIELD"), tag(360, &fields.hex())]));
    f.objects.push(object(fields, "DICTIONARY", dict, vec![tag(3, "TEXT"), tag(360, &field.hex())]));
    let code = vec![tag(1, "AcVar"), tag(2, "\\AcVar ctab"), tag(90, "0"), tag(97, "0"), tag(301, "MODEL")];
    f.objects.push(object(field, "FIELD", fields, code));
    ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() }
}

/// A title block drawing that says `value` in a text, an mtext, an attribute and a text inside a
/// block; with `fields` each of them is a CTAB field.
fn title_block(value: &str, fields: bool) -> Drawing {
    let mut d = Drawing::new_metric();
    let mut inner = Block::new("INNER");
    let in_block = d.new_handle();
    inner.entities.push(Entity { handle: in_block, common: Common::default(), kind: EntityKind::Text(text(value, 0.0)) });
    d.blocks.insert("INNER".into(), Arc::new(inner));
    let own = d.add(&Space::Model, Common::default(), EntityKind::Text(text(value, 20.0))).unwrap();
    let mtext = MText {
        insert: Vec3::new(10.0, 40.0, 0.0),
        height: 5.0,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: value.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    let mtext = d.add(&Space::Model, Common::default(), EntityKind::MText(mtext)).unwrap();
    let attrib = Attrib {
        tag: "Sheet".into(),
        text: text(value, 60.0),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let reference = Insert { attribs: vec![attrib], ..insert("INNER") };
    let reference = d.add(&Space::Model, Common::default(), EntityKind::Insert(reference)).unwrap();
    if fields {
        for h in [in_block, own, mtext] {
            let extra = field(&mut d, h);
            Arc::make_mut(&mut d.foreign).entities.insert(h, extra);
        }
        let extra = field(&mut d, reference);
        let key = ("ATTRIB".to_string(), format!("{}/SHEET/0", reference.hex()));
        Arc::make_mut(&mut d.foreign).records.insert(key, extra);
    }
    d
}

fn run(s: &mut Session, id: &str, p: Value) {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// Writes `d` as a file that stores an attribute's extension dictionary as owned by the attribute:
/// an attribute has no handle in the drawing, so only the written file can name it.
fn save(dir: &TempDir, name: &str, d: &Drawing) -> String {
    let dxf = cadcraft_io::write_dxf(d);
    let mut lines: Vec<&str> = dxf.lines().collect();
    let (mut kind, mut handle, mut attribute) = ("", "", None);
    for i in (0..lines.len().saturating_sub(1)).step_by(2) {
        let (code, value) = (lines[i].trim(), lines[i + 1]);
        match code {
            "0" => kind = value,
            "5" => handle = value,
            "360" if kind == "ATTRIB" => attribute = Some((handle, value)),
            "330" if kind == "DICTIONARY" => {
                if let Some((owner, _)) = attribute.filter(|(_, dictionary)| *dictionary == handle) {
                    lines[i + 1] = owner;
                }
            }
            _ => {}
        }
    }
    dir.file(name, lines.join("\n") + "\n")
}

/// A drawing with two layouts, each showing the xref TB read from `file`.
fn host(file: &str) -> Session {
    let mut s = Session::new();
    let mut d = Drawing::new_metric();
    for (k, name) in SHEETS.into_iter().enumerate() {
        d.layouts.push(Layout::new(name, 10 + k as u32));
        d.add(&Space::Paper(name.into()), Common::default(), EntityKind::Insert(insert("TB"))).unwrap();
    }
    s.open_drawing(d, "host", None);
    run(&mut s, "xattach", json!({ "path": file, "name": "TB" }));
    s
}

fn drawn(s: &Session, sheet: &str) -> String {
    let list = build_plot(&s.docs[s.active].doc, &Space::Paper(sheet.into()), &Options::default());
    assert!(!list.verts.is_empty(), "{sheet} draws nothing");
    format!("{:?}{:?}", list.verts, list.tris)
}

/// Each sheet of `s` draws as if the title block said the sheet's name in plain text.
fn assert_shows_the_sheets(dir: &TempDir, s: &Session, when: &str) {
    for sheet in SHEETS {
        let plain = host(&save(dir, &format!("{sheet}.dxf"), &title_block(sheet, false)));
        assert!(drawn(s, sheet) == drawn(&plain, sheet), "{when}: {sheet} does not show its own name");
    }
}

#[test]
fn a_ctab_field_in_an_xref_shows_each_layouts_name() {
    hooks();
    let dir = TempDir::new("xref-field");
    let mut s = host(&save(&dir, "tb.dxf", &title_block("MODEL", true)));
    assert_shows_the_sheets(&dir, &s, "attached");
    run(&mut s, "-xref", json!({ "option": "reload", "names": "TB" }));
    assert_shows_the_sheets(&dir, &s, "reloaded");
    // The xref's objects are not the host's to save, and neither are their fields.
    let saved = cadcraft_io::write_dxf(&s.docs[s.active].doc);
    assert!(!saved.lines().any(|l| l.trim() == "FIELD"), "the host is saved with a field of the xref");
    run(&mut s, "-xref", json!({ "option": "detach", "names": "TB" }));
    assert!(!s.docs[s.active].doc.foreign.has_ctab_fields(), "a detached xref leaves a field behind");
}

#[test]
fn a_ctab_field_in_a_nested_xref_shows_each_layouts_name() {
    hooks();
    let dir = TempDir::new("xref-field-nested");
    let tb = save(&dir, "tb.dxf", &title_block("MODEL", true));
    let mut frame = Session::new();
    frame.open_drawing(Drawing::new_metric(), "frame", None);
    run(&mut frame, "xattach", json!({ "path": tb }));
    let s = host(&save(&dir, "frame.dxf", &frame.docs[frame.active].doc));
    assert_shows_the_sheets(&dir, &s, "nested");
}

/// Binding does not make a field of the host's yet, so what shows is what a save keeps.
#[test]
fn a_bound_xref_shows_what_is_saved() {
    hooks();
    let dir = TempDir::new("xref-field-bind");
    let mut s = host(&save(&dir, "tb.dxf", &title_block("MODEL", true)));
    run(&mut s, "-xref", json!({ "option": "bind", "names": "TB" }));
    let saved = cadcraft_io::write_dxf(&s.docs[s.active].doc);
    let mut reopened = Session::new();
    reopened.open_drawing(cadcraft_io::read(saved.as_bytes(), "bound.dxf").unwrap(), "bound", None);
    for sheet in SHEETS {
        assert!(drawn(&s, sheet) == drawn(&reopened, sheet), "{sheet} reads otherwise once saved");
    }
}
