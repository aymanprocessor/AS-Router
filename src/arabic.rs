//! Draws Arabic text correctly. Taken from AS OCR Tools.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use eframe::egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, pos2};
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};

const FONT_FAMILY: &str = "arabic";
/// The usual height of a line, for a font size of 1.
const LINE_SPACING: f32 = 1.55;

/// One line on screen: its pieces from left to right.
type Line = Vec<String>;

/// Reads a font from the Windows fonts folder.
pub fn load_font(file: &str) -> Result<Vec<u8>> {
    let path = font_path(file)?;
    std::fs::read(&path).with_context(|| {
        format!(
            "could not read a font, needed to show Arabic, from {}",
            path.display()
        )
    })
}

pub fn font_path(file: &str) -> Result<PathBuf> {
    let windows = std::env::var_os("WINDIR").context("WINDIR is not set")?;
    Ok(PathBuf::from(windows).join("Fonts").join(file))
}

/// Registers the font from `load_font()`, which `layout()` needs.
pub fn add_font(fonts: &mut FontDefinitions, font: Vec<u8>) {
    let name = FONT_FAMILY;
    fonts
        .font_data
        .insert(name.to_owned(), Arc::new(FontData::from_owned(font)));
    // The default fonts follow, for symbols that the Arabic font does not have.
    let mut family = vec![name.to_owned()];
    family.extend(fonts.families[&FontFamily::Proportional].clone());
    fonts.families.insert(FontFamily::Name(name.into()), family);
}

/// Text that is ready to be drawn.
pub struct Paragraph {
    lines: Vec<Line>,
    font: FontId,
    line_height: f32,
}

/// Splits `text` into lines that fit in `width`.
pub fn layout(painter: &Painter, text: &str, size: f32, width: f32) -> Paragraph {
    let font = FontId::new(size, FontFamily::Name(FONT_FAMILY.into()));
    let measure = |piece: &str| {
        painter
            .layout_no_wrap(piece.to_owned(), font.clone(), Color32::BLACK)
            .rect
            .size()
    };
    Paragraph {
        lines: lines(text, width, |piece| measure(piece).x),
        // Some fonts, such as Traditional Arabic, need more than the usual space.
        line_height: measure("ا").y.max(size * LINE_SPACING).round(),
        font,
    }
}

impl Paragraph {
    /// The width of the longest line.
    pub fn width(&self, painter: &Painter) -> f32 {
        let measure = |piece: &String| {
            painter
                .layout_no_wrap(piece.clone(), self.font.clone(), Color32::BLACK)
                .rect
                .width()
        };
        let lines = self.lines.iter();
        lines
            .map(|line| line.iter().map(measure).sum())
            .fold(0.0, f32::max)
    }

    pub fn height(&self) -> f32 {
        self.lines.len() as f32 * self.line_height
    }

    /// Draws the lines that are visible, aligned to the right.
    pub fn draw(&self, painter: &Painter, right_top: Pos2, color: Color32) {
        let visible = painter.clip_rect().y_range();
        for (index, line) in self.lines.iter().enumerate() {
            let top = right_top.y + index as f32 * self.line_height;
            if top > visible.max || top + self.line_height < visible.min {
                continue;
            }
            let mut x = right_top.x;
            for piece in line.iter().rev() {
                let galley = painter.layout_no_wrap(piece.clone(), self.font.clone(), color);
                x -= galley.rect.width();
                painter.galley(pos2(x, top), galley, color);
            }
        }
    }
}

/// egui draws each piece correctly but cannot order the pieces of a right-to-left line, so this
/// wraps in reading order and then orders the pieces of every line.
fn lines(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> Vec<Line> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let bidi = BidiInfo::new(paragraph, Some(Level::rtl()));
        for range in wrap(paragraph, width, &measure) {
            // An empty paragraph is a blank line.
            let Some(info) = bidi.paragraphs.first().filter(|_| !range.is_empty()) else {
                lines.push(Line::new());
                continue;
            };
            let (levels, runs) = bidi.visual_runs(info, range);
            lines.push(
                runs.into_iter()
                    .map(|run| piece(&paragraph[run.clone()], levels[run.start]))
                    .collect(),
            );
        }
    }
    lines
}

/// The byte range of each line of `paragraph`, without the space at which it was wrapped.
fn wrap(paragraph: &str, width: f32, measure: impl Fn(&str) -> f32) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut line = 0..0;
    let mut word_start = 0;
    for word in paragraph.split(' ') {
        let word_end = word_start + word.len();
        if measure(&paragraph[line.start..word_end]) > width {
            if !line.is_empty() {
                lines.push(line.clone());
            }
            line.start = word_start;
            // A word wider than a line, such as a web address, is cut.
            for (index, letter) in word.char_indices() {
                let start = word_start + index;
                let end = start + letter.len_utf8();
                if start > line.start && measure(&paragraph[line.start..end]) > width {
                    lines.push(line.start..start);
                    line.start = start;
                }
            }
        }
        line.end = word_end;
        word_start = word_end + 1;
    }
    lines.push(line);
    lines
}

/// egui guesses the direction of a piece from its letters. A right-to-left piece without Arabic
/// letters, such as ") (", would be drawn left to right, so it is reversed here.
fn piece(text: &str, level: Level) -> String {
    let is_arabic = |letter| matches!(bidi_class(letter), BidiClass::AL | BidiClass::R);
    if level.is_ltr() || text.chars().any(is_arabic) {
        return text.to_owned();
    }
    text.chars().rev().map(mirror).collect()
}

fn mirror(letter: char) -> char {
    match letter {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lays out with letters that are all 1 wide.
    fn lines_of(text: &str, width: usize) -> Vec<Line> {
        lines(text, width as f32, |piece| piece.chars().count() as f32)
    }

    #[test]
    fn plain_arabic_is_one_piece() {
        assert_eq!(lines_of("مرحبا بك", 50), [["مرحبا بك"]]);
    }

    #[test]
    fn number_keeps_its_digits_in_order() {
        assert_eq!(lines_of("منذ 30 دقيقة", 50), [[" دقيقة", "30", "منذ "]]);
    }

    #[test]
    fn english_words_keep_their_order() {
        assert_eq!(
            lines_of("افتح Visual Studio الآن", 50),
            [[" الآن", "Visual Studio", "افتح "]]
        );
    }

    #[test]
    fn parentheses_with_arabic_are_left_to_egui() {
        assert_eq!(
            lines_of("جهاز Xbox (بقي 15) هنا", 50),
            [[") هنا", "15", " (بقي ", "Xbox", "جهاز "]]
        );
    }

    #[test]
    fn parentheses_without_arabic_are_mirrored() {
        // Read from the right: the number in parentheses, then the word.
        assert_eq!(
            lines_of("(2026) Settings", 50),
            [["Settings", " (", "2026", ")"]]
        );
    }

    #[test]
    fn wrapped_paragraph_starts_with_its_first_words() {
        assert_eq!(
            lines_of("كلمة أولى ثم Settings ورقم 2026 وأخيرة", 14),
            [
                vec!["كلمة أولى ثم"],
                vec![" ورقم", "Settings"],
                vec![" وأخيرة", "2026"],
            ]
        );
    }

    #[test]
    fn line_breaks_and_blank_lines_are_kept() {
        assert_eq!(
            lines_of("ملف\n\nتحرير", 50),
            [vec!["ملف"], vec![], vec!["تحرير"]]
        );
    }

    #[test]
    fn long_word_is_cut() {
        assert_eq!(
            lines_of("انظر example.com/abc هنا", 8),
            [vec!["انظر"], vec!["example."], vec!["com/abc"], vec!["هنا"]]
        );
    }
}
