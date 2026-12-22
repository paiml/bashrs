impl BashParser {
    /// Issue #93: Parse a command used as a condition in if/while statements
    /// Similar to parse_command but stops at `then`, `do`, and doesn't include redirections
    pub(crate) fn parse_condition_command(&mut self) -> ParseResult<BashStmt> {
        let env_prefixes = self.collect_env_prefixes();
        let cmd_name = self.consume_command_name()?;

        // Build the full name with env prefixes: "IFS= read" or "LC_ALL=C sort"
        let name = if env_prefixes.is_empty() {
            cmd_name
        } else {
            let mut full = env_prefixes.join(" ");
            full.push(' ');
            full.push_str(&cmd_name);
            full
        };

        let mut args = Vec::new();
        let mut redirects = Vec::new();

        // Parse arguments until semicolon, newline, then, do, or special tokens
        while !self.at_condition_arg_boundary() {
            if let Some(redir) = self.try_parse_condition_redirect()? {
                redirects.push(redir);
            } else {
                args.push(self.parse_expression()?);
            }
        }

        Ok(BashStmt::Command {
            name,
            args,
            redirects,
            span: Span::new(self.current_line, 0, self.current_line, 0),
        })
    }

    /// Collect env prefix assignments before a command: `IFS= read`, `LC_ALL=C sort`
    fn collect_env_prefixes(&mut self) -> Vec<String> {
        let mut env_prefixes = Vec::new();
        while matches!(self.peek(), Some(Token::Identifier(_)))
            && self.peek_ahead(1) == Some(&Token::Assign)
        {
            let var_name = if let Some(Token::Identifier(n)) = self.peek() {
                n.clone()
            } else {
                break;
            };
            self.advance(); // consume identifier
            let assign_idx = self.position;
            self.advance(); // consume =

            let value = self.consume_adjacent_value(assign_idx);
            if value.is_empty() {
                env_prefixes.push(format!("{var_name}="));
            } else {
                env_prefixes.push(format!("{var_name}={value}"));
            }
        }
        env_prefixes
    }

    /// Consume an adjacent token value for env prefix assignments.
    /// Returns empty string if no adjacent value.
    fn consume_adjacent_value(&mut self, assign_idx: usize) -> String {
        if !self.tokens_adjacent(assign_idx) {
            return String::new();
        }
        match self.peek() {
            Some(Token::Identifier(id)) => {
                let v = id.clone();
                self.advance();
                v
            }
            Some(Token::String(s)) => {
                let v = s.clone();
                self.advance();
                v
            }
            Some(Token::Number(n)) => {
                let v = n.to_string();
                self.advance();
                v
            }
            _ => String::new(),
        }
    }

    /// Consume and return the command name token.
    fn consume_command_name(&mut self) -> ParseResult<String> {
        match self.peek() {
            Some(Token::Identifier(n)) => {
                let cmd = n.clone();
                self.advance();
                Ok(cmd)
            }
            Some(Token::String(s)) => {
                let cmd = s.clone();
                self.advance();
                Ok(cmd)
            }
            Some(Token::Variable(v)) => {
                let cmd = format!("${v}");
                self.advance();
                Ok(cmd)
            }
            _ => Err(self.syntax_error("command name")),
        }
    }

    /// Check if we've reached a boundary token that ends condition command arguments.
    /// Stop at standalone & (background) but NOT &> (combined redirect).
    fn at_condition_arg_boundary(&self) -> bool {
        if self.is_at_end() {
            return true;
        }
        match self.peek() {
            Some(
                Token::Newline
                | Token::Semicolon
                | Token::Then
                | Token::Do
                | Token::Pipe
                | Token::And
                | Token::Or
                | Token::RightParen
                | Token::Comment(_),
            ) => true,
            Some(Token::Ampersand) => !matches!(self.peek_ahead(1), Some(Token::Gt)),
            _ => false,
        }
    }

    /// Try to parse a redirection at the current position.
    /// Returns `Ok(Some(redirect))` if a redirect was parsed,
    /// `Ok(None)` if no redirect pattern matched (caller should parse an argument).
    fn try_parse_condition_redirect(&mut self) -> ParseResult<Option<Redirect>> {
        // fd>& fd duplication: 2>&1
        if matches!(self.peek(), Some(Token::Number(_)))
            && matches!(self.peek_ahead(1), Some(Token::Gt))
            && matches!(self.peek_ahead(2), Some(Token::Ampersand))
            && matches!(self.peek_ahead(3), Some(Token::Number(_)))
        {
            return self.parse_fd_to_fd_redirect().map(Some);
        }
        // fd> redirect: 2>file
        if matches!(self.peek(), Some(Token::Number(_)))
            && matches!(self.peek_ahead(1), Some(Token::Gt))
        {
            self.advance();
            self.advance();
            let target = self.parse_redirect_target()?;
            return Ok(Some(Redirect::Error { target }));
        }
        // &> combined redirect
        if matches!(self.peek(), Some(Token::Ampersand))
            && matches!(self.peek_ahead(1), Some(Token::Gt))
        {
            self.advance();
            self.advance();
            let target = self.parse_redirect_target()?;
            return Ok(Some(Redirect::Combined { target }));
        }
        // >&fd duplication shorthand: >&2
        if matches!(self.peek(), Some(Token::Gt))
            && matches!(self.peek_ahead(1), Some(Token::Ampersand))
            && matches!(self.peek_ahead(2), Some(Token::Number(_)))
        {
            return self.parse_gt_ampersand_fd_redirect().map(Some);
        }
        // Simple > redirect
        if matches!(self.peek(), Some(Token::Gt)) {
            self.advance();
            let target = self.parse_redirect_target()?;
            return Ok(Some(Redirect::Output { target }));
        }
        // >> append redirect
        if matches!(self.peek(), Some(Token::GtGt)) {
            self.advance();
            let target = self.parse_redirect_target()?;
            return Ok(Some(Redirect::Append { target }));
        }
        // < input redirect
        if matches!(self.peek(), Some(Token::Lt)) {
            self.advance();
            let target = self.parse_redirect_target()?;
            return Ok(Some(Redirect::Input { target }));
        }
        Ok(None)
    }

    /// Parse `N>&M` fd-to-fd duplication redirect.
    fn parse_fd_to_fd_redirect(&mut self) -> ParseResult<Redirect> {
        let from_fd = if let Some(Token::Number(n)) = self.peek() {
            *n as i32
        } else {
            unreachable!()
        };
        self.advance(); // number
        self.advance(); // >
        self.advance(); // &
        let to_fd = if let Some(Token::Number(n)) = self.peek() {
            *n as i32
        } else {
            unreachable!()
        };
        self.advance();
        Ok(Redirect::Duplicate { from_fd, to_fd })
    }

    /// Parse `>&N` fd duplication shorthand (stdout to fd N).
    fn parse_gt_ampersand_fd_redirect(&mut self) -> ParseResult<Redirect> {
        self.advance(); // consume '>'
        self.advance(); // consume '&'
        let to_fd = if let Some(Token::Number(n)) = self.peek() {
            *n as i32
        } else {
            unreachable!()
        };
        self.advance();
        Ok(Redirect::Duplicate { from_fd: 1, to_fd })
    }

    /// Parse the inside of `[ ]` or `[[ ]]`, up to but not including the
    /// closing bracket. AND (`&&`, `-a`) binds tighter than OR (`||`, `-o`).
    pub(crate) fn parse_test_body(&mut self, double: bool) -> ParseResult<TestExpr> {
        if !double && self.at_negated_pair() {
            self.advance(); // consume '!'
            // `! (a -a b)` is `! a -o ! b`, which needs no parentheses
            let not = |test: Box<TestExpr>| Box::new(TestExpr::Not(test));
            return Ok(match self.parse_test_body(double)? {
                TestExpr::And(a, b) => TestExpr::Or(not(a), not(b)),
                TestExpr::Or(a, b) => TestExpr::And(not(a), not(b)),
                other => TestExpr::Not(Box::new(other)),
            });
        }
        let mut expr = self.parse_test_and(double)?;
        while self.at_test_connective(double, &Token::Or, "-o") {
            self.advance();
            let right = self.parse_test_and(double)?;
            expr = TestExpr::Or(Box::new(expr), Box::new(right));
        }
        Ok(expr)
    }

    fn parse_test_and(&mut self, double: bool) -> ParseResult<TestExpr> {
        let mut expr = self.parse_test_condition(double)?;
        while self.at_test_connective(double, &Token::And, "-a") {
            self.advance();
            let right = self.parse_test_condition(double)?;
            expr = TestExpr::And(Box::new(expr), Box::new(right));
        }
        Ok(expr)
    }

    /// `[ ! a -a b ]`: with exactly four words, `[` negates the whole pair.
    /// With more words `!` belongs to the first test only.
    fn at_negated_pair(&self) -> bool {
        self.check(&Token::Not)
            && matches!(self.peek_ahead(2), Some(Token::Identifier(s)) if s == "-a" || s == "-o")
            && self.peek_ahead(4) == Some(&Token::RightBracket)
    }

    /// `[[ ]]` joins tests with `&&` and `||`; `[ ]` joins them with `-a` and `-o`.
    fn at_test_connective(&self, double: bool, token: &Token, flag: &str) -> bool {
        if double {
            self.check(token)
        } else {
            matches!(self.peek(), Some(Token::Identifier(s)) if s == flag)
        }
    }

    /// Parse one test: a negation, a `( )` group, a unary test or a comparison.
    fn parse_test_condition(&mut self, double: bool) -> ParseResult<TestExpr> {
        // Issue #62: Handle negation operator ! at the start of test condition
        if self.check(&Token::Not) {
            self.advance(); // consume '!'
            let inner = self.parse_test_condition(double)?;
            return Ok(TestExpr::Not(Box::new(inner)));
        }
        if double && self.check(&Token::LeftParen) {
            self.advance(); // consume '('
            let inner = self.parse_test_body(double)?;
            self.expect(Token::RightParen)?;
            return Ok(inner);
        }
        if let Some(op) = self.peek_unary_test_operator() {
            self.advance(); // consume operator
            let operand = self.parse_test_operand(double)?;
            return Ok(Self::unary_test(op, operand));
        }
        let left = self.parse_test_operand(double)?;
        self.parse_binary_test(left, double)
    }

    /// The letter of the unary operator at the current token, if there is one.
    fn peek_unary_test_operator(&self) -> Option<char> {
        let Some(Token::Identifier(word)) = self.peek() else {
            return None;
        };
        let mut letters = word.strip_prefix('-')?.chars();
        let op = letters.next()?;
        let known = "nzefdrwxsvLhpbcgkutOGNS".contains(op);
        (known && letters.next().is_none()).then_some(op)
    }

    fn unary_test(op: char, operand: BashExpr) -> TestExpr {
        match op {
            'n' => TestExpr::StringNonEmpty(operand),
            'z' => TestExpr::StringEmpty(operand),
            'e' => TestExpr::FileExists(operand),
            'd' => TestExpr::FileDirectory(operand),
            'r' => TestExpr::FileReadable(operand),
            'w' => TestExpr::FileWritable(operand),
            'x' => TestExpr::FileExecutable(operand),
            _ => TestExpr::UnaryOp(op, operand),
        }
    }

    /// Parse an operand. `[[ ]]` does no filename expansion, so a glob there is
    /// plain text unless it is the right side of `==` or `!=`.
    fn parse_test_operand(&mut self, double: bool) -> ParseResult<BashExpr> {
        match self.parse_expression()? {
            BashExpr::Glob(text) if double => Ok(BashExpr::Literal(text)),
            other => Ok(other),
        }
    }

    /// Parse what follows the left operand: a comparison, or nothing, in which
    /// case the test is "is this string non-empty".
    fn parse_binary_test(&mut self, left: BashExpr, double: bool) -> ParseResult<TestExpr> {
        let op = match self.peek() {
            Some(Token::Assign | Token::Eq) => "=".to_string(),
            Some(Token::Ne) => "!=".to_string(),
            Some(Token::Lt) => "<".to_string(),
            Some(Token::Gt) => ">".to_string(),
            Some(Token::Identifier(word)) => word.clone(),
            _ => return Ok(TestExpr::StringNonEmpty(left)),
        };
        // The lexer puts the whole regex in the operator token.
        if let Some(regex) = op.strip_prefix("=~ ") {
            self.advance();
            return Ok(TestExpr::RegexMatch(left, regex.to_string()));
        }
        let build: fn(BashExpr, BashExpr) -> TestExpr = match op.as_str() {
            "=" | "!=" => return self.parse_string_equality(left, op == "=", double),
            "<" => TestExpr::StringLt,
            ">" => TestExpr::StringGt,
            "-eq" => TestExpr::IntEq,
            "-ne" => TestExpr::IntNe,
            "-lt" => TestExpr::IntLt,
            "-le" => TestExpr::IntLe,
            "-gt" => TestExpr::IntGt,
            "-ge" => TestExpr::IntGe,
            _ => return Ok(TestExpr::StringNonEmpty(left)),
        };
        self.advance();
        Ok(build(left, self.parse_test_operand(double)?))
    }

    fn parse_string_equality(
        &mut self,
        left: BashExpr,
        equal: bool,
        double: bool,
    ) -> ParseResult<TestExpr> {
        self.advance(); // consume the operator

        // An unquoted `@(a|b)` is a pattern, but the lexer reads it as a plain word.
        let extended =
            matches!(self.peek(), Some(Token::Identifier(word)) if is_extended_glob(word));
        let right = match self.parse_expression()? {
            BashExpr::Literal(word) if extended => BashExpr::Glob(word),
            other => other,
        };
        Ok(match (right, equal) {
            (BashExpr::Glob(pattern), true) if double => TestExpr::PatternEq(left, pattern),
            (BashExpr::Glob(pattern), false) if double => TestExpr::PatternNe(left, pattern),
            (right, true) => TestExpr::StringEq(left, right),
            (right, false) => TestExpr::StringNe(left, right),
        })
    }
}

/// Whether a pattern uses bash's `@(…)`, `+(…)`, `?(…)`, `*(…)` or `!(…)`.
pub(crate) fn is_extended_glob(pattern: &str) -> bool {
    ["@(", "+(", "?(", "*(", "!("]
        .iter()
        .any(|opener| pattern.contains(opener))
}
