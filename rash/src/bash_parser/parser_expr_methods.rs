impl BashParser {

    /// Parse a condition: one test or command, or several joined by `&&` and `||`.
    /// The shell gives the two equal precedence and groups them from the left.
    pub(crate) fn parse_test_expression(&mut self) -> ParseResult<BashExpr> {
        // Helper to extract TestExpr from BashExpr::Test, or wrap in StringNonEmpty
        fn unwrap_test(expr: BashExpr) -> Box<TestExpr> {
            match expr {
                BashExpr::Test(inner) => inner,
                other => Box::new(TestExpr::StringNonEmpty(other)),
            }
        }

        let mut left = self.parse_single_condition()?;
        while self.check(&Token::And) || self.check(&Token::Or) {
            let is_and = self.check(&Token::And);
            self.advance();
            let right = unwrap_test(self.parse_single_condition()?);
            let left_test = unwrap_test(left);
            left = BashExpr::Test(Box::new(if is_and {
                TestExpr::And(left_test, right)
            } else {
                TestExpr::Or(left_test, right)
            }));
        }
        Ok(left)
    }

    fn parse_single_condition(&mut self) -> ParseResult<BashExpr> {
        // Handle [ ... ] test syntax
        if self.check(&Token::LeftBracket) {
            return self.parse_single_bracket_test();
        }

        // Handle [[ ... ]] test syntax
        if self.check(&Token::DoubleLeftBracket) {
            return self.parse_double_bracket_test();
        }

        // Issue #133: Handle negated command/pipeline condition
        let negated = self.check(&Token::Not);
        if negated {
            self.advance(); // consume !
        }

        // Handle assignment-as-condition: `if pid=$(check_pid); then`
        if self.is_assignment_condition() {
            return self.parse_assignment_condition(negated);
        }

        // Handle subshell as condition: `if ( cmd1; cmd2 ); then`
        if self.check(&Token::LeftParen) {
            return self.parse_subshell_condition(negated);
        }

        // Issue #93, #133: Handle bare command / pipeline as condition
        if self.is_command_condition_start() {
            return self.parse_bare_command_condition(negated);
        }

        // If we consumed ! but didn't find a command, handle negated test expressions
        if negated {
            return self.parse_negated_test_fallback();
        }

        // Fallback to regular expression (for backwards compatibility)
        self.parse_expression()
    }

    /// Parse `[ cond1 -a cond2 ]` single-bracket test expression.
    fn parse_single_bracket_test(&mut self) -> ParseResult<BashExpr> {
        self.advance(); // consume [
        let expr = self.parse_test_body(false)?;
        self.expect(Token::RightBracket)?;
        Ok(BashExpr::Test(Box::new(expr)))
    }

    /// Parse `[[ cond1 && cond2 ]]` double-bracket test expression.
    fn parse_double_bracket_test(&mut self) -> ParseResult<BashExpr> {
        self.advance(); // consume [[
        let expr = self.parse_test_body(true)?;
        self.expect(Token::DoubleRightBracket)?;
        Ok(BashExpr::Test(Box::new(expr)))
    }

    /// Check if current position looks like an assignment-as-condition.
    /// Detect: Identifier + Assign + (CommandSubstitution|Variable|String) + (not Identifier)
    fn is_assignment_condition(&self) -> bool {
        matches!(self.peek(), Some(Token::Identifier(_)))
            && self.peek_ahead(1) == Some(&Token::Assign)
            && matches!(
                self.peek_ahead(2),
                Some(Token::CommandSubstitution(_) | Token::Variable(_) | Token::String(_))
            )
            && !matches!(self.peek_ahead(3), Some(Token::Identifier(_)))
    }

    /// Parse assignment-as-condition: `if pid=$(check_pid); then`
    fn parse_assignment_condition(&mut self, negated: bool) -> ParseResult<BashExpr> {
        let var_name = if let Some(Token::Identifier(n)) = self.peek() {
            n.clone()
        } else {
            unreachable!()
        };
        self.advance(); // consume variable name
        self.advance(); // consume =
        let value = self.parse_expression()?;
        let assign_stmt = BashStmt::Assignment {
            name: var_name,
            index: None,
            value,
            exported: false,
            span: Span::new(self.current_line, 0, self.current_line, 0),
        };
        let final_stmt = self.maybe_negate(assign_stmt, negated);
        Ok(BashExpr::CommandCondition(Box::new(final_stmt)))
    }

    /// Parse subshell as condition: `if ( cmd1; cmd2 ); then`
    fn parse_subshell_condition(&mut self, negated: bool) -> ParseResult<BashExpr> {
        let subshell = self.parse_subshell()?;
        let final_stmt = self.maybe_negate(subshell, negated);
        Ok(BashExpr::CommandCondition(Box::new(final_stmt)))
    }

    /// Check if current token starts a bare command condition.
    fn is_command_condition_start(&self) -> bool {
        match self.peek() {
            Some(Token::Identifier(name)) => !name.starts_with('-'),
            Some(Token::Variable(_)) => true,
            _ => false,
        }
    }

    /// Parse bare command or pipeline as condition.
    fn parse_bare_command_condition(&mut self, negated: bool) -> ParseResult<BashExpr> {
        let cmd = self.parse_condition_command()?;
        // Issue #133: If next token is Pipe, build a pipeline
        let stmt = if self.check(&Token::Pipe) {
            self.parse_pipeline_from(cmd)?
        } else {
            cmd
        };
        let final_stmt = self.maybe_negate(stmt, negated);
        Ok(BashExpr::CommandCondition(Box::new(final_stmt)))
    }

    /// Build a pipeline from an initial command.
    fn parse_pipeline_from(&mut self, first: BashStmt) -> ParseResult<BashStmt> {
        let mut commands = vec![first];
        while self.check(&Token::Pipe) {
            self.advance(); // consume |
            commands.push(self.parse_condition_command()?);
        }
        Ok(BashStmt::Pipeline {
            commands,
            span: Span::new(self.current_line, 0, self.current_line, 0),
        })
    }

    /// Wrap a statement in `Negated` if the negated flag is set.
    fn maybe_negate(&self, stmt: BashStmt, negated: bool) -> BashStmt {
        if negated {
            BashStmt::Negated {
                command: Box::new(stmt),
                span: Span::new(self.current_line, 0, self.current_line, 0),
            }
        } else {
            stmt
        }
    }

    /// Handle `! <test_expression>` when no command was found after `!`.
    fn parse_negated_test_fallback(&mut self) -> ParseResult<BashExpr> {
        let inner = self.parse_single_condition()?;
        match inner {
            BashExpr::Test(test_expr) => Ok(BashExpr::Test(Box::new(TestExpr::Not(test_expr)))),
            other => Ok(BashExpr::Test(Box::new(TestExpr::Not(Box::new(
                TestExpr::StringNonEmpty(other),
            ))))),
        }
    }

}

include!("parser_expr_methods_more.rs");

#[cfg(test)]
mod command_condition_start_pins {
    use super::*;

    /// Parse `input` and ask whether its first token starts a bare command condition.
    fn starts_command_condition(input: &str) -> bool {
        BashParser::new(input)
            .expect("input must tokenize")
            .is_command_condition_start()
    }

    #[test]
    fn test_is_command_condition_start_plain_identifier_is_command() {
        assert!(starts_command_condition("ls -l"));
        assert!(starts_command_condition("check_pid"));
    }

    #[test]
    fn test_is_command_condition_start_variable_is_command() {
        assert!(starts_command_condition("$runner"));
    }

    #[test]
    fn test_is_command_condition_start_leading_dash_identifier_is_not_command() {
        assert!(!starts_command_condition("-a"));
        assert!(!starts_command_condition("-verbose"));
    }

    #[test]
    fn test_is_command_condition_start_dash_only_at_the_front_matters() {
        // One character apart on each side of the `-` guard: a dash in the
        // middle of a name does not block, a dash at the front does.
        assert!(starts_command_condition("a-b"));
        assert!(!starts_command_condition("-b"));
    }

    #[test]
    fn test_is_command_condition_start_other_tokens_are_not_command() {
        assert!(!starts_command_condition("then"));
        assert!(!starts_command_condition("("));
        assert!(!starts_command_condition(""));
    }
}
