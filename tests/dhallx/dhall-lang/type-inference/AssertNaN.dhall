-- RUN: %dhall --check %lang/tests/type-inference/success/unit/AssertNaNA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{NaN ≡ NaN}}
