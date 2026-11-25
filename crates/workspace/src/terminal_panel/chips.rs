//! Where the strip of the shells' chips in the header comes to rest when there are more than fit.
//!
//! A strip scrolled by the pixel leaves the chip at its start cut through, which looks broken. The
//! strip rests only where a chip starts, so the one at the start is always whole; the end of the
//! strip gets the room it needs to rest on its last chip rather than on a cut one.

/// The extent of one chip along the strip, from where the strip's content starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Span {
    pub left: f32,
    pub right: f32,
}

/// Where the strip rests, and the room it asks after its last chip to rest there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rest {
    /// How far the strip is scrolled.
    pub offset: f32,
    /// Empty room after the last chip, so that the strip can end with a whole chip at its start.
    pub padding: f32,
}

/// Where a strip `viewport` wide that is scrolled to `offset` comes to rest, with `keep` the
/// chip that has to stay in view.
///
/// It rests at the start of the chip nearest to `offset`, and moves along only as far as `keep`
/// needs to show whole.
pub(super) fn rest(spans: &[Span], viewport: f32, offset: f32, keep: Option<usize>) -> Rest {
    let content = spans.last().map_or(0.0, |span| span.right);
    if content <= viewport {
        return Rest {
            offset: 0.0,
            padding: 0.0,
        };
    }
    // The strip ends at the first chip that, shown at the start, leaves no room unused beyond the
    // content: any later start would only scroll empty room into view.
    let last = spans
        .iter()
        .position(|span| span.left + viewport >= content)
        .unwrap_or(spans.len() - 1);
    let stops = &spans[..=last];
    let padding = (stops[last].left + viewport - content).max(0.0);
    let nearest = |from: f32| {
        stops
            .iter()
            .map(|span| span.left)
            .min_by(|a, b| (a - from).abs().total_cmp(&(b - from).abs()))
            .unwrap_or(0.0)
    };
    let mut offset = nearest(offset);
    if let Some(span) = keep.and_then(|index| spans.get(index)) {
        if span.right > offset + viewport {
            offset = stops
                .iter()
                .map(|stop| stop.left)
                .find(|left| left + viewport >= span.right)
                .unwrap_or(stops[last].left);
        }
        if span.left < offset {
            offset = stops
                .iter()
                .map(|stop| stop.left)
                .rev()
                .find(|left| *left <= span.left)
                .unwrap_or(0.0);
        }
    }
    Rest { offset, padding }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chips of the same width with a gap between, as the strip lays them out.
    fn chips(count: u16) -> Vec<Span> {
        (0..count)
            .map(|index| {
                let left = f32::from(index) * 104.0;
                Span {
                    left,
                    right: left + 100.0,
                }
            })
            .collect()
    }

    #[test]
    fn a_strip_that_fits_stays_at_its_start() {
        assert_eq!(
            rest(&chips(3), 400.0, 37.0, Some(2)),
            Rest {
                offset: 0.0,
                padding: 0.0
            }
        );
        assert_eq!(rest(&[], 100.0, 5.0, None).offset, 0.0);
    }

    #[test]
    fn the_strip_rests_where_a_chip_starts() {
        let spans = chips(8);
        assert_eq!(rest(&spans, 300.0, 30.0, None).offset, 0.0);
        assert_eq!(rest(&spans, 300.0, 70.0, None).offset, 104.0);
        assert_eq!(rest(&spans, 300.0, 230.0, None).offset, 208.0);
    }

    #[test]
    fn the_end_rests_on_a_whole_chip_with_room_after_it() {
        let spans = chips(5);
        // 5 chips take 516; a start at the 3rd chip (208) shows 300 of the last 308.
        let end = rest(&spans, 300.0, 9999.0, None);
        assert_eq!(end.offset, 312.0);
        assert_eq!(end.padding, 312.0 + 300.0 - 516.0);
        // The room is no more than one chip, and there is none to ask for when it ends flush.
        assert!(end.padding < 104.0);
    }

    #[test]
    fn the_chip_to_keep_is_shown_whole() {
        let spans = chips(8);
        // Resting at the start, the 4th chip (312..412) is cut at 300: scroll on to show it whole.
        assert_eq!(rest(&spans, 300.0, 0.0, Some(3)).offset, 208.0);
        // A chip before the start comes back into view by its own start.
        assert_eq!(rest(&spans, 300.0, 416.0, Some(1)).offset, 104.0);
        // One already whole does not move the strip.
        assert_eq!(rest(&spans, 300.0, 104.0, Some(2)).offset, 104.0);
    }
}
