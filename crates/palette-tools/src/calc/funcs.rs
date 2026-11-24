//! The functions and constants of the calculator.

use super::num::{Failure, Num};
use super::quantity::Quantity;
use super::units;

/// The value of a constant.
pub(super) fn constant(name: &str) -> Option<f64> {
    match name.to_lowercase().as_str() {
        "pi" | "π" => Some(std::f64::consts::PI),
        "e" => Some(std::f64::consts::E),
        "tau" | "τ" => Some(std::f64::consts::TAU),
        "phi" | "φ" => Some(std::f64::consts::GOLDEN_RATIO),
        _ => None,
    }
}

/// The names of the functions.
const FUNCTIONS: &[&str] = &[
    "sqrt",
    "cbrt",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "sinh",
    "cosh",
    "tanh",
    "exp",
    "ln",
    "log",
    "log2",
    "log10",
    "abs",
    "round",
    "floor",
    "ceil",
    "trunc",
    "sign",
    "min",
    "max",
    "sum",
    "avg",
    "mean",
    "pow",
    "hypot",
    "gcd",
    "lcm",
    "fact",
    "factorial",
    "deg",
    "rad",
];

pub(super) fn is_function(name: &str) -> bool {
    FUNCTIONS.contains(&name.to_lowercase().as_str())
}

/// The most that has a factorial that is not infinite.
const MOST_FACTORIAL: i128 = 170;

/// `n!`, whole while it fits.
pub(super) fn factorial(n: Num) -> Result<Num, Failure> {
    let n = n
        .whole()
        .filter(|n| (0..=MOST_FACTORIAL).contains(n))
        .ok_or_else(|| "A factorial is of a whole number from 0 to 170".to_owned())?;
    (2..=n).try_fold(Num::Int(1), |all, k| all.mul(Num::Int(k)))
}

fn arity(
    name: &str,
    args: &[Quantity],
    wanted: std::ops::RangeInclusive<usize>,
) -> Result<(), Failure> {
    if wanted.contains(&args.len()) {
        Ok(())
    } else {
        Err(format!("{name} does not take {} values", args.len()))
    }
}

/// The value of `name` applied to `args`, or `None` when no function has
/// that name.
pub(super) fn call(name: &str, args: &[Quantity]) -> Result<Option<Quantity>, Failure> {
    let lower = name.to_lowercase();
    let name = lower.as_str();
    if !is_function(name) {
        return Ok(None);
    }
    let result = match name {
        "min" | "max" | "sum" | "avg" | "mean" => aggregate(name, args),
        "round" => rounded(args),
        "abs" | "floor" | "ceil" | "trunc" | "sign" => same_unit(name, args),
        "gcd" | "lcm" => divisors(name, args),
        "sin" | "cos" | "tan" => trig(name, args),
        _ => numeric(name, args),
    };
    result.map(Some)
}

/// A function of unitless numbers.
fn numeric(name: &str, args: &[Quantity]) -> Result<Quantity, Failure> {
    let wanted = match name {
        "log" => 1..=2,
        "pow" | "hypot" | "atan2" => 2..=2,
        _ => 1..=1,
    };
    arity(name, args, wanted)?;
    let values: Vec<Num> = args
        .iter()
        .map(|arg| arg.unitless())
        .collect::<Result<_, _>>()?;
    let x = values[0].float();
    let float = |value: f64| Num::checked(value).map(Quantity::plain);
    match name {
        "sqrt" if x < 0.0 => Err("The square root of a negative number".to_owned()),
        "sqrt" => {
            let root = x.sqrt();
            // The root of a square is whole.
            match values[0].whole() {
                Some(n) if root.fract() == 0.0 && n >= 0 => {
                    Ok(Quantity::plain(Num::Int(root as i128)))
                }
                _ => float(root),
            }
        }
        "cbrt" => float(x.cbrt()),
        "asin" | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "exp" => float(match name {
            "asin" => x.asin(),
            "acos" => x.acos(),
            "atan" => x.atan(),
            "sinh" => x.sinh(),
            "cosh" => x.cosh(),
            "tanh" => x.tanh(),
            _ => x.exp(),
        }),
        "ln" | "log2" | "log10" | "log" if x <= 0.0 => {
            Err("A logarithm is of a positive number".to_owned())
        }
        "ln" => float(x.ln()),
        "log2" => float(x.log2()),
        "log" if values.len() == 2 => float(x.log(values[1].float())),
        "log10" | "log" => float(x.log10()),
        "pow" => values[0].pow(values[1]).map(Quantity::plain),
        "hypot" => float(x.hypot(values[1].float())),
        "atan2" => float(x.atan2(values[1].float())),
        "fact" | "factorial" => factorial(values[0]).map(Quantity::plain),
        "deg" => float(x.to_degrees()),
        _ => float(x.to_radians()),
    }
}

/// Sine, cosine and tangent of an angle, in radians unless it has a unit.
fn trig(name: &str, args: &[Quantity]) -> Result<Quantity, Failure> {
    arity(name, args, 1..=1)?;
    let radians = match args[0].unit {
        Some(unit) => {
            let radian = units::find("rad").ok_or("No radians")?;
            args[0]
                .to_unit(radian)
                .map(|angle| angle.num.float())
                .map_err(|_| format!("{name} takes an angle, not a value in {}", unit.symbol))?
        }
        None => args[0].unitless()?.float(),
    };
    let value = match name {
        "sin" => radians.sin(),
        "cos" => radians.cos(),
        _ => radians.tan(),
    };
    // What the floating point leaves of sin(pi) is no number to show.
    let value = if value.abs() < 1e-15 { 0.0 } else { value };
    Num::checked(value).map(Quantity::plain)
}

/// A function whose answer is in the unit of its argument.
fn same_unit(name: &str, args: &[Quantity]) -> Result<Quantity, Failure> {
    arity(name, args, 1..=1)?;
    let arg = args[0].resolved()?;
    let num = match (name, arg.num) {
        ("abs", Num::Int(n)) => n
            .checked_abs()
            .map_or(Num::Float((n as f64).abs()), Num::Int),
        ("abs", Num::Float(x)) => Num::Float(x.abs()),
        ("sign", num) => Num::Int(if num.float() == 0.0 {
            0
        } else if num.is_negative() {
            -1
        } else {
            1
        }),
        (_, Num::Int(n)) => Num::Int(n),
        ("floor", Num::Float(x)) => whole_or_float(x.floor()),
        ("ceil", Num::Float(x)) => whole_or_float(x.ceil()),
        (_, Num::Float(x)) => whole_or_float(x.trunc()),
    };
    Ok(Quantity { num, ..arg })
}

fn whole_or_float(x: f64) -> Num {
    Num::Float(x).whole().map_or(Num::Float(x), Num::Int)
}

/// `round(x)` or `round(x, digits)`.
fn rounded(args: &[Quantity]) -> Result<Quantity, Failure> {
    arity("round", args, 1..=2)?;
    let arg = args[0].resolved()?;
    let digits = match args.get(1) {
        Some(digits) => digits
            .unitless()?
            .whole()
            .filter(|d| (-15..=15).contains(d))
            .ok_or_else(|| "round takes up to 15 digits".to_owned())?,
        None => 0,
    };
    let num = match arg.num {
        Num::Int(n) if digits >= 0 => Num::Int(n),
        num => {
            let scale = 10f64.powi(digits as i32);
            // Halves round away from zero, as taught.
            whole_or_float((num.float() * scale).round() / scale)
        }
    };
    Ok(Quantity { num, ..arg })
}

/// `min`, `max`, `sum` and `avg` of any number of values of one unit.
fn aggregate(name: &str, args: &[Quantity]) -> Result<Quantity, Failure> {
    let first = args.first().ok_or_else(|| format!("{name} needs values"))?;
    let first = first.resolved()?;
    let mut values = Vec::with_capacity(args.len());
    for arg in args {
        let arg = arg.resolved()?;
        values.push(match (first.unit, arg.unit) {
            (Some(unit), Some(_)) => arg.to_unit(unit)?.num,
            (None, None) => arg.num,
            _ => return Err(format!("{name} takes values of the same unit")),
        });
    }
    let num = match name {
        "min" | "max" => values.iter().copied().try_fold(values[0], |best, value| {
            let better = if name == "min" {
                value.float() < best.float()
            } else {
                value.float() > best.float()
            };
            Ok::<_, Failure>(if better { value } else { best })
        })?,
        _ => {
            let sum = values.iter().copied().try_fold(Num::Int(0), Num::add)?;
            if name == "sum" {
                sum
            } else {
                sum.div(Num::Int(values.len() as i128))?
            }
        }
    };
    Ok(Quantity { num, ..first })
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// `gcd` and `lcm` of whole numbers.
fn divisors(name: &str, args: &[Quantity]) -> Result<Quantity, Failure> {
    arity(name, args, 2..=2)?;
    let whole = |arg: &Quantity| {
        arg.unitless()?
            .whole()
            .ok_or_else(|| format!("{name} takes whole numbers"))
    };
    let (a, b) = (whole(&args[0])?, whole(&args[1])?);
    let divisor = gcd(a, b);
    let num = if name == "gcd" {
        Num::Int(divisor)
    } else if divisor == 0 {
        Num::Int(0)
    } else {
        Num::Int(a / divisor).mul(Num::Int(b.abs()))?
    };
    Ok(Quantity::plain(num))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(value: i128) -> Quantity {
        Quantity::plain(Num::Int(value))
    }

    fn f(value: f64) -> Quantity {
        Quantity::plain(Num::Float(value))
    }

    fn call_num(name: &str, args: &[Quantity]) -> Num {
        call(name, args).expect("call").expect("function").num
    }

    #[test]
    fn constants_are_known_in_any_case() {
        assert_eq!(constant("PI"), Some(std::f64::consts::PI));
        assert_eq!(constant("e"), Some(std::f64::consts::E));
        assert_eq!(constant("π"), Some(std::f64::consts::PI));
        assert_eq!(constant("x"), None);
    }

    #[test]
    fn roots_of_squares_stay_whole() {
        assert_eq!(call_num("sqrt", &[n(144)]), Num::Int(12));
        assert_eq!(call_num("sqrt", &[n(2)]), Num::Float(2f64.sqrt()));
        assert!(call("sqrt", &[n(-1)]).is_err());
        assert_eq!(call_num("cbrt", &[n(27)]), Num::Float(3.0));
    }

    #[test]
    fn logarithms_need_positive_numbers() {
        assert_eq!(call_num("log", &[n(1000)]), Num::Float(3.0));
        assert_eq!(call_num("log", &[n(8), n(2)]), Num::Float(3.0));
        assert_eq!(call_num("log2", &[n(1024)]), Num::Float(10.0));
        assert_eq!(call_num("ln", &[f(std::f64::consts::E)]), Num::Float(1.0));
        assert!(call("ln", &[n(0)]).is_err());
        assert!(call("log10", &[n(-5)]).is_err());
    }

    #[test]
    fn trigonometry_takes_radians_or_an_angle() {
        assert_eq!(call_num("sin", &[n(0)]), Num::Float(0.0));
        assert_eq!(call_num("cos", &[n(0)]), Num::Float(1.0));
        let degrees = Quantity::with_unit(Num::Int(90), units::find("deg").expect("unit"));
        assert_eq!(call_num("sin", &[degrees]), Num::Float(1.0));
        // sin(pi) is not shown as 1.2e-16.
        assert_eq!(call_num("sin", &[f(std::f64::consts::PI)]), Num::Float(0.0));
        let metres = Quantity::with_unit(Num::Int(1), units::find("m").expect("unit"));
        assert!(call("sin", &[metres]).is_err());
    }

    #[test]
    fn rounding_works_to_digits_and_away_from_zero() {
        assert_eq!(call_num("round", &[f(2.5)]), Num::Int(3));
        assert_eq!(call_num("round", &[f(-2.5)]), Num::Int(-3));
        assert_eq!(call_num("round", &[f(1.23456), n(2)]), Num::Float(1.23));
        assert_eq!(call_num("round", &[n(1234), n(-2)]), Num::Int(1200));
        assert_eq!(call_num("floor", &[f(-1.5)]), Num::Int(-2));
        assert_eq!(call_num("ceil", &[f(1.2)]), Num::Int(2));
        assert_eq!(call_num("trunc", &[f(-1.9)]), Num::Int(-1));
        assert_eq!(call_num("abs", &[n(-4)]), Num::Int(4));
        assert_eq!(call_num("sign", &[f(-0.1)]), Num::Int(-1));
    }

    #[test]
    fn aggregates_take_any_number_of_values() {
        assert_eq!(call_num("min", &[n(3), n(1), n(2)]), Num::Int(1));
        assert_eq!(call_num("max", &[n(3), f(7.5), n(2)]), Num::Float(7.5));
        assert_eq!(call_num("sum", &[n(1), n(2), n(3)]), Num::Int(6));
        assert_eq!(call_num("avg", &[n(1), n(2)]), Num::Float(1.5));
        assert!(call("max", &[]).is_err());
    }

    #[test]
    fn whole_number_functions() {
        assert_eq!(call_num("gcd", &[n(12), n(18)]), Num::Int(6));
        assert_eq!(call_num("lcm", &[n(4), n(6)]), Num::Int(12));
        assert_eq!(call_num("fact", &[n(5)]), Num::Int(120));
        assert_eq!(
            factorial(Num::Int(20)),
            Ok(Num::Int(2_432_902_008_176_640_000))
        );
        assert!(matches!(factorial(Num::Int(33)), Ok(Num::Int(_))));
        assert!(matches!(factorial(Num::Int(34)), Ok(Num::Float(_))));
        assert!(matches!(factorial(Num::Int(100)), Ok(Num::Float(_))));
        assert!(factorial(Num::Int(171)).is_err());
        assert!(factorial(Num::Float(2.5)).is_err());
        assert!(call("gcd", &[f(1.5), n(2)]).is_err());
    }

    #[test]
    fn unknown_names_are_not_functions_and_arity_is_checked() {
        assert_eq!(call("banana", &[n(1)]), Ok(None));
        assert!(call("sqrt", &[n(1), n(2)]).is_err());
        assert!(call("pow", &[n(1)]).is_err());
        assert_eq!(call_num("pow", &[n(2), n(10)]), Num::Int(1024));
        assert!(is_function("SQRT"));
    }
}
