//! A number that may have a unit or be a percentage, and the arithmetic on
//! such numbers.

use super::num::{Failure, Num};
use super::units::{self, Unit};

/// A number, in a unit or not, that may be a percentage of something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Quantity {
    pub num: Num,
    pub unit: Option<&'static Unit>,
    /// Written with a `%`: `num` is the count of hundredths.
    pub percent: bool,
}

impl Quantity {
    pub(super) fn plain(num: Num) -> Self {
        Self {
            num,
            unit: None,
            percent: false,
        }
    }

    pub(super) fn with_unit(num: Num, unit: &'static Unit) -> Self {
        Self {
            num,
            unit: Some(unit),
            percent: false,
        }
    }

    /// The same value, a percentage turned into the fraction it stands for.
    pub(super) fn resolved(self) -> Result<Self, Failure> {
        if self.percent {
            Ok(Self {
                num: self.num.div(Num::Int(100))?,
                unit: self.unit,
                percent: false,
            })
        } else {
            Ok(self)
        }
    }

    /// The number of a quantity that has no unit.
    pub(super) fn unitless(self) -> Result<Num, Failure> {
        match self.resolved()? {
            Self {
                unit: None, num, ..
            } => Ok(num),
            Self {
                unit: Some(unit), ..
            } => Err(format!("This does not take a value in {}", unit.symbol)),
        }
    }

    /// The same value with the same unit, signs turned.
    pub(super) fn negated(self) -> Result<Self, Failure> {
        Ok(Self {
            num: self.num.neg()?,
            ..self
        })
    }

    /// The value in `target`, which must measure the same thing.
    pub(super) fn to_unit(self, target: &'static Unit) -> Result<Self, Failure> {
        let value = self.resolved()?;
        match value.unit {
            Some(from) if from == target => Ok(value),
            Some(from) if from.dim == target.dim => Ok(Self::with_unit(
                Num::checked(units::convert(value.num.float(), from, target))?,
                target,
            )),
            Some(from) => Err(format!(
                "Cannot convert {} to {}",
                from.dim.name(),
                target.dim.name()
            )),
            // An angle given alone is in radians.
            None if target.dim == units::Dim::Angle => {
                let radian = units::find("rad").ok_or("No radians")?;
                Self::with_unit(value.num, radian).to_unit(target)
            }
            None => Err(format!(
                "Give a value in {} a unit first",
                target.dim.name()
            )),
        }
    }
}

/// `a + b` or `a - b`: a percentage after a sum is of what came before it,
/// and units are converted into the first one.
pub(super) fn add(a: Quantity, b: Quantity, subtract: bool) -> Result<Quantity, Failure> {
    let sign = |q: Quantity| if subtract { q.negated() } else { Ok(q) };
    if a.percent && b.percent {
        let num = a.num.add(sign(b)?.num)?;
        return Ok(Quantity { num, ..a });
    }
    let b = if b.percent {
        // 200 + 10% is 200 plus a tenth of it.
        let part = a.resolved()?.num.mul(b.num)?.div(Num::Int(100))?;
        Quantity {
            num: part,
            unit: a.unit,
            percent: false,
        }
    } else {
        b
    };
    let a = a.resolved()?;
    let b = match (a.unit, b.unit) {
        (None, None) => b,
        (Some(unit), Some(_)) => b.to_unit(unit)?,
        _ => return Err("Add numbers of the same unit".to_owned()),
    };
    let b = sign(b)?;
    Ok(Quantity {
        num: a.num.add(b.num)?,
        ..a
    })
}

pub(super) fn mul(a: Quantity, b: Quantity) -> Result<Quantity, Failure> {
    let (a, b) = (a.resolved()?, b.resolved()?);
    let unit = match (a.unit, b.unit) {
        (Some(_), Some(_)) => return Err("Units cannot be multiplied".to_owned()),
        (unit, None) | (None, unit) => unit,
    };
    Ok(Quantity {
        num: a.num.mul(b.num)?,
        unit,
        percent: false,
    })
}

pub(super) fn div(a: Quantity, b: Quantity) -> Result<Quantity, Failure> {
    let (a, b) = (a.resolved()?, b.resolved()?);
    match (a.unit, b.unit) {
        (_, None) => Ok(Quantity {
            num: a.num.div(b.num)?,
            ..a
        }),
        (Some(_), Some(unit)) => {
            // A ratio of two like values has no unit.
            let a = a.to_unit(unit)?;
            Ok(Quantity::plain(a.num.div(b.num)?))
        }
        (None, Some(_)) => Err("A number cannot be divided by a unit".to_owned()),
    }
}

/// `a % of b`.
pub(super) fn percent_of(a: Quantity, b: Quantity) -> Result<Quantity, Failure> {
    mul(a.resolved()?, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(value: i128) -> Quantity {
        Quantity::plain(Num::Int(value))
    }

    fn unit(symbol: &str, value: i128) -> Quantity {
        Quantity::with_unit(Num::Int(value), units::find(symbol).expect("unit"))
    }

    fn percent(value: i128) -> Quantity {
        Quantity {
            percent: true,
            ..n(value)
        }
    }

    #[test]
    fn a_percentage_after_a_sum_is_of_what_came_before() {
        assert_eq!(
            add(n(200), percent(10), false).expect("sum").num,
            Num::Int(220)
        );
        assert_eq!(
            add(n(200), percent(10), true).expect("sum").num,
            Num::Int(180)
        );
        assert_eq!(
            add(percent(10), percent(5), false).expect("sum").num,
            Num::Int(15)
        );
    }

    #[test]
    fn units_are_added_in_the_first_ones_unit() {
        let sum = add(unit("km", 1), unit("m", 500), false).expect("sum");
        assert_eq!(sum.unit.map(|u| u.symbol), Some("km"));
        assert_eq!(sum.num, Num::Float(1.5));
        assert!(add(unit("km", 1), unit("kg", 1), false).is_err());
        assert!(add(unit("km", 1), n(1), false).is_err());
    }

    #[test]
    fn units_scale_but_do_not_multiply() {
        assert_eq!(mul(unit("km", 2), n(3)).expect("product").num, Num::Int(6));
        assert!(mul(unit("km", 2), unit("km", 3)).is_err());
        assert_eq!(div(unit("km", 6), n(3)).expect("quotient").num, Num::Int(2));
        let ratio = div(unit("km", 3), unit("m", 500)).expect("ratio");
        assert!(ratio.unit.is_none());
        assert_eq!(ratio.num, Num::Float(6.0));
        assert!(div(n(1), unit("km", 1)).is_err());
    }

    #[test]
    fn a_percentage_of_a_value_keeps_its_unit() {
        let part = percent_of(percent(25), unit("km", 80)).expect("part");
        assert_eq!(part.num.whole(), Some(20));
        assert_eq!(part.unit.map(|u| u.symbol), Some("km"));
    }

    #[test]
    fn conversion_needs_the_same_dimension_or_an_angle_alone() {
        let km = units::find("km").expect("unit");
        let kg = units::find("kg").expect("unit");
        assert!(unit("mi", 1).to_unit(km).is_ok());
        assert!(unit("mi", 1).to_unit(kg).is_err());
        assert!(n(1).to_unit(km).is_err());
        let degrees = n(1)
            .to_unit(units::find("deg").expect("unit"))
            .expect("angle");
        assert!((degrees.num.float() - 57.295_779_513).abs() < 1e-6);
    }
}
