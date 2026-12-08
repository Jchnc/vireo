//! Positions inside a ligature.
//!
//! A font whose ligatures are made of one glyph for several characters has no glyph to say where
//! the second character of `=>` starts. The text system answers for such a place with the glyph
//! after the ligature, so a caret between the two characters would be drawn after both, and a
//! click on the left half of the `>` would put it there too. Here a cluster, the characters one
//! glyph stands for, is divided evenly among them, which is what a font that keeps its cells does
//! as well when it shapes each character with a glyph of its own.

use vireo_ui::gpui::{Pixels, ShapedLine, px};

/// Where byte `index` of `line` starts, from the start of the line.
pub(crate) fn x_for_index(line: &ShapedLine, index: usize) -> Pixels {
    let mut cluster: Option<(usize, Pixels)> = None;
    for glyph in line.runs.iter().flat_map(|run| &run.glyphs) {
        if glyph.index < index {
            if cluster.is_none_or(|(start, _)| glyph.index > start) {
                cluster = Some((glyph.index, glyph.position.x));
            }
            continue;
        }
        return match cluster {
            Some(from) if glyph.index > index => {
                inside(line, from, (glyph.index, glyph.position.x), index)
            }
            _ => glyph.position.x,
        };
    }
    match cluster {
        Some(from) if index < line.len() => inside(line, from, (line.len(), line.width()), index),
        _ => line.width(),
    }
}

/// The byte of `line` nearest to horizontal position `x`: the start of a character, which in a
/// ligature is one of the characters it is made of. At or past the start of the last glyph of a
/// line of single characters, the end of the line, as the text system says.
pub(crate) fn closest_index_for_x(line: &ShapedLine, x: Pixels) -> usize {
    let mut before = (0, px(0.0));
    for glyph in line.runs.iter().flat_map(|run| &run.glyphs) {
        let here = (glyph.index, glyph.position.x);
        if here.1 >= x {
            return nearest(line, before, here, x);
        }
        before = here;
    }
    let end = (line.len(), line.width());
    if characters(line, before.0, end.0) > 1 {
        nearest(line, before, end, x)
    } else if line.len() == 1 && x <= line.width() / 2.0 {
        0
    } else {
        line.len()
    }
}

/// The byte nearest to `x` between the clusters that start at `from` and `to`, each given as its
/// byte and its position.
fn nearest(line: &ShapedLine, from: (usize, Pixels), to: (usize, Pixels), x: Pixels) -> usize {
    let count = characters(line, from.0, to.0);
    let span = to.1 - from.1;
    if count == 0 || span <= px(0.0) {
        return to.0;
    }
    // The middle of a character belongs to the one before it, as in the text system.
    let characters_before = (0..count)
        .take_while(|before| x > from.1 + span * ((count_f32(*before) + 0.5) / count_f32(count)))
        .count();
    byte_after(line, from.0, characters_before)
}

/// Where byte `index` is inside the cluster from `from` to `to`.
fn inside(line: &ShapedLine, from: (usize, Pixels), to: (usize, Pixels), index: usize) -> Pixels {
    let count = characters(line, from.0, to.0);
    let before = line
        .text
        .get(from.0..index)
        .map_or(0, |text| text.chars().count());
    if count == 0 {
        return to.1;
    }
    from.1 + (to.1 - from.1) * (count_f32(before.min(count)) / count_f32(count))
}

/// How many characters of `line` lie between bytes `from` and `to`.
fn characters(line: &ShapedLine, from: usize, to: usize) -> usize {
    line.text
        .get(from..to)
        .map_or(0, |text| text.chars().count())
}

/// The byte `count` characters after byte `from`.
fn byte_after(line: &ShapedLine, from: usize, count: usize) -> usize {
    line.text.get(from..).map_or(from, |text| {
        from + text
            .char_indices()
            .nth(count)
            .map_or(text.len(), |(offset, _)| offset)
    })
}

/// A count of characters as a fraction's operand.
#[expect(clippy::cast_precision_loss, reason = "a few characters")]
fn count_f32(count: usize) -> f32 {
    count as f32
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use vireo_ui::gpui::{FontId, GlyphId, LineLayout, ShapedGlyph, ShapedRun, point};

    use super::*;

    /// A line of cells `cell` wide whose text is `text` and whose glyphs start at the bytes
    /// `starts`; a cluster that is several characters long is one glyph.
    fn shaped(text: &str, starts: &[usize], cell: f32) -> ShapedLine {
        let at: Vec<(usize, usize)> = text
            .char_indices()
            .enumerate()
            .map(|(column, (byte, _))| (byte, column))
            .collect();
        let glyphs = starts
            .iter()
            .map(|start| {
                let column = at
                    .iter()
                    .find(|(byte, _)| byte == start)
                    .map_or(0, |(_, column)| *column);
                ShapedGlyph {
                    id: GlyphId(0),
                    position: point(px(cell * count_f32(column)), px(0.0)),
                    index: *start,
                    is_emoji: false,
                }
            })
            .collect();
        let mut line = ShapedLine::default();
        let layout: &mut Arc<LineLayout> = &mut line;
        *layout = Arc::new(LineLayout {
            font_size: px(14.0),
            width: px(cell * count_f32(text.chars().count())),
            ascent: px(11.0),
            descent: px(3.0),
            runs: vec![ShapedRun {
                font_id: FontId(0),
                glyphs,
            }],
            len: text.len(),
        });
        line.text = text.to_owned().into();
        line
    }

    fn xs(line: &ShapedLine) -> Vec<f32> {
        (0..=line.text.len())
            .filter(|index| line.text.is_char_boundary(*index))
            .map(|index| x_for_index(line, index).as_f32())
            .collect()
    }

    #[test]
    fn a_font_that_keeps_its_cells_is_placed_as_the_text_system_places_it() {
        let line = shaped("a => b", &[0, 1, 2, 3, 4, 5], 10.0);
        assert_eq!(xs(&line), [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0]);
        for index in 0..=line.len() {
            assert_eq!(x_for_index(&line, index), line.x_for_index(index));
        }
    }

    #[test]
    fn a_ligature_is_divided_among_its_characters() {
        // `!==` is one glyph, and so is `=>`.
        let line = shaped("a !== b => c", &[0, 1, 2, 5, 6, 7, 9, 10, 11], 10.0);
        let positions = xs(&line);
        assert_eq!(positions[2], 20.0);
        assert!((positions[3] - 30.0).abs() < 0.001);
        assert!((positions[4] - 40.0).abs() < 0.001);
        assert_eq!(positions[5], 50.0);
        assert_eq!(positions[9], 90.0);
        assert!((positions[10] - 100.0).abs() < 0.001);
    }

    #[test]
    fn a_ligature_at_the_end_of_the_line_reaches_its_width() {
        let line = shaped("x =>", &[0, 1, 2], 10.0);
        let positions = xs(&line);
        assert!((positions[3] - 30.0).abs() < 0.001);
        assert_eq!(positions[4], 40.0);
    }

    #[test]
    fn a_click_inside_a_ligature_lands_between_its_characters() {
        // The `!==` is the third to the fifth cell, and the cells are 10 wide.
        let line = shaped("a !== b", &[0, 1, 2, 5, 6], 10.0);
        let at = |x: f32| closest_index_for_x(&line, px(x));
        assert_eq!(at(1.0), 0);
        assert_eq!(at(24.0), 2);
        assert_eq!(at(26.0), 3);
        assert_eq!(at(34.0), 3);
        assert_eq!(at(36.0), 4);
        assert_eq!(at(44.0), 4);
        assert_eq!(at(46.0), 5);
        assert_eq!(at(56.0), 6);
    }

    #[test]
    fn a_click_past_a_line_of_single_characters_is_the_end_as_before() {
        let line = shaped("abc", &[0, 1, 2], 10.0);
        for x in [0.0, 4.0, 6.0, 14.0, 16.0, 24.0, 26.0, 99.0] {
            assert_eq!(
                closest_index_for_x(&line, px(x)),
                line.closest_index_for_x(px(x)),
                "{x}"
            );
        }
    }

    #[test]
    fn a_click_inside_a_ligature_at_the_end_of_a_line_lands_between_its_characters() {
        let line = shaped("a=>", &[0, 1], 10.0);
        let at = |x: f32| closest_index_for_x(&line, px(x));
        assert_eq!(at(16.0), 2);
        assert_eq!(at(26.0), 3);
    }

    #[test]
    fn multibyte_characters_are_counted_as_one() {
        // The `=>` between the two letters is one glyph, from the second cell to the fourth.
        let line = shaped("é=>é", &[0, 2, 4], 10.0);
        assert_eq!(xs(&line), [0.0, 10.0, 20.0, 30.0, 40.0]);
        assert_eq!(closest_index_for_x(&line, px(16.0)), 3);
    }
}
