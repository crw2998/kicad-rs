//! PDF output validation with lopdf: the file parses, the page tree is
//! present and the (Flate-compressed) content stream decodes.

use kicad_math::{Box2I, Vector2D, Vector2I, Vector2L, ANGLE_0, EdaAngle};
use kicad_plot::page_info::PageSizeType;
use kicad_plot::{Color4D, FillType, PageInfo, PdfPlotter, Plotter};

const MM: i32 = 1_000_000;

fn new_plotter() -> PdfPlotter {
    let mut p = PdfPlotter::new();
    p.state_mut().creator = "kicad-rs".to_owned();
    p.state_mut().title = "test plot".to_owned();
    p.state_mut().page_info = PageInfo::new(PageSizeType::A4, false);
    p.state_mut().render_settings.default_pen_width = MM / 10;
    p.open_file("test.pdf");
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.start_plot("1");
    p
}

#[test]
fn pdf_parses_and_content_decodes() {
    let mut p = new_plotter();

    p.set_color(Color4D::BLACK);
    p.rect(
        Vector2I::new(10 * MM, 10 * MM),
        Vector2I::new(50 * MM, 30 * MM),
        FillType::NoFill,
        MM / 4,
        0,
    );
    p.circle(Vector2I::new(30 * MM, 20 * MM), 10 * MM, FillType::FilledShape, 0);
    p.thick_segment(Vector2I::new(0, 0), Vector2I::new(20 * MM, 20 * MM), MM / 2, None);
    p.arc(
        Vector2D::new(50.0 * MM as f64, 50.0 * MM as f64),
        ANGLE_0,
        EdaAngle::from_degrees(90.0),
        10.0 * MM as f64,
        FillType::NoFill,
        MM / 4,
    );
    p.plot_poly(
        &[
            Vector2I::new(0, 60 * MM),
            Vector2I::new(10 * MM, 60 * MM),
            Vector2I::new(10 * MM, 70 * MM),
            Vector2I::new(0, 60 * MM),
        ],
        FillType::FilledShape,
        0,
        None,
    );

    p.end_plot();
    let bytes = p.into_output();

    // Header sanity: PDF-1.5 with binary junk line
    assert!(bytes.starts_with(b"%PDF-1.5\n"));
    assert!(bytes.ends_with(b"%%EOF\n"));

    let doc = lopdf::Document::load_mem(&bytes).expect("lopdf can parse our output");

    // Page tree present with one page
    let pages = doc.get_pages();
    assert_eq!(pages.len(), 1);

    // The content stream decodes (it is Flate-compressed)
    let page_id = pages[&1];
    let content = doc.get_and_decode_page_content(page_id).expect("content stream decodes");
    assert!(!content.operations.is_empty());

    // Initial CTM (StartPage default graphic settings) then our operators
    let ops: Vec<&str> = content.operations.iter().map(|op| op.operator.as_str()).collect();
    assert_eq!(ops[0], "cm");
    assert!(ops.contains(&"re"), "rect operator missing: {:?}", ops);
    assert!(ops.contains(&"c"), "bezier circle operator missing");
    assert!(ops.contains(&"S") || ops.contains(&"b") || ops.contains(&"f"));

    // Info dictionary
    let trailer = &doc.trailer;
    assert!(trailer.get(b"Info").is_ok());
    assert!(trailer.get(b"Root").is_ok());

    // MediaBox is A4 in points: 11693 mils * 0.072 = 841.896 x 595.296
    let page_dict = doc.get_dictionary(page_id).expect("page dict");
    let media_box = page_dict.get(b"MediaBox").expect("MediaBox").as_array().expect("array");
    let w = media_box[2].as_float().unwrap_or(0.0);
    let h = media_box[3].as_float().unwrap_or(0.0);
    assert!((w - 841.896).abs() < 0.01, "{}", w);
    assert!((h - 595.296).abs() < 0.01, "{}", h);
}

#[test]
fn pdf_hyperlink_and_bookmark() {
    let mut p = new_plotter();

    p.thick_segment(Vector2I::new(0, 0), Vector2I::new(MM, MM), MM / 2, None);

    let bbox = Box2I::new(Vector2I::new(10 * MM, 10 * MM), Vector2L::new(MM as i64, MM as i64));
    p.hyperlink_box(&bbox, "https://kicad.org");
    p.bookmark(&bbox, "R1", "Symbols");

    p.end_plot();
    let bytes = p.into_output();

    let doc = lopdf::Document::load_mem(&bytes).expect("parse");

    let pages = doc.get_pages();
    let page_dict = doc.get_dictionary(pages[&1]).expect("page dict");

    // Annotation array with a /Link to the URL
    assert!(page_dict.get(b"Annots").is_ok(), "no Annots in page dict");

    let mut found_link = false;

    for (_, obj) in doc.objects.iter() {
        if let Ok(dict) = obj.as_dict() {
            if dict.get(b"Subtype").and_then(|o| o.as_name()).ok() == Some(b"Link") {
                let action = dict.get(b"A").and_then(|o| o.as_dict()).expect("link action");
                let uri = action.get(b"URI").and_then(|o| o.as_str()).expect("URI");
                assert_eq!(uri, b"https://kicad.org");
                found_link = true;
            }
        }
    }

    assert!(found_link, "URI link annotation not found");

    // Outline present (page node + bookmark group + bookmark)
    let root = doc
        .trailer
        .get(b"Root")
        .and_then(|o| o.as_reference())
        .and_then(|id| doc.get_dictionary(id))
        .expect("catalog");
    assert!(root.get(b"Outlines").is_ok(), "no /Outlines in catalog");
    assert_eq!(
        root.get(b"PageMode").and_then(|o| o.as_name()).expect("PageMode"),
        b"UseOutlines"
    );
}

#[test]
fn pdf_multi_page() {
    let mut p = new_plotter();
    p.thick_segment(Vector2I::new(0, 0), Vector2I::new(MM, MM), MM / 2, None);

    p.close_page();
    p.start_page("2", "", "", "");
    p.thick_segment(Vector2I::new(0, 0), Vector2I::new(2 * MM, MM), MM / 2, None);

    p.end_plot();
    let bytes = p.into_output();

    let doc = lopdf::Document::load_mem(&bytes).expect("parse");
    assert_eq!(doc.get_pages().len(), 2);
}
