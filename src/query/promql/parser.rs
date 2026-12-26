use super::lexer::{Token, tokenize};
use crate::tsdb::labels::{MatchOp, Matcher};

#[derive(Clone, Debug)]
pub enum Expr {
    Number(f64),
    String(String),
    Selector(Selector),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        modifier: Modifier,
        matching: VectorMatching,
    },
    Aggregate {
        op: AggOp,
        expr: Box<Expr>,
        param: Option<Box<Expr>>,
        grouping: Grouping,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
}

#[derive(Clone, Debug)]
pub struct Selector {
    pub matchers: Vec<Matcher>,
    pub range_ms: Option<i64>,
    pub offset_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Plus,
    Minus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    And,
    Or,
    Unless,
}

impl BinaryOp {
    pub fn is_comparison(&self) -> bool {
        matches!(
            self,
            BinaryOp::Eq | BinaryOp::Neq | BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte
        )
    }

    pub fn is_set(&self) -> bool {
        matches!(self, BinaryOp::And | BinaryOp::Or | BinaryOp::Unless)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    None,
    Bool,
}

#[derive(Clone, Debug, Default)]
pub struct VectorMatching {
    pub on: bool,
    pub labels: Vec<String>,
    pub group_left: bool,
    pub group_right: bool,
    pub include: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggOp {
    Sum,
    Avg,
    Min,
    Max,
    Count,
    Stddev,
    Stdvar,
    Topk,
    Bottomk,
    Quantile,
    CountValues,
    Group,
}

impl AggOp {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "sum" => AggOp::Sum,
            "avg" => AggOp::Avg,
            "min" => AggOp::Min,
            "max" => AggOp::Max,
            "count" => AggOp::Count,
            "stddev" => AggOp::Stddev,
            "stdvar" => AggOp::Stdvar,
            "topk" => AggOp::Topk,
            "bottomk" => AggOp::Bottomk,
            "quantile" => AggOp::Quantile,
            "count_values" => AggOp::CountValues,
            "group" => AggOp::Group,
            _ => return None,
        })
    }

    fn takes_param(&self) -> bool {
        matches!(
            self,
            AggOp::Topk | AggOp::Bottomk | AggOp::Quantile | AggOp::CountValues
        )
    }
}

#[derive(Clone, Debug, Default)]
pub enum Grouping {
    #[default]
    None,
    By(Vec<String>),
    Without(Vec<String>),
}

pub fn parse(input: &str) -> Result<Expr, String> {
    let tokens = tokenize(input)?;
    let mut parser = Parser { tokens, position: 0 };
    let expr = parser.parse_expr(0)?;
    if parser.position < parser.tokens.len() {
        return Err(format!("unexpected token {:?}", parser.tokens[parser.position]));
    }
    Ok(expr)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        if token.is_some() {
            self.position += 1;
        }
        token
    }

    fn expect(&mut self, expected: Token) -> Result<(), String> {
        match self.next() {
            Some(token) if token == expected => Ok(()),
            other => Err(format!("expected {:?}, got {other:?}", expected)),
        }
    }

    fn peek_ident(&self, text: &str) -> bool {
        matches!(self.peek(), Some(Token::Ident(value)) if value == text)
    }

    fn parse_expr(&mut self, min_precedence: u8) -> Result<Expr, String> {
        let mut lhs = self.parse_unary()?;
        while let Some((op, precedence, right_associative)) = self.peek_binary_op() {
            if precedence < min_precedence {
                break;
            }
            self.next();
            let mut modifier = Modifier::None;
            if self.peek_ident("bool") {
                self.next();
                modifier = Modifier::Bool;
            }
            let mut matching = VectorMatching::default();
            if self.peek_ident("on") || self.peek_ident("ignoring") {
                let on = self.peek_ident("on");
                self.next();
                matching.on = on;
                matching.labels = self.parse_label_list()?;
            }
            if self.peek_ident("group_left") {
                self.next();
                matching.group_left = true;
                if matches!(self.peek(), Some(Token::LParen)) {
                    matching.include = self.parse_label_list()?;
                }
            } else if self.peek_ident("group_right") {
                self.next();
                matching.group_right = true;
                if matches!(self.peek(), Some(Token::LParen)) {
                    matching.include = self.parse_label_list()?;
                }
            }
            let next_min = if right_associative { precedence } else { precedence + 1 };
            let rhs = self.parse_expr(next_min)?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                modifier,
                matching,
            };
        }
        Ok(lhs)
    }

    fn peek_binary_op(&self) -> Option<(BinaryOp, u8, bool)> {
        match self.peek()? {
            Token::Ident(name) if name == "or" => Some((BinaryOp::Or, 1, false)),
            Token::Ident(name) if name == "and" => Some((BinaryOp::And, 2, false)),
            Token::Ident(name) if name == "unless" => Some((BinaryOp::Unless, 2, false)),
            Token::Eq => Some((BinaryOp::Eq, 3, false)),
            Token::Neq => Some((BinaryOp::Neq, 3, false)),
            Token::Lt => Some((BinaryOp::Lt, 3, false)),
            Token::Lte => Some((BinaryOp::Lte, 3, false)),
            Token::Gt => Some((BinaryOp::Gt, 3, false)),
            Token::Gte => Some((BinaryOp::Gte, 3, false)),
            Token::Plus => Some((BinaryOp::Add, 4, false)),
            Token::Minus => Some((BinaryOp::Sub, 4, false)),
            Token::Star => Some((BinaryOp::Mul, 5, false)),
            Token::Slash => Some((BinaryOp::Div, 5, false)),
            Token::Percent => Some((BinaryOp::Mod, 5, false)),
            Token::Caret => Some((BinaryOp::Pow, 6, true)),
            _ => None,
        }
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Some(Token::Minus) => {
                self.next();
                Ok(Expr::Unary {
                    op: UnaryOp::Minus,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            Some(Token::Plus) => {
                self.next();
                Ok(Expr::Unary {
                    op: UnaryOp::Plus,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Token::Number(value)) => Ok(Expr::Number(value)),
            Some(Token::Str(value)) => Ok(Expr::String(value)),
            Some(Token::LParen) => {
                let expr = self.parse_expr(0)?;
                self.expect(Token::RParen)?;
                Ok(expr)
            }
            Some(Token::LBrace) => self.parse_selector(None),
            Some(Token::Ident(name)) => {
                if let Some(op) = AggOp::from_name(&name)
                    && (matches!(self.peek(), Some(Token::LParen))
                        || self.peek_ident("by")
                        || self.peek_ident("without"))
                {
                    return self.parse_aggregate(op);
                }
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.parse_call(name)
                } else {
                    self.parse_selector(Some(name))
                }
            }
            Some(Token::Duration(ms)) => Ok(Expr::Number(ms as f64 / 1000.0)),
            other => Err(format!("unexpected token {other:?}")),
        }
    }

    fn parse_aggregate(&mut self, op: AggOp) -> Result<Expr, String> {
        let mut grouping = Grouping::None;
        if self.peek_ident("by") || self.peek_ident("without") {
            grouping = self.parse_grouping()?;
        }
        self.expect(Token::LParen)?;
        let first = self.parse_expr(0)?;
        let (param, expr) = if op.takes_param() {
            self.expect(Token::Comma)?;
            let expr = self.parse_expr(0)?;
            (Some(Box::new(first)), Box::new(expr))
        } else {
            (None, Box::new(first))
        };
        self.expect(Token::RParen)?;
        if matches!(grouping, Grouping::None) && (self.peek_ident("by") || self.peek_ident("without")) {
            grouping = self.parse_grouping()?;
        }
        Ok(Expr::Aggregate {
            op,
            expr,
            param,
            grouping,
        })
    }

    fn parse_grouping(&mut self) -> Result<Grouping, String> {
        let by = self.peek_ident("by");
        self.next();
        let labels = self.parse_label_list()?;
        Ok(if by {
            Grouping::By(labels)
        } else {
            Grouping::Without(labels)
        })
    }

    fn parse_label_list(&mut self) -> Result<Vec<String>, String> {
        self.expect(Token::LParen)?;
        let mut labels = Vec::new();
        loop {
            match self.next() {
                Some(Token::RParen) => break,
                Some(Token::Ident(name)) => labels.push(name),
                other => return Err(format!("expected label name, got {other:?}")),
            }
            if matches!(self.peek(), Some(Token::Comma)) {
                self.next();
            }
        }
        Ok(labels)
    }

    fn parse_call(&mut self, name: String) -> Result<Expr, String> {
        self.expect(Token::LParen)?;
        let mut args = Vec::new();
        if matches!(self.peek(), Some(Token::RParen)) {
            self.next();
            return Ok(Expr::Call { name, args });
        }
        loop {
            args.push(self.parse_expr(0)?);
            match self.next() {
                Some(Token::Comma) => continue,
                Some(Token::RParen) => break,
                other => return Err(format!("expected ',' or ')' in call, got {other:?}")),
            }
        }
        Ok(Expr::Call { name, args })
    }

    fn parse_selector(&mut self, metric: Option<String>) -> Result<Expr, String> {
        let mut matchers = Vec::new();
        if let Some(metric) = metric {
            matchers.push(Matcher::equal("__name__", metric));
        }
        if matches!(self.peek(), Some(Token::LBrace)) {
            self.next();
            loop {
                match self.peek() {
                    Some(Token::RBrace) => {
                        self.next();
                        break;
                    }
                    Some(Token::Ident(_)) => {
                        let Some(Token::Ident(name)) = self.next() else {
                            unreachable!()
                        };
                        let op = match self.next() {
                            Some(Token::Eq) => MatchOp::Equal,
                            Some(Token::Neq) => MatchOp::NotEqual,
                            Some(Token::EqRegex) => MatchOp::Regex,
                            Some(Token::NeqRegex) => MatchOp::NotRegex,
                            other => return Err(format!("expected matcher operator, got {other:?}")),
                        };
                        let value = match self.next() {
                            Some(Token::Str(value)) => value,
                            other => return Err(format!("expected string matcher value, got {other:?}")),
                        };
                        matchers.push(Matcher::new(name, op, value)?);
                    }
                    other => return Err(format!("expected label matcher, got {other:?}")),
                }
                if matches!(self.peek(), Some(Token::Comma)) {
                    self.next();
                }
            }
        }
        let mut range_ms = None;
        if matches!(self.peek(), Some(Token::LBracket)) {
            self.next();
            let duration = match self.next() {
                Some(Token::Duration(ms)) => ms,
                other => return Err(format!("expected range duration, got {other:?}")),
            };
            range_ms = Some(duration);
            self.expect(Token::RBracket)?;
        }
        let mut offset_ms = 0i64;
        if self.peek_ident("offset") {
            self.next();
            let negative = if matches!(self.peek(), Some(Token::Minus)) {
                self.next();
                true
            } else {
                false
            };
            let duration = match self.next() {
                Some(Token::Duration(ms)) => ms,
                other => return Err(format!("expected offset duration, got {other:?}")),
            };
            offset_ms = if negative { -duration } else { duration };
        }
        Ok(Expr::Selector(Selector {
            matchers,
            range_ms,
            offset_ms,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_selectors_and_functions() {
        let expr = parse("rate(http_requests_total{job=\"api\", code=~\"5..\"}[5m])").unwrap();
        match expr {
            Expr::Call { name, args } => {
                assert_eq!(name, "rate");
                assert_eq!(args.len(), 1);
                match &args[0] {
                    Expr::Selector(selector) => {
                        assert_eq!(selector.range_ms, Some(300_000));
                        assert_eq!(selector.matchers.len(), 3);
                    }
                    other => panic!("unexpected {other:?}"),
                }
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_aggregations_and_binary_ops() {
        let expr = parse("sum by (job) (rate(x[5m])) / on (job) group_left sum(y) * 2").unwrap();
        match expr {
            Expr::Binary {
                op: BinaryOp::Mul, lhs, ..
            } => {
                assert!(matches!(*lhs, Expr::Binary { op: BinaryOp::Div, .. }));
            }
            other => panic!("unexpected {other:?}"),
        }
        let expr = parse("topk(5, sum(metric) by (job))").unwrap();
        assert!(matches!(expr, Expr::Aggregate { op: AggOp::Topk, .. }));
    }

    #[test]
    fn parses_durations_and_offsets() {
        let expr = parse("metric offset 1h30m").unwrap();
        match expr {
            Expr::Selector(selector) => assert_eq!(selector.offset_ms, 5_400_000),
            other => panic!("unexpected {other:?}"),
        }
        assert!(parse("1 +").is_err());
    }
}
