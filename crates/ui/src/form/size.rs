//! The sizes every form control is built from.

/// How tall a control is, and what scales with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldSize {
    /// 24 px, for dense panels such as find bars.
    Small,
    /// 28 px, for forms and sidebar panels.
    #[default]
    Medium,
    /// 32 px, for prominent fields such as a page's search.
    Large,
}

impl FieldSize {
    /// Height of the control, border included.
    pub const fn height(self) -> f32 {
        match self {
            Self::Small => 24.0,
            Self::Medium => 28.0,
            Self::Large => 32.0,
        }
    }

    /// Size of the text typed or shown.
    pub const fn text(self) -> f32 {
        match self {
            Self::Small => 12.5,
            Self::Medium => 13.0,
            Self::Large => 14.0,
        }
    }

    /// Size of the icons in the control.
    pub const fn icon(self) -> f32 {
        match self {
            Self::Small => 14.0,
            Self::Medium => 15.0,
            Self::Large => 16.0,
        }
    }

    /// Space between the border and the content, left and right.
    pub const fn inset(self) -> f32 {
        match self {
            Self::Small => 6.0,
            Self::Medium => 8.0,
            Self::Large => 10.0,
        }
    }

    /// Space between the parts of the content.
    pub const fn gap(self) -> f32 {
        match self {
            Self::Small => 4.0,
            Self::Medium | Self::Large => 6.0,
        }
    }

    /// Side of a button that sits inside a field of this size, leaving the
    /// same margin on every side.
    pub const fn inner_button(self) -> f32 {
        self.height() - 6.0
    }

    /// Width of the stepper column of a number field.
    pub const fn stepper(self) -> f32 {
        match self {
            Self::Small => 18.0,
            Self::Medium => 22.0,
            Self::Large => 24.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_are_the_documented_ones() {
        assert!((FieldSize::Small.height() - 24.0).abs() < f32::EPSILON);
        assert!((FieldSize::Medium.height() - 28.0).abs() < f32::EPSILON);
        assert!((FieldSize::Large.height() - 32.0).abs() < f32::EPSILON);
        assert_eq!(FieldSize::default(), FieldSize::Medium);
    }

    #[test]
    fn inner_buttons_fit_inside_the_border() {
        for size in [FieldSize::Small, FieldSize::Medium, FieldSize::Large] {
            // A 1 px border on each side, and a margin of at least 2 px.
            assert!(size.inner_button() + 2.0 * 3.0 <= size.height());
            assert!(size.stepper() < size.height());
        }
    }

    #[test]
    fn everything_grows_with_the_size() {
        let sizes = [FieldSize::Small, FieldSize::Medium, FieldSize::Large];
        for pair in sizes.windows(2) {
            assert!(pair[0].text() <= pair[1].text());
            assert!(pair[0].icon() <= pair[1].icon());
            assert!(pair[0].inset() <= pair[1].inset());
            assert!(pair[0].stepper() <= pair[1].stepper());
        }
    }
}
