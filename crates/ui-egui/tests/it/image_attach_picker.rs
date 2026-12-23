//! IMAGEATTACH from the Insert menu or typed (#1702): the host's image picker asks for the file,
//! then the command line asks where to put it. Cancelling the picker attaches nothing, and JSON
//! calls never open it.

use std::cell::Cell;
use std::rc::Rc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::set_image_decoder;
use cadcraft_engine::doc::{EntityKind, Raster};
use cadcraft_ui_egui::{CadApp, Services, menus};
use serde_json::json;

/// The app's own image decoder: it is set once for all the tests of this program.
fn decoder() {
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
}

/// A PNG file of 4 x 2 pixels.
fn png() -> Vec<u8> {
    cadcraft_io::raster::encode_png(&Raster::new(4, 2, vec![255; 32]).unwrap()).unwrap()
}

/// An app whose image picker counts its calls and answers `answer`.
fn app(answer: Option<String>) -> (CadApp, Rc<Cell<u32>>) {
    decoder();
    let picks = Rc::new(Cell::new(0));
    let counted = picks.clone();
    let services = Services {
        pick_image: Some(Box::new(move || {
            counted.set(counted.get() + 1);
            answer.clone()
        })),
        ..Services::default()
    };
    (CadApp::new(Session::new(), services), picks)
}

/// Where the host shows its dialogs without waiting (macOS sheets, #1527), IMAGEATTACH asks for
/// the image picker and starts once the answer arrives, in a later frame; a cancelled sheet
/// starts nothing.
#[test]
fn a_deferred_image_picker_starts_the_command_when_it_answers() {
    type Done = Box<dyn FnOnce(Option<String>) + Send>;
    decoder();
    let dir = std::env::temp_dir().join(format!("cadcraft-imageattach-sheet-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("photo.png");
    std::fs::write(&file, png()).unwrap();
    let asked: Rc<std::cell::RefCell<Vec<cadcraft_ui_egui::Pick>>> = Rc::default();
    let answer: Rc<std::cell::RefCell<Option<Done>>> = Rc::default();
    let (log, slot) = (asked.clone(), answer.clone());
    let services = Services {
        pick_image: Some(Box::new(|| None)),
        start_pick: Some(Box::new(move |pick, done| {
            log.borrow_mut().push(pick);
            *slot.borrow_mut() = Some(done);
        })),
        ..Services::default()
    };
    let mut app = CadApp::new(Session::new(), services);
    let ctx = egui::Context::default();

    menus::activate(&mut app, "imageattach");
    assert_eq!(asked.borrow().as_slice(), [cadcraft_ui_egui::Pick::Image]);
    assert!(app.session.running.is_none(), "nothing starts before the answer");
    (answer.borrow_mut().take().unwrap())(None);
    app.logic(&ctx);
    assert!(app.session.running.is_none(), "a cancelled sheet starts nothing");

    menus::activate(&mut app, "imageattach");
    (answer.borrow_mut().take().unwrap())(Some(file.to_string_lossy().into_owned()));
    app.logic(&ctx);
    let prompt = app.session.prompt_text();
    assert!(prompt.contains("Specify insertion point"), "{prompt}");
    app.session.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

fn images(app: &CadApp) -> usize {
    app.session.doc().map_or(0, |d| d.model.iter().filter(|e| matches!(e.kind, EntityKind::Image(_))).count())
}

#[test]
fn the_menu_picks_the_file_and_the_command_line_places_it() {
    let dir = std::env::temp_dir().join(format!("cadcraft-imageattach-picker-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("photo.png");
    std::fs::write(&file, png()).unwrap();
    let (mut app, picks) = app(Some(file.to_string_lossy().into_owned()));

    menus::activate(&mut app, "imageattach");
    assert_eq!(picks.get(), 1);
    let prompt = app.session.prompt_text();
    assert!(prompt.contains("Specify insertion point"), "{prompt}");
    app.cmdline("2,3");
    app.cmdline("8");
    app.cmdline("0");
    assert!(app.session.running.is_none());
    assert_eq!(images(&app), 1);
    let path = app.session.doc().unwrap().model.iter().find_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i.path.clone()) } else { None });
    assert_eq!(path.as_deref(), Some(file.to_string_lossy().as_ref()), "an unsaved drawing keeps the full path");

    // Typed, it asks too.
    app.cmdline("IAT");
    assert_eq!(picks.get(), 2);
    app.session.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancelling_the_picker_attaches_nothing_and_json_never_picks() {
    let (mut app, picks) = app(None);
    menus::activate(&mut app, "imageattach");
    assert_eq!(picks.get(), 1);
    assert!(app.session.running.is_none(), "no prompt is left waiting");
    assert_eq!(images(&app), 0);

    let r = app.run("imageattach", json!({ "path": "nowhere.png" }));
    assert!(r.is_err(), "{r:?}");
    assert_eq!(picks.get(), 1, "a JSON call runs the command as it is");
}

/// With no file system (the web) there is no name to ask for: IMAGEATTACH says what to do instead
/// of leaving a prompt that could never read the file.
#[test]
fn without_a_file_system_it_says_what_to_do() {
    let mut app = CadApp::new(Session::new(), Services { no_file_system: true, ..Services::default() });
    menus::activate(&mut app, "imageattach");
    assert!(app.session.running.is_none());
    let log = &app.session.log;
    assert!(log.iter().any(|l| l.contains("no file system")) && log.iter().any(|l| l.contains("`data`")), "{log:?}");
    // Each line fits a narrow command history.
    assert!(log.iter().filter(|l| l.contains("IMAGEATTACH") || l.contains("Attach the image")).all(|l| l.chars().count() <= 60), "{log:?}");
}

#[test]
fn without_a_picker_the_command_line_asks_for_the_file() {
    let mut app = CadApp::new(Session::new(), Services::default());
    menus::activate(&mut app, "imageattach");
    let prompt = app.session.prompt_text();
    assert!(prompt.contains("Enter image file name"), "{prompt}");
    app.session.cancel();
}

/// A file as the window system hands it over when it is dropped on the window.
#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// Run `app` for one frame with `paths` dropped on its window.
fn drop_files(app: &mut CadApp, paths: &[&std::path::Path]) {
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let dropped_files = paths.iter().map(|p| std::sync::Arc::new(Dropped(p.to_path_buf())) as egui::DroppedFileHandle).collect();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))),
        dropped_files,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        app.logic(&ui.ctx().clone());
        app.ui(ui);
    });
    // Nothing is painted here.
    output.textures_delta.clear();
}

#[test]
fn an_image_dropped_on_a_drawing_is_attached_where_it_is_placed() {
    let dir = std::env::temp_dir().join(format!("cadcraft-imageattach-drop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (first, second) = (dir.join("site.PNG"), dir.join("plan.png"));
    for file in [&first, &second] {
        std::fs::write(file, png()).unwrap();
    }
    let (mut app, picks) = app(None);

    // A command left waiting gives way, as it does to a command chosen from a menu.
    app.start("line");
    drop_files(&mut app, &[&first, &second]);
    let prompt = app.session.prompt_text();
    assert!(prompt.contains("Specify insertion point"), "{prompt}");
    assert!(app.status.is_some(), "the second image is reported as not attached");
    for answer in ["2,3", "8", "0"] {
        app.cmdline(answer);
    }
    assert_eq!((images(&app), app.session.docs.len(), picks.get()), (1, 1, 0), "one image, no new drawing, no picker");

    // A damaged file is reported and leaves the drawing as it was.
    std::fs::write(&second, b"not an image").unwrap();
    drop_files(&mut app, &[&second]);
    app.session.cancel();
    assert_eq!(images(&app), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
