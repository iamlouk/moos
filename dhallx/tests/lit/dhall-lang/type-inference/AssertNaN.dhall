-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/AssertNaNA.dhall | FileCheck %s

-- CHECK: {{NaN ≡ NaN}}
