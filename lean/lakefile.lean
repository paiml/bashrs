import Lake
open Lake DSL

package provableContracts where
  leanOptions := #[
    ⟨`autoImplicit, false⟩
  ]

@[default_target]
lean_lib ProvableContracts where
  srcDir := "."
