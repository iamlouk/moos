-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionApplicationNormalizeResultA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True ≡ True}}
