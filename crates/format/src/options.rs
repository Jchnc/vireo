/// How a level of nesting is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indent {
    /// This many spaces.
    Spaces(u8),
    /// A tab.
    Tabs,
}

/// Which quotes strings are written in, when either would do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Quotes {
    /// `"like this"`.
    #[default]
    Double,
    /// `'like this'`.
    Single,
}

/// Whether statements end with a semicolon.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Semicolons {
    /// Always.
    #[default]
    Always,
    /// Only where leaving it out would change the meaning.
    AsNeeded,
}

/// Where a comma may follow the last item of a list that breaks over lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TrailingCommas {
    /// The language's usual way: after everything that allows it in JavaScript and TypeScript,
    /// and kept as the file has it in JSON with comments.
    #[default]
    Auto,
    /// After everything that allows it, including function parameters.
    All,
    /// Where ES5 allows it: lists and objects, not parameters.
    Es5,
    /// Never.
    None,
}

/// Whether the parameter of an arrow function is wrapped in parentheses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ArrowParens {
    /// `(x) => x`.
    #[default]
    Always,
    /// `x => x`.
    AsNeeded,
}

/// What formatters follow, for the file at hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// The width lines are kept within where they can be broken.
    pub print_width: usize,
    /// How a level of nesting is written.
    pub indent: Indent,
    /// How many columns a tab takes when lines are measured.
    pub tab_width: usize,
    /// The quotes of JavaScript, TypeScript and CSS strings.
    pub quotes: Quotes,
    /// Whether JavaScript and TypeScript statements end with semicolons.
    pub semicolons: Semicolons,
    /// Trailing commas.
    pub trailing_commas: TrailingCommas,
    /// Whether `{ a }` has spaces inside its braces.
    pub bracket_spacing: bool,
    /// The parentheses of arrow functions.
    pub arrow_parens: ArrowParens,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            print_width: 80,
            indent: Indent::Spaces(2),
            tab_width: 4,
            quotes: Quotes::default(),
            semicolons: Semicolons::default(),
            trailing_commas: TrailingCommas::default(),
            bracket_spacing: true,
            arrow_parens: ArrowParens::default(),
        }
    }
}

impl Options {
    /// One level of nesting, as it is written.
    pub fn indent_unit(&self) -> String {
        match self.indent {
            Indent::Spaces(count) => " ".repeat(usize::from(count)),
            Indent::Tabs => "\t".to_owned(),
        }
    }

    /// The columns of one level of nesting.
    pub fn indent_columns(&self) -> usize {
        match self.indent {
            Indent::Spaces(count) => usize::from(count),
            Indent::Tabs => self.tab_width,
        }
    }

    /// The width, from 20 to 400 columns, that Biome accepts and that makes sense.
    pub(crate) fn clamped_width(&self) -> u16 {
        u16::try_from(self.print_width.clamp(20, 400)).unwrap_or(80)
    }

    /// The spaces of an indent, from 1 to 16, that Biome accepts.
    pub(crate) fn clamped_indent_width(&self) -> u8 {
        u8::try_from(self.indent_columns().clamp(1, 16)).unwrap_or(2)
    }
}
