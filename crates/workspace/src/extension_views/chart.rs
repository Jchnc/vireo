//! Charts of a view, drawn with paths and quads in the colors of the theme: lines, areas, bars and
//! sparks. There is no chart library behind them: a chart is a few lines of geometry.

#![expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a chart has a few thousand points at most, which pixels do not need more digits for"
)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use vireo_extensions::{Chart, ChartKind, Num, Series, Tone};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Bounds, Context, Hsla, IntoElement, ParentElement, PathBuilder, Pixels, Point,
    Styled, Window, canvas, div, fill, point, px, size,
};
use vireo_ui::zoom::zoomed;

use super::draw::tone_color;
use super::view::ExtensionView;

/// The width of the strip of labels beside the vertical axis, at a zoom of one.
const AXIS_WIDTH: f32 = 38.0;

/// How thick a line is, at a zoom of one.
const LINE: f32 = 1.75;

/// How much of its color the area under a line is tinted with.
const AREA_OPACITY: f32 = 0.14;

/// How much of the room of a bar's slot the bar fills.
const BAR_FILL: f32 = 0.62;

/// How many lines the grid has, the baseline included.
const GRID: usize = 4;

/// The least width of a label along the bottom, so that they are thinned out when they crowd.
const LABEL_WIDTH: f32 = 54.0;

/// How wide the charts were drawn, in pixels, by the id of the chart, so that their labels are
/// thinned out for the room they have.
pub(super) type ChartWidths = Rc<RefCell<HashMap<String, f32>>>;

/// The tones the series of a chart take in turn when the script does not choose.
const SEQUENCE: [Tone; 5] = [
    Tone::Accent,
    Tone::Info,
    Tone::Success,
    Tone::Warning,
    Tone::Error,
];

/// The color of series number `at`.
fn series_color(series: &Series, at: usize, cx: &App) -> Hsla {
    let tone = series.tone.unwrap_or(SEQUENCE[at % SEQUENCE.len()]);
    let theme = cx.theme();
    match tone {
        Tone::Muted => theme.muted_foreground,
        Tone::Accent => theme.primary,
        Tone::Info => theme.info,
        Tone::Success => theme.success,
        Tone::Warning => theme.warning,
        Tone::Error => theme.danger,
    }
}

/// The range the vertical axis shows: what the script set, or the data, which starts at zero for
/// bars and areas and for data that does not go below it.
fn range(chart: &Chart) -> (f64, f64) {
    let values = chart
        .series
        .iter()
        .flat_map(|series| series.values.iter().copied().map(Num::get));
    let (mut low, mut high) = values.fold((f64::MAX, f64::MIN), |(low, high), value| {
        (low.min(value), high.max(value))
    });
    if low > high {
        (low, high) = (0.0, 1.0);
    }
    let from_zero =
        matches!(chart.kind, ChartKind::Bar | ChartKind::Area) || low >= 0.0 && low < high * 0.5;
    if from_zero {
        low = low.min(0.0);
    } else {
        let pad = (high - low) * 0.08;
        low -= pad;
        high += pad;
    }
    let low = chart.min.map_or(low, Num::get);
    let mut high = chart.max.map_or(high, Num::get);
    if high <= low {
        high = low + 1.0;
    }
    if chart.min.is_none() && chart.max.is_none() {
        rounded(low, high)
    } else {
        (low, high)
    }
}

/// The step between grid lines that reads well and covers `raw`: 1, 2, 2.5 or 5 times a power
/// of ten.
fn round_step(raw: f64) -> f64 {
    let magnitude = 10_f64.powf(raw.log10().floor());
    let fraction = raw / magnitude;
    let nice = if fraction <= 1.0 {
        1.0
    } else if fraction <= 2.0 {
        2.0
    } else if fraction <= 2.5 {
        2.5
    } else if fraction <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * magnitude
}

/// `low` to `high` widened so that each line of the grid falls on a round number, as `0, 10,
/// 20, 30` rather than `0, 8.7, 17.3, 26`.
fn rounded(low: f64, high: f64) -> (f64, f64) {
    let intervals = (GRID - 1) as f64;
    let mut step = round_step((high - low) / intervals);
    for _ in 0..8 {
        let start = (low / step).floor() * step;
        let end = start + step * intervals;
        if end >= high - step * 1e-9 {
            return (start, end);
        }
        step = round_step(step * 1.001);
    }
    (low, high)
}

/// A number written short for an axis: `1.2k`, `3M`, `0.5`.
fn short(value: f64, unit: Option<&str>) -> String {
    let magnitude = value.abs();
    let text = if magnitude >= 1e6 {
        format!("{:.1}M", value / 1e6)
    } else if magnitude >= 1e4 {
        format!("{:.0}k", value / 1e3)
    } else if magnitude >= 1e3 {
        format!("{:.1}k", value / 1e3)
    } else if value.fract().abs() < 0.005 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    };
    let text = text.replace(".0", "");
    format!("{text}{}", unit.unwrap_or_default())
}

/// Where the point `at` of `count`, with `value`, lies in `bounds`.
fn place(
    bounds: Bounds<Pixels>,
    at: usize,
    count: usize,
    value: f64,
    (low, high): (f64, f64),
    centered: bool,
) -> Point<Pixels> {
    let across = if centered {
        (at as f32 + 0.5) / count as f32
    } else if count > 1 {
        at as f32 / (count - 1) as f32
    } else {
        0.5
    };
    let up = ((value - low) / (high - low)) as f32;
    point(
        bounds.origin.x + bounds.size.width * across,
        bounds.origin.y + bounds.size.height * (1.0 - up),
    )
}

/// Paints the series of `chart` into `bounds`.
fn paint(chart: &Chart, colors: &[Hsla], grid: Hsla, bounds: Bounds<Pixels>, window: &mut Window) {
    let range = range(chart);
    let count = chart
        .series
        .iter()
        .map(|series| series.values.len())
        .max()
        .unwrap_or(0);
    if count == 0 {
        return;
    }
    let bars = chart.kind == ChartKind::Bar;
    if chart.kind != ChartKind::Spark {
        let mut lines = PathBuilder::stroke(px(1.0));
        for line in 0..GRID {
            let y = bounds.origin.y + bounds.size.height * (line as f32 / (GRID - 1) as f32);
            lines.move_to(point(bounds.origin.x, y));
            lines.line_to(point(bounds.origin.x + bounds.size.width, y));
        }
        if let Ok(path) = lines.build() {
            window.paint_path(path, grid);
        }
    }
    let base = place(bounds, 0, 1, range.0.max(0.0_f64.min(range.1)), range, true).y;
    for (index, series) in chart.series.iter().enumerate() {
        let color = colors[index];
        if bars {
            let slot = bounds.size.width / count as f32;
            let each = slot * BAR_FILL / chart.series.len() as f32;
            let start = slot * (1.0 - BAR_FILL) / 2.0 + each * index as f32;
            for (at, value) in series.values.iter().enumerate() {
                let top = place(bounds, at, count, value.get(), range, true).y;
                let (y, height) = if top < base {
                    (top, base - top)
                } else {
                    (base, top - base)
                };
                let left = bounds.origin.x + slot * at as f32 + start;
                window.paint_quad(fill(
                    Bounds::new(point(left, y), size(each, height.max(px(1.0)))),
                    color,
                ));
            }
            continue;
        }
        let points: Vec<Point<Pixels>> = series
            .values
            .iter()
            .enumerate()
            .map(|(at, value)| place(bounds, at, count, value.get(), range, false))
            .collect();
        if points.is_empty() {
            continue;
        }
        if chart.kind == ChartKind::Area && points.len() > 1 {
            let mut area = PathBuilder::fill();
            area.move_to(point(points[0].x, base));
            for each in &points {
                area.line_to(*each);
            }
            area.line_to(point(points[points.len() - 1].x, base));
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, color.opacity(AREA_OPACITY));
            }
        }
        let mut line = PathBuilder::stroke(zoomed(LINE));
        line.move_to(points[0]);
        for each in &points[1..] {
            line.line_to(*each);
        }
        if let Ok(path) = line.build() {
            window.paint_path(path, color);
        }
        // The last point is marked, which is the one that is read.
        let dot = zoomed(if chart.kind == ChartKind::Spark {
            3.0
        } else {
            4.0
        });
        let last = points[points.len() - 1];
        window.paint_quad(vireo_ui::gpui::quad(
            Bounds::centered_at(last, size(dot, dot)),
            dot / 2.0,
            color,
            px(0.0),
            Hsla::transparent_black(),
            vireo_ui::gpui::BorderStyle::default(),
        ));
    }
}

impl ExtensionView {
    /// The chart drawn: its plot with the axes of a line, area or bar chart, or just the line
    /// of a spark.
    pub(super) fn chart_block(&self, chart: &Chart, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let colors: Vec<Hsla> = chart
            .series
            .iter()
            .enumerate()
            .map(|(at, series)| series_color(series, at, cx))
            .collect();
        let height = zoomed(f32::from(chart.height));
        let plot = {
            let (chart, colors, grid) = (chart.clone(), colors.clone(), theme.border);
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| paint(&chart, &colors, grid, bounds, window),
            )
            .size_full()
        };
        if chart.kind == ChartKind::Spark {
            return div().w_full().h(height).child(plot).into_any_element();
        }
        let (low, high) = range(chart);
        let unit = chart.unit.as_deref();
        let axis = v_flex()
            .w(zoomed(AXIS_WIDTH))
            .flex_none()
            .h(height)
            .justify_between()
            .items_end()
            .pr(zoomed(6.0))
            .text_size(zoomed(10.5))
            .text_color(theme.muted_foreground)
            .children((0..GRID).map(|line| {
                let value = high - (high - low) * line as f64 / (GRID - 1) as f64;
                short(value, unit)
            }));
        let labels = (!chart.labels.is_empty()).then(|| self.chart_labels(chart, cx));
        let legend = (chart.series.len() > 1).then(|| {
            h_flex()
                .gap(zoomed(12.0))
                .pl(zoomed(AXIS_WIDTH))
                .text_size(zoomed(11.5))
                .text_color(theme.muted_foreground)
                .children(chart.series.iter().zip(&colors).map(|(series, color)| {
                    h_flex()
                        .gap(zoomed(5.0))
                        .items_center()
                        .child(div().size(zoomed(7.0)).rounded(zoomed(2.0)).bg(*color))
                        .child(series.name.clone())
                }))
        });
        v_flex()
            .w_full()
            .gap(zoomed(6.0))
            .child(
                h_flex()
                    .w_full()
                    .child(axis)
                    .child(div().flex_1().min_w_0().h(height).child(plot)),
            )
            .when_some(labels, ParentElement::child)
            .when_some(legend, ParentElement::child)
            .into_any_element()
    }

    /// The names along the bottom of a chart, thinned out so that they do not run into each other.
    fn chart_labels(&self, chart: &Chart, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let count = chart.labels.len();
        // How many labels fit in the room the chart had when it was last drawn, or at the width
        // a chart usually has before that.
        let room = self
            .chart_widths
            .borrow()
            .get(&chart.id)
            .map_or(480.0, |width| width / f32::from(zoomed(1.0)) - AXIS_WIDTH);
        let fit = (room / LABEL_WIDTH) as usize;
        let step = count.div_ceil(fit.max(1)).max(1);
        h_flex()
            .relative()
            .w_full()
            .pl(zoomed(AXIS_WIDTH))
            .text_size(zoomed(10.5))
            .text_color(theme.muted_foreground)
            .children(chart.labels.iter().enumerate().map(|(at, label)| {
                // A label that is kept has the room of those that are not, so it is not cut.
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .whitespace_nowrap()
                    .when(at % step != 0, Styled::invisible)
                    .child(label.clone())
            }))
            .child(self.width_recorder(&chart.id, cx))
            .into_any_element()
    }

    /// Notes how wide the chart `id` is drawn, and has the view drawn again when that changed.
    fn width_recorder(&self, id: &str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (widths, id, view) = (
            Rc::clone(&self.chart_widths),
            id.to_owned(),
            cx.weak_entity(),
        );
        canvas(
            move |bounds, window, cx| {
                let width = f32::from(bounds.size.width);
                let known = widths.borrow().get(&id).copied();
                if known.is_none_or(|known| (known - width).abs() > 1.0) {
                    widths.borrow_mut().insert(id.clone(), width);
                    let view = view.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// A tiny line of numbers, as the spark of a stat.
    pub(super) fn spark(values: &[Num], tone: Option<Tone>, cx: &Context<Self>) -> AnyElement {
        let chart = Chart {
            id: String::new(),
            kind: ChartKind::Spark,
            series: vec![Series {
                name: String::new(),
                values: values.to_vec(),
                tone,
            }],
            labels: Vec::new(),
            height: 28,
            min: None,
            max: None,
            unit: None,
        };
        let color = tone_color(tone.or(Some(Tone::Accent)), cx).unwrap_or(cx.theme().primary);
        let plot = {
            let chart = chart.clone();
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    paint(&chart, &[color], Hsla::default(), bounds, window);
                },
            )
            .size_full()
        };
        div()
            .w(zoomed(72.0))
            .h(zoomed(26.0))
            .flex_none()
            .child(plot)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{rounded, short};

    fn labels(low: f64, high: f64) -> Vec<String> {
        let (low, high) = rounded(low, high);
        (0..super::GRID)
            .map(|line| short(low + (high - low) * line as f64 / 3.0, None))
            .collect()
    }

    #[test]
    fn grid_lines_fall_on_round_numbers() {
        assert_eq!(labels(0.0, 26.0), ["0", "10", "20", "30"]);
        assert_eq!(labels(0.0, 700.0), ["0", "250", "500", "750"]);
        assert_eq!(labels(0.0, 300.0), ["0", "100", "200", "300"]);
        assert_eq!(labels(0.0, 1.0), ["0", "0.5", "1", "1.5"]);
    }

    #[test]
    fn a_range_away_from_zero_stays_where_the_data_is() {
        let (low, high) = rounded(96.0, 131.0);
        assert!(low <= 96.0 && high >= 131.0);
        assert!(low >= 80.0, "{low}");
    }
}
