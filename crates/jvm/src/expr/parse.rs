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
}

/// Reads `text` as one expression.
pub fn parse(text: &str) -> Result<Expr, String> {
    let tokens = lex(text)?;
    if tokens.is_empty() {
        return Err("The expression is empty.".to_owned());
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
        while let Some(op) = self.operator().filter(|op| operators.contains(op)) {
            self.at += 1;
            let right = self.binary(level + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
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
                "new" => Err("Creating objects is not supported in expressions.".to_owned()),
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
    fn what_is_not_an_expression_says_why() {
        for bad in ["", "1 +", "a b", "foo(", "new Foo()", "a.", ")"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
