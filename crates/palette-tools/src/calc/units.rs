//! The units the calculator converts between.

/// What a unit measures; units of one dimension convert into each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dim {
    Length,
    Mass,
    Temperature,
    Data,
    Time,
    Volume,
    Angle,
    Speed,
}

impl Dim {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Length => "length",
            Self::Mass => "mass",
            Self::Temperature => "temperature",
            Self::Data => "data size",
            Self::Time => "time",
            Self::Volume => "volume",
            Self::Angle => "angle",
            Self::Speed => "speed",
        }
    }
}

/// A unit: its value in the base unit of its dimension is
/// `value * factor + offset`.
#[derive(Debug, PartialEq)]
pub(super) struct Unit {
    /// How it is written in answers.
    pub symbol: &'static str,
    /// The names it is typed as, besides its symbol.
    names: &'static [&'static str],
    pub dim: Dim,
    factor: f64,
    offset: f64,
}

const fn unit(symbol: &'static str, names: &'static [&'static str], dim: Dim, factor: f64) -> Unit {
    Unit {
        symbol,
        names,
        dim,
        factor,
        offset: 0.0,
    }
}

/// An inch, in metres; the pixel and point of CSS are fractions of it.
const INCH: f64 = 0.0254;
const KIB: f64 = 1024.0;
const GALLON: f64 = 3.785_411_784;

/// Every unit, the first of a spelling winning when units differ only in case:
/// bytes come before bits, so `mb` is megabytes and `Mb` megabits.
static UNITS: &[Unit] = &[
    // Length, in metres.
    unit(
        "nm",
        &["nanometer", "nanometers", "nanometre", "nanometres"],
        Dim::Length,
        1e-9,
    ),
    unit(
        "µm",
        &["um", "micrometer", "micrometers", "micron", "microns"],
        Dim::Length,
        1e-6,
    ),
    unit(
        "mm",
        &["millimeter", "millimeters", "millimetre", "millimetres"],
        Dim::Length,
        1e-3,
    ),
    unit(
        "cm",
        &["centimeter", "centimeters", "centimetre", "centimetres"],
        Dim::Length,
        1e-2,
    ),
    unit(
        "m",
        &["meter", "meters", "metre", "metres"],
        Dim::Length,
        1.0,
    ),
    unit(
        "km",
        &["kilometer", "kilometers", "kilometre", "kilometres"],
        Dim::Length,
        1e3,
    ),
    unit("in", &["inch", "inches", "\""], Dim::Length, INCH),
    unit("ft", &["foot", "feet", "'"], Dim::Length, 12.0 * INCH),
    unit("yd", &["yard", "yards"], Dim::Length, 36.0 * INCH),
    unit("mi", &["mile", "miles"], Dim::Length, 63_360.0 * INCH),
    unit(
        "nmi",
        &["nauticalmile", "nauticalmiles"],
        Dim::Length,
        1852.0,
    ),
    unit("px", &["pixel", "pixels"], Dim::Length, INCH / 96.0),
    unit("pt", &["point", "points"], Dim::Length, INCH / 72.0),
    unit("rem", &["em"], Dim::Length, 16.0 * INCH / 96.0),
    // Mass, in kilograms.
    unit("mg", &["milligram", "milligrams"], Dim::Mass, 1e-6),
    unit("g", &["gram", "grams"], Dim::Mass, 1e-3),
    unit(
        "kg",
        &["kilogram", "kilograms", "kilo", "kilos"],
        Dim::Mass,
        1.0,
    ),
    unit("t", &["tonne", "tonnes"], Dim::Mass, 1e3),
    unit("oz", &["ounce", "ounces"], Dim::Mass, 0.028_349_523_125),
    unit("lb", &["lbs", "pound", "pounds"], Dim::Mass, 0.453_592_37),
    unit("st", &["stone", "stones"], Dim::Mass, 6.350_293_18),
    // Temperature, in kelvin.
    Unit {
        symbol: "°C",
        names: &["c", "celsius", "degc", "centigrade"],
        dim: Dim::Temperature,
        factor: 1.0,
        offset: 273.15,
    },
    Unit {
        symbol: "°F",
        names: &["f", "fahrenheit", "degf"],
        dim: Dim::Temperature,
        factor: 5.0 / 9.0,
        offset: 273.15 - 32.0 * 5.0 / 9.0,
    },
    unit("K", &["kelvin"], Dim::Temperature, 1.0),
    // Data, in bytes.
    unit("B", &["byte", "bytes"], Dim::Data, 1.0),
    unit("KB", &["kilobyte", "kilobytes"], Dim::Data, 1e3),
    unit("MB", &["megabyte", "megabytes"], Dim::Data, 1e6),
    unit("GB", &["gigabyte", "gigabytes"], Dim::Data, 1e9),
    unit("TB", &["terabyte", "terabytes"], Dim::Data, 1e12),
    unit("PB", &["petabyte", "petabytes"], Dim::Data, 1e15),
    unit("KiB", &["kibibyte", "kibibytes"], Dim::Data, KIB),
    unit("MiB", &["mebibyte", "mebibytes"], Dim::Data, KIB * KIB),
    unit(
        "GiB",
        &["gibibyte", "gibibytes"],
        Dim::Data,
        KIB * KIB * KIB,
    ),
    unit(
        "TiB",
        &["tebibyte", "tebibytes"],
        Dim::Data,
        KIB * KIB * KIB * KIB,
    ),
    unit(
        "PiB",
        &["pebibyte", "pebibytes"],
        Dim::Data,
        KIB * KIB * KIB * KIB * KIB,
    ),
    unit("b", &["bit", "bits"], Dim::Data, 0.125),
    unit("Kb", &["kbit", "kilobit", "kilobits"], Dim::Data, 125.0),
    unit("Mb", &["mbit", "megabit", "megabits"], Dim::Data, 125_000.0),
    unit(
        "Gb",
        &["gbit", "gigabit", "gigabits"],
        Dim::Data,
        125_000_000.0,
    ),
    // Time, in seconds.
    unit("ns", &["nanosecond", "nanoseconds"], Dim::Time, 1e-9),
    unit(
        "µs",
        &["us", "microsecond", "microseconds"],
        Dim::Time,
        1e-6,
    ),
    unit("ms", &["millisecond", "milliseconds"], Dim::Time, 1e-3),
    unit("s", &["sec", "secs", "second", "seconds"], Dim::Time, 1.0),
    unit("min", &["mins", "minute", "minutes"], Dim::Time, 60.0),
    unit("h", &["hr", "hrs", "hour", "hours"], Dim::Time, 3600.0),
    unit("d", &["day", "days"], Dim::Time, 86_400.0),
    unit("wk", &["w", "week", "weeks"], Dim::Time, 604_800.0),
    unit("mo", &["month", "months"], Dim::Time, 2_629_800.0),
    unit("yr", &["y", "year", "years"], Dim::Time, 31_557_600.0),
    // Volume, in litres.
    unit(
        "ml",
        &["milliliter", "milliliters", "millilitre", "millilitres"],
        Dim::Volume,
        1e-3,
    ),
    unit(
        "cl",
        &["centiliter", "centiliters", "centilitre", "centilitres"],
        Dim::Volume,
        1e-2,
    ),
    unit(
        "l",
        &["liter", "liters", "litre", "litres"],
        Dim::Volume,
        1.0,
    ),
    unit(
        "tsp",
        &["teaspoon", "teaspoons"],
        Dim::Volume,
        0.004_928_921_593_75,
    ),
    unit(
        "tbsp",
        &["tablespoon", "tablespoons"],
        Dim::Volume,
        0.014_786_764_781_25,
    ),
    unit("fl oz", &["floz"], Dim::Volume, GALLON / 128.0),
    unit("cup", &["cups"], Dim::Volume, GALLON / 16.0),
    unit("pint", &["pints"], Dim::Volume, GALLON / 8.0),
    unit("qt", &["quart", "quarts"], Dim::Volume, GALLON / 4.0),
    unit("gal", &["gallon", "gallons"], Dim::Volume, GALLON),
    // Angles, in radians.
    unit("rad", &["radian", "radians"], Dim::Angle, 1.0),
    unit(
        "°",
        &["deg", "degree", "degrees"],
        Dim::Angle,
        std::f64::consts::PI / 180.0,
    ),
    unit("turn", &["turns"], Dim::Angle, std::f64::consts::TAU),
    // Speed, in metres per second.
    unit("m/s", &["mps"], Dim::Speed, 1.0),
    unit("km/h", &["kph", "kmh", "kmph"], Dim::Speed, 1000.0 / 3600.0),
    unit("mph", &["mi/h"], Dim::Speed, 0.447_04),
    unit("kn", &["kt", "knot", "knots"], Dim::Speed, 1852.0 / 3600.0),
    unit("ft/s", &["fps"], Dim::Speed, 0.3048),
];

/// Words that are no unit, though a unit is spelled that way elsewhere.
const NOT_UNITS: [&str; 6] = ["in", "to", "as", "of", "mod", "xor"];

/// The unit a name stands for: an exact spelling first, then any case.
pub(super) fn find(name: &str) -> Option<&'static Unit> {
    if NOT_UNITS.contains(&name.to_ascii_lowercase().as_str()) {
        return None;
    }
    let exact = UNITS
        .iter()
        .find(|unit| unit.symbol == name || unit.names.contains(&name));
    exact.or_else(|| {
        let lower = name.to_lowercase();
        UNITS.iter().find(|unit| {
            unit.symbol.to_lowercase() == lower || unit.names.iter().any(|n| *n == lower)
        })
    })
}

/// `value` of unit `from` in unit `to`, which measures the same thing.
pub(super) fn convert(value: f64, from: &Unit, to: &Unit) -> f64 {
    (value * from.factor + from.offset - to.offset) / to.factor
}

/// The symbols of the units worth offering for a value of `unit`, other than
/// the unit itself.
pub(super) fn popular(unit: &Unit) -> Vec<&'static Unit> {
    let symbols: &[&str] = match unit.dim {
        Dim::Length => &["mm", "cm", "m", "km", "in", "ft", "mi"],
        Dim::Mass => &["g", "kg", "oz", "lb"],
        Dim::Temperature => &["°C", "°F", "K"],
        Dim::Data => &["B", "KB", "MB", "GB", "KiB", "MiB", "GiB"],
        Dim::Time => &["s", "min", "h", "d", "wk"],
        Dim::Volume => &["ml", "l", "cup", "gal"],
        Dim::Angle => &["°", "rad", "turn"],
        Dim::Speed => &["m/s", "km/h", "mph", "kn"],
    };
    symbols
        .iter()
        .filter_map(|symbol| UNITS.iter().find(|unit| unit.symbol == *symbol))
        .filter(|other| other.symbol != unit.symbol)
        .take(4)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(name: &str) -> &'static Unit {
        find(name).unwrap_or_else(|| panic!("no unit {name}"))
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= b.abs() * 1e-9 + 1e-12
    }

    #[test]
    fn units_are_found_by_symbol_name_and_case() {
        assert_eq!(unit("km").symbol, "km");
        assert_eq!(unit("kilometers").symbol, "km");
        assert_eq!(unit("GiB").symbol, "GiB");
        assert_eq!(unit("gib").symbol, "GiB");
        assert_eq!(unit("kB").symbol, "KB");
        assert_eq!(unit("feet").symbol, "ft");
        assert_eq!(unit("c").symbol, "°C");
        assert_eq!(unit("F").symbol, "°F");
        assert_eq!(unit("°").symbol, "°");
        assert_eq!(unit("deg").symbol, "°");
    }

    #[test]
    fn bytes_and_bits_keep_their_case() {
        assert_eq!(unit("B").symbol, "B");
        assert_eq!(unit("b").symbol, "b");
        assert_eq!(unit("MB").symbol, "MB");
        assert_eq!(unit("Mb").symbol, "Mb");
        // Any other case is read as bytes.
        assert_eq!(unit("mb").symbol, "MB");
    }

    #[test]
    fn words_of_the_calculator_are_no_units() {
        for word in ["in", "to", "as", "of", "mod", "xor", "banana", ""] {
            assert!(find(word).is_none(), "{word}");
        }
    }

    #[test]
    fn units_convert_both_ways() {
        assert!(close(convert(1.0, unit("GiB"), unit("MB")), 1_073.741_824));
        assert!(close(convert(1.0, unit("mi"), unit("km")), 1.609_344));
        assert!(close(convert(100.0, unit("°C"), unit("°F")), 212.0));
        assert!(close(
            convert(72.0, unit("°F"), unit("°C")),
            22.222_222_222_222_22
        ));
        assert!(close(convert(0.0, unit("K"), unit("°C")), -273.15));
        assert!(close(convert(90.0, unit("min"), unit("h")), 1.5));
        assert!(close(convert(24.0, unit("px"), unit("rem")), 1.5));
        assert!(close(convert(60.0, unit("mph"), unit("km/h")), 96.560_64));
        assert!(close(
            convert(180.0, unit("°"), unit("rad")),
            std::f64::consts::PI
        ));
        assert!(close(convert(1.0, unit("gal"), unit("l")), 3.785_411_784));
        assert!(close(convert(8.0, unit("Mb"), unit("MB")), 1.0));
    }

    #[test]
    fn the_popular_units_leave_out_the_unit_itself() {
        let symbols: Vec<_> = popular(unit("km")).iter().map(|u| u.symbol).collect();
        assert_eq!(symbols, ["mm", "cm", "m", "in"]);
        assert!(
            popular(unit("°C"))
                .iter()
                .all(|u| u.dim == Dim::Temperature)
        );
    }

    #[test]
    fn no_two_units_share_a_spelling_but_in_case() {
        let mut seen = Vec::new();
        for unit in UNITS {
            for name in std::iter::once(&unit.symbol).chain(unit.names) {
                assert!(!seen.contains(name), "{name}");
                seen.push(name);
            }
        }
    }
}
