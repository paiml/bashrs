/// The arguments of `println!`, `eprintln!`, `print!` or `format!` as one text value (#1464).
fn convert_format_args(tokens: proc_macro2::TokenStream, macro_name: &str) -> Result<Expr> {
    let args = syn::punctuated::Punctuated::<SynExpr, syn::Token![,]>::parse_terminated
        .parse2(tokens)
        .map_err(|_| Error::Validation(format!("Invalid {macro_name}! arguments")))?;
    let mut args = args.iter();
    let Some(first) = args.next() else {
        return Ok(Expr::Literal(Literal::Str(String::new())));
    };
    let SynExpr::Lit(syn::ExprLit {
        lit: Lit::Str(format),
        ..
    }) = first
    else {
        if args.next().is_some() {
            return Err(Error::Validation(format!(
                "The first argument of {macro_name}! must be a string literal"
            )));
        }
        return convert_expr(first);
    };
    let values = FormatValues::read(args)?;
    let mut parts = Vec::new();
    let mut next = 0;
    for piece in placeholder::read(&format.value()).map_err(Error::Validation)? {
        let (arg, layout) = match piece {
            Piece::Text(text) => {
                parts.push(Expr::Literal(Literal::Str(text)));
                continue;
            }
            Piece::Value { arg, layout } => (arg, layout),
        };
        let index = match arg {
            Arg::Name(name) => {
                parts.push(with_layout(values.named(&name), layout));
                continue;
            }
            Arg::Index(index) => index,
            Arg::Next => {
                next += 1;
                next - 1
            }
        };
        let value = values.positional.get(index).ok_or_else(|| {
            Error::Validation(format!(
                "{macro_name}! has no argument for a placeholder of `{}`",
                format.value()
            ))
        })?;
        parts.push(with_layout(value.clone(), layout));
    }
    Ok(match parts.len() {
        0 => Expr::Literal(Literal::Str(String::new())),
        1 => parts.remove(0),
        _ => Expr::FunctionCall {
            name: "__format_concat".to_string(),
            args: parts,
        },
    })
}

/// The arguments after the format string. A named argument also has a position, as in Rust.
struct FormatValues {
    positional: Vec<Expr>,
    names: Vec<(String, usize)>,
}

impl FormatValues {
    fn read<'a>(args: impl Iterator<Item = &'a SynExpr>) -> Result<Self> {
        let mut values = Self {
            positional: Vec::new(),
            names: Vec::new(),
        };
        for arg in args {
            let value = match arg {
                SynExpr::Assign(named) => {
                    if let SynExpr::Path(name) = &*named.left {
                        values
                            .names
                            .push((path_to_suffix(name), values.positional.len()));
                    }
                    &*named.right
                }
                value => value,
            };
            values.positional.push(convert_expr(value)?);
        }
        Ok(values)
    }

    /// `{name}` is the argument of this name, else the variable.
    fn named(&self, name: &str) -> Expr {
        self.names
            .iter()
            .find(|(known, _)| known == name)
            .and_then(|(_, index)| self.positional.get(*index).cloned())
            .unwrap_or_else(|| Expr::Variable(name.to_string()))
    }
}

fn with_layout(value: Expr, layout: Layout) -> Expr {
    if layout == Layout::Plain {
        return value;
    }
    Expr::FunctionCall {
        name: "__format_layout".to_string(),
        args: vec![Expr::Literal(Literal::Str(layout.spec())), value],
    }
}

fn convert_macro_stmt(macro_stmt: &syn::StmtMacro) -> Result<Stmt> {
    let macro_path = &macro_stmt.mac.path;
    let macro_name = macro_path
        .segments
        .last()
        .ok_or_else(|| Error::Validation("Empty macro path".to_string()))?
        .ident
        .to_string();

    if macro_name != "println" && macro_name != "eprintln" && macro_name != "print" {
        return Err(Error::Validation(format!(
            "Unsupported macro: {macro_name}!"
        )));
    }

    let arg = convert_format_args(macro_stmt.mac.tokens.clone(), &macro_name)?;
    let func_name = print_macro_func_name(&macro_name);
    Ok(Stmt::Expr(Expr::FunctionCall {
        name: func_name.to_string(),
        args: vec![arg],
    }))
}

/// Convert an if-expression used in expression position (e.g., `let x = if c { a } else { b }`).
/// For simple single-expression branches: __if_expr(cond, then_val, else_val).
/// For multi-statement branches: Expr::Block([Stmt::If{...}]) to preserve all statements.
/// Check if an if-expression has any multi-statement branches.
fn has_multi_stmt_branch(expr_if: &syn::ExprIf) -> bool {
    if expr_if.then_branch.stmts.len() > 1 {
        return true;
    }
    if let Some((_, else_expr)) = &expr_if.else_branch {
        if let SynExpr::Block(block) = &**else_expr {
            return block.block.stmts.len() > 1;
        }
    }
    false
}

/// Extract the value from an else branch expression.
fn extract_else_value(else_expr: &SynExpr) -> Result<Expr> {
    match else_expr {
        SynExpr::Block(block) => extract_branch_value(&block.block),
        SynExpr::If(nested_if) => convert_if_expr(nested_if),
        other => convert_expr(other),
    }
}

fn convert_if_expr(expr_if: &syn::ExprIf) -> Result<Expr> {
    if has_multi_stmt_branch(expr_if) {
        let if_stmt = convert_if_stmt(expr_if)?;
        return Ok(Expr::Block(vec![if_stmt]));
    }

    let condition = convert_expr(&expr_if.cond)?;
    let then_value = extract_branch_value(&expr_if.then_branch)?;

    let else_value = if let Some((_, else_expr)) = &expr_if.else_branch {
        extract_else_value(else_expr)?
    } else {
        Expr::Literal(Literal::Str(String::new()))
    };

    Ok(Expr::FunctionCall {
        name: "__if_expr".to_string(),
        args: vec![condition, then_value, else_value],
    })
}

/// Extract the last expression from a block as the block's value.
fn extract_branch_value(block: &syn::Block) -> Result<Expr> {
    if let Some(last_stmt) = block.stmts.last() {
        match last_stmt {
            SynStmt::Expr(expr, None) => convert_expr(expr),
            SynStmt::Expr(expr, Some(_)) => convert_expr(expr),
            _ => Ok(Expr::Literal(Literal::Str(String::new()))),
        }
    } else {
        Ok(Expr::Literal(Literal::Str(String::new())))
    }
}

fn convert_if_stmt(expr_if: &syn::ExprIf) -> Result<Stmt> {
    let condition = convert_expr(&expr_if.cond)?;
    let then_block = convert_block(&expr_if.then_branch)?;
    let else_block = convert_else_block(&expr_if.else_branch)?;

    Ok(Stmt::If {
        condition,
        then_block,
        else_block,
    })
}

fn convert_else_block(
    else_branch: &Option<(syn::token::Else, Box<SynExpr>)>,
) -> Result<Option<Vec<Stmt>>> {
    let Some((_, else_expr)) = else_branch else {
        return Ok(None);
    };

    match &**else_expr {
        SynExpr::Block(block) => Ok(Some(convert_block(&block.block)?)),
        SynExpr::If(nested_if) => convert_else_if(nested_if),
        _ => Ok(None),
    }
}

fn convert_else_if(nested_if: &syn::ExprIf) -> Result<Option<Vec<Stmt>>> {
    let nested_condition = convert_expr(&nested_if.cond)?;
    let nested_then = convert_block(&nested_if.then_branch)?;
    let nested_else = convert_nested_else(&nested_if.else_branch)?;

    Ok(Some(vec![Stmt::If {
        condition: nested_condition,
        then_block: nested_then,
        else_block: nested_else,
    }]))
}

fn convert_nested_else(
    else_branch: &Option<(syn::token::Else, Box<SynExpr>)>,
) -> Result<Option<Vec<Stmt>>> {
    let Some((_, nested_else_expr)) = else_branch else {
        return Ok(None);
    };

    match &**nested_else_expr {
        SynExpr::Block(block) => Ok(Some(convert_block(&block.block)?)),
        SynExpr::If(_) => {
            // Recursively handle else-if-else-if chains
            let stmt = SynStmt::Expr((**nested_else_expr).clone(), None);
            Ok(Some(vec![convert_stmt(&stmt)?]))
        }
        _ => Ok(None),
    }
}

fn convert_repeat_expr(expr_repeat: &syn::ExprRepeat) -> Result<Expr> {
    let count = match &*expr_repeat.len {
        SynExpr::Lit(syn::ExprLit {
            lit: Lit::Int(count),
            ..
        }) => count.base10_parse::<usize>().ok(),
        _ => None,
    };
    let count = count.ok_or_else(|| {
        Error::Validation(format!(
            "Unsupported array length at line {}: it must be a number literal",
            line_of(&expr_repeat.len)
        ))
    })?;
    let value = convert_expr(&expr_repeat.expr)?;
    Ok(Expr::Array(vec![value; count]))
}

fn convert_block_expr(expr_block: &syn::ExprBlock) -> Result<Expr> {
    let mut stmts = Vec::new();
    for stmt in &expr_block.block.stmts {
        stmts.push(convert_stmt(stmt)?);
    }
    Ok(Expr::Block(stmts))
}

fn convert_let_expr(expr_let: &syn::ExprLet) -> Result<Expr> {
    let rhs = convert_expr(&expr_let.expr)?;
    match &*expr_let.pat {
        Pat::Lit(lit_pat) => {
            let lhs = convert_literal_expr(&syn::ExprLit {
                attrs: vec![],
                lit: lit_pat.lit.clone(),
            })?;
            Ok(Expr::Binary {
                op: BinaryOp::Eq,
                left: Box::new(rhs),
                right: Box::new(lhs),
            })
        }
        pattern => Err(Error::Validation(format!(
            "Unsupported `let` pattern in a condition at line {}: the shell has no `Option` or \
             `Result`",
            syn::spanned::Spanned::span(pattern).start().line
        ))),
    }
}

fn line_of(expr: &SynExpr) -> usize {
    syn::spanned::Spanned::span(expr).start().line
}

/// `t.1` is element 1 of the tuple `t`. A named field has no such place in the shell (#1503).
fn convert_field_expr(expr_field: &syn::ExprField) -> Result<Expr> {
    let syn::Member::Unnamed(position) = &expr_field.member else {
        return Err(named_field_error(expr_field));
    };
    Ok(Expr::Index {
        object: Box::new(convert_expr(&expr_field.base)?),
        index: Box::new(Expr::Literal(Literal::U32(position.index))),
    })
}

fn named_field_error(expr_field: &syn::ExprField) -> Error {
    let name = match &expr_field.member {
        syn::Member::Named(name) => name.to_string(),
        syn::Member::Unnamed(position) => position.index.to_string(),
    };
    let line = syn::spanned::Spanned::span(expr_field).start().line;
    Error::Validation(format!(
        "Unsupported field `.{name}` at line {line}: the shell has no structs. Use one variable for \
         each field"
    ))
}

fn cast_type(ty: &SynType) -> String {
    match ty {
        SynType::Path(path) => path
            .path
            .get_ident()
            .map_or_else(|| "?".to_string(), ToString::to_string),
        _ => "?".to_string(),
    }
}

fn convert_tuple_expr(expr_tuple: &syn::ExprTuple) -> Result<Expr> {
    let mut elements = Vec::new();
    for elem in &expr_tuple.elems {
        elements.push(convert_expr(elem)?);
    }
    Ok(Expr::Array(elements))
}

fn convert_expr(expr: &SynExpr) -> Result<Expr> {
    match expr {
        SynExpr::Lit(expr_lit) => convert_literal_expr(expr_lit),
        SynExpr::Path(expr_path) => convert_path_expr(expr_path),
        SynExpr::Call(expr_call) => convert_call_expr(expr_call),
        SynExpr::Binary(expr_binary) => convert_binary_expr(expr_binary),
        SynExpr::Unary(expr_unary) => convert_unary_expr(expr_unary),
        SynExpr::MethodCall(method_call) => convert_method_call_expr(method_call),
        SynExpr::Return(_) => Err(Error::Validation(format!(
            "Unsupported `return` inside an expression at line {}: write it as a statement",
            line_of(expr)
        ))),
        SynExpr::Paren(expr_paren) => convert_expr(&expr_paren.expr),
        SynExpr::Array(expr_array) => convert_array_expr(expr_array),
        SynExpr::Reference(expr_ref) => convert_reference_expr(expr_ref),
        SynExpr::If(expr_if) => convert_if_expr(expr_if),
        SynExpr::Range(range_expr) => convert_range_expr(range_expr),
        SynExpr::Macro(expr_macro) => convert_macro_expr(expr_macro),
        SynExpr::Index(expr_index) => {
            let object = convert_expr(&expr_index.expr)?;
            let index = convert_expr(&expr_index.index)?;
            Ok(Expr::Index {
                object: Box::new(object),
                index: Box::new(index),
            })
        }
        SynExpr::Repeat(expr_repeat) => convert_repeat_expr(expr_repeat),
        SynExpr::Block(expr_block) => convert_block_expr(expr_block),
        SynExpr::Cast(expr_cast) => Ok(Expr::FunctionCall {
            name: "__cast".to_string(),
            args: vec![
                Expr::Literal(Literal::Str(cast_type(&expr_cast.ty))),
                convert_expr(&expr_cast.expr)?,
            ],
        }),
        SynExpr::Match(expr_match) => {
            let match_stmt = convert_match_stmt(expr_match)?;
            Ok(Expr::Block(vec![match_stmt]))
        }
        SynExpr::Tuple(expr_tuple) => convert_tuple_expr(expr_tuple),
        SynExpr::Closure(closure) => Err(closure_error(closure, None)),
        SynExpr::Let(expr_let) => convert_let_expr(expr_let),
        SynExpr::Struct(_) => Err(Error::Validation(format!(
            "Unsupported struct value at line {}: the shell has no structs. Use one variable for \
             each field",
            line_of(expr)
        ))),
        SynExpr::Field(expr_field) => convert_field_expr(expr_field),
        other => Err(unsupported_expr_error(other)),
    }
}

fn convert_array_expr(expr_array: &syn::ExprArray) -> Result<Expr> {
    let mut elements = Vec::new();
    for elem in &expr_array.elems {
        elements.push(convert_expr(elem)?);
    }
    Ok(Expr::Array(elements))
}

fn convert_reference_expr(expr_ref: &syn::ExprReference) -> Result<Expr> {
    // &[...] -> unwrap reference, convert inner array expression
    // &expr -> unwrap reference, convert inner expression
    convert_expr(&expr_ref.expr)
}

/// Map a print-family macro name to its rash function name.
fn print_macro_func_name(macro_name: &str) -> &'static str {
    match macro_name {
        "eprintln" => "rash_eprintln",
        "print" => "rash_print",
        _ => "rash_println",
    }
}

fn convert_macro_expr_vec(tokens: proc_macro2::TokenStream) -> Result<Expr> {
    let token_str = tokens.to_string();
    let array_str = format!("[{token_str}]");
    if let Ok(parsed) = syn::parse_str::<syn::ExprArray>(&array_str) {
        return convert_array_expr(&parsed);
    }
    Err(Error::Validation(
        "Could not parse vec! arguments".to_string(),
    ))
}


include!("parser_convert.rs");

/// Human-readable name of a `syn` expression kind, for diagnostics.
fn expr_kind_name(expr: &SynExpr) -> &'static str {
    match expr {
        SynExpr::Try(_) => "`?` (try operator)",
        SynExpr::Unsafe(_) => "`unsafe` block",
        SynExpr::Async(_) => "`async` block",
        SynExpr::Await(_) => "`.await`",
        SynExpr::ForLoop(_) => "`for` loop in expression position",
        SynExpr::While(_) => "`while` loop in expression position",
        SynExpr::Loop(_) => "`loop` in expression position",
        SynExpr::Break(_) => "`break`",
        SynExpr::Continue(_) => "`continue`",
        SynExpr::Assign(_) => "assignment in expression position",
        SynExpr::Const(_) => "`const` block",
        SynExpr::Infer(_) => "`_` placeholder",
        SynExpr::RawAddr(_) => "raw address-of (`&raw`)",
        SynExpr::TryBlock(_) => "`try` block",
        SynExpr::Yield(_) => "`yield`",
        SynExpr::Verbatim(_) => "unparsed (verbatim) expression",
        _ => "unrecognised expression",
    }
}

/// Build the "Unsupported expression type" error, naming the expression kind
/// and its source line (issue #521). The message keeps the original prefix so
/// diagnostic categorisation is unchanged.
fn unsupported_expr_error(expr: &SynExpr) -> Error {
    let line = syn::spanned::Spanned::span(expr).start().line;
    Error::Validation(format!(
        "Unsupported expression type: {} at line {line}",
        expr_kind_name(expr)
    ))
}
