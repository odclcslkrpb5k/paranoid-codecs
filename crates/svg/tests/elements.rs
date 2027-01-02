//! Drawings that are part of another document, pictures by their addresses, and files whose entities are not wanted.
#![expect(
    clippy::unwrap_used,
    reason = "a test: built drawings, where a failure is a test failure"
)]

use paranoid_svg::{
    Elements, Error, Limits, Missing, NoFonts, NoPictures, Pictures, Size, Sources, render_with,
};
use std::borrow::Cow;
use std::cell::RefCell;

const SVG: Option<&str> = Some("http://www.w3.org/2000/svg");
const HEAD: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='2' height='1'>";
const GREEN: &str = "<path fill='#0f0' d='M0 0h2v1h-2z'/></svg>";

fn size() -> Size {
    Size::new(2, 1).unwrap()
}

/// One picture, a drawing in green; and what it was asked for.
struct One(RefCell<Vec<String>>, String);

impl Pictures for One {
    fn find(&self, address: &str) -> Option<Cow<'_, [u8]>> {
        self.0.borrow_mut().push(address.to_owned());
        (address == "a b.svg").then_some(Cow::Borrowed(self.1.as_bytes()))
    }
}

fn shown(file: &str, pictures: &dyn Pictures, limits: Limits) -> (Vec<u8>, Missing) {
    let sources = Sources { fonts: &NoFonts, pictures };
    let image = render_with(file.as_bytes(), size(), sources, limits, &mut 0).unwrap();
    (image.raster.samples().to_vec(), image.missing)
}

#[test]
fn pictures_are_asked_for_by_address() {
    let one = One(RefCell::default(), format!("{HEAD}{GREEN}"));
    let (samples, missing) =
        shown(&format!("{HEAD}<image href=' a b.svg '/></svg>"), &one, Limits::default());
    assert_eq!(samples, [0, 255, 0, 255, 0, 255, 0, 255]);
    assert!(missing.is_nothing());
    // What there is not is said to be left out. What the file carries, or is a part of it, is nobody else's to have.
    let inside = "<image href='c.png'/><image href='data:,x'/><image href='#x'/><image href=''/>";
    one.0.borrow_mut().clear();
    let (samples, missing) = shown(&format!("{HEAD}{inside}</svg>"), &one, Limits::default());
    assert!(samples.iter().all(|v| *v == 0) && missing.left_out);
    assert_eq!(*one.0.borrow(), ["c.png"]);
}

/// A drawing that shows itself would have no end.
#[test]
fn a_picture_gets_no_pictures() {
    let file = format!("{HEAD}<image href='a b.svg'/></svg>");
    let one = One(RefCell::default(), file.clone());
    let (_, missing) = shown(&file, &one, Limits::default());
    assert!(missing.left_out);
    // (For its size, and to be read.)
    assert_eq!(one.0.borrow().len(), 2);
}

#[test]
fn entities_are_expanded_only_if_wanted() {
    let file = format!(
        "<!DOCTYPE svg [<!ENTITY a '#0f0'>]>{HEAD}<path fill='&a;' d='M0 0h2v1h-2z'/></svg>"
    );
    let (samples, missing) = shown(&file, &NoPictures, Limits::default());
    assert_eq!((samples, missing.is_nothing()), ([0, 255, 0, 255].repeat(2), true));
    let limits = Limits { max_entities: 0, ..Limits::default() };
    let (samples, missing) = shown(&file, &NoPictures, limits);
    assert!(samples.iter().all(|v| *v == 0) && missing.damaged);
}

/// Begins a drawing two by one, and a green path in it.
fn begun(limits: Limits) -> Elements<'static> {
    let mut all = Elements::new(limits);
    all.begin(SVG, "svg", [(None, "viewBox", Cow::Borrowed("0 0 2 1"))]).unwrap();
    let path =
        [(None, "d", Cow::Borrowed("M0 0h2v1h-2z")), (None, "fill", "#0f0".to_owned().into())];
    all.begin(SVG, "path", path).unwrap();
    all.end();
    all
}

#[test]
fn elements_end_where_the_drawing_does() {
    let sources = Sources { fonts: &NoFonts, pictures: &NoPictures };
    let green = [0, 255, 0, 255].repeat(2);
    let path = [(None, "d", Cow::Borrowed("M0 0h2v1h-2z"))];
    // What comes after its end is of the document around it, a style sheet too.
    let mut all = begun(Limits::default());
    all.end();
    all.begin(SVG, "style", []).unwrap();
    all.text("path { fill: red }".into()).unwrap();
    all.end();
    let own = all.finish().unwrap();
    let info = own.probe(&mut 0).unwrap();
    assert!(info.width > 1.9 && info.width < 2.1 && own.spent() > 0);
    let image = own.render(size(), sources, &mut 0).unwrap();
    assert!(image.complete && image.raster.samples() == green);
    // One that does not end is shown, and damaged.
    let image = begun(Limits::default()).finish().unwrap().render(size(), sources, &mut 0).unwrap();
    assert!(image.missing.damaged && image.raster.samples() == green);
    // So is one of too many elements, without those past the limit.
    let mut all = begun(Limits { max_elements: 2, ..Limits::default() });
    all.begin(SVG, "path", path).unwrap();
    all.end();
    all.end();
    let image = all.finish().unwrap().render(size(), sources, &mut 0).unwrap();
    assert!(image.missing.limited && image.raster.samples() == green);
}

#[test]
fn what_is_no_drawing_is_refused() {
    assert_eq!(Elements::new(Limits::default()).finish().unwrap_err(), Error::NotSvg);
    let mut all = Elements::new(Limits::default());
    all.begin(Some("http://www.w3.org/1999/xhtml"), "svg", []).unwrap();
    assert_eq!(all.finish().unwrap_err(), Error::NotSvg);
    let mut all = Elements::new(Limits { max_work: 100, ..Limits::default() });
    let long = "x".repeat(200);
    assert_eq!(all.begin(SVG, "svg", [(None, "id", Cow::Borrowed(&*long))]), Err(Error::WorkLimit));
    let own = begun(Limits { max_side: 1, ..Limits::default() });
    let sources = Sources { fonts: &NoFonts, pictures: &NoPictures };
    let image = own.finish().unwrap().render(size(), sources, &mut 0);
    assert_eq!(image, Err(Error::TooLarge { width: 2, height: 1 }));
}

/// Names that are not borrowed from the file, as where a reference had to be read in them.
#[test]
fn names_that_were_changed_are_found() {
    let green = "<path id='a&amp;b' fill='#0f0' d='M0 0h2v1h-2z'/>";
    let file =
        format!("{HEAD}<defs><g id='z'/>{green}<g id='b'/></defs><use href='#a&amp;b'/></svg>");
    let (samples, missing) = shown(&file, &NoPictures, Limits::default());
    assert_eq!((samples, missing.is_nothing()), ([0, 255, 0, 255].repeat(2), true));
}
