/// Convert a syn path to an underscore-joined string (e.g., `std::io` → `std_io`).
fn path_to_suffix(path: &syn::ExprPath) -> String {
    path.path
        .segments
        .iter()
        .map(|seg| seg.ident.to_string())
        .collect::<Vec<_>>()
        .join("_")
}

/// Check if a BinOp is a compound assignment operator (+=, -=, *=, /=, %=)
fn is_compound_assign(op: &BinOp) -> bool {
    matches!(
        op,
        BinOp::AddAssign(_)
            | BinOp::SubAssign(_)
            | BinOp::MulAssign(_)
            | BinOp::DivAssign(_)
            | BinOp::RemAssign(_)
            | BinOp::BitAndAssign(_)
            | BinOp::BitOrAssign(_)
            | BinOp::BitXorAssign(_)
            | BinOp::ShlAssign(_)
            | BinOp::ShrAssign(_)
    )
}

/// Desugar compound assignment: x += expr -> x = x + expr
fn compound_assign_to_binary_op(op: &BinOp) -> Result<BinaryOp> {
    match op {
        BinOp::AddAssign(_) => Ok(BinaryOp::Add),
        BinOp::SubAssign(_) => Ok(BinaryOp::Sub),
        BinOp::MulAssign(_) => Ok(BinaryOp::Mul),
        BinOp::DivAssign(_) => Ok(BinaryOp::Div),
        BinOp::RemAssign(_) => Ok(BinaryOp::Rem),
        BinOp::BitAndAssign(_) => Ok(BinaryOp::BitAnd),
        BinOp::BitOrAssign(_) => Ok(BinaryOp::BitOr),
        BinOp::BitXorAssign(_) => Ok(BinaryOp::BitXor),
        BinOp::ShlAssign(_) => Ok(BinaryOp::Shl),
        BinOp::ShrAssign(_) => Ok(BinaryOp::Shr),
        _ => Err(Error::Validation(
            "Unsupported compound assignment operator".to_string(),
        )),
    }
}

fn convert_compound_assign_stmt(expr_binary: &syn::ExprBinary) -> Result<Stmt> {
    // `x += v` is `x = x + v`, and the same for an element of an array.
    let value = Expr::Binary {
        op: compound_assign_to_binary_op(&expr_binary.op)?,
        left: Box::new(convert_expr(&expr_binary.left)?),
        right: Box::new(convert_expr(&expr_binary.right)?),
    };
    convert_assignment(&expr_binary.left, value)
}

include!("parser_convert_2.rs");
