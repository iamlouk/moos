-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionApplicationNormalizeResultA.dhall | FileCheck %s

-- CHECK: {{True ≡ True}}
