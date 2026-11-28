//! Reading the words of an expression into a tree.

use super::lex::{Token, lex};

/// The primitive types a cast can name.
const PRIMITIVES: &[&str] = &[
    "boolean", "byte", "char", "short", "int", "long", "float", "double",
];

/// An expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// An `int` or a `long`.
    Int(i64, bool),
    /// A `double` or a `float`.
    Float(f64, bool),
    /// A `char`.
    Char(u16),
    /// A text.
    Str(String),
    /// A name: a variable, a field, a class or the start of a package.
    Name(String),
    /// `this`.
    This,
    /// `target.name`.
    Field(Box<Expr>, String),
    /// `target[index]`.
    Index(Box<Expr>, Box<Expr>),
    /// `target.name(arguments)`, or `name(arguments)` of `this` without a target.
    Call(Option<Box<Expr>>, String, Vec<Expr>),
    /// `-x`, `!x`, `~x`.
    Unary(&'static str, Box<Expr>),
    /// `a + b` and the others.
    Binary(&'static str, Box<Expr>, Box<Expr>),
    /// `a ? b : c`.
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `(int) x`: to a primitive type. A cast to a class changes nothing and is dropped.
    Cast(String, Box<Expr>),
    /// `target = value`.
    Assign(Box<Expr>, Box<Expr>),
    /// `value instanceof Type`, which Kotlin writes `value is Type`.
    InstanceOf(Box<Expr>, String),
    /// `new Type(arguments)`: an object made by one of the class's constructors.
    New(String, Vec<Expr>),
    /// `new Type[length]` or `new Type[] {items}`: an array of `Type`, which may itself be one.
    NewArray(String, Option<Box<Expr>>, Vec<Expr>),
}

/// Why a lambda is not worked out: it is a class that the program would have to be given, and
/// the debugger cannot add classes to a program.
const NO_LAMBDAS: &str = "Lambdas and method references cannot be evaluated: the debugger cannot add a class to the program. Call a method of the program by name, or work out the pieces one by one.";

/// Reads `text` as one expression.
pub fn parse(text: &str) -> Result<Expr, String> {
    let tokens = lex(text)?;
    if tokens.is_empty() {
        return Err("The expression is empty.".to_owned());
    }
    if tokens
        .iter()
        .any(|token| matches!(token, Token::Op("->" | "::")))
    {
        return Err(NO_LAMBDAS.to_owned());
    }
    let mut parser = Parser { tokens, at: 0 };
    let expr = parser.assignment()?;
    match parser.tokens.get(parser.at) {
        None => Ok(expr),
        Some(token) => Err(format!("Unexpected {} in the expression.", show(token))),
    }
}

fn show(token: &Token) -> String {
    match token {
        Token::Name(name) => format!("\"{name}\""),
        Token::Op(op) => format!("\"{op}\""),
        Token::Int(..) | Token::Float(..) => "a number".to_owned(),
        Token::Char(_) | Token::Str(_) => "a text".to_owned(),
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

/// The levels of binary operators, the loosest first.
const LEVELS: &[&[&str]] = &[
    &["||"],
    &["&&"],
    &["|"],
    &["^"],
    &["&"],
    &["==", "!="],
    &["<", ">", "<=", ">="],
    &["<<", ">>", ">>>"],
    &["+", "-"],
    &["*", "/", "%"],
];

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn operator(&self) -> Option<&'static str> {
        match self.peek() {
            Some(Token::Op(op)) => Some(op),
            _ => None,
        }
    }

    fn eat(&mut self, op: &str) -> bool {
        if self.operator() == Some(op) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    /// Takes the next word when it is one of `names`.
    fn eat_name(&mut self, names: &[&str]) -> bool {
        match self.peek() {
            Some(Token::Name(name)) if names.contains(&name.as_str()) => {
                self.at += 1;
                true
            }
            _ => false,
        }
    }

    /// A name that may be qualified: `java.util.List`.
    fn qualified_name(&mut self) -> Result<String, String> {
        let Some(Token::Name(first)) = self.peek().cloned() else {
            return Err("Expected a type in the expression.".to_owned());
        };
        self.at += 1;
        let mut name = first;
        while self.operator() == Some(".") {
            let Some(Token::Name(next)) = self.tokens.get(self.at + 1).cloned() else {
                return Err("Expected a name after \".\" in the expression.".to_owned());
            };
            self.at += 2;
            name.push('.');
            name.push_str(&next);
        }
        Ok(name)
    }

    /// Takes `[]` as many times as it comes, and adds it to `name`.
    fn dimensions(&mut self, name: &mut String) {
        while self.operator() == Some("[") && self.tokens.get(self.at + 1) == Some(&Token::Op("]"))
        {
            self.at += 2;
            name.push_str("[]");
        }
    }

    /// A type: a name with the arguments of a generic type left out, and `[]` for each
    /// dimension of an array.
    fn type_name(&mut self) -> Result<String, String> {
        let mut name = self.qualified_name()?;
        self.skip_type_arguments()?;
        self.dimensions(&mut name);
        Ok(name)
    }

    /// Passes over `<...>` after a type, which the program does not keep.
    fn skip_type_arguments(&mut self) -> Result<(), String> {
        if self.operator() != Some("<") {
            return Ok(());
        }
        let mut depth = 0_usize;
        while let Some(token) = self.peek() {
            depth = match token {
                Token::Op("<") => depth + 1,
                Token::Op(">") => depth.saturating_sub(1),
                Token::Op(">>") => depth.saturating_sub(2),
                Token::Op(">>>") => depth.saturating_sub(3),
                Token::Name(_) | Token::Op("," | "." | "?" | "[" | "]") => depth,
                _ => return Err("Expected \">\" in the expression.".to_owned()),
            };
            self.at += 1;
            if depth == 0 {
                return Ok(());
            }
        }
        Err("Expected \">\" in the expression.".to_owned())
    }

    /// What follows `new`: the arguments of a constructor, or the length or the items of an
    /// array.
    fn creation(&mut self) -> Result<Expr, String> {
        let mut name = self.qualified_name()?;
        self.skip_type_arguments()?;
        if self.operator() == Some("(") {
            let arguments = self.arguments()?;
            if self.operator() == Some("{") {
                return Err(
                    "A class made on the spot cannot be created in an expression.".to_owned(),
                );
            }
            return Ok(Expr::New(name, arguments));
        }
        self.expect("[")?;
        if self.eat("]") {
            // The type of `new T[][] {items}` is `T[]`, whose items are listed.
            self.dimensions(&mut name);
            self.expect("{")?;
            let mut items = Vec::new();
            while !self.eat("}") {
                items.push(self.assignment()?);
                if self.operator() != Some("}") {
                    self.expect(",")?;
                }
            }
            return Ok(Expr::NewArray(name, None, items));
        }
        let length = self.assignment()?;
        self.expect("]")?;
        self.dimensions(&mut name);
        Ok(Expr::NewArray(name, Some(Box::new(length)), Vec::new()))
    }

    fn expect(&mut self, op: &str) -> Result<(), String> {
        if self.eat(op) {
            Ok(())
        } else {
            Err(format!("Expected \"{op}\" in the expression."))
        }
    }

    fn assignment(&mut self) -> Result<Expr, String> {
        let target = self.conditional()?;
        if self.eat("=") {
            let value = self.assignment()?;
            return Ok(Expr::Assign(Box::new(target), Box::new(value)));
        }
        Ok(target)
    }

    fn conditional(&mut self) -> Result<Expr, String> {
        let condition = self.binary(0)?;
        if !self.eat("?") {
            return Ok(condition);
        }
        let then = self.assignment()?;
        self.expect(":")?;
        let otherwise = self.conditional()?;
        Ok(Expr::Conditional(
            Box::new(condition),
            Box::new(then),
            Box::new(otherwise),
        ))
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        let Some(operators) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        loop {
            if operators.contains(&"<") && self.eat_name(&["instanceof", "is"]) {
                let kind = self.type_name()?;
                if matches!(self.peek(), Some(Token::Name(_))) {
                    return Err("A name cannot be given to the value in an expression.".to_owned());
                }
                left = Expr::InstanceOf(Box::new(left), kind);
            } else if let Some(op) = self.operator().filter(|op| operators.contains(op)) {
                self.at += 1;
                let right = self.binary(level + 1)?;
                left = Expr::Binary(op, Box::new(left), Box::new(right));
            } else {
                return Ok(left);
            }
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if let Some(op @ ("-" | "+" | "!" | "~")) = self.operator() {
            self.at += 1;
            let operand = self.unary()?;
            return Ok(Expr::Unary(op, Box::new(operand)));
        }
        if let Some(cast) = self.cast()? {
            return Ok(cast);
        }
        self.postfix()
    }

    /// `(type) operand`, when the parenthesis starts a cast: a primitive type always, a
    /// class when what follows can only be an operand.
    fn cast(&mut self) -> Result<Option<Expr>, String> {
        if self.operator() != Some("(") {
            return Ok(None);
        }
        let Some(Token::Name(name)) = self.tokens.get(self.at + 1).cloned() else {
            return Ok(None);
        };
        // The type may be a qualified name, or an array.
        let mut end = self.at + 2;
        while matches!(self.tokens.get(end), Some(Token::Op("."))) {
            end += 2;
        }
        if !matches!(self.tokens.get(end), Some(Token::Op(")"))) {
            return Ok(None);
        }
        let primitive = PRIMITIVES.contains(&name.as_str());
        let operand_follows = match self.tokens.get(end + 1) {
            Some(
                Token::Name(_) | Token::Int(..) | Token::Float(..) | Token::Char(_) | Token::Str(_),
            ) => true,
            Some(Token::Op(op)) => {
                matches!(*op, "(" | "!" | "~") || (primitive && matches!(*op, "-" | "+"))
            }
            None => false,
        };
        let class = name.chars().next().is_some_and(char::is_uppercase);
        if !operand_follows || !(primitive || class) {
            return Ok(None);
        }
        self.at = end + 1;
        let operand = self.unary()?;
        Ok(Some(if primitive {
            Expr::Cast(name, Box::new(operand))
        } else {
            operand
        }))
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.primary()?;
        loop {
            if self.eat(".") {
                let Some(Token::Name(name)) = self.peek().cloned() else {
                    return Err("Expected a name after \".\" in the expression.".to_owned());
                };
                self.at += 1;
                expr = if self.operator() == Some("(") {
                    let arguments = self.arguments()?;
                    Expr::Call(Some(Box::new(expr)), name, arguments)
                } else {
                    Expr::Field(Box::new(expr), name)
                };
            } else if self.eat("[") {
                let index = self.assignment()?;
                self.expect("]")?;
                expr = Expr::Index(Box::new(expr), Box::new(index));
            } else {
                return Ok(expr);
            }
        }
    }

    fn arguments(&mut self) -> Result<Vec<Expr>, String> {
        self.expect("(")?;
        let mut arguments = Vec::new();
        if self.eat(")") {
            return Ok(arguments);
        }
        loop {
            arguments.push(self.assignment()?);
            if self.eat(")") {
                return Ok(arguments);
            }
            self.expect(",")?;
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let Some(token) = self.peek().cloned() else {
            return Err("The expression ends too soon.".to_owned());
        };
        self.at += 1;
        match token {
            Token::Int(number, long) => Ok(Expr::Int(number, long)),
            Token::Float(number, single) => Ok(Expr::Float(number, single)),
            Token::Char(unit) => Ok(Expr::Char(unit)),
            Token::Str(text) => Ok(Expr::Str(text)),
            Token::Name(name) => match name.as_str() {
                "null" => Ok(Expr::Null),
                "true" => Ok(Expr::Bool(true)),
                "false" => Ok(Expr::Bool(false)),
                "this" => Ok(Expr::This),
                "new" => self.creation(),
                _ if self.operator() == Some("(") => {
                    let arguments = self.arguments()?;
                    Ok(Expr::Call(None, name, arguments))
                }
                _ => Ok(Expr::Name(name)),
            },
            Token::Op("(") => {
                let inner = self.assignment()?;
                self.expect(")")?;
                Ok(inner)
            }
            other @ Token::Op(_) => Err(format!("Unexpected {} in the expression.", show(&other))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> Expr {
        Expr::Name(text.to_owned())
    }

    #[test]
    fn operators_bind_the_way_java_binds_them() {
        let expr = parse("a + b * 2 == c && !d").expect("parses");
        let sum = Expr::Binary(
            "+",
            Box::new(name("a")),
            Box::new(Expr::Binary(
                "*",
                Box::new(name("b")),
                Box::new(Expr::Int(2, false)),
            )),
        );
        assert_eq!(
            expr,
            Expr::Binary(
                "&&",
                Box::new(Expr::Binary("==", Box::new(sum), Box::new(name("c")))),
                Box::new(Expr::Unary("!", Box::new(name("d"))))
            )
        );
    }

    #[test]
    fn a_chain_of_fields_calls_and_indexes_is_read_left_to_right() {
        let expr = parse("list.get(i).name[0]").expect("parses");
        let call = Expr::Call(
            Some(Box::new(name("list"))),
            "get".to_owned(),
            vec![Expr::Name("i".to_owned())],
        );
        let field = Expr::Field(Box::new(call), "name".to_owned());
        assert_eq!(
            expr,
            Expr::Index(Box::new(field), Box::new(Expr::Int(0, false)))
        );
        assert_eq!(
            parse("size()").expect("parses"),
            Expr::Call(None, "size".to_owned(), Vec::new())
        );
    }

    #[test]
    fn a_cast_to_a_primitive_is_kept_and_to_a_class_is_dropped() {
        assert_eq!(
            parse("(int) x").expect("parses"),
            Expr::Cast("int".to_owned(), Box::new(name("x")))
        );
        assert_eq!(
            parse("(String) x").expect("parses"),
            Expr::Name("x".to_owned())
        );
        // A parenthesis that is no cast stays one.
        assert_eq!(
            parse("(a) - b").expect("parses"),
            Expr::Binary("-", Box::new(name("a")), Box::new(name("b")))
        );
    }

    #[test]
    fn conditionals_and_assignments_nest_to_the_right() {
        let expr = parse("a ? b : c ? d : e").expect("parses");
        assert!(
            matches!(expr, Expr::Conditional(_, _, otherwise) if matches!(*otherwise, Expr::Conditional(..)))
        );
        let expr = parse("x = y = 1").expect("parses");
        assert!(matches!(expr, Expr::Assign(_, value) if matches!(*value, Expr::Assign(..))));
    }

    #[test]
    fn instanceof_binds_like_a_comparison_and_names_a_type_without_its_arguments() {
        let expr = parse("a instanceof java.util.List<String> && b").expect("parses");
        assert_eq!(
            expr,
            Expr::Binary(
                "&&",
                Box::new(Expr::InstanceOf(
                    Box::new(name("a")),
                    "java.util.List".to_owned()
                )),
                Box::new(name("b"))
            )
        );
        assert_eq!(
            parse("a is int[]").expect("parses"),
            Expr::InstanceOf(Box::new(name("a")), "int[]".to_owned())
        );
        assert_eq!(
            parse("x instanceof Map<String, List<Integer>>").expect("parses"),
            Expr::InstanceOf(Box::new(name("x")), "Map".to_owned())
        );
        // A pattern would have to bind a variable of the program.
        assert!(parse("a instanceof Foo f").is_err());
    }

    #[test]
    fn new_makes_objects_and_arrays() {
        assert_eq!(
            parse("new java.util.ArrayList<>(3)").expect("parses"),
            Expr::New("java.util.ArrayList".to_owned(), vec![Expr::Int(3, false)])
        );
        assert_eq!(
            parse("new int[n + 1]").expect("parses"),
            Expr::NewArray(
                "int".to_owned(),
                Some(Box::new(Expr::Binary(
                    "+",
                    Box::new(name("n")),
                    Box::new(Expr::Int(1, false))
                ))),
                Vec::new()
            )
        );
        assert_eq!(
            parse("new String[] {\"a\", \"b\",}").expect("parses"),
            Expr::NewArray(
                "String".to_owned(),
                None,
                vec![Expr::Str("a".to_owned()), Expr::Str("b".to_owned())]
            )
        );
        assert!(parse("new Foo() { }").is_err());
    }

    #[test]
    fn lambdas_and_method_references_say_why_they_cannot_be_worked_out() {
        for text in ["x -> x * 2", "list.map(String::length)", "(a, b) -> a + b"] {
            let message = parse(text).expect_err(text);
            assert!(message.contains("Lambdas"), "{message}");
        }
    }

    #[test]
    fn what_is_not_an_expression_says_why() {
        for bad in [
            "", "1 +", "a b", "foo(", "new", "a.", ")", "new Foo(", "new int[",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
