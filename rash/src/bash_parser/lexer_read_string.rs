impl Lexer {
    fn read_heredoc(&mut self) -> Result<Token, LexerError> {
        let delimiter = self.read_heredoc_delimiter()?;
        self.skip_to_next_line();

        // Read heredoc content until we find a line matching the delimiter
        let content = self.read_heredoc_content(&delimiter, false);

        Ok(Token::Heredoc { delimiter, content })
    }

    /// BUG-007 FIX: Read indented heredoc (<<-DELIMITER)
    /// In indented heredocs, leading tabs are stripped from content lines
    /// and the delimiter can be indented with tabs
    fn read_heredoc_indented(&mut self) -> Result<Token, LexerError> {
        let delimiter = self.read_heredoc_delimiter()?;
        self.skip_to_next_line();

        // Read heredoc content - strip leading tabs
        let content = self.read_heredoc_content(&delimiter, true);

        Ok(Token::Heredoc { delimiter, content })
    }

    /// Skip spaces and tabs.
    fn skip_spaces_and_tabs(&mut self) {
        while !self.is_at_end() && (self.current_char() == ' ' || self.current_char() == '\t') {
            self.advance();
        }
    }

    /// Read a heredoc delimiter, handling optional quoting (<<'EOF' or <<"EOF").
    /// BUG-006 FIX: Handle quoted delimiters.
    fn read_heredoc_delimiter(&mut self) -> Result<String, LexerError> {
        // Skip any leading whitespace
        self.skip_spaces_and_tabs();

        // Check for quoted delimiter
        let quote_char =
            if !self.is_at_end() && (self.current_char() == '\'' || self.current_char() == '"') {
                let q = self.current_char();
                self.advance(); // skip opening quote
                Some(q)
            } else {
                None
            };

        // Read delimiter characters
        let delimiter = match quote_char {
            Some(q) => self.read_quoted_delimiter(q),
            None => self.read_bare_delimiter(),
        };

        if delimiter.is_empty() {
            let ch = if self.is_at_end() {
                '\0'
            } else {
                self.current_char()
            };
            return Err(LexerError::UnexpectedChar(ch, self.line, self.column));
        }

        Ok(delimiter)
    }

    /// Delimiter characters up to the closing quote `q`, which is consumed.
    fn read_quoted_delimiter(&mut self, q: char) -> String {
        let mut delimiter = String::new();
        while !self.is_at_end() {
            if self.current_char() == q {
                self.advance(); // skip closing quote
                break;
            }
            delimiter.push(self.advance());
        }
        delimiter
    }

    /// An unquoted delimiter: alphanumerics and underscores.
    fn read_bare_delimiter(&mut self) -> String {
        let mut delimiter = String::new();
        while !self.is_at_end() {
            let ch = self.current_char();
            if !(ch.is_alphanumeric() || ch == '_') {
                break;
            }
            delimiter.push(self.advance());
        }
        delimiter
    }

    /// Skip to the end of the current line and consume the newline character.
    fn skip_to_next_line(&mut self) {
        while !self.is_at_end() && self.current_char() != '\n' {
            self.advance();
        }
        if !self.is_at_end() {
            self.advance(); // skip newline
        }
    }

    /// A heredoc line as compared with the delimiter, and as added to the content.
    fn heredoc_line(line: &str, strip_tabs: bool) -> (&str, &str) {
        if strip_tabs {
            let stripped = line.trim_start_matches('\t');
            (stripped, stripped)
        } else {
            (line.trim(), line)
        }
    }

    /// Append a line to heredoc content, separated from the previous one by a newline.
    fn push_heredoc_line(content: &mut String, line: &str) {
        if !content.is_empty() {
            content.push('\n');
        }
        content.push_str(line);
    }

    /// Read heredoc content lines until a line matches the delimiter.
    /// If `strip_tabs` is true, leading tabs are stripped from each line (<<- mode).
    fn read_heredoc_content(&mut self, delimiter: &str, strip_tabs: bool) -> String {
        let mut content = String::new();
        let mut current_line = String::new();

        while !self.is_at_end() {
            if self.current_char() != '\n' {
                current_line.push(self.advance());
                continue;
            }

            let (check_line, line_to_add) = Self::heredoc_line(&current_line, strip_tabs);
            if check_line == delimiter {
                // Don't consume the trailing newline — let it become a
                // Token::Newline so the parser sees the statement boundary.
                break;
            }

            // Not delimiter - add line to content (with newline)
            Self::push_heredoc_line(&mut content, line_to_add);
            current_line.clear();

            self.advance(); // skip newline
        }

        // Handle delimiter on last line without trailing newline
        if !current_line.is_empty() {
            let (check_line, line_to_add) = Self::heredoc_line(&current_line, strip_tabs);
            if check_line != delimiter {
                Self::push_heredoc_line(&mut content, line_to_add);
            }
        }

        content
    }

    /// Issue #61: Read a here-string (<<< word)
    /// Here-strings provide a single word/string to stdin
    /// Examples:
    ///   cat <<< "hello world"
    ///   read word <<< hello
    ///   cmd <<< "$variable"
    fn read_herestring(&mut self) -> Result<Token, LexerError> {
        // Skip whitespace after <<<
        self.skip_spaces_and_tabs();

        if self.is_at_end() {
            return Err(LexerError::UnexpectedChar('\0', self.line, self.column));
        }

        let ch = self.current_char();
        let content = if ch == '"' || ch == '\'' {
            self.read_quoted_herestring(ch)
        } else {
            self.read_bare_herestring()
        };
        Ok(Token::HereString(content))
    }

    /// The body of a quoted here-string; the cursor is on the opening quote.
    fn read_quoted_herestring(&mut self, quote: char) -> String {
        self.advance(); // skip opening quote
        let mut content = String::new();

        while !self.is_at_end() {
            let c = self.current_char();
            if c == quote {
                self.advance(); // skip closing quote
                break;
            } else if c == '\\' && quote == '"' {
                // Handle escape sequences in double quotes
                self.advance();
                if !self.is_at_end() {
                    content.push(self.advance());
                }
            } else {
                content.push(self.advance());
            }
        }
        content
    }

    /// An unquoted here-string word (or $variable).
    fn read_bare_herestring(&mut self) -> String {
        let mut content = String::new();

        while !self.is_at_end() {
            let c = self.current_char();
            // Stop at whitespace, newline, pipe, or other shell metacharacters
            if c.is_whitespace() || c == '\n' || c == '|' || c == ';' || c == '&' {
                break;
            }
            content.push(self.advance());
        }
        content
    }

    /// Push what the escape `\<escaped>` stands for inside a quoted string.
    fn push_string_escape(string: &mut String, escaped: char) {
        match escaped {
            'n' => string.push('\n'),
            't' => string.push('\t'),
            'r' => string.push('\r'),
            '\\' => string.push('\\'),
            _ => {
                string.push('\\');
                string.push(escaped);
            }
        }
    }

    /// Read the character after a `\` in a double-quoted string.
    ///
    /// The shell drops a `\` and the line break after it. Only a string without a
    /// `$` or a backquote needs that here, because it may be written in single
    /// quotes. Any other stays in double quotes, where the shell does it, and the
    /// pair may be text there: `"$(echo 'a\` with `b')"` on the next line.
    fn read_string_escape(&mut self, string: &mut String) {
        match self.advance() {
            '\n' if !string.contains(['$', '`']) => {}
            escaped => Self::push_string_escape(string, escaped),
        }
    }

    /// Follow `$(...)` nesting inside a quoted string: `ch` was just pushed.
    fn track_command_substitution(&mut self, ch: char, depth: &mut i32, string: &mut String) {
        if ch == '$' && !self.is_at_end() && self.current_char() == '(' {
            // Entering command substitution $(...)
            // Issue #59: Handle nested quotes inside command substitution
            string.push(self.advance()); // push '('
            *depth += 1;
        } else if ch == '(' && *depth > 0 {
            // Nested parenthesis inside command substitution
            *depth += 1;
        } else if ch == ')' && *depth > 0 {
            // Closing parenthesis - might be end of command substitution
            *depth -= 1;
        }
    }

    /// Read `'text'`, in which the shell gives no character a special meaning.
    ///
    /// A string token holds text as it would stand in double quotes once it has
    /// a `$` or a backquote in it, so a literal one is escaped. Without that,
    /// `'$(cmd)'` would be written back as `"$(cmd)"` and run the command.
    fn read_single_quoted(&mut self) -> Result<Token, LexerError> {
        let (start_line, start_col) = (self.line, self.column);
        self.advance(); // skip opening quote
        let mut text = String::new();
        while !self.is_at_end() && self.current_char() != '\'' {
            text.push(self.advance());
        }
        if self.is_at_end() {
            return Err(LexerError::UnterminatedString(start_line, start_col));
        }
        self.advance(); // skip closing quote
        if text.contains(['$', '`']) {
            text = text
                .replace('\\', "\\\\")
                .replace('$', "\\$")
                .replace('`', "\\`");
        }
        Ok(Token::String(text))
    }

    fn read_string(&mut self, quote: char) -> Result<Token, LexerError> {
        if quote == '\'' {
            return self.read_single_quoted();
        }
        let start_line = self.line;
        let start_col = self.column;

        self.advance(); // skip opening quote
        let mut string = String::new();

        // Track nesting depth for command substitutions $(...)
        // When inside a command substitution, quotes are part of the command,
        // not terminators for the outer string.
        let mut cmd_subst_depth = 0;

        while !self.is_at_end() {
            let ch = self.current_char();

            // Only treat quote as terminator if we're not inside a command substitution
            if ch == quote && cmd_subst_depth == 0 {
                break;
            }

            // Advance past the character
            let ch = self.advance();

            if ch == '\\' && !self.is_at_end() {
                self.read_string_escape(&mut string);
                continue;
            }

            string.push(ch);
            self.track_command_substitution(ch, &mut cmd_subst_depth, &mut string);
        }

        if self.is_at_end() {
            return Err(LexerError::UnterminatedString(start_line, start_col));
        }

        self.advance(); // skip closing quote
        Ok(Token::String(string))
    }

    fn read_number(&mut self) -> Result<Token, LexerError> {
        let mut num_str = String::new();

        while !self.is_at_end() && self.current_char().is_ascii_digit() {
            num_str.push(self.advance());
            self.join_lines();
        }

        // If followed by ':' + digit, treat as word (port mapping 8080:8080, version 1:2:3)
        if !self.is_at_end()
            && self.current_char() == ':'
            && self.peek_char(1).is_some_and(|c| c.is_ascii_digit())
        {
            num_str.push(self.advance()); // consume ':'
            while !self.is_at_end()
                && (self.current_char().is_ascii_digit() || self.current_char() == ':')
            {
                num_str.push(self.advance());
            }
            return Ok(Token::Identifier(num_str));
        }

        num_str
            .parse::<i64>()
            .map(Token::Number)
            .map_err(|_| LexerError::InvalidNumber(num_str))
    }

    fn read_identifier_or_keyword(&mut self) -> Token {
        let mut ident = String::new();
        let mut has_special_chars = false;

        while !self.is_at_end() {
            let ch = self.current_char();
            if ch.is_alphanumeric() || ch == '_' {
                ident.push(self.advance());
            } else if self.is_ident_continuation_char(ch) || self.is_ident_separator_with_next(ch) {
                has_special_chars = true;
                ident.push(self.advance());
            } else {
                break;
            }
            self.join_lines();
        }

        // Keywords can only match if the identifier has no special characters
        if !has_special_chars {
            if let Some(keyword) = Self::lookup_keyword(&ident) {
                return keyword;
            }
        }
        Token::Identifier(ident)
    }

    /// Characters that are always allowed as identifier continuations (paths, globs).
    fn is_ident_continuation_char(&self, ch: char) -> bool {
        ch == '/' || ch == '*' || ch == '?'
    }

    /// Characters that are allowed in identifiers only when followed by an
    /// alphanumeric character (or '/' for colon in URLs like http://...).
    /// BUG-010 FIX: Allow dashes in identifiers for function names like my-func.
    fn is_ident_separator_with_next(&self, ch: char) -> bool {
        if !matches!(ch, '-' | '.' | ':' | '@') {
            return false;
        }
        match self.next_joined_char() {
            Some(next) => next.is_alphanumeric() || (ch == ':' && next == '/'),
            None => false,
        }
    }

    /// Look up a keyword token from an identifier string.
    /// Returns `None` if the string is not a keyword.
    fn lookup_keyword(ident: &str) -> Option<Token> {
        match ident {
            "if" => Some(Token::If),
            "then" => Some(Token::Then),
            "elif" => Some(Token::Elif),
            "else" => Some(Token::Else),
            "fi" => Some(Token::Fi),
            "for" => Some(Token::For),
            "while" => Some(Token::While),
            "until" => Some(Token::Until),
            "select" => Some(Token::Select),
            "do" => Some(Token::Do),
            "done" => Some(Token::Done),
            "case" => Some(Token::Case),
            "esac" => Some(Token::Esac),
            "in" => Some(Token::In),
            "function" => Some(Token::Function),
            "return" => Some(Token::Return),
            "export" => Some(Token::Export),
            "local" => Some(Token::Local),
            "coproc" => Some(Token::Coproc),
            _ => None,
        }
    }

    fn read_bare_word(&mut self) -> Token {
        let mut word = String::new();

        loop {
            self.join_lines();
            if self.is_at_end() {
                break;
            }
            let ch = self.current_char();

            // Handle escape sequences (e.g., \; in find -exec ... \;)
            if ch == '\\' {
                word.push(self.advance()); // include backslash
                if !self.is_at_end() {
                    word.push(self.advance()); // include escaped char
                }
                continue;
            }

            // Handle extended glob patterns inline: @(...), +(...), ?(...), !(...)
            if self.is_extended_glob_start(ch) {
                self.read_inline_extended_glob(&mut word);
            } else if Self::is_bare_word_char(ch) {
                word.push(self.advance());
            } else {
                break;
            }
        }

        Token::Identifier(word)
    }

    /// Check if the current character starts an extended glob pattern: @(, +(, ?(, !(
    fn is_extended_glob_start(&self, ch: char) -> bool {
        matches!(ch, '@' | '+' | '?' | '!') && self.peek_char(1) == Some('(')
    }

    /// Read an extended glob pattern (@(...), +(...), etc.) and append it to `word`.
    fn read_inline_extended_glob(&mut self, word: &mut String) {
        word.push(self.advance()); // push @/+/?/!
        word.push(self.advance()); // push (
        let mut depth = 1;
        while !self.is_at_end() && depth > 0 {
            let c = self.current_char();
            if c == '(' {
                depth += 1;
            } else if c == ')' {
                depth -= 1;
                if depth == 0 {
                    word.push(self.advance());
                    break;
                }
            }
            word.push(self.advance());
        }
    }

}

include!("lexer_read_operators.rs");
