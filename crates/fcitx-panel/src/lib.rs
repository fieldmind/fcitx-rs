//! Shared candidate-panel pixels for native Wayland and toolkit-owned windows.

use std::cell::OnceCell;

use fcitx_core::{CandidateAppearance, CandidateTheme};

type Rgb = (f64, f64, f64);

struct Palette {
    background: Rgb,
    border: Rgb,
    input: Rgb,
    text: Rgb,
    selected: Rgb,
    selected_text: Rgb,
    divider: Rgb,
    footer: Rgb,
}

fn palette(theme: CandidateTheme) -> Palette {
    match theme {
        CandidateTheme::Light => Palette {
            background: (0.976, 0.976, 0.984),
            border: (0.78, 0.79, 0.82),
            input: (0.93, 0.94, 0.96),
            text: (0.12, 0.13, 0.16),
            selected: (0.16, 0.37, 0.77),
            selected_text: (1.0, 1.0, 1.0),
            divider: (0.80, 0.81, 0.84),
            footer: (0.36, 0.38, 0.42),
        },
        CandidateTheme::Dark => Palette {
            background: (0.15, 0.16, 0.19),
            border: (0.31, 0.33, 0.38),
            input: (0.21, 0.23, 0.27),
            text: (0.95, 0.96, 0.98),
            selected: (0.38, 0.55, 0.88),
            selected_text: (0.04, 0.06, 0.10),
            divider: (0.34, 0.36, 0.41),
            footer: (0.75, 0.78, 0.84),
        },
    }
}

fn set_rgb(cr: &cairo::Context, (red, green, blue): Rgb) {
    cr.set_source_rgb(red, green, blue);
}

struct PanelFont {
    // Drop the Cairo face before the FreeType library it uses.
    face: cairo::FontFace,
    _library: cairo::freetype::Library,
}

thread_local! {
    static PANEL_FONT: OnceCell<Result<PanelFont, String>> = const { OnceCell::new() };
}

fn panel_font() -> Result<cairo::FontFace, String> {
    PANEL_FONT.with(|cell| {
        cell.get_or_init(|| {
            let library = cairo::freetype::Library::init().map_err(|e| e.to_string())?;
            // Index 2 is Simplified Chinese in the bundled Noto CJK collection.
            let face = library
                .new_memory_face(
                    include_bytes!("../../../assets/fonts/NotoSansCJK-Regular.ttc").to_vec(),
                    2,
                )
                .map_err(|e| e.to_string())?;
            let face = cairo::FontFace::create_from_ft(&face).map_err(|e| e.to_string())?;
            Ok(PanelFont {
                face,
                _library: library,
            })
        })
        .as_ref()
        .map(|font| font.face.clone())
        .map_err(Clone::clone)
    })
}

pub struct Panel<'a> {
    pub engine: &'a str,
    pub input: &'a str,
    pub candidates: &'a [String],
    pub page_index: usize,
    pub selected_slot: usize,
    pub page_count: usize,
    pub vertical_candidates: bool,
    pub appearance: CandidateAppearance,
}

pub fn appearance(theme: &str, font_size: u8) -> CandidateAppearance {
    CandidateAppearance {
        theme: if theme == "dark" {
            CandidateTheme::Dark
        } else {
            CandidateTheme::Light
        },
        font_size: if matches!(font_size, 16 | 18 | 20 | 22) {
            font_size
        } else {
            18
        },
    }
}

pub struct Image {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    /// Cairo ARGB32 premultiplied pixels, suitable for Wayland ARGB8888 SHM.
    pub pixels: Vec<u8>,
    /// Candidate hit regions in rendered pixel coordinates, in display order.
    pub candidate_regions: Vec<CandidateRegion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CandidateRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl CandidateRegion {
    pub fn contains_logical(self, x: f64, y: f64, scale: i32) -> bool {
        if !x.is_finite() || !y.is_finite() || scale <= 0 {
            return false;
        }
        let px = x * f64::from(scale);
        let py = y * f64::from(scale);
        px >= f64::from(self.x)
            && px < f64::from(self.x + self.width)
            && py >= f64::from(self.y)
            && py < f64::from(self.y + self.height)
    }
}

impl Image {
    /// Returns the displayed slot at a frontend-local logical position.
    pub fn candidate_at(&self, x: f64, y: f64, scale: i32) -> Option<usize> {
        self.candidate_regions
            .iter()
            .position(|region| region.contains_logical(x, y, scale))
    }
}

const MAX_WIDTH: i32 = 720;
const MAX_COLUMN_WIDTH: f64 = 224.0;

/// Conservative vertical row budget for a compositor-owned native popup.
/// The input field is often near the output midpoint, and this protocol does
/// not give the input method the popup's global position.
pub fn vertical_rows_for_output(logical_height: i32, font_size: u8) -> usize {
    let available = (logical_height / 2 - 30).max(1) as f64;
    let factor = f64::from(font_size.clamp(16, 22)) / 18.0;
    ((available / factor - 70.0) / 28.0).floor().max(1.0) as usize
}

fn footer_label(panel: &Panel<'_>, candidate_count: usize) -> String {
    let engine_name = source_name(panel.engine);
    let page_keys = if panel.vertical_candidates {
        "←→"
    } else {
        "↑↓"
    };
    format!(
        "{engine_name} · {}/{} · 1–{candidate_count}  {page_keys}",
        panel.page_index + 1,
        panel.page_count,
    )
}

fn source_name(engine: &str) -> &str {
    match engine {
        "pinyin" => "拼音",
        "aosp-pinyin" => "AOSP 拼音",
        "wubi" => "五笔 86",
        "direct" => "ABC",
        other => other,
    }
}

/// Small, non-interactive source-change notice for a caret-owned popup.
pub fn render_source_notice(
    engine: &str,
    appearance: CandidateAppearance,
    scale: i32,
) -> Result<Image, String> {
    let scale = scale.clamp(1, 8);
    let factor = f64::from(appearance.font_size.clamp(16, 22)) / 18.0;
    let palette = palette(appearance.theme);
    let width = (170.0 * factor).ceil() as i32 * scale;
    let height = (42.0 * factor).ceil() as i32 * scale;
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)
        .map_err(|e| e.to_string())?;
    {
        let cr = cairo::Context::new(&surface).map_err(|e| e.to_string())?;
        cr.scale(scale as f64 * factor, scale as f64 * factor);
        cr.set_operator(cairo::Operator::Clear);
        cr.paint().map_err(|e| e.to_string())?;
        cr.set_operator(cairo::Operator::Over);
        rounded_rect(&cr, 1.0, 1.0, 168.0, 40.0, 10.0);
        set_rgb(&cr, palette.background);
        cr.fill_preserve().map_err(|e| e.to_string())?;
        set_rgb(&cr, palette.border);
        cr.set_line_width(1.0);
        cr.stroke().map_err(|e| e.to_string())?;
        cr.set_font_face(&panel_font()?);
        cr.set_font_size(18.0);
        set_rgb(&cr, palette.text);
        cr.move_to(12.0, 27.0);
        let label = fit_text(&cr, source_name(engine), 145.0)?;
        cr.show_text(&label).map_err(|e| e.to_string())?;
    }
    surface.flush();
    let stride = surface.stride();
    let pixels = surface.data().map_err(|e| e.to_string())?.to_vec();
    Ok(Image {
        width,
        height,
        stride,
        pixels,
        candidate_regions: Vec::new(),
    })
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, width: f64, height: f64, radius: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    cr.new_sub_path();
    cr.arc(x + width - radius, y + radius, radius, -FRAC_PI_2, 0.0);
    cr.arc(
        x + width - radius,
        y + height - radius,
        radius,
        0.0,
        FRAC_PI_2,
    );
    cr.arc(x + radius, y + height - radius, radius, FRAC_PI_2, PI);
    cr.arc(x + radius, y + radius, radius, PI, 3.0 * FRAC_PI_2);
    cr.close_path();
}

fn fit_text(cr: &cairo::Context, text: &str, available: f64) -> Result<String, String> {
    if cr
        .text_extents(text)
        .map_err(|e| e.to_string())?
        .x_advance()
        <= available
    {
        return Ok(text.to_owned());
    }
    let mut shortened = text.to_owned();
    while !shortened.is_empty() {
        shortened.pop();
        let display = format!("{shortened}…");
        if cr
            .text_extents(&display)
            .map_err(|e| e.to_string())?
            .x_advance()
            <= available
        {
            return Ok(display);
        }
    }
    Ok(String::new())
}

pub fn render(panel: &Panel<'_>, scale: i32) -> Result<Option<Image>, String> {
    let candidates = &panel.candidates[..panel.candidates.len().min(9)];
    if candidates.is_empty() {
        return Ok(None);
    }
    let scale = scale.clamp(1, 8);
    let factor = f64::from(panel.appearance.font_size.clamp(16, 22)) / 18.0;
    let palette = palette(panel.appearance.theme);
    let rows = if panel.vertical_candidates {
        candidates.len() as i32
    } else {
        1
    };
    let height = 56 + 28 * rows;
    // Measure in logical pixels before allocating the buffer. A fixed 100 px
    // column causes longer dictionary entries to draw over the next choice.
    let measuring =
        cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1).map_err(|e| e.to_string())?;
    let measure = cairo::Context::new(&measuring).map_err(|e| e.to_string())?;
    let font = panel_font()?;
    measure.set_font_face(&font);
    measure.set_font_size(18.0);
    let mut columns = if panel.vertical_candidates {
        vec![100.0_f64]
    } else {
        vec![52.0_f64; candidates.len()]
    };
    for (index, candidate) in candidates.iter().enumerate() {
        let label = format!("{}. {}", index + 1, candidate);
        let advance = measure
            .text_extents(&label)
            .map_err(|e| e.to_string())?
            .x_advance();
        let column = &mut columns[if panel.vertical_candidates { 0 } else { index }];
        *column = column.max((advance + 12.0).min(MAX_COLUMN_WIDTH));
    }
    let total_columns: f64 = columns.iter().sum();
    if !panel.vertical_candidates && total_columns > f64::from(MAX_WIDTH - 20) {
        let limit = f64::from(MAX_WIDTH - 20) / candidates.len() as f64;
        columns.fill(limit);
    }
    let footer = footer_label(panel, candidates.len());
    let candidate_width = (20.0 + columns.iter().sum::<f64>()).ceil() as i32;
    let input_width = (28.0
        + measure
            .text_extents(panel.input)
            .map_err(|e| e.to_string())?
            .x_advance())
    .ceil() as i32;
    measure.set_font_size(12.0);
    let footer_width = (24.0
        + measure
            .text_extents(&footer)
            .map_err(|e| e.to_string())?
            .x_advance())
    .ceil() as i32;
    let logical_width = 280
        .max(candidate_width)
        .max(input_width)
        .max(footer_width)
        .min(MAX_WIDTH);
    let width = (f64::from(logical_width) * factor).ceil() as i32 * scale;
    let output_height = (f64::from(height) * factor).ceil() as i32 * scale;
    let mut candidate_regions = Vec::with_capacity(candidates.len());
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, output_height)
        .map_err(|e| e.to_string())?;
    {
        let cr = cairo::Context::new(&surface).map_err(|e| e.to_string())?;
        cr.scale(scale as f64 * factor, scale as f64 * factor);
        cr.set_operator(cairo::Operator::Clear);
        cr.paint().map_err(|e| e.to_string())?;
        cr.set_operator(cairo::Operator::Over);
        rounded_rect(
            &cr,
            1.0,
            1.0,
            f64::from(logical_width - 2),
            f64::from(height - 2),
            10.0,
        );
        set_rgb(&cr, palette.background);
        cr.fill_preserve().map_err(|e| e.to_string())?;
        set_rgb(&cr, palette.border);
        cr.set_line_width(1.0);
        cr.stroke().map_err(|e| e.to_string())?;
        cr.set_font_face(&font);
        cr.set_font_size(18.0);
        rounded_rect(&cr, 7.0, 5.0, f64::from(logical_width - 14), 25.0, 6.0);
        set_rgb(&cr, palette.input);
        cr.fill().map_err(|e| e.to_string())?;
        set_rgb(&cr, palette.text);
        cr.move_to(14.0, 25.0);
        let display_input = fit_text(&cr, panel.input, f64::from(logical_width - 28))?;
        cr.show_text(&display_input).map_err(|e| e.to_string())?;
        let mut position = 12.0;
        for (index, candidate) in candidates.iter().enumerate() {
            let column = if panel.vertical_candidates { 0 } else { index };
            let row = if panel.vertical_candidates {
                index as f64
            } else {
                0.0
            };
            let baseline = 49.0 + 28.0 * row;
            let hit_scale = factor * f64::from(scale);
            candidate_regions.push(CandidateRegion {
                x: ((position - 4.0) * hit_scale).floor() as i32,
                y: ((baseline - 20.0) * hit_scale).floor() as i32,
                width: (columns[column] * hit_scale).ceil() as i32,
                height: (28.0 * hit_scale).ceil() as i32,
            });
            if index == panel.selected_slot {
                set_rgb(&cr, palette.selected);
                rounded_rect(
                    &cr,
                    position - 4.0,
                    baseline - 19.0,
                    columns[column] - 4.0,
                    25.0,
                    5.0,
                );
                cr.fill().map_err(|e| e.to_string())?;
                set_rgb(&cr, palette.selected_text);
            } else {
                set_rgb(&cr, palette.text);
            }
            cr.move_to(position, baseline);
            let label = fit_text(
                &cr,
                &format!("{}. {}", index + 1, candidate),
                columns[column] - 12.0,
            )?;
            cr.show_text(&label).map_err(|e| e.to_string())?;
            if !panel.vertical_candidates {
                position += columns[column];
            }
        }
        set_rgb(&cr, palette.divider);
        cr.move_to(8.0, 28.0 + 28.0 * rows as f64);
        cr.line_to(f64::from(logical_width - 8), 28.0 + 28.0 * rows as f64);
        cr.stroke().map_err(|e| e.to_string())?;
        cr.set_font_size(12.0);
        set_rgb(&cr, palette.footer);
        cr.move_to(12.0, 46.0 + 28.0 * rows as f64);
        let display_footer = fit_text(&cr, &footer, f64::from(logical_width - 24))?;
        cr.show_text(&display_footer).map_err(|e| e.to_string())?;
    }
    surface.flush();
    let stride = surface.stride();
    let pixels = surface.data().map_err(|e| e.to_string())?.to_vec();
    Ok(Some(Image {
        width,
        height: output_height,
        stride,
        pixels,
        candidate_regions,
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn output_height_limits_native_vertical_rows() {
        assert_eq!(super::vertical_rows_for_output(720, 20), 8);
        assert_eq!(super::vertical_rows_for_output(360, 20), 2);
    }

    use super::*;

    fn relative_luminance((r, g, b): Rgb) -> f64 {
        let linear = |value: f64| {
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    fn contrast_ratio(foreground: Rgb, background: Rgb) -> f64 {
        let foreground = relative_luminance(foreground);
        let background = relative_luminance(background);
        let light = foreground.max(background);
        let dark = foreground.min(background);
        (light + 0.05) / (dark + 0.05)
    }

    #[test]
    fn both_themes_keep_all_candidate_text_legible() {
        for theme in [CandidateTheme::Light, CandidateTheme::Dark] {
            let colors = palette(theme);
            for (foreground, background) in [
                (colors.text, colors.background),
                (colors.text, colors.input),
                (colors.selected_text, colors.selected),
                (colors.footer, colors.background),
            ] {
                assert!(
                    contrast_ratio(foreground, background) >= 5.5,
                    "{theme:?} text contrast fell below the panel's 5.5:1 floor"
                );
            }
        }
    }

    #[test]
    fn renders_visible_composition_and_scales_for_wayland() {
        let candidates = vec!["是".to_owned(), "时".to_owned()];
        let panel = Panel {
            engine: "pinyin",
            input: "shi",
            candidates: &candidates,
            page_index: 0,
            selected_slot: 0,
            page_count: 1,
            vertical_candidates: false,
            appearance: CandidateAppearance::default(),
        };
        let image = render(&panel, 2).unwrap().unwrap();
        assert_eq!((image.width, image.height), (560, 168));
        assert_eq!(image.pixels.len(), (image.stride * image.height) as usize);
        assert_eq!(image.pixels[3], 0, "panel corner must be transparent");
        assert!(image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel != &[255; 4]));
        let empty = Panel {
            candidates: &[],
            ..panel
        };
        assert!(render(&empty, 1).unwrap().is_none());
    }

    #[test]
    fn long_candidates_expand_columns_without_unbounded_popup_width() {
        let long_candidate = "输入法候选词示例很长很长".repeat(8);
        let candidates = vec![
            long_candidate.clone(),
            "短词".to_owned(),
            "another long candidate phrase".to_owned(),
        ];
        let panel = Panel {
            engine: "pinyin",
            input: "shurufa",
            candidates: &candidates,
            page_index: 0,
            selected_slot: 0,
            page_count: 1,
            vertical_candidates: false,
            appearance: CandidateAppearance::default(),
        };
        let image = render(&panel, 1).unwrap().unwrap();
        assert!(image.width > 320);
        assert!(image.width <= MAX_WIDTH);
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1).unwrap();
        let cr = cairo::Context::new(&surface).unwrap();
        cr.select_font_face(
            "Noto Sans CJK SC",
            cairo::FontSlant::Normal,
            cairo::FontWeight::Normal,
        );
        cr.set_font_size(18.0);
        let label = fit_text(
            &cr,
            &format!("1. {long_candidate}"),
            MAX_COLUMN_WIDTH - 12.0,
        )
        .unwrap();
        assert!(label.ends_with('…'));
        assert!(cr.text_extents(&label).unwrap().x_advance() <= MAX_COLUMN_WIDTH - 12.0);
    }

    #[test]
    fn orientation_changes_candidate_window_geometry() {
        let candidates = (1..=9).map(|n| format!("候选{n}")).collect::<Vec<_>>();
        let mut panel = Panel {
            engine: "pinyin",
            input: "houxuan",
            candidates: &candidates,
            page_index: 0,
            selected_slot: 0,
            page_count: 2,
            vertical_candidates: false,
            appearance: CandidateAppearance::default(),
        };
        let horizontal = render(&panel, 1).unwrap().unwrap();
        panel.vertical_candidates = true;
        let vertical = render(&panel, 1).unwrap().unwrap();
        assert!(horizontal.width > vertical.width);
        assert!(horizontal.height < vertical.height);
    }

    #[test]
    fn rendered_candidate_regions_match_pointer_positions() {
        let candidates = vec!["是".to_owned(), "输入法候选词".to_owned(), "时".to_owned()];
        let mut panel = Panel {
            engine: "pinyin",
            input: "shi",
            candidates: &candidates,
            page_index: 0,
            selected_slot: 0,
            page_count: 1,
            vertical_candidates: false,
            appearance: CandidateAppearance::default(),
        };
        for vertical in [false, true] {
            panel.vertical_candidates = vertical;
            panel.appearance.font_size = if vertical { 22 } else { 16 };
            let image = render(&panel, 2).unwrap().unwrap();
            assert_eq!(image.candidate_regions.len(), candidates.len());
            for (slot, region) in image.candidate_regions.iter().enumerate() {
                let x = f64::from(region.x + region.width / 2) / 2.0;
                let y = f64::from(region.y + region.height / 2) / 2.0;
                assert_eq!(image.candidate_at(x, y, 2), Some(slot));
            }
            assert_eq!(image.candidate_at(15.0, 20.0, 2), None);
            assert_eq!(image.candidate_at(15.0, f64::from(image.height), 2), None);
        }
    }

    #[test]
    fn footer_names_the_source_and_the_layouts_page_keys() {
        let candidates = vec!["是".to_owned(), "时".to_owned()];
        let mut panel = Panel {
            engine: "aosp-pinyin",
            input: "shi",
            candidates: &candidates,
            page_index: 0,
            selected_slot: 0,
            page_count: 2,
            vertical_candidates: false,
            appearance: CandidateAppearance::default(),
        };
        assert_eq!(footer_label(&panel, 2), "AOSP 拼音 · 1/2 · 1–2  ↑↓");
        panel.vertical_candidates = true;
        panel.engine = "wubi";
        assert_eq!(footer_label(&panel, 2), "五笔 86 · 1/2 · 1–2  ←→");
    }

    #[test]
    fn source_notice_is_compact_and_has_no_candidate_hit_regions() {
        let image = render_source_notice("aosp-pinyin", CandidateAppearance::default(), 2)
            .expect("source notice");
        assert_eq!((image.width, image.height), (340, 84));
        assert!(image.candidate_regions.is_empty());
        assert_eq!(image.pixels.len(), (image.stride * image.height) as usize);
    }

    #[test]
    fn built_in_theme_and_font_size_change_the_rendered_pixels() {
        let candidates = vec!["是".to_owned(), "时".to_owned()];
        let mut panel = Panel {
            engine: "pinyin",
            input: "shi",
            candidates: &candidates,
            page_index: 0,
            selected_slot: 0,
            page_count: 1,
            vertical_candidates: false,
            appearance: CandidateAppearance::default(),
        };
        let light = render(&panel, 1).unwrap().unwrap();
        panel.appearance.theme = CandidateTheme::Dark;
        let dark = render(&panel, 1).unwrap().unwrap();
        assert_eq!((light.width, light.height), (dark.width, dark.height));
        assert_ne!(light.pixels, dark.pixels);
        panel.appearance.font_size = 22;
        let large = render(&panel, 1).unwrap().unwrap();
        assert!(large.width > dark.width);
        assert!(large.height > dark.height);
    }

    #[test]
    fn highlight_follows_selected_candidate_slot() {
        let candidates = vec!["是".to_owned(), "时".to_owned()];
        let mut panel = Panel {
            engine: "pinyin",
            input: "shi",
            candidates: &candidates,
            page_index: 0,
            selected_slot: 0,
            page_count: 1,
            vertical_candidates: false,
            appearance: CandidateAppearance::default(),
        };
        let first = render(&panel, 1).unwrap().unwrap();
        panel.selected_slot = 1;
        let second = render(&panel, 1).unwrap().unwrap();
        assert_eq!((first.width, first.height), (second.width, second.height));
        assert_ne!(first.pixels, second.pixels);
    }
}
