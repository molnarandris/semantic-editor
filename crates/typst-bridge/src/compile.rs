//! Per-block compilation and rasterization.

use std::sync::Arc;

use typst_layout::{Page, PagedDocument};

use typst::WorldExt;

use crate::serialize::PREAMBLE;
use crate::world::BridgeWorld;

/// Transparent margin around every block page, in points. Glyphs may extend
/// beyond the line box (descenders, big operators); the margin keeps them in
/// the raster. Layout coordinates are relative to the content, not the page.
pub const BLOCK_PAD_PT: f64 = 8.0;

/// Typst code compiled around a block's snippet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Around {
    /// The document header and the code blocks before the block: definitions
    /// and rules in force. Shared between blocks (it can be large).
    pub header: Arc<str>,
    /// Right before the snippet (e.g. restoring counters).
    pub prefix: String,
    /// Right after the snippet (e.g. reporting counters).
    pub suffix: String,
    /// The project's files (pictures, bibliography files).
    pub files: model::Files,
}

/// Build the standalone document for one block whose content is `width_pt`
/// wide. Returns the source and the byte offset at which `snippet` starts,
/// to shift the block's span map by. The page is set up after the header,
/// so page settings there (paper, margins, page numbers) do not apply.
pub fn block_document(around: &Around, snippet: &str, width_pt: f64) -> (String, usize) {
    let page = width_pt + 2.0 * BLOCK_PAD_PT;
    let mut src = format!(
        "{PREAMBLE}{}\n#set page(width: {page}pt, height: auto, margin: {BLOCK_PAD_PT}pt, \
         fill: none, header: none, footer: none, background: none, foreground: none, columns: 1)\n{}",
        around.header, around.prefix
    );
    let offset = src.len();
    src.push_str(snippet);
    src.push_str(&around.suffix);
    (src, offset)
}

/// Typst code drawing a heading as an entry of an outline (the editor's
/// outline pane): its number and title, indented by level, level 1 bold,
/// at a fixed size (whatever the header makes of headings) and in `color`
/// (Typst code, `rgb("#202020")`). A wrapped title continues under its
/// first letter, not under the number. Lines span ascender to descender, so
/// every entry's line box has the same height and the page holds its ink.
pub fn outline_entry_rule(color: &str) -> String {
    format!(
        "#show heading: it => pad(left: (it.level - 1) * 1em, {{
  set text(size: 11pt, fill: {color}, weight: if it.level == 1 {{ \"bold\" }} else {{ \"regular\" }},
    top-edge: \"ascender\", bottom-edge: \"descender\")
  set par(justify: false, leading: 0.25em)
  if it.numbering == none {{ it.body }} else {{
    grid(columns: (auto, 1fr), column-gutter: 0.5em, row-gutter: 0.25em,
      context counter(heading).display(it.numbering), it.body)
  }}
}})
"
    )
}

/// Typst code before a chat answer (after the paper's header, whose text
/// size it keeps): text in `color` (Typst code, `rgb("#202020")`), not justified (the
/// column is narrow), a display formula too wide for it scaled down.
pub fn snippet_rule(color: &str) -> String {
    format!(
        "#set text(fill: {color})
#set par(justify: false)
#show math.equation.where(block: true): it => layout(size => {{
  let w = measure(it).width
  if w > size.width {{ scale(size.width / w * 100%, reflow: true, it) }} else {{ it }}
}})
"
    )
}

/// Compile a complete Typst document. Errors are returned as messages.
pub fn compile(world: &mut BridgeWorld, text: &str) -> Result<PagedDocument, Vec<String>> {
    compile_located(world, text).map_err(|errors| errors.into_iter().map(|e| e.message).collect())
}

/// A compile error and where it happened in the main source.
#[derive(Clone, Debug, PartialEq)]
pub struct Located {
    pub message: String,
    /// Byte offsets in the main source, innermost first: the error itself,
    /// then the calls it happened in (one in another file is left out).
    pub at: Vec<usize>,
}

/// [`compile`], with the places of the errors.
pub fn compile_located(world: &mut BridgeWorld, text: &str) -> Result<PagedDocument, Vec<Located>> {
    world.set_main_text(text);
    let main = world.main_source().id();
    let at = |span: typst::syntax::DiagSpan| {
        (span.id() == Some(main))
            .then(|| world.range(span))
            .flatten()
            .map(|r| r.start)
    };
    typst::compile::<PagedDocument>(&*world)
        .output
        .map_err(|errors| {
            errors
                .iter()
                .map(|e| Located {
                    message: e.message.to_string(),
                    at: std::iter::once(e.span)
                        .chain(e.trace.iter().map(|t| t.span.into()))
                        .filter_map(at)
                        .collect(),
                })
                .collect()
        })
}

/// An RGBA8 (premultiplied) raster of one page.
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Raster {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Raster({}x{})", self.width, self.height)
    }
}

impl Raster {
    /// The smallest rectangle `(x, y, width, height)` holding every pixel
    /// with ink (alpha > 0), or `None` if the raster is blank.
    pub fn ink_bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let (w, h) = (self.width as usize, self.height as usize);
        let inked = |x: usize, y: usize| self.data[(y * w + x) * 4 + 3] > 0;
        let row_inked = |y: usize| (0..w).any(|x| inked(x, y));
        let top = (0..h).find(|&y| row_inked(y))?;
        let bottom = (0..h).rev().find(|&y| row_inked(y))?;
        let col_inked = |x: usize| (top..=bottom).any(|y| inked(x, y));
        let left = (0..w).find(|&x| col_inked(x))?;
        let right = (0..w).rev().find(|&x| col_inked(x))?;
        Some((
            left as u32,
            top as u32,
            (right - left + 1) as u32,
            (bottom - top + 1) as u32,
        ))
    }

    /// A copy of the rectangle `(x, y, width, height)`.
    pub fn crop(&self, (x, y, cw, ch): (u32, u32, u32, u32)) -> Raster {
        let stride = self.width as usize * 4;
        let mut data = Vec::with_capacity(cw as usize * ch as usize * 4);
        for row in y as usize..(y + ch) as usize {
            let start = row * stride + x as usize * 4;
            data.extend_from_slice(&self.data[start..start + cw as usize * 4]);
        }
        Raster {
            width: cw,
            height: ch,
            data,
        }
    }
}

/// Rasterize a page at `pixel_per_pt` (zoom × device scale).
pub fn render_page(page: &Page, pixel_per_pt: f64) -> Raster {
    let opts = typst_render::RenderOptions {
        pixel_per_pt: pixel_per_pt.into(),
        render_bleed: false,
    };
    let pixmap = typst_render::render(page, &opts);
    Raster {
        width: pixmap.width(),
        height: pixmap.height(),
        data: pixmap.take(),
    }
}

/// Compile a whole document (e.g. from `serialize_document`) with the
/// project's `files` and export it as PDF. Uses its own world, so it can
/// run on any thread.
pub fn compile_pdf(source: &str, files: model::Files) -> Result<Vec<u8>, Vec<String>> {
    let mut world = BridgeWorld::new();
    world.set_files(files);
    let doc = compile(&mut world, source)?;
    typst_pdf::pdf(&doc, &typst_pdf::PdfOptions::default())
        .map_err(|errors| errors.iter().map(|e| e.message.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat answer as Claude writes it (Typst markup, math, code)
    /// compiles after a header with `snippet_rule`, and has ink.
    #[test]
    fn chat_answers_compile() {
        let around = Around {
            header: "#set text(size: 12pt)\n#let RR = $bb(R)$\n".into(),
            prefix: snippet_rule("rgb(\"#202020\")"),
            ..Around::default()
        };
        let answer = "The proof uses *two* facts:\n\n- $f: RR -> RR$ is _monotone_,\n\
                      - the bound $ sum_(i=1)^n a_i <= C $\n\nChange it to:\n\n\
                      ```typ\n#theorem[$a = b$]\n```\n\n\
                      $ f((x+y)/2) = f(1/2 x + (1 - 1/2) y) <= 1/2 f(x) + (1 - 1/2) f(y) $";
        let (src, _) = block_document(&around, answer, 300.0);
        let mut world = BridgeWorld::new();
        let doc = compile(&mut world, &src).expect("compiles");
        let raster = render_page(&doc.pages()[0], 1.0);
        let (x, _, w, _) = raster.ink_bounds().expect("ink");
        // The wide formula is scaled into the page's content box.
        let pad = BLOCK_PAD_PT as u32;
        assert!(x >= pad && x + w <= raster.width - pad, "{x} {w}");
    }

    #[test]
    fn ink_bounds_and_crop() {
        let (w, h) = (6u32, 5u32);
        let mut data = vec![0u8; (w * h * 4) as usize];
        for (x, y) in [(2, 1), (4, 3)] {
            data[((y * w + x) * 4 + 3) as usize] = 255;
        }
        let raster = Raster {
            width: w,
            height: h,
            data,
        };
        let bounds = raster.ink_bounds();
        assert_eq!(bounds, Some((2, 1, 3, 3)));
        let cropped = raster.crop(bounds.unwrap());
        assert_eq!((cropped.width, cropped.height), (3, 3));
        assert_eq!(cropped.data[3], 255);
        assert_eq!(cropped.data[(2 * 3 + 2) * 4 + 3], 255);
        let blank = Raster {
            width: 2,
            height: 2,
            data: vec![0; 16],
        };
        assert_eq!(blank.ink_bounds(), None);
    }

    #[test]
    fn formula_compiles_and_renders_ink() {
        let mut world = BridgeWorld::new();
        let doc = compile(
            &mut world,
            &block_document(&Around::default(), "$ S <= (log chi)/(2) + c $", 300.0).0,
        )
        .expect("compiles");
        let raster = render_page(&doc.pages()[0], 2.0);
        assert_eq!(raster.width, (2.0 * (300.0 + 2.0 * BLOCK_PAD_PT)) as u32);
        let dark = raster.data.chunks(4).filter(|px| px[0] < 128).count();
        assert!(dark > 200, "only {dark} dark pixels");
    }

    /// An outline entry: the number (from the counters before it), the
    /// title, its own size whatever the header sets for headings.
    #[test]
    fn outline_entries() {
        let ink = |header: &str, prefix: &str, snippet: &str| {
            let mut world = BridgeWorld::new();
            let around = Around {
                header: header.into(),
                prefix: format!("{prefix}{}", outline_entry_rule("rgb(\"#202020\")")),
                ..Around::default()
            };
            let doc =
                compile(&mut world, &block_document(&around, snippet, 200.0).0).expect("compiles");
            let raster = render_page(&doc.pages()[0], 2.0);
            let (_, _, w, h) = raster.ink_bounds().expect("ink");
            (w, h)
        };
        let numbered = "#set heading(numbering: \"1.1\")";
        let plain = ink("", "", "= The $x$ map");
        let big = ink("#show heading: set text(size: 30pt)", "", "= The $x$ map");
        assert_eq!(plain, big);
        let first = ink(numbered, "", "= The $x$ map");
        // The page is the line box: as high with descenders as without.
        let page = |snippet: &str| {
            let mut world = BridgeWorld::new();
            let around = Around {
                prefix: outline_entry_rule("black"),
                ..Around::default()
            };
            let doc =
                compile(&mut world, &block_document(&around, snippet, 200.0).0).expect("compiles");
            doc.pages()[0].frame.height().to_pt()
        };
        assert!((page("= Name") - page("= Typing")).abs() < 0.01);
        // A wrapped title's second line starts under its first letter: the
        // lower half's ink starts right of the number's.
        let mut world = BridgeWorld::new();
        let around = Around {
            header: numbered.into(),
            prefix: outline_entry_rule("black"),
            ..Around::default()
        };
        let long = "= Wide words wrap onto a second line here";
        let doc = compile(&mut world, &block_document(&around, long, 120.0).0).expect("compiles");
        let raster = render_page(&doc.pages()[0], 2.0);
        let (_, y, _, h) = raster.ink_bounds().expect("ink");
        let half = |top: u32, bottom: u32| {
            let band = raster.crop((0, top, raster.width, bottom - top));
            band.ink_bounds().expect("ink").0
        };
        let (upper, lower) = (half(y, y + h / 2), half(y + h / 2, y + h));
        assert!(lower > upper + 10, "{upper} {lower}");
        assert!(first.0 > plain.0 + 10, "{first:?} {plain:?}");
        // The counters before it: 1.1 is narrower than 12.1.
        let later = ink(
            numbered,
            "#counter(heading).update((12,))\n",
            "== The $x$ map",
        );
        let early = ink(
            numbered,
            "#counter(heading).update((1,))\n",
            "== The $x$ map",
        );
        assert!(later.0 > early.0, "{later:?} {early:?}");
    }

    /// The project's files are found by their path, as `image` names them.
    #[test]
    fn project_files() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#;
        let mut files = model::Files::default();
        files.insert("images/box.svg", svg.as_bytes().to_vec());
        let snippet = "#image(\"images/box.svg\", width: 2cm)";
        let mut world = BridgeWorld::new();
        let src = block_document(&Around::default(), snippet, 200.0).0;
        assert!(compile(&mut world, &src).is_err(), "no such file yet");
        world.set_files(files);
        let doc = compile(&mut world, &src).expect("compiles");
        let raster = render_page(&doc.pages()[0], 1.0);
        let (_, _, w, h) = raster.ink_bounds().expect("ink");
        // 2cm wide, half as high.
        assert!(
            (w as f64 - 56.7).abs() < 2.0 && (h as f64 - 28.3).abs() < 2.0,
            "{w}x{h}"
        );
    }

    #[test]
    fn errors_are_reported() {
        let mut world = BridgeWorld::new();
        assert!(compile(&mut world, "#undefined-thing").is_err());
    }

    /// An error inside a function defined before reports the call too.
    #[test]
    fn errors_are_located() {
        let mut world = BridgeWorld::new();
        let src = "#let f(x) = x + \"s\"\nSome #f(1) text";
        let errors = compile_located(&mut world, src).unwrap_err();
        let call = src.find("f(1)").unwrap();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].at.contains(&call), "{:?}", errors[0]);
        assert!(errors[0].at[0] < call, "the error itself first");
    }
}
